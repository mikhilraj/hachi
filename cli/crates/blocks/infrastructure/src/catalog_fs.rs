//! Held-lease immutable catalog index loader + on-demand manifest & verified distribution reader.

use blocks_application::ports::CatalogStore;
use blocks_domain::model::{
    BlockAvailability, BlockManifest, BlockProvenance, BlockRole, CatalogIndexEntry,
    CatalogSnapshot, CatalogSourceKind, CopyMapping, CopySource, FileDigest, InstallMode,
    ReferenceSpec, UpdatePolicy, check_path_component_hygiene, normalize_notice_path,
};
use blocks_domain::plan::canonical_tree_manifest;
use blocks_domain::semver::{Version, compare_versions};
use shared_digest_infrastructure::sha256_hex;
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::Dir;
use shared_serialization_infrastructure::{serde, toml};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

const MAX_CATALOG_FILE_BYTES: u64 = 4 * 1024 * 1024;

type DistributionRootCacheKey = (String, String, String);

struct CachedCatalogIndex {
    snapshot: CatalogSnapshot,
    by_id: BTreeMap<String, usize>,
}

/// Checks whether a regular file exists relative to an opened [`Dir`] lease without following
/// symlinks on any component and without reading the file's payload bytes.
fn has_regular_file(root: &Dir, rel: &str) -> Result<bool> {
    let clean = sanitize_relative_path(rel)?;
    let parts: Vec<&str> = clean
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    let Some((file_name, parents)) = parts.split_last() else {
        return Ok(false);
    };
    let Some(dir) = root.walk(parents)? else {
        return Ok(false);
    };
    Ok(dir.open_file(file_name)?.is_some())
}

/// Reads a regular file relative to an opened [`Dir`] lease without following symlinks on any component.
fn read_dir_bytes_optional(root: &Dir, rel: &str) -> Result<Option<Vec<u8>>> {
    let clean = sanitize_relative_path(rel)?;
    let parts: Vec<&str> = clean
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    let Some((file_name, parents)) = parts.split_last() else {
        return Ok(None);
    };
    let Some(dir) = root.walk(parents)? else {
        return Ok(None);
    };
    let Some((mut file, len)) = dir.open_file(file_name)? else {
        return Ok(None);
    };
    if len > MAX_CATALOG_FILE_BYTES {
        return Err(HachiError::InvalidManifest(format!(
            "catalog file '{rel}' exceeds maximum size ({len} > {MAX_CATALOG_FILE_BYTES} bytes)"
        )));
    }
    let mut buf = Vec::with_capacity(len as usize);
    file.by_ref()
        .take(MAX_CATALOG_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| HachiError::io(dir.path().join(file_name), e))?;
    if buf.len() as u64 > MAX_CATALOG_FILE_BYTES {
        return Err(HachiError::InvalidManifest(format!(
            "catalog file '{rel}' grew past maximum size while reading"
        )));
    }
    Ok(Some(buf))
}

pub(crate) fn read_dir_string_optional(root: &Dir, rel: &str) -> Result<Option<String>> {
    let Some(bytes) = read_dir_bytes_optional(root, rel)? else {
        return Ok(None);
    };
    String::from_utf8(bytes).map(Some).map_err(|_| {
        HachiError::InvalidManifest(format!("catalog file '{rel}' is not valid UTF-8"))
    })
}

/// Layered catalog store reading the stack catalog strictly through the held `ResolvedStack` `Dir` lease.
pub struct LeasedCatalogStore<'a> {
    stack_dir: &'a Dir,
    extra_catalog_dirs: Vec<PathBuf>,
    project_catalog_dir: Option<PathBuf>,
    repo_root_canonical: Option<PathBuf>,
    distribution_cache_dirs: Vec<PathBuf>,
    distribution_root_cache: Mutex<BTreeMap<DistributionRootCacheKey, PathBuf>>,
    /// Operation-scoped index cache populated once per `LeasedCatalogStore` instance
    /// (dropped when the command/MCP call completes — zero cross-operation staleness).
    index_cache: Mutex<Option<CachedCatalogIndex>>,
    /// Exact repo-relative paths and SHA-256 hex digests of in-repo catalog files read during
    /// this operation (used to bind `read_preconditions` at apply and replay).
    in_repo_read_digests: Mutex<BTreeMap<String, String>>,
    #[cfg(test)]
    index_load_count: AtomicUsize,
}

impl<'a> LeasedCatalogStore<'a> {
    pub fn new(
        stack_dir: &'a Dir,
        extra_catalog_dirs: Vec<PathBuf>,
        repo_root: Option<&Path>,
        distribution_cache_dirs: Vec<PathBuf>,
    ) -> Self {
        let project_catalog_dir = repo_root.map(|r| r.join(".hachi/product/catalog"));
        let repo_root_canonical = repo_root.and_then(|r| fs::canonicalize(r).ok());
        let mut cache_dirs = distribution_cache_dirs;
        if let Ok(env_dir) = std::env::var("HACHI_BLOCKS_CACHE_DIR")
            && !env_dir.trim().is_empty()
        {
            cache_dirs.push(PathBuf::from(env_dir));
        }
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
            && !xdg.trim().is_empty()
        {
            cache_dirs.push(PathBuf::from(xdg).join("hachi/catalogs"));
        } else if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            cache_dirs.push(PathBuf::from(home).join(".cache/hachi/catalogs"));
        }
        Self {
            stack_dir,
            extra_catalog_dirs,
            project_catalog_dir,
            repo_root_canonical,
            distribution_cache_dirs: cache_dirs,
            distribution_root_cache: Mutex::new(BTreeMap::new()),
            index_cache: Mutex::new(None),
            in_repo_read_digests: Mutex::new(BTreeMap::new()),
            #[cfg(test)]
            index_load_count: AtomicUsize::new(0),
        }
    }

    fn record_in_repo_read(&self, base_dir: &Path, rel_path: &str, bytes: &[u8]) {
        let Some(repo_root) = &self.repo_root_canonical else {
            return;
        };
        let Ok(canon_base) = fs::canonicalize(base_dir) else {
            return;
        };
        let Ok(rel_base) = canon_base.strip_prefix(repo_root) else {
            return;
        };
        let joined = rel_base.join(rel_path);
        let raw = joined.to_string_lossy().replace('\\', "/");
        if raw.contains('\\') || raw.starts_with('/') || raw.split('/').any(|s| s == "..") {
            return;
        }
        let norm = blocks_domain::model::normalize_repo_rel_path(&raw);
        if norm == "."
            || norm
                .split('/')
                .any(|s| s.eq_ignore_ascii_case(".git") || s.ends_with(['.', ' ']))
        {
            return;
        }
        let sha = sha256_hex(bytes);
        if let Ok(mut guard) = self.in_repo_read_digests.lock() {
            guard.insert(norm, sha);
        }
    }

    fn load_index_uncached(&self) -> Result<CatalogSnapshot> {
        #[cfg(test)]
        self.index_load_count.fetch_add(1, AtomicOrdering::SeqCst);

        let (meta, stack_entries) = self.load_stack_index()?;
        let mut effective_by_id: BTreeMap<String, CatalogIndexEntry> = BTreeMap::new();
        let mut warnings: Vec<String> = Vec::new();

        let mut ingest = |entries: Vec<CatalogIndexEntry>| {
            for entry in entries {
                if let Some(prev) = effective_by_id.get(&entry.id) {
                    let candidate_wins = entry_precedes(&entry, prev);
                    let winner = if candidate_wins { &entry } else { prev };
                    let loser = if candidate_wins { prev } else { &entry };
                    warnings.push(format!(
                        "ambiguous catalog block '{}': defined in both '{}@{}' and '{}@{}' (effective winner: '{}@{}')",
                        entry.id,
                        loser.source_kind.as_str(),
                        loser.version,
                        winner.source_kind.as_str(),
                        winner.version,
                        winner.source_kind.as_str(),
                        winner.version
                    ));
                    if candidate_wins {
                        effective_by_id.insert(entry.id.clone(), entry);
                    }
                } else {
                    effective_by_id.insert(entry.id.clone(), entry);
                }
            }
        };

        ingest(stack_entries);
        for extra in &self.extra_catalog_dirs {
            if extra.is_dir() {
                ingest(self.load_fs_layer_index(extra, CatalogSourceKind::External)?);
            }
        }
        if let Some(local_dir) = &self.project_catalog_dir
            && local_dir.is_dir()
        {
            ingest(self.load_fs_layer_index(local_dir, CatalogSourceKind::ProjectLocal)?);
        }

        let entries: Vec<CatalogIndexEntry> = effective_by_id.into_values().collect();
        let combined_manifest = canonical_tree_manifest(
            entries
                .iter()
                .map(|e| {
                    (
                        format!("{}:{}:{}", e.source_kind.as_str(), e.id, e.version),
                        e.manifest_sha256.clone(),
                    )
                })
                .collect(),
        );
        let combined_sha = if self.extra_catalog_dirs.is_empty()
            && self
                .project_catalog_dir
                .as_ref()
                .is_none_or(|p| !p.is_dir())
            && !meta.index_sha256.is_empty()
        {
            meta.index_sha256
        } else {
            sha256_hex(combined_manifest.as_bytes())
        };

        Ok(CatalogSnapshot {
            catalog_id: if meta.catalog_id.is_empty() {
                "hachi-core".into()
            } else {
                meta.catalog_id
            },
            catalog_version: if meta.catalog_version.is_empty() {
                "0.1.0".into()
            } else {
                meta.catalog_version
            },
            index_sha256: combined_sha,
            entries,
            warnings,
        })
    }

    fn with_cached_index<R>(&self, f: impl FnOnce(&CachedCatalogIndex) -> R) -> Result<R> {
        let mut guard = self
            .index_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_none() {
            let snapshot = self.load_index_uncached()?;
            let by_id: BTreeMap<String, usize> = snapshot
                .entries
                .iter()
                .enumerate()
                .map(|(idx, entry)| (entry.id.clone(), idx))
                .collect();
            *guard = Some(CachedCatalogIndex { snapshot, by_id });
        }
        Ok(f(guard.as_ref().expect("index populated above")))
    }

    fn load_stack_index(&self) -> Result<(CatalogIndexMeta, Vec<CatalogIndexEntry>)> {
        let Some(raw) = read_dir_string_optional(self.stack_dir, "catalog/index.toml")? else {
            return Ok((CatalogIndexMeta::default(), Vec::new()));
        };
        self.record_in_repo_read(self.stack_dir.path(), "catalog/index.toml", raw.as_bytes());
        let parsed: RawIndex = toml::from_str(&raw)
            .map_err(|e| HachiError::InvalidManifest(format!("catalog/index.toml: {e}")))?;
        if parsed.schema_version != 1 {
            return Err(HachiError::InvalidManifest(format!(
                "catalog/index.toml: unsupported schema_version {}",
                parsed.schema_version
            )));
        }
        // Verify canonical index digest against listed manifest hashes.
        let canonical = canonical_tree_manifest(
            parsed
                .entries
                .iter()
                .map(|e| (e.manifest_path.clone(), e.manifest_sha256.clone()))
                .collect(),
        );
        let computed = sha256_hex(canonical.as_bytes());
        if !parsed.index_sha256.is_empty() && computed != parsed.index_sha256 {
            return Err(HachiError::InvalidManifest(format!(
                "catalog/index.toml index_sha256 mismatch: expected {}, computed {computed}",
                parsed.index_sha256
            )));
        }
        let meta = CatalogIndexMeta {
            catalog_id: parsed.catalog_id,
            catalog_version: parsed.catalog_version,
            index_sha256: computed,
        };
        let mut entries = Vec::with_capacity(parsed.entries.len());
        for raw_entry in parsed.entries {
            entries.push(raw_entry.into_domain(CatalogSourceKind::Stack, None)?);
        }
        Ok((meta, entries))
    }

    fn load_fs_layer_index(
        &self,
        dir: &Path,
        kind: CatalogSourceKind,
    ) -> Result<Vec<CatalogIndexEntry>> {
        let root_str = dir.display().to_string();
        let opened = Dir::open(dir)?;
        if let Some(raw) = read_dir_string_optional(&opened, "index.toml")? {
            self.record_in_repo_read(dir, "index.toml", raw.as_bytes());
            let parsed: RawIndex = toml::from_str(&raw).map_err(|e| {
                HachiError::InvalidManifest(format!("{}/index.toml: {e}", dir.display()))
            })?;
            if parsed.schema_version != 1 {
                return Err(HachiError::InvalidManifest(format!(
                    "{}/index.toml: unsupported schema_version {}",
                    dir.display(),
                    parsed.schema_version
                )));
            }
            if !parsed.index_sha256.is_empty() {
                let canonical = canonical_tree_manifest(
                    parsed
                        .entries
                        .iter()
                        .map(|e| (e.manifest_path.clone(), e.manifest_sha256.clone()))
                        .collect(),
                );
                let computed = sha256_hex(canonical.as_bytes());
                if computed != parsed.index_sha256 {
                    return Err(HachiError::InvalidManifest(format!(
                        "{}/index.toml index_sha256 mismatch: expected {}, computed {computed}",
                        dir.display(),
                        parsed.index_sha256
                    )));
                }
            }
            let mut entries = Vec::with_capacity(parsed.entries.len());
            for raw_entry in parsed.entries {
                entries.push(raw_entry.into_domain(kind, Some(root_str.clone()))?);
            }
            return Ok(entries);
        }
        // Fallback for project-local/external layers that drop manifests directly into `blocks/*.toml`.
        let blocks_dir = dir.join("blocks");
        if !blocks_dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut files: Vec<PathBuf> = fs::read_dir(&blocks_dir)
            .map_err(|e| HachiError::io(blocks_dir.display().to_string(), e))?
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("toml"))
            .collect();
        files.sort();
        let mut entries = Vec::with_capacity(files.len());
        for path in files {
            let rel = path
                .strip_prefix(dir)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = read_dir_bytes_optional(&opened, &rel)?.ok_or_else(|| {
                HachiError::InvalidManifest(format!("unable to read manifest '{}'", path.display()))
            })?;
            let manifest_sha = sha256_hex(&bytes);
            let raw = String::from_utf8(bytes).map_err(|_| {
                HachiError::InvalidManifest(format!("{}: non-UTF-8", path.display()))
            })?;
            let parsed: RawBlockManifest = toml::from_str(&raw)
                .map_err(|e| HachiError::InvalidManifest(format!("{}: {e}", path.display())))?;
            let manifest =
                parsed.into_domain(kind, Some(root_str.clone()), manifest_sha.clone(), &path)?;
            entries.push(CatalogIndexEntry {
                source_kind: kind,
                source_root: Some(root_str.clone()),
                id: manifest.id,
                version: manifest.version,
                manifest_path: rel,
                manifest_sha256: manifest_sha,
                title: manifest.title,
                summary: manifest.summary,
                category: manifest.category,
                capability: manifest.capability,
                language: manifest.language,
                layer: manifest.layer,
                role: manifest.role,
                provider: manifest.provider,
                targets: manifest.targets,
                msrv: manifest.msrv,
                license: manifest.license,
                availability: manifest.availability,
                features: manifest.features,
                tags: manifest.tags,
                requires_blocks: manifest.requires_blocks,
                wraps_external: manifest.wraps_external,
                supported_modes: manifest.supported_modes,
                default_mode: manifest.default_mode,
                reuse_kernel_port: manifest.reuse_kernel_port,
            });
        }
        Ok(entries)
    }

    fn distribution_cache_key(block: &BlockManifest) -> DistributionRootCacheKey {
        let rev_key = if block.provenance.rev.is_empty() {
            block.provenance.tag.as_str()
        } else {
            block.provenance.rev.as_str()
        };
        (
            block.id.clone(),
            rev_key.to_string(),
            block.provenance.distribution_tree_sha256.clone(),
        )
    }

    fn invalidate_distribution_root_cache(&self, key: &DistributionRootCacheKey) {
        if let Ok(mut guard) = self.distribution_root_cache.lock() {
            guard.remove(key);
        }
    }

    fn validate_cache_dir_no_symlink(path: &Path) -> Result<bool> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(HachiError::io(path.display().to_string(), e)),
            Ok(meta) if meta.file_type().is_symlink() => Err(HachiError::PathEscape(format!(
                "symlink refused at catalog cache root '{}'",
                path.display()
            ))),
            Ok(meta) if !meta.is_dir() => Err(HachiError::InvalidManifest(format!(
                "catalog cache root '{}' is not a directory",
                path.display()
            ))),
            Ok(_) => Ok(true),
        }
    }

    fn find_distribution_root(&self, block: &BlockManifest) -> Result<Option<PathBuf>> {
        let cache_key = Self::distribution_cache_key(block);
        if let Ok(guard) = self.distribution_root_cache.lock()
            && let Some(cached) = guard.get(&cache_key).cloned()
        {
            drop(guard);
            match Self::validate_cache_dir_no_symlink(&cached) {
                Ok(true) => return Ok(Some(cached)),
                Ok(false) => {
                    self.invalidate_distribution_root_cache(&cache_key);
                }
                Err(err) => {
                    self.invalidate_distribution_root_cache(&cache_key);
                    return Err(err);
                }
            }
        }

        let rev_key = cache_key.1.as_str();
        let short_sha = &block.provenance.distribution_tree_sha256
            [..block.provenance.distribution_tree_sha256.len().min(16)];
        let candidates_names = [
            format!("{}-{}-{}", block.id, rev_key, short_sha),
            format!("{}-{}", block.id, rev_key),
            block.id.clone(),
            format!("hachi-{}-{}", block.capability, block.version),
            format!("hachi-{}", block.capability),
        ];
        let mut fallback_direct: Option<PathBuf> = None;
        let mut resolved: Option<PathBuf> = None;
        for cache_root in &self.distribution_cache_dirs {
            if !Self::validate_cache_dir_no_symlink(cache_root)? {
                continue;
            }
            let opened = Dir::open(cache_root)?;
            for name in &candidates_names {
                if let Some(_sub) = opened.open_dir(name)? {
                    resolved = Some(cache_root.join(name));
                    break;
                }
            }
            if resolved.is_some() {
                break;
            }
            if !block.distribution_files.is_empty() {
                let mut all_paths_present = true;
                let mut any_path_present = false;
                for file in &block.distribution_files {
                    if has_regular_file(&opened, &file.path)? {
                        any_path_present = true;
                    } else {
                        all_paths_present = false;
                    }
                }
                if all_paths_present {
                    resolved = Some(cache_root.clone());
                    break;
                }
                if any_path_present && fallback_direct.is_none() {
                    fallback_direct = Some(cache_root.clone());
                }
            }
        }
        let chosen = resolved.or(fallback_direct);
        if let Some(root) = &chosen
            && let Ok(mut guard) = self.distribution_root_cache.lock()
        {
            guard.insert(cache_key, root.clone());
        }
        Ok(chosen)
    }

    fn resolve_distribution_root(&self, block: &BlockManifest) -> Result<PathBuf> {
        let rev_key = if block.provenance.rev.is_empty() {
            block.provenance.tag.as_str()
        } else {
            block.provenance.rev.as_str()
        };
        self.find_distribution_root(block)?.ok_or_else(|| {
            HachiError::InvalidManifest(format!(
                "distribution bundle for '{}' (rev={}, sha256={}) not found in prepared local catalog cache; supply --cache-dir or HACHI_BLOCKS_CACHE_DIR",
                block.id, rev_key, block.provenance.distribution_tree_sha256
            ))
        })
    }
}

fn entry_precedes(candidate: &CatalogIndexEntry, current: &CatalogIndexEntry) -> bool {
    match candidate.source_kind.cmp(&current.source_kind) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => {
            compare_versions(&candidate.version, &current.version) == std::cmp::Ordering::Greater
        }
    }
}

impl CatalogStore for LeasedCatalogStore<'_> {
    fn load_index(&self) -> Result<CatalogSnapshot> {
        self.with_cached_index(|cached| cached.snapshot.clone())
    }

    fn load_manifest(&self, id: &str) -> Result<BlockManifest> {
        let entry = self
            .with_cached_index(|cached| {
                cached
                    .by_id
                    .get(id)
                    .map(|&idx| cached.snapshot.entries[idx].clone())
            })?
            .ok_or_else(|| HachiError::InvalidArgument(format!("unknown catalog block '{id}'")))?;

        let safe_rel = sanitize_relative_path(&entry.manifest_path)?;
        let rel_str = safe_rel.to_string_lossy().replace('\\', "/");
        let (raw, display_path) = match entry.source_kind {
            CatalogSourceKind::Stack => {
                let stack_rel = format!("catalog/{rel_str}");
                let raw =
                    read_dir_string_optional(self.stack_dir, &stack_rel)?.ok_or_else(|| {
                        HachiError::InvalidManifest(format!("missing stack manifest '{stack_rel}'"))
                    })?;
                self.record_in_repo_read(self.stack_dir.path(), &stack_rel, raw.as_bytes());
                (raw, PathBuf::from(stack_rel))
            }
            CatalogSourceKind::External | CatalogSourceKind::ProjectLocal => {
                let root_str = entry.source_root.as_deref().ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "missing source_root for '{}' entry '{id}'",
                        entry.source_kind.as_str()
                    ))
                })?;
                let root_path = PathBuf::from(root_str);
                let dir = Dir::open(&root_path)?;
                let raw = read_dir_string_optional(&dir, &rel_str)?.ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "missing manifest '{rel_str}' under '{root_str}'"
                    ))
                })?;
                self.record_in_repo_read(&root_path, &rel_str, raw.as_bytes());
                (raw, root_path.join(&safe_rel))
            }
        };

        let actual_sha = sha256_hex(raw.as_bytes());
        if !entry.manifest_sha256.is_empty() && actual_sha != entry.manifest_sha256 {
            return Err(HachiError::InvalidManifest(format!(
                "manifest SHA-256 mismatch for '{id}' ({}): expected {}, got {actual_sha}",
                entry.source_kind.as_str(),
                entry.manifest_sha256
            )));
        }
        let parsed: RawBlockManifest = toml::from_str(&raw)
            .map_err(|e| HachiError::InvalidManifest(format!("{}: {e}", display_path.display())))?;
        let manifest = parsed.into_domain(
            entry.source_kind,
            entry.source_root,
            actual_sha,
            &display_path,
        )?;
        if manifest.id != entry.id || manifest.version != entry.version {
            return Err(HachiError::InvalidManifest(format!(
                "manifest identity mismatch for '{}': index says '{}@{}', file declares '{}@{}'",
                display_path.display(),
                entry.id,
                entry.version,
                manifest.id,
                manifest.version
            )));
        }
        Ok(manifest)
    }

    fn read_template_file(&self, block: &BlockManifest, rel_path: &str) -> Result<Vec<u8>> {
        let safe_dir = sanitize_relative_path(&block.provenance.templates_dir)?;
        let safe_file = sanitize_relative_path(rel_path)?;
        let combined = safe_dir.join(safe_file);
        let rel_str = combined.to_string_lossy().replace('\\', "/");
        match block.provenance.source_kind {
            CatalogSourceKind::Stack => {
                let bytes =
                    read_dir_bytes_optional(self.stack_dir, &rel_str)?.ok_or_else(|| {
                        HachiError::InvalidManifest(format!(
                            "missing template file '{rel_str}' in held stack lease"
                        ))
                    })?;
                self.record_in_repo_read(self.stack_dir.path(), &rel_str, &bytes);
                Ok(bytes)
            }
            CatalogSourceKind::External | CatalogSourceKind::ProjectLocal => {
                let root_str = block.provenance.source_root.as_deref().ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "missing source_root for '{}' block '{}'",
                        block.provenance.source_kind.as_str(),
                        block.id
                    ))
                })?;
                let root_path = Path::new(root_str);
                let dir = Dir::open(root_path)?;
                let bytes = read_dir_bytes_optional(&dir, &rel_str)?.ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "missing template '{rel_str}' in '{root_str}'"
                    ))
                })?;
                self.record_in_repo_read(root_path, &rel_str, &bytes);
                Ok(bytes)
            }
        }
    }

    fn has_distribution_bundle(&self, block: &BlockManifest) -> Result<bool> {
        Ok(self.find_distribution_root(block)?.is_some())
    }

    fn read_distribution_file(&self, block: &BlockManifest, rel_path: &str) -> Result<Vec<u8>> {
        let safe_file = sanitize_relative_path(rel_path)?;
        let cache_key = Self::distribution_cache_key(block);
        let root = self.resolve_distribution_root(block)?;
        if !Self::validate_cache_dir_no_symlink(&root)? {
            self.invalidate_distribution_root_cache(&cache_key);
            return Err(HachiError::InvalidManifest(format!(
                "distribution cache root '{}' disappeared while reading '{rel_path}'",
                root.display()
            )));
        }
        let dir = match Dir::open(&root) {
            Ok(d) => d,
            Err(err) => {
                self.invalidate_distribution_root_cache(&cache_key);
                return Err(err);
            }
        };
        let rel_str = safe_file.to_string_lossy().replace('\\', "/");
        match read_dir_bytes_optional(&dir, &rel_str) {
            Ok(Some(bytes)) => {
                self.record_in_repo_read(&root, &rel_str, &bytes);
                Ok(bytes)
            }
            Ok(None) => {
                self.invalidate_distribution_root_cache(&cache_key);
                Err(HachiError::InvalidManifest(format!(
                    "missing distribution file '{rel_str}' in '{}'",
                    root.display()
                )))
            }
            Err(err) => {
                self.invalidate_distribution_root_cache(&cache_key);
                Err(err)
            }
        }
    }

    fn in_repo_read_digests(&self) -> BTreeMap<String, String> {
        self.in_repo_read_digests
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

pub(crate) fn sanitize_relative_path(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(HachiError::InvalidArgument(format!(
            "invalid relative path '{raw}'"
        )));
    }
    if let Err(reason) = check_path_component_hygiene(raw) {
        return Err(HachiError::InvalidArgument(format!(
            "invalid relative path '{raw}': {reason}"
        )));
    }
    if raw.contains('\\') {
        return Err(HachiError::InvalidArgument(format!(
            "invalid relative path '{raw}': backslash is not allowed"
        )));
    }
    let path = Path::new(raw);
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            _ => {
                return Err(HachiError::InvalidArgument(format!(
                    "disallowed path traversal or root component in '{raw}'"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(HachiError::InvalidArgument(format!(
            "empty normalized path from '{raw}'"
        )));
    }
    Ok(clean)
}

#[derive(Default)]
struct CatalogIndexMeta {
    catalog_id: String,
    catalog_version: String,
    index_sha256: String,
}

#[derive(serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawIndex {
    schema_version: u32,
    #[serde(default)]
    catalog_id: String,
    #[serde(default)]
    catalog_version: String,
    #[serde(default)]
    index_sha256: String,
    #[serde(default)]
    entries: Vec<RawIndexEntry>,
}

#[derive(serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawIndexEntry {
    id: String,
    version: String,
    manifest_path: String,
    #[serde(default)]
    manifest_sha256: String,
    title: String,
    summary: String,
    #[serde(default)]
    category: String,
    capability: String,
    language: String,
    layer: String,
    role: String,
    provider: String,
    targets: Vec<String>,
    msrv: String,
    license: String,
    #[serde(default = "default_avail")]
    availability: String,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    requires_blocks: Vec<String>,
    #[serde(default)]
    wraps_external: Vec<String>,
    supported_modes: Vec<String>,
    default_mode: String,
    #[serde(default)]
    reuse_kernel_port: bool,
}

fn default_avail() -> String {
    "metadata_only".into()
}

impl RawIndexEntry {
    fn into_domain(
        self,
        source_kind: CatalogSourceKind,
        source_root: Option<String>,
    ) -> Result<CatalogIndexEntry> {
        Version::parse_semver(&self.version).map_err(|e| {
            HachiError::InvalidManifest(format!(
                "invalid SemVer version '{}' for '{}': {e}",
                self.version, self.id
            ))
        })?;
        let role = BlockRole::parse(&self.role).ok_or_else(|| {
            HachiError::InvalidManifest(format!("invalid role '{}' for '{}'", self.role, self.id))
        })?;
        let availability = BlockAvailability::parse(&self.availability).ok_or_else(|| {
            HachiError::InvalidManifest(format!(
                "invalid availability '{}' for '{}'",
                self.availability, self.id
            ))
        })?;
        let default_mode = InstallMode::parse(&self.default_mode)
            .filter(|m| *m != InstallMode::Create)
            .ok_or_else(|| {
                HachiError::InvalidManifest(format!(
                    "invalid default_mode '{}' for '{}' (expected 'reference' or 'copy')",
                    self.default_mode, self.id
                ))
            })?;
        let mut supported_modes = Vec::with_capacity(self.supported_modes.len());
        for raw_mode in self.supported_modes {
            let mode = InstallMode::parse(&raw_mode)
                .filter(|m| *m != InstallMode::Create)
                .ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "invalid supported mode '{}' for '{}' (expected 'reference' or 'copy')",
                        raw_mode, self.id
                    ))
                })?;
            supported_modes.push(mode);
        }
        Ok(CatalogIndexEntry {
            source_kind,
            source_root,
            id: self.id,
            version: self.version,
            manifest_path: self.manifest_path,
            manifest_sha256: self.manifest_sha256,
            title: self.title,
            summary: self.summary,
            category: if self.category.is_empty() {
                self.capability.clone()
            } else {
                self.category
            },
            capability: self.capability,
            language: self.language,
            layer: self.layer,
            role,
            provider: self.provider,
            targets: self.targets,
            msrv: self.msrv,
            license: self.license,
            availability,
            features: self.features,
            tags: self.tags,
            requires_blocks: self.requires_blocks,
            wraps_external: self.wraps_external,
            supported_modes,
            default_mode,
            reuse_kernel_port: self.reuse_kernel_port,
        })
    }
}

#[derive(serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawBlockManifest {
    schema_version: u32,
    id: String,
    version: String,
    title: String,
    summary: String,
    #[serde(default)]
    category: String,
    capability: String,
    language: String,
    layer: String,
    role: String,
    provider: String,
    targets: Vec<String>,
    msrv: String,
    license: String,
    #[serde(default = "default_avail")]
    availability: String,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    requires_blocks: Vec<String>,
    #[serde(default)]
    wraps_external: Vec<String>,
    #[serde(default)]
    incompatible_external_owners: Vec<String>,
    supported_modes: Vec<String>,
    default_mode: String,
    #[serde(default)]
    reuse_kernel_port: bool,
    #[serde(default)]
    target_slots: BTreeMap<String, String>,
    provenance: RawProvenance,
    #[serde(default)]
    reference: Option<RawReference>,
    #[serde(default)]
    port_copy_files: Vec<RawPortCopyMapping>,
    #[serde(default)]
    copy_files: Vec<RawCopyMapping>,
    #[serde(default)]
    kernel_copy_files: Vec<RawCopyMapping>,
    #[serde(default)]
    template_files: Vec<RawFileDigest>,
    #[serde(default)]
    distribution_files: Vec<RawFileDigest>,
}

#[derive(serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawProvenance {
    repo: String,
    #[serde(default)]
    subdir: String,
    #[serde(default)]
    tag: String,
    #[serde(default)]
    rev: String,
    #[serde(default)]
    distribution_tree_sha256: String,
    #[serde(default)]
    templates_dir: String,
    #[serde(default)]
    templates_tree_sha256: String,
    #[serde(default)]
    notice_path: String,
    update_policy: String,
}

#[derive(serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawReference {
    package_name: String,
    package_version: String,
    #[serde(default)]
    default_features: bool,
    #[serde(default)]
    optional_features: Vec<String>,
    #[serde(default)]
    target_gated_features: BTreeMap<String, String>,
    #[serde(default)]
    facade_files: Vec<RawCopyMapping>,
    #[serde(default)]
    kernel_facade_files: Vec<RawCopyMapping>,
}

#[derive(serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawPortCopyMapping {
    source: String,
    dest: String,
}

#[derive(serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawCopyMapping {
    #[serde(default = "default_copy_from")]
    from: String,
    source: String,
    dest: String,
}

fn default_copy_from() -> String {
    "template".into()
}

#[derive(serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawFileDigest {
    path: String,
    sha256: String,
}

impl RawBlockManifest {
    fn into_domain(
        self,
        layer_kind: CatalogSourceKind,
        source_root: Option<String>,
        manifest_sha256: String,
        path: &Path,
    ) -> Result<BlockManifest> {
        if self.schema_version != 1 {
            return Err(HachiError::InvalidManifest(format!(
                "{}: unsupported schema_version {}",
                path.display(),
                self.schema_version
            )));
        }
        Version::parse_semver(&self.version).map_err(|e| {
            HachiError::InvalidManifest(format!(
                "{}: invalid SemVer version '{}': {e}",
                path.display(),
                self.version
            ))
        })?;
        let role = BlockRole::parse(&self.role).ok_or_else(|| {
            HachiError::InvalidManifest(format!("{}: invalid role '{}'", path.display(), self.role))
        })?;
        let availability = BlockAvailability::parse(&self.availability).ok_or_else(|| {
            HachiError::InvalidManifest(format!(
                "{}: invalid availability '{}'",
                path.display(),
                self.availability
            ))
        })?;
        let default_mode = InstallMode::parse(&self.default_mode)
            .filter(|m| *m != InstallMode::Create)
            .ok_or_else(|| {
                HachiError::InvalidManifest(format!(
                    "{}: invalid default_mode '{}' (expected 'reference' or 'copy')",
                    path.display(),
                    self.default_mode
                ))
            })?;
        let mut supported_modes = Vec::with_capacity(self.supported_modes.len());
        for raw in self.supported_modes {
            let mode = InstallMode::parse(&raw)
                .filter(|m| *m != InstallMode::Create)
                .ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "{}: invalid supported_mode '{raw}' (expected 'reference' or 'copy')",
                        path.display()
                    ))
                })?;
            supported_modes.push(mode);
        }
        let update_policy =
            UpdatePolicy::parse(&self.provenance.update_policy).ok_or_else(|| {
                HachiError::InvalidManifest(format!(
                    "{}: invalid update_policy '{}'",
                    path.display(),
                    self.provenance.update_policy
                ))
            })?;

        let validate_manifest_rel = |field: &str, raw: &str| -> Result<()> {
            if let Err(reason) = check_path_component_hygiene(raw) {
                return Err(HachiError::InvalidManifest(format!(
                    "{}: invalid {field} '{raw}': {reason}",
                    path.display()
                )));
            }
            if raw.contains('\\') || raw.starts_with('/') || raw.split('/').any(|s| s == "..") {
                return Err(HachiError::InvalidManifest(format!(
                    "{}: invalid {field} '{raw}': disallowed backslash, absolute root, or '..' traversal",
                    path.display()
                )));
            }
            Ok(())
        };
        validate_manifest_rel("capability", &self.capability)?;
        validate_manifest_rel("layer", &self.layer)?;
        for (target_key, slot_val) in &self.target_slots {
            validate_manifest_rel(&format!("target_slots.{target_key}"), slot_val)?;
        }
        validate_manifest_rel("provenance.subdir", &self.provenance.subdir)?;
        validate_manifest_rel("provenance.templates_dir", &self.provenance.templates_dir)?;
        let normalized_notice_path =
            normalize_notice_path(&self.provenance.notice_path).map_err(|reason| {
                HachiError::InvalidManifest(format!(
                    "{}: invalid provenance.notice_path '{}': {reason}",
                    path.display(),
                    self.provenance.notice_path
                ))
            })?;

        let map_copy = |field: &str, items: Vec<RawCopyMapping>| -> Result<Vec<CopyMapping>> {
            items
                .into_iter()
                .map(|c| {
                    let from = CopySource::parse(&c.from).ok_or_else(|| {
                        HachiError::InvalidManifest(format!(
                            "{}: invalid copy source '{}'",
                            path.display(),
                            c.from
                        ))
                    })?;
                    validate_manifest_rel(&format!("{field}.source"), &c.source)?;
                    validate_manifest_rel(&format!("{field}.dest"), &c.dest)?;
                    Ok(CopyMapping {
                        from,
                        source: c.source,
                        dest: c.dest,
                    })
                })
                .collect()
        };

        let reference = match self.reference {
            None => None,
            Some(r) => {
                Version::parse_semver(&r.package_version).map_err(|e| {
                    HachiError::InvalidManifest(format!(
                        "{}: invalid [reference].package_version '{}': {e}",
                        path.display(),
                        r.package_version
                    ))
                })?;
                for feat in &r.optional_features {
                    if feat.is_empty() || feat != feat.trim() || feat.chars().any(char::is_control)
                    {
                        return Err(HachiError::InvalidManifest(format!(
                            "{}: invalid [reference].optional_features entry '{feat}'",
                            path.display()
                        )));
                    }
                }
                for (feat, cfg) in &r.target_gated_features {
                    if feat.is_empty() || feat != feat.trim() || feat.chars().any(char::is_control)
                    {
                        return Err(HachiError::InvalidManifest(format!(
                            "{}: invalid [reference.target_gated_features] feature key '{feat}'",
                            path.display()
                        )));
                    }
                    if cfg.is_empty() || cfg != cfg.trim() || cfg.chars().any(char::is_control) {
                        return Err(HachiError::InvalidManifest(format!(
                            "{}: invalid [reference.target_gated_features].{feat} cfg predicate '{cfg}'",
                            path.display()
                        )));
                    }
                }
                Some(ReferenceSpec {
                    package_name: r.package_name,
                    package_version: r.package_version,
                    default_features: r.default_features,
                    optional_features: r.optional_features,
                    target_gated_features: r.target_gated_features,
                    facade_files: map_copy("reference.facade_files", r.facade_files)?,
                    kernel_facade_files: map_copy(
                        "reference.kernel_facade_files",
                        r.kernel_facade_files,
                    )?,
                })
            }
        };

        let mut port_copy_files = Vec::with_capacity(self.port_copy_files.len());
        for p in self.port_copy_files {
            validate_manifest_rel("port_copy_files.source", &p.source)?;
            validate_manifest_rel("port_copy_files.dest", &p.dest)?;
            port_copy_files.push(CopyMapping {
                from: CopySource::Distribution,
                source: p.source,
                dest: p.dest,
            });
        }
        let copy_files = map_copy("copy_files", self.copy_files)?;
        let kernel_copy_files = map_copy("kernel_copy_files", self.kernel_copy_files)?;
        let mut template_files = Vec::with_capacity(self.template_files.len());
        for f in self.template_files {
            validate_manifest_rel("template_files.path", &f.path)?;
            template_files.push(FileDigest {
                path: f.path,
                sha256: f.sha256,
            });
        }
        let mut distribution_files = Vec::with_capacity(self.distribution_files.len());
        for f in self.distribution_files {
            validate_manifest_rel("distribution_files.path", &f.path)?;
            distribution_files.push(FileDigest {
                path: f.path,
                sha256: f.sha256,
            });
        }

        Ok(BlockManifest {
            schema_version: self.schema_version,
            id: self.id,
            version: self.version,
            manifest_sha256,
            title: self.title,
            summary: self.summary,
            category: if self.category.is_empty() {
                self.capability.clone()
            } else {
                self.category
            },
            capability: self.capability,
            language: self.language,
            layer: self.layer,
            role,
            provider: self.provider,
            targets: self.targets,
            msrv: self.msrv,
            license: self.license,
            availability,
            features: self.features,
            tags: self.tags,
            requires_blocks: self.requires_blocks,
            wraps_external: self.wraps_external,
            incompatible_external_owners: self.incompatible_external_owners,
            supported_modes,
            default_mode,
            reuse_kernel_port: self.reuse_kernel_port,
            target_slots: self.target_slots,
            provenance: BlockProvenance {
                source_kind: layer_kind,
                source_root,
                repo: self.provenance.repo,
                subdir: self.provenance.subdir,
                tag: self.provenance.tag,
                rev: self.provenance.rev,
                distribution_tree_sha256: self.provenance.distribution_tree_sha256,
                templates_dir: self.provenance.templates_dir,
                templates_tree_sha256: self.provenance.templates_tree_sha256,
                notice_path: normalized_notice_path,
                update_policy,
            },
            reference,
            port_copy_files,
            copy_files,
            kernel_copy_files,
            template_files,
            distribution_files,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_block(id: &str, rev: &str, dist_files: Vec<FileDigest>) -> BlockManifest {
        let tree_sha = sha256_hex(
            canonical_tree_manifest(
                dist_files
                    .iter()
                    .map(|f| (f.path.clone(), f.sha256.clone()))
                    .collect(),
            )
            .as_bytes(),
        );
        BlockManifest {
            schema_version: 1,
            id: id.into(),
            version: "0.1.0".into(),
            manifest_sha256: "0".repeat(64),
            title: id.into(),
            summary: String::new(),
            category: "test".into(),
            capability: "test".into(),
            language: "rust".into(),
            layer: "infrastructure".into(),
            role: BlockRole::Adapter,
            provider: "test".into(),
            targets: vec!["rust-sdk".into()],
            msrv: "1.89".into(),
            license: "Apache-2.0".into(),
            availability: BlockAvailability::Installable,
            features: vec![],
            tags: vec![],
            requires_blocks: vec![],
            wraps_external: vec![],
            incompatible_external_owners: vec![],
            supported_modes: vec![InstallMode::Copy],
            default_mode: InstallMode::Copy,
            reuse_kernel_port: false,
            target_slots: BTreeMap::new(),
            provenance: BlockProvenance {
                source_kind: CatalogSourceKind::External,
                source_root: None,
                repo: "https://example.invalid/repo.git".into(),
                subdir: ".".into(),
                tag: "v0.1.0".into(),
                rev: rev.into(),
                distribution_tree_sha256: tree_sha,
                templates_dir: "templates".into(),
                templates_tree_sha256: String::new(),
                notice_path: "NOTICE".into(),
                update_policy: UpdatePolicy::Pinned,
            },
            reference: None,
            port_copy_files: vec![],
            copy_files: vec![],
            kernel_copy_files: vec![],
            template_files: vec![],
            distribution_files: dist_files,
        }
    }

    #[test]
    fn distribution_root_cache_handles_named_and_direct_layouts_and_fails_closed_on_drift() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!(
            "hachi-dist-root-cache-{}-{nanos}",
            std::process::id()
        ));
        let stack_root = tmp.join("stack");
        fs::create_dir_all(&stack_root).unwrap();
        let stack_dir = Dir::open(&stack_root).unwrap();

        let rev = "1111111111111111111111111111111111111111";
        let notice_bytes = b"Apache-2.0\n";
        let lib_bytes = b"pub fn ok() {}\n";
        let dist_files = vec![
            FileDigest {
                path: "NOTICE".into(),
                sha256: sha256_hex(notice_bytes),
            },
            FileDigest {
                path: "src/lib.rs".into(),
                sha256: sha256_hex(lib_bytes),
            },
        ];
        let block = sample_block("rust-sample", rev, dist_files);
        let short_sha = &block.provenance.distribution_tree_sha256[..16];

        // 1. Named `<block-id>-<rev>-<short_sha>` cache layout.
        let named_cache = tmp.join("named-cache");
        let named_bundle = named_cache.join(format!("rust-sample-{rev}-{short_sha}"));
        fs::create_dir_all(named_bundle.join("src")).unwrap();
        fs::write(named_bundle.join("NOTICE"), notice_bytes).unwrap();
        fs::write(named_bundle.join("src/lib.rs"), lib_bytes).unwrap();

        let named_store = LeasedCatalogStore::new(&stack_dir, vec![], None, vec![named_cache]);
        assert!(named_store.has_distribution_bundle(&block).unwrap());
        assert_eq!(
            named_store
                .distribution_root_cache
                .lock()
                .unwrap()
                .get(&LeasedCatalogStore::distribution_cache_key(&block)),
            Some(&named_bundle)
        );
        assert_eq!(
            named_store
                .read_distribution_file(&block, "NOTICE")
                .unwrap(),
            notice_bytes
        );
        assert_eq!(
            named_store
                .read_distribution_file(&block, "src/lib.rs")
                .unwrap(),
            lib_bytes
        );

        // Modifying a file on disk is immediately observed (file bytes are never stale-cached).
        fs::write(named_bundle.join("src/lib.rs"), b"pub fn tampered() {}\n").unwrap();
        assert_eq!(
            named_store
                .read_distribution_file(&block, "src/lib.rs")
                .unwrap(),
            b"pub fn tampered() {}\n"
        );

        // Removing a file invalidates the cached root and fails closed.
        fs::remove_file(named_bundle.join("src/lib.rs")).unwrap();
        assert!(
            named_store
                .read_distribution_file(&block, "src/lib.rs")
                .is_err()
        );
        assert!(
            !named_store
                .distribution_root_cache
                .lock()
                .unwrap()
                .contains_key(&LeasedCatalogStore::distribution_cache_key(&block))
        );

        // 2. Direct export root cache layout (`--cache-dir <export-root>`).
        let direct_cache = tmp.join("direct-export");
        fs::create_dir_all(direct_cache.join("src")).unwrap();
        fs::write(direct_cache.join("NOTICE"), notice_bytes).unwrap();
        fs::write(direct_cache.join("src/lib.rs"), lib_bytes).unwrap();

        let direct_store =
            LeasedCatalogStore::new(&stack_dir, vec![], None, vec![direct_cache.clone()]);
        assert!(direct_store.has_distribution_bundle(&block).unwrap());
        assert_eq!(
            direct_store
                .distribution_root_cache
                .lock()
                .unwrap()
                .get(&LeasedCatalogStore::distribution_cache_key(&block)),
            Some(&direct_cache)
        );
        assert_eq!(
            direct_store
                .read_distribution_file(&block, "NOTICE")
                .unwrap(),
            notice_bytes
        );
        assert_eq!(
            direct_store
                .read_distribution_file(&block, "src/lib.rs")
                .unwrap(),
            lib_bytes
        );

        // Missing file in direct root fails closed & clears cache entry.
        fs::remove_file(direct_cache.join("NOTICE")).unwrap();
        assert!(
            direct_store
                .read_distribution_file(&block, "NOTICE")
                .is_err()
        );
        assert!(
            !direct_store
                .distribution_root_cache
                .lock()
                .unwrap()
                .contains_key(&LeasedCatalogStore::distribution_cache_key(&block))
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn operation_scoped_index_cache_loads_once_per_store_without_cross_operation_staleness() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp =
            std::env::temp_dir().join(format!("hachi-index-cache-{}-{nanos}", std::process::id()));
        let stack_path = tmp.join("stack");
        let extra_cat = tmp.join("extra-catalog");
        fs::create_dir_all(stack_path.join("catalog")).unwrap();
        fs::create_dir_all(extra_cat.join("blocks")).unwrap();
        fs::create_dir_all(extra_cat.join("templates/sample")).unwrap();
        let tpl = "pub fn ready() -> bool { true }\n";
        fs::write(extra_cat.join("templates/sample/lib.rs"), tpl).unwrap();
        let tpl_sha = sha256_hex(tpl.as_bytes());
        let tpl_tree = sha256_hex(format!("lib.rs:{tpl_sha}\n").as_bytes());
        let dist_sha = sha256_hex(b"NOTICE\n");
        let dist_tree = sha256_hex(format!("NOTICE:{dist_sha}\n").as_bytes());

        let write_block = |id: &str, version: &str| {
            let content = format!(
                r#"schema_version = 1
id = "{id}"
version = "{version}"
title = "Sample {id}"
summary = "Sample block"
category = "sample"
capability = "{id}"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "std"
targets = ["rust-sdk"]
msrv = "1.89"
license = "Apache-2.0"
availability = "installable"
supported_modes = ["copy"]
default_mode = "copy"

[provenance]
source_kind = "external"
repo = "https://example.com/{id}.git"
subdir = "."
tag = "v{version}"
rev = "1111111111111111111111111111111111111111"
distribution_tree_sha256 = "{dist_tree}"
templates_dir = "templates/sample"
templates_tree_sha256 = "{tpl_tree}"
notice_path = "NOTICE"
update_policy = "pinned"

[[copy_files]]
from = "template"
source = "lib.rs"
dest = "src/lib.rs"

[[template_files]]
path = "lib.rs"
sha256 = "{tpl_sha}"

[[distribution_files]]
path = "NOTICE"
sha256 = "{dist_sha}"
"#
            );
            fs::write(extra_cat.join(format!("blocks/{id}.toml")), content).unwrap();
        };
        write_block("sample-a", "0.1.0");
        write_block("sample-b", "0.1.0");

        let stack_dir = Dir::open(&stack_path).unwrap();
        let store1 = LeasedCatalogStore::new(&stack_dir, vec![extra_cat.clone()], None, vec![]);
        let snap1 = store1.load_index().unwrap();
        assert_eq!(snap1.entries.len(), 2);
        let ma = store1.load_manifest("sample-a").unwrap();
        let mb = store1.load_manifest("sample-b").unwrap();
        assert_eq!(ma.version, "0.1.0");
        assert_eq!(mb.version, "0.1.0");
        assert_eq!(
            store1.index_load_count.load(AtomicOrdering::SeqCst),
            1,
            "load_index + multiple load_manifest calls on one store must parse index exactly once"
        );

        // Mutate extra catalog on disk and construct a fresh operation-scoped store:
        // must immediately observe the updated version (zero cross-operation stale cache).
        write_block("sample-a", "0.2.0");
        let store2 = LeasedCatalogStore::new(&stack_dir, vec![extra_cat], None, vec![]);
        let ma2 = store2.load_manifest("sample-a").unwrap();
        assert_eq!(ma2.version, "0.2.0");
        assert_eq!(store2.index_load_count.load(AtomicOrdering::SeqCst), 1);

        let _ = fs::remove_dir_all(&tmp);
    }
}
