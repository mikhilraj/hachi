//! Contract archive transport, checking and locked extraction.
use contracts_application::BundleRef;
use contracts_domain::{
    check_safe_rel_path,
    policy::{ENV_CONTRACT_BUNDLE_PATH, local_override},
    validate_bundle_url, verify_digest,
};
use shared_digest_infrastructure::{Digest, Sha256};
use shared_kernel_domain::error::{HachiError, Result};
use shared_stack_infrastructure::cache::{cache_root, is_offline, lock_file_exclusive};
use std::{
    collections::BTreeSet,
    env,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

/// Maximum permitted archive size (256 MiB) and entry count (4096) for bundle extraction.
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 4096;

/// Compute `sha256:<64 hex>` digest of a file on disk.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).map_err(|source| HachiError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|source| HachiError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

fn is_ci_env() -> bool {
    matches!(
        env::var("CI").ok().as_deref(),
        Some("true" | "1" | "TRUE" | "yes")
    )
}

fn contract_cache_dir(id: &str, version: &str, bundle_sha256: &str) -> Result<PathBuf> {
    let short = bundle_sha256
        .strip_prefix("sha256:")
        .unwrap_or(bundle_sha256)
        .chars()
        .take(16)
        .collect::<String>();
    Ok(cache_root()?
        .join("contracts")
        .join(id)
        .join(format!("{version}-{short}")))
}

// With --numeric-owner, GNU tar prints "mode uid/gid size" and bsdtar prints
// "mode links uid gid size". An unrecognized size must never count as zero.
fn listed_entry_size(parts: &[&str]) -> Result<u64> {
    let column = if parts.get(1).is_some_and(|owner| owner.contains('/')) {
        2
    } else {
        4
    };
    parts
        .get(column)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| {
            HachiError::InvalidManifest("cannot determine uncompressed tar entry size".into())
        })
}

/// Inspect a `.tar.gz` archive with `tar -tvzf` and reject symlinks, hardlinks, devices,
/// traversal, absolute paths, and entry/size caps before extracting.
pub fn validate_and_extract_tarball(archive: &Path, dest: &Path) -> Result<()> {
    let list = Command::new("tar")
        .args(["--numeric-owner", "-tvzf"])
        .arg(archive)
        .output()
        .map_err(|source| HachiError::Io {
            path: archive.to_path_buf(),
            source,
        })?;
    if !list.status.success() {
        return Err(HachiError::InvalidManifest(format!(
            "tar inspection failed for {}: {}",
            archive.display(),
            String::from_utf8_lossy(&list.stderr)
        )));
    }
    let stdout = String::from_utf8_lossy(&list.stdout);
    let mut entries = 0usize;
    let mut total_bytes = 0u64;
    for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
        entries += 1;
        if entries > MAX_ARCHIVE_ENTRIES {
            return Err(HachiError::InvalidManifest(format!(
                "archive {} exceeds max entry count ({MAX_ARCHIVE_ENTRIES})",
                archive.display()
            )));
        }
        let kind = line.chars().next().unwrap_or('?');
        if !matches!(kind, '-' | 'd') {
            return Err(HachiError::PathEscape(format!(
                "forbidden tar entry type '{kind}' in {}: {line}",
                archive.display()
            )));
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        total_bytes = total_bytes.saturating_add(listed_entry_size(&parts)?);
        if total_bytes > MAX_ARCHIVE_BYTES {
            return Err(HachiError::InvalidManifest(format!(
                "archive {} exceeds max uncompressed size ({MAX_ARCHIVE_BYTES} bytes)",
                archive.display()
            )));
        }
        if let Some(name) = parts.last() {
            let trimmed = name.trim_end_matches('/');
            if !trimmed.is_empty() && trimmed != "." {
                check_safe_rel_path(trimmed)?;
            }
        }
    }
    fs::create_dir_all(dest).map_err(|source| HachiError::Io {
        path: dest.to_path_buf(),
        source,
    })?;
    let extract = Command::new("tar")
        .args(["-xzf"])
        .arg(archive)
        .arg("-C")
        .arg(dest)
        .output()
        .map_err(|source| HachiError::Io {
            path: archive.to_path_buf(),
            source,
        })?;
    if !extract.status.success() {
        return Err(HachiError::InvalidManifest(format!(
            "tar extraction failed for {}: {}",
            archive.display(),
            String::from_utf8_lossy(&extract.stderr)
        )));
    }
    Ok(())
}

fn download_https(url: &str, dest: &Path) -> Result<()> {
    validate_bundle_url(url)?;
    let out = Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--output",
        ])
        .arg(dest)
        .arg(url)
        .output()
        .map_err(|source| HachiError::Io {
            path: dest.to_path_buf(),
            source,
        })?;
    if !out.status.success() {
        return Err(HachiError::InvalidManifest(format!(
            "failed to download {url}: {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    Ok(())
}

pub(crate) fn ensure_bundle_extracted(
    bundle: BundleRef<'_>,
    offline: bool,
    strict_pin: bool,
) -> Result<PathBuf> {
    let BundleRef {
        id,
        version,
        url,
        expected_bundle_sha256,
        expected_manifest_sha256,
        manifest_name,
    } = bundle;
    let requested = env::var(ENV_CONTRACT_BUNDLE_PATH).ok();
    if let Some(local_override) = local_override(requested.as_deref(), strict_pin, is_ci_env())? {
        let p = PathBuf::from(local_override);
        if p.join(manifest_name).is_file() {
            return Ok(p);
        }
        return Err(HachiError::NotFound(format!(
            "{ENV_CONTRACT_BUNDLE_PATH} does not contain {manifest_name}: {}",
            p.display()
        )));
    }

    let cache_dir = contract_cache_dir(id, version, expected_bundle_sha256)?;
    let extracted_dir = cache_dir.join("extracted");
    let archive_path = cache_dir.join("bundle.tar.gz");
    let offline = offline || is_offline(false);
    if offline && !archive_path.is_file() {
        return Err(HachiError::OfflineCacheMiss {
            version: format!("{id}@{version}"),
            cache_dir,
        });
    }
    fs::create_dir_all(&cache_dir).map_err(|e| HachiError::io(&cache_dir, e))?;
    let _lock = lock_file_exclusive(&cache_dir.join("bundle.lock"))?;
    if !archive_path.is_file() {
        if offline {
            return Err(HachiError::OfflineCacheMiss {
                version: format!("{id}@{version}"),
                cache_dir,
            });
        }
        let tmp_archive = cache_dir.join("bundle.tar.gz.tmp");
        download_https(url, &tmp_archive)?;
        let actual = sha256_file(&tmp_archive)?;
        if let Err(e) = verify_digest(id, version, expected_bundle_sha256, actual) {
            let _ = fs::remove_file(&tmp_archive);
            return Err(e);
        }
        fs::rename(&tmp_archive, &archive_path).map_err(|source| HachiError::Io {
            path: archive_path.clone(),
            source,
        })?;
    } else {
        verify_digest(
            id,
            version,
            expected_bundle_sha256,
            sha256_file(&archive_path)?,
        )?;
    }

    let tmp_extract = cache_dir.join("extracted.tmp");
    if tmp_extract.exists() {
        let _ = fs::remove_dir_all(&tmp_extract);
    }
    validate_and_extract_tarball(&archive_path, &tmp_extract)?;
    let tmp_manifest = tmp_extract.join(manifest_name);
    if !tmp_manifest.is_file() {
        let _ = fs::remove_dir_all(&tmp_extract);
        return Err(HachiError::InvalidManifest(format!(
            "bundle {id}@{version} missing required {manifest_name}"
        )));
    }
    let actual_manifest = sha256_file(&tmp_manifest)?;
    if let Err(e) = verify_digest(id, version, expected_manifest_sha256, actual_manifest) {
        let _ = fs::remove_dir_all(&tmp_extract);
        return Err(e);
    }
    // A manifest digest covers neither extracted crates nor fixture contents. Compare
    // every payload with a fresh extraction of the verified archive before reusing it.
    if extracted_dir.exists() {
        let matches = same_payload(&tmp_extract, &extracted_dir);
        fs::remove_dir_all(&tmp_extract).map_err(|e| HachiError::io(&tmp_extract, e))?;
        if !matches? {
            return Err(HachiError::InvalidManifest(format!(
                "cached payload for {id}@{version} differs from the verified archive; remove {} and retry",
                extracted_dir.display()
            )));
        }
        return Ok(extracted_dir);
    }
    fs::rename(&tmp_extract, &extracted_dir).map_err(|source| HachiError::Io {
        path: extracted_dir.clone(),
        source,
    })?;
    Ok(extracted_dir)
}

fn same_payload(expected: &Path, cached: &Path) -> Result<bool> {
    let list = |dir: &Path| {
        fs::read_dir(dir)
            .and_then(|entries| {
                entries
                    .map(|e| e.map(|f| f.file_name()))
                    .collect::<std::io::Result<BTreeSet<_>>>()
            })
            .map_err(|e| HachiError::io(dir, e))
    };
    let names = list(expected)?;
    if cached.is_symlink() || !cached.is_dir() || names != list(cached)? {
        return Ok(false);
    }
    for name in names {
        let a = expected.join(&name);
        let b = cached.join(&name);
        let equal = if a.is_dir() {
            same_payload(&a, &b)?
        } else {
            b.is_file() && !b.is_symlink() && sha256_file(&a)? == sha256_file(&b)?
        };
        if !equal {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod archive_tests {
    use super::listed_entry_size;

    #[test]
    fn sizes_from_gnu_and_bsd_tar_use_numeric_owner_columns() {
        for line in [
            "-rw-r--r-- 501/20 268435457 2026-12-19 20:15 ./demo",
            "-rw-r--r--  0 501 20 268435457 Dec 19 20:15 ./demo",
        ] {
            let fields: Vec<_> = line.split_whitespace().collect();
            assert_eq!(listed_entry_size(&fields).unwrap(), 268435457);
        }
        assert!(listed_entry_size(&["-rw-r--r--", "0/0", "?", "2026-12-19"]).is_err());
    }
}
