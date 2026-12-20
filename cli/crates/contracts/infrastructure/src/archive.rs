//! Contract archive transport, checking and locked extraction.
use contracts_application::BundleRef;
use contracts_domain::{
    policy::{ENV_CONTRACT_BUNDLE_PATH, local_override},
    validate_bundle_url, verify_digest,
};
use shared_archive_infrastructure::{self as archive, ArchiveError, MAX_STREAM};
use shared_digest_infrastructure::{Digest, Sha256, finalize_hex};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::{proc, publication::temp_name};
use shared_stack_infrastructure::cache::{cache_root, is_offline, lock_file_exclusive};
use std::{
    collections::BTreeSet,
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    time::Duration,
};

/// Compute `sha256:<64 hex>` digest of a file on disk.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).map_err(|source| HachiError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        proc::check_cancelled()?;
        let n = file.read(&mut buf).map_err(|source| HachiError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("sha256:{}", finalize_hex(hasher)))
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

/// Extract a bounded gzip archive, publishing only a complete validated tree.
pub fn validate_and_extract_tarball(file: &Path, dest: &Path) -> Result<()> {
    archive::extract(file, dest, || proc::check_cancelled().is_err()).map_err(|error| match error {
        ArchiveError::Cancelled => HachiError::Cancelled,
        ArchiveError::Entry(name) => HachiError::PathEscape(format!(
            "forbidden tar entry type in {}: {name}",
            file.display()
        )),
        ArchiveError::Path(name) => HachiError::PathEscape(format!(
            "invalid contract path in {}: {name}",
            file.display()
        )),
        error => HachiError::InvalidManifest(format!("{}: {error}", file.display())),
    })
}

/// The supervisor must not block on disk writes. Keep at most 1,024 of
/// its 8 KiB chunks in flight, aborting if storage cannot keep up.
fn stream_download(
    cmd: &mut Command,
    file: File,
    path: &Path,
    timeout: Duration,
    max_bytes: u64,
) -> Result<()> {
    let out = std::thread::scope(|scope| -> Result<_> {
        let (send, receive) = mpsc::sync_channel::<Box<[u8]>>(1024);
        let writer = scope.spawn(move || -> io::Result<()> {
            let mut file = io::BufWriter::new(file);
            for chunk in receive {
                file.write_all(&chunk)?;
            }
            file.flush()
        });
        let mut left = max_bytes;
        let mut sink = move |data: &[u8]| {
            left = left
                .checked_sub(data.len() as u64)
                .ok_or_else(|| io::Error::other("archive limit exceeded"))?;
            send.try_send(data.into())
                .map_err(|_| io::Error::other("archive writer unavailable or too slow"))
        };
        let result =
            proc::run_scoped_command_with_stdout(cmd, timeout, 64 * 1024, Some(&mut sink), |e| {
                HachiError::io(path, e)
            });
        drop(sink);
        let written = writer
            .join()
            .map_err(|_| HachiError::io(path, io::Error::other("archive writer failed")))?;
        let output = result?;
        written.map_err(|e| HachiError::io(path, e))?;
        Ok(output)
    })?;
    if out.timed_out || out.stdout_pipe_timed_out || out.stderr_pipe_timed_out {
        return Err(HachiError::InvalidManifest(
            "contract download timed out".into(),
        ));
    }
    if !out.status.success() {
        return Err(HachiError::InvalidManifest(format!(
            "contract download failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    proc::check_cancelled()
}

/// Remove only the fresh temporary files owned by this extraction.
struct Pending {
    dir: PathBuf,
    archive: Option<PathBuf>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(path) = &self.archive {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub(crate) fn ensure_bundle_extracted(
    bundle: BundleRef<'_>,
    offline: bool,
    strict_pin: bool,
) -> Result<PathBuf> {
    proc::check_cancelled()?;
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

    let mut pending = Pending {
        dir: cache_dir.join(temp_name("extracted")),
        archive: None,
    };
    if !archive_path.is_file() {
        if offline {
            return Err(HachiError::OfflineCacheMiss {
                version: format!("{id}@{version}"),
                cache_dir,
            });
        }
        validate_bundle_url(url)?;
        let tmp = cache_dir.join(temp_name("bundle"));
        let file = File::create_new(&tmp).map_err(|e| HachiError::io(&tmp, e))?;
        pending.archive = Some(tmp);
        stream_download(
            &mut archive::curl(url),
            file,
            pending.archive.as_deref().unwrap(),
            Duration::from_secs(190),
            MAX_STREAM,
        )?;
    }
    let source = pending.archive.as_deref().unwrap_or(&archive_path);
    verify_digest(id, version, expected_bundle_sha256, sha256_file(source)?)?;
    validate_and_extract_tarball(source, &pending.dir)?;
    let tmp_manifest = pending.dir.join(manifest_name);
    if !tmp_manifest.is_file() {
        return Err(HachiError::InvalidManifest(format!(
            "bundle {id}@{version} missing required {manifest_name}"
        )));
    }
    verify_digest(
        id,
        version,
        expected_manifest_sha256,
        sha256_file(&tmp_manifest)?,
    )?;

    // A manifest digest alone does not cover extracted files or fixtures.
    // Compare the complete payload before retaining a previous extraction.
    let cached = extracted_dir
        .try_exists()
        .map_err(|e| HachiError::io(&extracted_dir, e))?;
    if cached && !same_payload(&pending.dir, &extracted_dir)? {
        return Err(HachiError::InvalidManifest(format!(
            "cached payload for {id}@{version} differs from the verified archive; remove {} and retry",
            extracted_dir.display()
        )));
    }
    proc::check_cancelled()?;
    if let Some(tmp) = &pending.archive {
        fs::rename(tmp, &archive_path).map_err(|e| HachiError::io(&archive_path, e))?;
    }
    if !cached {
        fs::rename(&pending.dir, &extracted_dir).map_err(|e| HachiError::io(&extracted_dir, e))?;
    }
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
        proc::check_cancelled()?;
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    fn fixture(script: &str, max: u64, timeout: Duration) -> (Result<()>, Vec<u8>) {
        let path = std::env::temp_dir().join(temp_name("download-test"));
        let file = File::create_new(&path).unwrap();
        // Exercise the same supervised stdout path without resolving curl.
        let result = stream_download(
            Command::new("sh").args(["-c", script]),
            file,
            &path,
            timeout,
            max,
        );
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        (result, bytes)
    }

    #[test]
    fn supervises_stream_limits_failures_and_deadlines() {
        let deadline = Duration::from_secs(5);
        let (result, body) = fixture("printf demo", 4, deadline);
        result.unwrap();
        assert_eq!(body, b"demo");
        let (result, body) = fixture("printf oversized", 4, deadline);
        assert!(result.unwrap_err().to_string().contains("limit exceeded"));
        assert!(body.len() <= 4);
        let (result, _) = fixture("printf 'fixture failed' >&2; exit 7", 4, deadline);
        assert!(result.unwrap_err().to_string().contains("fixture failed"));
        let (result, _) = fixture("sleep 5", 4, Duration::from_millis(75));
        assert!(result.unwrap_err().to_string().contains("timed out"));
    }

    #[test]
    fn cancellation_remains_distinct_from_download_failure() {
        let cancel = Arc::new(AtomicBool::new(false));
        let _scope = proc::CancelScope::enter(cancel.clone());
        let trigger = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            cancel.store(true, Ordering::SeqCst);
        });
        let (result, _) = fixture("sleep 5", 4, Duration::from_secs(3));
        trigger.join().unwrap();
        assert!(matches!(result, Err(HachiError::Cancelled)));
    }
}
