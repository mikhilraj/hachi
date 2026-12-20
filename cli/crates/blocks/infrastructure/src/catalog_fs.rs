//! Held-lease immutable catalog index loader + on-demand manifest & verified distribution reader.

use blocks_application::ports::CatalogStore;
use blocks_domain::model::{
    BlockAvailability, BlockManifest, BlockProvenance, BlockRole, CatalogIndexEntry,
    CatalogSnapshot, CatalogSourceKind, CopyMapping, CopySource, FileDigest, InstallMode,
    ReferenceSpec, UpdatePolicy,
};
use blocks_domain::plan::canonical_tree_manifest;
use shared_digest_infrastructure::sha256_hex;
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::Dir;
use shared_serialization_infrastructure::{serde, toml};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const MAX_CATALOG_FILE_BYTES: u64 = 4 * 1024 * 1024;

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
    distribution_cache_dirs: Vec<PathBuf>,
}

impl<'a> LeasedCatalogStore<'a> {
    pub fn new(
        stack_dir: &'a Dir,
        extra_catalog_dirs: Vec<PathBuf>,
        repo_root: Option<&Path>,
        distribution_cache_dirs: Vec<PathBuf>,
    ) -> Self {
        let project_catalog_dir = repo_root.map(|r| r.join(".hachi/product/catalog"));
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
            distribution_cache_dirs: cache_dirs,
        }
    }

    fn load_stack_index(&self) -> Result<(CatalogIndexMeta, Vec<CatalogIndexEntry>)> {
        let Some(raw) = read_dir_string_optional(self.stack_dir, "catalog/index.toml")? else {
            return Ok((CatalogIndexMeta::default(), Vec::new()));
        };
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
            entries.push(raw_entry.into_domain(CatalogSourceKind::Stack)?);
        }
        Ok((meta, entries))
    }

    fn load_fs_layer_index(
        &self,
        dir: &Path,
        kind: CatalogSourceKind,
    ) -> Result<Vec<CatalogIndexEntry>> {
        let index_path = dir.join("index.toml");
        if index_path.is_file() {
            let raw = fs::read_to_string(&index_path)
                .map_err(|e| HachiError::io(index_path.display().to_string(), e))?;
            let parsed: RawIndex = toml::from_str(&raw).map_err(|e| {
                HachiError::InvalidManifest(format!("{}: {e}", index_path.display()))
            })?;
            let mut entries = Vec::with_capacity(parsed.entries.len());
            for raw_entry in parsed.entries {
                entries.push(raw_entry.into_domain(kind)?);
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
            let bytes =
                fs::read(&path).map_err(|e| HachiError::io(path.display().to_string(), e))?;
            let manifest_sha = sha256_hex(&bytes);
            let raw = String::from_utf8(bytes).map_err(|_| {
                HachiError::InvalidManifest(format!("{}: non-UTF-8", path.display()))
            })?;
            let parsed: RawBlockManifest = toml::from_str(&raw)
                .map_err(|e| HachiError::InvalidManifest(format!("{}: {e}", path.display())))?;
            let manifest = parsed.into_domain(kind, &path)?;
            let rel = path
                .strip_prefix(dir)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            entries.push(CatalogIndexEntry {
                source_kind: kind,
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

    fn resolve_distribution_root(&self, block: &BlockManifest) -> Result<PathBuf> {
        let rev_key = if block.provenance.rev.is_empty() {
            block.provenance.tag.as_str()
        } else {
            block.provenance.rev.as_str()
        };
        let short_sha = &block.provenance.distribution_tree_sha256
            [..block.provenance.distribution_tree_sha256.len().min(16)];
        let candidates_names = [
            format!("{}-{}-{}", block.id, rev_key, short_sha),
            format!("{}-{}", block.id, rev_key),
            block.id.clone(),
            format!("hachi-{}-{}", block.capability, block.version),
            format!("hachi-{}", block.capability),
        ];
        for cache_root in &self.distribution_cache_dirs {
            for name in &candidates_names {
                let candidate = cache_root.join(name);
                if candidate.is_dir() {
                    return Ok(candidate);
                }
            }
            // Also allow cache_root itself to point directly at a prepared clean distribution tree.
            if let Some(first) = block.distribution_files.first()
                && cache_root.join(&first.path).is_file()
            {
                return Ok(cache_root.clone());
            }
        }
        Err(HachiError::InvalidManifest(format!(
            "distribution bundle for '{}' (rev={}, sha256={}) not found in prepared local catalog cache; supply --cache-dir or HACHI_BLOCKS_CACHE_DIR",
            block.id, rev_key, block.provenance.distribution_tree_sha256
        )))
    }
}

impl CatalogStore for LeasedCatalogStore<'_> {
    fn load_index(&self) -> Result<CatalogSnapshot> {
        let (meta, stack_entries) = self.load_stack_index()?;
        let mut by_key: BTreeMap<(CatalogSourceKind, String, String), CatalogIndexEntry> =
            BTreeMap::new();
        let mut seen_ids: BTreeMap<String, CatalogSourceKind> = BTreeMap::new();
        let mut warnings: Vec<String> = Vec::new();

        let mut ingest = |entries: Vec<CatalogIndexEntry>| {
            for entry in entries {
                if let Some(prev_kind) = seen_ids.get(&entry.id)
                    && *prev_kind != entry.source_kind
                {
                    warnings.push(format!(
                        "ambiguous catalog block '{}': defined in both '{}' and '{}' (higher-precedence layer wins on install)",
                        entry.id,
                        prev_kind.as_str(),
                        entry.source_kind.as_str()
                    ));
                }
                seen_ids.insert(entry.id.clone(), entry.source_kind);
                by_key.insert(
                    (entry.source_kind, entry.id.clone(), entry.version.clone()),
                    entry,
                );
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

        let entries: Vec<CatalogIndexEntry> = by_key.into_values().collect();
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

    fn load_manifest(&self, id: &str) -> Result<BlockManifest> {
        let index = self.load_index()?;
        // Highest precedence source_kind wins deterministically.
        let entry = index
            .entries
            .into_iter()
            .filter(|e| e.id == id)
            .max_by_key(|e| (e.source_kind, e.version.clone()))
            .ok_or_else(|| HachiError::InvalidArgument(format!("unknown catalog block '{id}'")))?;

        let safe_rel = sanitize_relative_path(&entry.manifest_path)?;
        match entry.source_kind {
            CatalogSourceKind::Stack => {
                let stack_rel =
                    format!("catalog/{}", safe_rel.to_string_lossy().replace('\\', "/"));
                let raw =
                    read_dir_string_optional(self.stack_dir, &stack_rel)?.ok_or_else(|| {
                        HachiError::InvalidManifest(format!("missing stack manifest '{stack_rel}'"))
                    })?;
                let actual_sha = sha256_hex(raw.as_bytes());
                if !entry.manifest_sha256.is_empty() && actual_sha != entry.manifest_sha256 {
                    return Err(HachiError::InvalidManifest(format!(
                        "manifest SHA-256 mismatch for '{id}': expected {}, got {actual_sha}",
                        entry.manifest_sha256
                    )));
                }
                let parsed: RawBlockManifest = toml::from_str(&raw)
                    .map_err(|e| HachiError::InvalidManifest(format!("{stack_rel}: {e}")))?;
                parsed.into_domain(CatalogSourceKind::Stack, Path::new(&stack_rel))
            }
            CatalogSourceKind::External => {
                for extra in self.extra_catalog_dirs.iter().rev() {
                    let full = extra.join(&safe_rel);
                    if full.is_file() {
                        let raw = fs::read_to_string(&full)
                            .map_err(|e| HachiError::io(full.display().to_string(), e))?;
                        let parsed: RawBlockManifest = toml::from_str(&raw).map_err(|e| {
                            HachiError::InvalidManifest(format!("{}: {e}", full.display()))
                        })?;
                        return parsed.into_domain(CatalogSourceKind::External, &full);
                    }
                }
                Err(HachiError::InvalidManifest(format!(
                    "external manifest '{}' for '{id}' disappeared",
                    entry.manifest_path
                )))
            }
            CatalogSourceKind::ProjectLocal => {
                let base = self.project_catalog_dir.as_ref().ok_or_else(|| {
                    HachiError::InvalidManifest("missing project catalog directory".into())
                })?;
                let full = base.join(&safe_rel);
                let raw = fs::read_to_string(&full)
                    .map_err(|e| HachiError::io(full.display().to_string(), e))?;
                let parsed: RawBlockManifest = toml::from_str(&raw)
                    .map_err(|e| HachiError::InvalidManifest(format!("{}: {e}", full.display())))?;
                parsed.into_domain(CatalogSourceKind::ProjectLocal, &full)
            }
        }
    }

    fn read_template_file(&self, block: &BlockManifest, rel_path: &str) -> Result<Vec<u8>> {
        let safe_dir = sanitize_relative_path(&block.provenance.templates_dir)?;
        let safe_file = sanitize_relative_path(rel_path)?;
        let combined = safe_dir.join(safe_file);
        let rel_str = combined.to_string_lossy().replace('\\', "/");
        match block.provenance.source_kind {
            CatalogSourceKind::Stack => read_dir_bytes_optional(self.stack_dir, &rel_str)?
                .ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "missing template file '{rel_str}' in held stack lease"
                    ))
                }),
            CatalogSourceKind::External => {
                for extra in self.extra_catalog_dirs.iter().rev() {
                    let full = extra.join(&combined);
                    if full.is_file() {
                        return fs::read(&full)
                            .map_err(|e| HachiError::io(full.display().to_string(), e));
                    }
                }
                Err(HachiError::InvalidManifest(format!(
                    "missing external template '{rel_str}'"
                )))
            }
            CatalogSourceKind::ProjectLocal => {
                let base = self.project_catalog_dir.as_ref().ok_or_else(|| {
                    HachiError::InvalidManifest("missing project catalog dir".into())
                })?;
                let full = base.join(&combined);
                fs::read(&full).map_err(|e| HachiError::io(full.display().to_string(), e))
            }
        }
    }

    fn read_distribution_file(&self, block: &BlockManifest, rel_path: &str) -> Result<Vec<u8>> {
        let safe_file = sanitize_relative_path(rel_path)?;
        let root = self.resolve_distribution_root(block)?;
        let dir = Dir::open(&root)?;
        let rel_str = safe_file.to_string_lossy().replace('\\', "/");
        read_dir_bytes_optional(&dir, &rel_str)?.ok_or_else(|| {
            HachiError::InvalidManifest(format!(
                "missing distribution file '{rel_str}' in '{}'",
                root.display()
            ))
        })
    }
}

pub(crate) fn sanitize_relative_path(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(HachiError::InvalidArgument(format!(
            "invalid relative path '{raw}'"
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
    fn into_domain(self, source_kind: CatalogSourceKind) -> Result<CatalogIndexEntry> {
        let role = BlockRole::parse(&self.role).ok_or_else(|| {
            HachiError::InvalidManifest(format!("invalid role '{}' for '{}'", self.role, self.id))
        })?;
        let availability = BlockAvailability::parse(&self.availability).ok_or_else(|| {
            HachiError::InvalidManifest(format!(
                "invalid availability '{}' for '{}'",
                self.availability, self.id
            ))
        })?;
        let default_mode = InstallMode::parse(&self.default_mode).ok_or_else(|| {
            HachiError::InvalidManifest(format!(
                "invalid default_mode '{}' for '{}'",
                self.default_mode, self.id
            ))
        })?;
        let mut supported_modes = Vec::with_capacity(self.supported_modes.len());
        for raw_mode in self.supported_modes {
            let mode = InstallMode::parse(&raw_mode).ok_or_else(|| {
                HachiError::InvalidManifest(format!(
                    "invalid supported mode '{}' for '{}'",
                    raw_mode, self.id
                ))
            })?;
            supported_modes.push(mode);
        }
        Ok(CatalogIndexEntry {
            source_kind,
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
    fn into_domain(self, layer_kind: CatalogSourceKind, path: &Path) -> Result<BlockManifest> {
        if self.schema_version != 1 {
            return Err(HachiError::InvalidManifest(format!(
                "{}: unsupported schema_version {}",
                path.display(),
                self.schema_version
            )));
        }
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
        let default_mode = InstallMode::parse(&self.default_mode).ok_or_else(|| {
            HachiError::InvalidManifest(format!(
                "{}: invalid default_mode '{}'",
                path.display(),
                self.default_mode
            ))
        })?;
        let mut supported_modes = Vec::with_capacity(self.supported_modes.len());
        for raw in self.supported_modes {
            let mode = InstallMode::parse(&raw).ok_or_else(|| {
                HachiError::InvalidManifest(format!(
                    "{}: invalid supported_mode '{raw}'",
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

        let map_copy = |items: Vec<RawCopyMapping>| -> Result<Vec<CopyMapping>> {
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
            Some(r) => Some(ReferenceSpec {
                package_name: r.package_name,
                package_version: r.package_version,
                default_features: r.default_features,
                optional_features: r.optional_features,
                target_gated_features: r.target_gated_features,
                facade_files: map_copy(r.facade_files)?,
                kernel_facade_files: map_copy(r.kernel_facade_files)?,
            }),
        };

        Ok(BlockManifest {
            schema_version: self.schema_version,
            id: self.id,
            version: self.version,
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
                repo: self.provenance.repo,
                subdir: self.provenance.subdir,
                tag: self.provenance.tag,
                rev: self.provenance.rev,
                distribution_tree_sha256: self.provenance.distribution_tree_sha256,
                templates_dir: self.provenance.templates_dir,
                templates_tree_sha256: self.provenance.templates_tree_sha256,
                notice_path: self.provenance.notice_path,
                update_policy,
            },
            reference,
            port_copy_files: self
                .port_copy_files
                .into_iter()
                .map(|p| CopyMapping {
                    from: CopySource::Distribution,
                    source: p.source,
                    dest: p.dest,
                })
                .collect(),
            copy_files: map_copy(self.copy_files)?,
            kernel_copy_files: map_copy(self.kernel_copy_files)?,
            template_files: self
                .template_files
                .into_iter()
                .map(|f| FileDigest {
                    path: f.path,
                    sha256: f.sha256,
                })
                .collect(),
            distribution_files: self
                .distribution_files
                .into_iter()
                .map(|f| FileDigest {
                    path: f.path,
                    sha256: f.sha256,
                })
                .collect(),
        })
    }
}
