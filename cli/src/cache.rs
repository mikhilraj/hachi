use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::casefold::case_fold;
use crate::dir::{self, Dir, EntryKind};
use crate::error::{HachiError, Result};
use crate::pin::{
    self, HachiPin, PinLookup, PinSource, ResolutionMode, ResolvedStack, absolutize_path,
    read_text_capped, redact_repo_url, replace_file, stack_version_in_dir, validate_repo_url,
    validate_version_ref,
};
use crate::proc::{
    CancelScope, DEFAULT_TIMEOUT_SECS, ENV_GIT_TIMEOUT_SECS, MAX_OUTPUT_BYTES, check_cancelled,
    clear_git_repo_env, run_command_with_files, run_scoped_command, timeout_from_env,
};

/// Environment variable overriding the shared cache base directory.
pub const ENV_CACHE_DIR: &str = "HACHI_CACHE_DIR";

/// Environment variable enabling strict offline mode (fail closed on cache miss).
pub const ENV_OFFLINE: &str = "HACHI_OFFLINE";

/// Maximum bytes accepted from `git ls-tree -r -z <commit>` (~300k files).
const MAX_LS_TREE_BYTES: usize = 32 * 1024 * 1024;

/// Safety cap when reading a `.meta/<entry_key>.json` file (a few hundred bytes when genuine).
const MAX_META_BYTES: u64 = 64 * 1024;

/// The format of the tree a cache entry holds, recorded as `export_format` in its metadata.
///
/// Format 1 is every committed blob written byte for byte, with no checkout and therefore no
/// smudge filter, end-of-line conversion or `ident` expansion. Metadata without a format was
/// written by an earlier release, possibly from a filtered checkout: such an entry is rebuilt
/// online and refused offline, never served.
pub const EXPORT_FORMAT: u32 = 1;

/// How many times one `ensure_cached` call verifies an entry that another process keeps
/// replacing between its exclusive and shared lock phases before giving up.
const MAX_OPEN_ATTEMPTS: usize = 3;

/// Metadata persisted beside each cached stack tree at `<cache>/.meta/<entry_key>.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheMeta {
    pub repo: String,
    pub version: String,
    pub resolved_commit: String,
    pub sha256: String,
    pub fetched_at_unix: u64,
    /// The entry's [`EXPORT_FORMAT`]; 0 in metadata written before the format was recorded.
    #[serde(default)]
    pub export_format: u32,
    /// The digest an earlier release recorded for this entry before it was rebuilt in the current
    /// format, kept through every later rebuild: a pin that still holds it gets the migration
    /// guidance of [`HachiError::LegacyDigest`], whichever consumer of the shared cache rebuilt
    /// the entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_sha256: Option<String>,
}

/// Handle to a verified, read-only cached stack version.
#[derive(Debug, Clone)]
pub struct CachedEntry {
    pub version_dir: PathBuf,
    pub stack_root: PathBuf,
    pub meta: CacheMeta,
    pub newly_fetched: bool,
    /// Keeps the entry exactly as verified for as long as any clone of it is alive.
    pub lease: CacheLease,
}

/// Holds a verified cache entry in place while it is used.
///
/// The entry's shared lock stays held, so no `hachi` process repairs or replaces the entry, and
/// the verified `stack/` directory stays open, so reads through it reach the very tree whose
/// digest was checked. Clones share one lease; the lock is released with the last of them.
#[derive(Clone)]
pub struct CacheLease(Arc<Lease>);

struct Lease {
    /// The entry's shared lock (see [`acquire_shared_os_lock`]).
    _lock: OsLockGuard,
    stack: Dir,
}

impl CacheLease {
    /// The verified `stack/` directory.
    pub(crate) fn stack_dir(&self) -> &Dir {
        &self.0.stack
    }
}

impl fmt::Debug for CacheLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CacheLease")
            .field("stack", &self.0.stack.path())
            .finish_non_exhaustive()
    }
}

/// Returns `true` when offline mode is requested via CLI flag or `HACHI_OFFLINE`.
pub fn is_offline(flag: bool) -> bool {
    if flag {
        return true;
    }
    matches!(
        env::var(ENV_OFFLINE)
            .ok()
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref(),
        Some("1" | "true" | "yes" | "y" | "on")
    )
}

/// Resolve and absolutize the shared versioned cache root directory.
///
/// Order: `HACHI_CACHE_DIR` -> `$XDG_CACHE_HOME/hachi` -> `$HOME/.cache/hachi`, and on Windows,
/// where `HOME` is usually unset, then `%LOCALAPPDATA%\hachi` -> `%USERPROFILE%\.cache\hachi`.
pub fn cache_root() -> Result<PathBuf> {
    absolutize_path(&default_cache_root(
        |name| env::var_os(name),
        cfg!(windows),
    )?)
}

/// The cache root [`cache_root`] chooses from the environment variables `var` reads, with the
/// Windows fallbacks when `windows`. Trim UTF-8 values and preserve other paths verbatim.
fn default_cache_root(var: impl Fn(&str) -> Option<OsString>, windows: bool) -> Result<PathBuf> {
    let set = |name: &str| {
        let raw = var(name)?;
        let path = match raw.to_str() {
            Some(text) => PathBuf::from(text.trim()),
            None => PathBuf::from(raw),
        };
        (!path.as_os_str().is_empty()).then_some(path)
    };
    let found = set(ENV_CACHE_DIR)
        .or_else(|| set("XDG_CACHE_HOME").map(|xdg| xdg.join("hachi")))
        .or_else(|| set("HOME").map(|home| home.join(".cache").join("hachi")))
        .or_else(|| {
            windows
                .then(|| {
                    set("LOCALAPPDATA")
                        .map(|local| local.join("hachi"))
                        .or_else(|| {
                            set("USERPROFILE").map(|profile| profile.join(".cache").join("hachi"))
                        })
                })
                .flatten()
        });
    found.ok_or_else(|| {
        HachiError::NotFound(format!(
            "could not determine cache directory: set HACHI_CACHE_DIR, XDG_CACHE_HOME, or HOME{}",
            if windows {
                " (or LOCALAPPDATA or USERPROFILE)"
            } else {
                ""
            }
        ))
    })
}

/// Build a collision-free, case-safe cache directory key incorporating both `repo` and `version`.
///
/// Namespacing by `repo` prevents cross-repository cache poisoning when two repos pin the same
/// tag name from different origins, and hashing case-sensitive strings avoids collisions on
/// case-insensitive filesystems (macOS APFS / Windows NTFS).
pub fn cache_entry_key(repo: &str, version: &str) -> Result<String> {
    let repo_clean = validate_repo_url(repo)?;
    let ver_clean = validate_version_ref(version)?;

    let sanitized: String = ver_clean
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-') {
                c
            } else if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let prefix: String = sanitized.trim_start_matches('.').chars().take(48).collect();
    let safe_prefix = if prefix.is_empty() { "ref" } else { &prefix };

    let mut hasher = Sha256::new();
    hasher.update(repo_clean.as_bytes());
    hasher.update(b"\0");
    hasher.update(ver_clean.as_bytes());
    let digest = hex_encode(&hasher.finalize());
    Ok(format!("{safe_prefix}-{}", &digest[..16]))
}

/// Resolve an offline audit input. Keep the same origin, verification and
/// shared lock as a normal pin when the repository identifies a managed entry.
/// For standalone stack trees without pin metadata require an unambiguous tag.
pub(crate) fn cached_tag(
    origin: Option<&str>,
    tag: &str,
) -> Result<Option<(Dir, Option<CacheLease>)>> {
    let Ok(base) = cache_root() else {
        return Ok(None);
    };
    if !base.is_dir() {
        return Ok(None);
    }
    let cache = Dir::open(&base)?;
    let meta = cache.open_dir(".meta")?;
    let expected = origin.map(|url| cache_entry_key(url, tag)).transpose()?;
    if let (Some(repo), Some(key)) = (origin, &expected)
        && entry_or_lock_present(&base, key, &EntryPaths::new(&base, key))
    {
        let pin = HachiPin {
            repo: repo.into(),
            version: tag.into(),
            sha256: None,
        };
        let cached = ensure_cached_with(&pin, true, true)?;
        return Ok(Some((
            cached.lease.stack_dir().try_clone()?,
            Some(cached.lease),
        )));
    }
    let prefix = format!("{tag}-");
    let mut found = None;
    for entry in cache.entry_names()? {
        check_cancelled()?;
        let Some(key) = entry.to_str().filter(|name| name.starts_with(&prefix)) else {
            continue;
        };
        if cache.kind(key)? != Some(EntryKind::Dir) {
            continue;
        }
        if origin.is_some()
            && let Some(meta) = &meta
            && meta.kind(&format!("{key}.json"))?.is_some()
        {
            continue;
        }
        if let Some(stack) = cache.walk(&[key, "stack"])?
            && found.replace((stack, None)).is_some()
        {
            return Err(HachiError::InvalidArgument(format!(
                "multiple cached stacks for {tag}, supply a local stack directory"
            )));
        }
    }
    Ok(found)
}

/// Compute a deterministic SHA-256 digest over all regular files of the working tree `root`.
///
/// Files are ordered lexicographically by POSIX relative path; symlinks and non-UTF-8 path
/// components are rejected. Like the cache export, the digest leaves out `.git`, `__pycache__`
/// and `.DS_Store` entries and `<root>/cli/target`, and it skips other non-regular entries.
pub fn compute_tree_sha256(root: &Path) -> Result<String> {
    working_tree_sha256(&Dir::open(root)?)
}

/// [`compute_tree_sha256`] of an opened working tree.
pub(crate) fn working_tree_sha256(root: &Dir) -> Result<String> {
    tree_sha256_of(root, TreeKind::Working)
}

/// The digest of a tree the export wrote at `root` (see [`TreeKind::Export`]); publication hashes
/// the export through the directory it holds instead.
#[cfg(test)]
fn exported_tree_sha256(root: &Path) -> Result<String> {
    tree_sha256_of(&Dir::open(root)?, TreeKind::Export)
}

/// What a tree digest walks over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TreeKind {
    /// A checkout someone works in: whatever the export leaves out is skipped.
    Working,
    /// A tree the export wrote. It holds exactly what the export wrote, so an excluded name, a
    /// special file, a symlink, an empty directory or a file with other names (hard links) means
    /// the tree changed afterwards: it is refused, never skipped, because a lookup could otherwise
    /// read bytes the digest never covered (or find an empty directory that hides a file of the
    /// same name elsewhere), and a file with other names cannot be made read-only without
    /// changing them (see [`Dir::make_file_read_only`]).
    Export,
    /// A tree the cache published: an [`TreeKind::Export`] whose every directory and file is
    /// read-only, as publication left it. A writable one may have been changed since. A file
    /// that has gained another name since (a deduplicating backup tool, say) is accepted: the
    /// name shares its permissions, so while the file is read-only no name can change it.
    Published,
}

/// Whether the export leaves `name` (inside the tree directory `parent_rel`) out: version-control
/// metadata, interpreter caches, Finder litter and the CLI's build output.
fn excluded_from_export(parent_rel: &str, name: &str) -> bool {
    matches!(name, ".git" | "__pycache__" | ".DS_Store")
        || (parent_rel == "cli" && name == "target")
}

/// The digest of the tree below the opened directory `root`.
///
/// Every directory is listed, and every file opened, through the descriptor of the directory
/// holding it, so a directory renamed or swapped for a symlink during the walk cannot redirect
/// the digest to another tree.
fn tree_sha256_of(root: &Dir, kind: TreeKind) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    hash_dir(root, "", kind, &mut hasher, &mut buf)?;
    Ok(hex_encode(&hasher.finalize()))
}

/// Feed every regular file below `dir` (whose tree-relative path is `rel_dir`) into the digest.
///
/// Files are hashed in the lexicographic order of their full POSIX relative paths. Below a
/// directory every path continues with `/`, so ordering a directory's entries by name, with `/`
/// appended to the names of subdirectories, makes this depth-first walk visit the files in
/// exactly that order while only the directories on the current path are held open.
fn hash_dir(
    dir: &Dir,
    rel_dir: &str,
    kind: TreeKind,
    hasher: &mut Sha256,
    buf: &mut [u8],
) -> Result<()> {
    if kind == TreeKind::Published && dir.is_writable()? {
        return Err(writable_entry(dir.path()));
    }
    let mut entries: Vec<(String, bool)> = Vec::new();
    for raw in dir.entry_names()? {
        let name = utf8_component(&raw, dir.path())?.to_string();
        let rel = join_rel(rel_dir, &name);
        let path = dir.path().join(&name);
        if excluded_from_export(rel_dir, &name) {
            if kind == TreeKind::Working {
                continue;
            }
            return Err(HachiError::StackTree(format!(
                "cached stack tree holds '{rel}' ({}), which the export never writes",
                path.display()
            )));
        }
        if let Some(problem) = dir::component_problem(&name) {
            return Err(HachiError::PathEscape(format!(
                "refusing to hash '{rel}' ({}): its name is {problem}",
                path.display()
            )));
        }
        match dir.kind(&name)? {
            Some(EntryKind::Dir) => entries.push((name, true)),
            Some(EntryKind::File) => entries.push((name, false)),
            Some(EntryKind::Symlink) => {
                return Err(HachiError::PathEscape(format!(
                    "symlink refused inside stack tree: {}",
                    path.display()
                )));
            }
            Some(EntryKind::Other) if kind == TreeKind::Working => {}
            Some(EntryKind::Other) => return Err(not_regular(&rel, &path)),
            None => {
                return Err(HachiError::StackTree(format!(
                    "'{}' changed while it was being hashed",
                    path.display()
                )));
            }
        }
    }
    if kind != TreeKind::Working && entries.is_empty() {
        return Err(HachiError::StackTree(format!(
            "cached stack tree holds the empty directory {}, which the export never writes",
            dir.path().display()
        )));
    }
    entries.sort_by(digest_order);

    for (name, is_dir) in entries {
        let rel = join_rel(rel_dir, &name);
        let path = dir.path().join(&name);
        if is_dir {
            let sub = dir.open_dir(&name)?.ok_or_else(|| {
                HachiError::StackTree(format!(
                    "'{}' changed while it was being hashed",
                    path.display()
                ))
            })?;
            hash_dir(&sub, &rel, kind, hasher, buf)?;
        } else {
            let (file, len) = dir
                .open_file(&name)?
                .ok_or_else(|| not_regular(&rel, &path))?;
            if kind == TreeKind::Export
                && dir::link_count(&file).map_err(|e| HachiError::io(&path, e))? > 1
            {
                return Err(HachiError::StackTree(format!(
                    "cached stack tree holds '{rel}' ({}), a file with other names (hard links), which the export never creates",
                    path.display()
                )));
            }
            if kind == TreeKind::Published
                && dir::is_writable(&file).map_err(|e| HachiError::io(&path, e))?
            {
                return Err(writable_entry(&path));
            }
            hash_file(hasher, &rel, file, len, &path, buf)?;
        }
    }
    Ok(())
}

/// A published cache file or directory that is no longer read-only.
fn writable_entry(path: &Path) -> HachiError {
    HachiError::StackTree(format!(
        "cache entry {} is writable, but the cache publishes every file and directory read-only, so it may have been changed since; run `hachi fetch` online to rebuild it",
        path.display()
    ))
}

/// The order of a directory's entries in the digest walk (see [`hash_dir`]).
fn digest_order(a: &(String, bool), b: &(String, bool)) -> Ordering {
    fn key((name, is_dir): &(String, bool)) -> impl Iterator<Item = u8> + '_ {
        name.bytes().chain(is_dir.then_some(b'/'))
    }
    key(a).cmp(key(b))
}

fn join_rel(rel_dir: &str, name: &str) -> String {
    if rel_dir.is_empty() {
        name.to_string()
    } else {
        format!("{rel_dir}/{name}")
    }
}

fn not_regular(rel: &str, path: &Path) -> HachiError {
    HachiError::StackTree(format!(
        "cached stack tree holds '{rel}' ({}), which is not a regular file",
        path.display()
    ))
}

/// Feed one opened regular file of `len` bytes into the tree digest as
/// `F\0<rel>\0<length>\0<bytes>\n`.
///
/// Exactly the length the file had when it was opened is streamed through a fixed buffer, and a
/// file that shrinks or grows meanwhile is refused instead of hashed as a mix. `path` only names
/// the file in diagnostics.
fn hash_file(
    hasher: &mut Sha256,
    rel: &str,
    mut file: File,
    len: u64,
    path: &Path,
    buf: &mut [u8],
) -> Result<()> {
    let changed = || {
        HachiError::StackTree(format!(
            "'{}' changed while it was being hashed",
            path.display()
        ))
    };
    hasher.update(b"F\0");
    hasher.update(rel.as_bytes());
    hasher.update(b"\0");
    hasher.update(len.to_string().as_bytes());
    hasher.update(b"\0");
    let mut remaining = len;
    loop {
        let want = usize::try_from(remaining).map_or(buf.len(), |r| r.min(buf.len()));
        // With nothing left to hash, one more byte means the file grew.
        let probe = if want == 0 { 1 } else { want };
        let n = match file.read(&mut buf[..probe]) {
            Ok(n) => n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(HachiError::io(path, err)),
        };
        match (remaining, n) {
            (0, 0) => break,
            (0, _) | (_, 0) => return Err(changed()),
            _ => {
                hasher.update(&buf[..n]);
                remaining -= n as u64;
            }
        }
    }
    hasher.update(b"\n");
    Ok(())
}

/// A stack path component as UTF-8.
///
/// The tree digest hashes path text, so a lossy conversion would let two distinct non-UTF-8
/// names collapse into one digest entry; such a name is refused instead.
fn utf8_component<'a>(component: &'a OsStr, within: &Path) -> Result<&'a str> {
    component.to_str().ok_or_else(|| {
        HachiError::PathEscape(format!(
            "non-UTF-8 path component refused inside stack tree: {}",
            within.display()
        ))
    })
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// The paths of one cache entry.
struct EntryPaths {
    version_dir: PathBuf,
    stack_dir: PathBuf,
    meta_dir: PathBuf,
    meta_name: String,
    meta_path: PathBuf,
}

impl EntryPaths {
    fn new(base: &Path, key: &str) -> Self {
        let version_dir = base.join(key);
        let meta_dir = base.join(".meta");
        let meta_name = format!("{key}.json");
        Self {
            stack_dir: version_dir.join("stack"),
            meta_path: meta_dir.join(&meta_name),
            meta_name,
            version_dir,
            meta_dir,
        }
    }
}

/// What [`load_existing`] found at an entry's paths.
enum Lookup {
    /// A verified entry: its opened `stack/` directory and its metadata.
    Verified { stack: Dir, meta: CacheMeta },
    /// Nothing that can be served (absent; online also damaged, or written by an earlier
    /// release), so the entry is (re)built. `legacy_sha256` is the digest an earlier release
    /// recorded for the entry, when known, which the rebuilt entry keeps.
    Missing { legacy_sha256: Option<String> },
}

/// Ensure the pinned version is present, verified, and read-only in the shared cache.
///
/// Every call re-hashes the cached tree under the entry's shared advisory lock and returns the
/// entry holding that lock, and the verified `stack/` directory, in its [`CacheLease`]: until the
/// returned entry (and every clone) is dropped, no `hachi` process repairs or replaces it, so a
/// query or gate run uses exactly the tree that was verified. A long-running `hachi mcp` session
/// never serves bytes that changed after an earlier call.
pub fn ensure_cached(pin: &HachiPin, offline_flag: bool) -> Result<CachedEntry> {
    ensure_cached_with(pin, offline_flag, false)
}

fn ensure_cached_with(pin: &HachiPin, offline_flag: bool, read_only: bool) -> Result<CachedEntry> {
    let repo = validate_repo_url(&pin.repo)?;
    let version = validate_version_ref(&pin.version)?;
    // Only an omitted digest is `None`: a supplied one, even a blank one, must be valid.
    let sha256 = pin
        .sha256
        .as_deref()
        .map(pin::normalize_sha256)
        .transpose()?;
    let clean_pin = HachiPin {
        repo,
        version,
        sha256,
    };

    let base = cache_root()?;
    let key = cache_entry_key(&clean_pin.repo, &clean_pin.version)?;
    let entry = EntryPaths::new(&base, &key);
    let offline = read_only || is_offline(offline_flag);

    // A missing or damaged entry is (re)built under the exclusive lock, which is then released and
    // the entry verified again under a shared lock: a lock cannot be downgraded atomically, so
    // another process may replace the entry in between.
    let mut legacy_digest: Option<String> = None;
    let mut fetched = false;
    for _ in 0..MAX_OPEN_ATTEMPTS {
        // Offline, a key with neither an entry nor a lock file is a plain miss, found without
        // taking a lock: no fetch of it is under way (a fetch creates its lock file first), and
        // the shared lock would leave a lock file behind for every version looked up but never
        // fetched.
        if base.is_dir() && (!offline || entry_or_lock_present(&base, &key, &entry)) {
            let shared = if read_only {
                acquire_shared_lock_with(&base, &key, false, &open_lock_file)?
            } else {
                acquire_shared_os_lock(&base, &key)?
            };
            match load_existing(&entry, &clean_pin, offline)? {
                Lookup::Verified { stack, meta } => {
                    return Ok(CachedEntry {
                        version_dir: entry.version_dir.clone(),
                        stack_root: entry.stack_dir.clone(),
                        meta,
                        newly_fetched: fetched,
                        lease: CacheLease(Arc::new(Lease {
                            _lock: shared,
                            stack,
                        })),
                    });
                }
                Lookup::Missing { legacy_sha256 } => {
                    if legacy_sha256.is_some() {
                        legacy_digest = legacy_sha256;
                    }
                }
            }
        }

        if offline {
            return Err(HachiError::OfflineCacheMiss {
                version: clean_pin.version.clone(),
                cache_dir: entry.version_dir.clone(),
            });
        }

        fs::create_dir_all(&base).map_err(|e| HachiError::io(&base, e))?;
        let _exclusive = acquire_os_lock(&base, &key)?;
        // A concurrent process may have published the entry while this one waited for the lock.
        if let Lookup::Missing { legacy_sha256 } = load_existing(&entry, &clean_pin, false)? {
            if legacy_sha256.is_some() {
                legacy_digest = legacy_sha256;
            }
            publish_entry(&base, &key, &entry, &clean_pin, legacy_digest.as_deref())?;
            fetched = true;
        }
    }
    Err(HachiError::StackTree(format!(
        "the cache entry for '{}' at {} changed every time it was verified; stop the process that keeps rewriting it and retry",
        clean_pin.version,
        entry.version_dir.display()
    )))
}

/// Remove staging, backup and metadata entries left by an interrupted fetch of this cache key.
///
/// The caller holds the key's exclusive lock. Unrelated keys are untouched, and every stale
/// entry is listed and removed through the held `.staging` handle, never following a symlink
/// found at or below it (see [`Dir::remove_tree`]).
fn remove_stale_staging_entries(staging: &Dir, key: &str) -> Result<()> {
    let patterns = [
        (format!("{key}-"), ""),
        (format!("old-{key}-"), ""),
        (format!("meta-{key}-"), ".json"),
    ];
    let is_stale = |name: &str| {
        patterns.iter().any(|(prefix, extension)| {
            name.strip_prefix(prefix)
                .and_then(|tag| tag.strip_suffix(*extension))
                .and_then(|tag| tag.split_once('-'))
                .is_some_and(|(pid, nanos)| {
                    [pid, nanos].iter().all(|part| {
                        !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
                    })
                })
        })
    };
    // Listed in full first (only the stale names are kept): removing entries while the listing
    // is read is unspecified.
    let mut stale = Vec::new();
    staging.for_each_entry(&mut |name| {
        if let Some(name) = name.to_str()
            && is_stale(name)
        {
            stale.push(name.to_string());
        }
        Ok(())
    })?;
    for name in stale {
        staging.remove_tree(&name)?;
    }
    Ok(())
}

/// Fetch and export `pin` into a new staging directory, verify it, and publish it as the entry.
///
/// Runs under the entry's exclusive lock. `legacy_digest` is the digest an earlier release's entry
/// recorded, which explains a mismatch with the pin's own digest (see [`HachiError::LegacyDigest`])
/// and is kept in the new entry's metadata for every later consumer of the shared cache.
fn publish_entry(
    base: &Path,
    key: &str,
    entry: &EntryPaths,
    pin: &HachiPin,
    legacy_digest: Option<&str>,
) -> Result<()> {
    let staging_root = base.join(".staging");
    ensure_non_symlink_dir(&staging_root)?;
    let staging = Dir::open(&staging_root)?;
    remove_stale_staging_entries(&staging, key)?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tag = format!("{key}-{}-{nonce}", std::process::id());
    let stage_dir = staging_root.join(&tag);
    // The stage and its `stack/` are created, and then exported into, rid of the fetched
    // repository, hashed and made read-only, through directory handles held from their creation
    // on, and a stage that fails is removed through the `.staging` handle held here, never by
    // path: in a shared cache that others may write to, a staging directory (or an ancestor)
    // replaced meanwhile cannot redirect a file the export creates, nor a removal. Only git,
    // which takes paths, works in `stage_dir`, and publication renames `stage_dir` by path (a
    // rename moves a symlink itself, never what it points to).
    let stage = staging.create_dir(&tag, false)?;
    let result = (|| -> Result<CacheMeta> {
        let stack = stage.create_dir("stack", false)?;
        let resolved_commit = git_export_version(&pin.repo, &pin.version, &stage, &stack)?;
        discard_fetch_dir(&stage)?;

        if stack.kind("_cross_target")? != Some(EntryKind::Dir) {
            return Err(HachiError::InvalidManifest(format!(
                "fetched ref '{}' from '{}' does not contain _cross_target/",
                pin.version,
                redact_repo_url(&pin.repo)
            )));
        }

        let actual_sha = tree_sha256_of(&stack, TreeKind::Export)?;
        if let Some(expected) = &pin.sha256
            && expected != &actual_sha
        {
            if legacy_digest == Some(expected.as_str()) {
                return Err(HachiError::LegacyDigest {
                    version: pin.version.clone(),
                    recorded: expected.clone(),
                    actual: actual_sha,
                });
            }
            return Err(HachiError::IntegrityMismatch {
                version: pin.version.clone(),
                expected: expected.clone(),
                actual: actual_sha,
            });
        }

        let meta = CacheMeta {
            repo: pin.repo.clone(),
            version: pin.version.clone(),
            resolved_commit,
            legacy_sha256: legacy_digest
                .filter(|&legacy| legacy != actual_sha)
                .map(str::to_string),
            sha256: actual_sha,
            fetched_at_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            export_format: EXPORT_FORMAT,
        };

        make_tree_read_only(&stack)?;
        Ok(meta)
    })();

    let meta = match result {
        Ok(m) => m,
        Err(err) => {
            let _ = staging.remove_tree(&tag);
            return Err(err);
        }
    };

    // Replace any incomplete/corrupt previous entry atomically via staging rename.
    let version_dir = &entry.version_dir;
    move_aside(version_dir, &staging_root.join(format!("old-{tag}")));
    if let Err(err) = fs::rename(&stage_dir, version_dir) {
        let _ = staging.remove_tree(&tag);
        return Err(HachiError::io(version_dir, err));
    }
    // Lock version_dir read-only AFTER rename (macOS/BSD rename updates `..` inside a moved dir).
    make_dir_read_only(version_dir)?;

    // Persist metadata outside `<version_dir>` so `<version_dir>` holds strictly `stack/`
    // (keeping pre-0.9.0 `--config-root <version_dir>` walks clean of metadata files).
    let meta_path = &entry.meta_path;
    ensure_non_symlink_dir(&entry.meta_dir)?;
    let meta_tmp_name = format!("meta-{tag}.json");
    let meta_tmp = staging_root.join(&meta_tmp_name);
    let meta_json = serde_json::to_string_pretty(&meta)
        .map_err(|e| HachiError::InvalidManifest(e.to_string()))?;
    {
        let mut file = staging.create_file(&meta_tmp_name, false)?;
        use std::io::Write as _;
        file.write_all(meta_json.as_bytes())
            .and_then(|_| file.flush())
            .map_err(|e| HachiError::io(&meta_tmp, e))?;
    }

    // Replace the metadata file without a missing-file window (see `replace_file`); only a
    // corrupt directory in its place is removed first.
    if let Ok(m) = fs::symlink_metadata(meta_path)
        && m.is_dir()
    {
        let _ = remove_read_only_tree(meta_path);
    }
    // A rename replaces a read-only file only on Unix: elsewhere the previous metadata (this
    // cache's own file, rewritten under the exclusive lock) is made writable first, and the new
    // one is made read-only once in place.
    #[cfg(unix)]
    require_read_only(&meta_tmp, staging.make_file_read_only(&meta_tmp_name)?)?;
    #[cfg(not(unix))]
    let _ = Dir::open(&entry.meta_dir).and_then(|dir| dir.make_file_writable(&entry.meta_name));
    if let Err(err) = replace_file(&meta_tmp, meta_path) {
        let _ = staging.remove_tree(&meta_tmp_name);
        return Err(HachiError::io(meta_path, err));
    }
    #[cfg(not(unix))]
    make_file_read_only(&entry.meta_dir, &entry.meta_name)?;
    Ok(())
}

/// Look up and verify the entry at `entry` for `pin`.
///
/// Offline, anything wrong with an existing entry is an error; online it makes the entry a miss,
/// so it is rebuilt. Besides its digest, the entry must still be read-only throughout (its
/// metadata, its version directory and every directory and file of its stack tree), as
/// publication left it: a writable entry may have been changed since.
fn load_existing(entry: &EntryPaths, pin: &HachiPin, offline: bool) -> Result<Lookup> {
    let missing = |legacy_sha256: Option<String>| Ok(Lookup::Missing { legacy_sha256 });
    let refuse = |err: HachiError| if offline { Err(err) } else { missing(None) };

    // Never follow a symlinked `.meta` container directory (fail closed both online and offline).
    if let Ok(m) = fs::symlink_metadata(&entry.meta_dir)
        && m.file_type().is_symlink()
    {
        return Err(HachiError::PathEscape(format!(
            "symlink refused in cache at '{}'",
            entry.meta_dir.display()
        )));
    }
    // Reject symlinks on cache entry paths (self-heal online, fail closed offline).
    for check_path in [&entry.version_dir, &entry.stack_dir, &entry.meta_path] {
        if let Ok(m) = fs::symlink_metadata(check_path)
            && m.file_type().is_symlink()
        {
            return refuse(HachiError::PathEscape(format!(
                "symlink refused in cache at '{}'",
                check_path.display()
            )));
        }
    }

    if !entry.stack_dir.join("_cross_target").is_dir() || !entry.meta_path.is_file() {
        return missing(None);
    }
    let meta_text = match read_meta(entry) {
        Ok(t) => t,
        Err(err) => return refuse(err),
    };
    let meta: CacheMeta = match serde_json::from_str(&meta_text) {
        Ok(m) => m,
        // Only the kind and position of the problem: serde's message can quote a value of the
        // file (see `shown_meta_field`).
        Err(err) => {
            return refuse(HachiError::InvalidManifest(format!(
                "corrupt cache metadata at {}: {} at line {}, column {}",
                entry.meta_path.display(),
                match err.classify() {
                    serde_json::error::Category::Syntax => "invalid JSON",
                    serde_json::error::Category::Eof => "truncated JSON",
                    serde_json::error::Category::Data =>
                        "a field of the wrong type or a missing field",
                    serde_json::error::Category::Io => "unreadable JSON",
                },
                err.line(),
                err.column()
            )));
        }
    };

    if meta.repo != pin.repo || meta.version != pin.version {
        return refuse(HachiError::InvalidManifest(format!(
            "cache metadata mismatch at {} (cached {} @ {}, requested {} @ {})",
            entry.meta_path.display(),
            // Metadata written by an older release can still hold a credential-bearing URL.
            shown_meta_repo(&meta.repo),
            shown_meta_field(
                &meta.version,
                validate_version_ref(&meta.version).is_ok_and(|version| version == meta.version),
                "version"
            ),
            redact_repo_url(&pin.repo),
            pin.version
        )));
    }

    // An entry an earlier release wrote may hold a filtered checkout rather than the committed
    // blobs, and its digest may not be reproducible: it is never served.
    if meta.export_format != EXPORT_FORMAT {
        if !offline {
            // Kept (and later recorded again) only when it is a digest at all.
            return missing(is_sha256_hex(&meta.sha256).then_some(meta.sha256));
        }
        let pinned_from_it = pin.sha256.as_deref() == Some(meta.sha256.as_str());
        return Err(HachiError::StackTree(format!(
            "cache entry {} was written by an earlier hachi release, possibly from a filtered git checkout, and is not served; run `hachi fetch` online to rebuild it{}",
            entry.version_dir.display(),
            if pinned_from_it {
                " (the pin's sha256 was recorded from that entry, and the rebuilt tree can digest differently)"
            } else {
                ""
            }
        )));
    }
    // From here on, a rebuilt entry keeps the digest an earlier release recorded for it (when it
    // is a digest at all).
    let refuse = |err: HachiError| {
        if offline {
            Err(err)
        } else {
            missing(
                meta.legacy_sha256
                    .clone()
                    .filter(|legacy| is_sha256_hex(legacy)),
            )
        }
    };

    // A full object-ID pin names one immutable commit: an entry recorded for any other commit
    // (for example one fetched through a same-named remote ref) is never served.
    if let Some(expected) = pinned_commit_id(&pin.version)
        && !meta.resolved_commit.eq_ignore_ascii_case(&expected)
    {
        return refuse(HachiError::CommitMismatch {
            expected,
            actual: shown_meta_field(
                &meta.resolved_commit,
                pinned_commit_id(&meta.resolved_commit).is_some(),
                "commit ID",
            ),
            location: format!("cache entry {}", entry.meta_path.display()),
        });
    }

    // The entry holds exactly the `stack/` directory its publication renamed into place, and the
    // published tree is re-hashed strictly through the opened directory: anything the export never
    // writes (an excluded name, a special file, an empty directory), and anything no longer
    // read-only, fails verification instead of being skipped and later served.
    let stack = match open_published_stack(entry) {
        Ok(stack) => stack,
        Err(err) => return refuse(err),
    };
    let actual = match tree_sha256_of(&stack, TreeKind::Published) {
        Ok(sha) => sha,
        Err(err) => return refuse(err),
    };
    if actual != meta.sha256 {
        return refuse(HachiError::IntegrityMismatch {
            version: pin.version.clone(),
            expected: shown_meta_field(&meta.sha256, is_sha256_hex(&meta.sha256), "sha256 digest"),
            actual,
        });
    }
    if let Some(expected) = &pin.sha256
        && &actual != expected
    {
        // A pin recorded from the entry an earlier release wrote, which another consumer of the
        // shared cache has since rebuilt: the same migration guidance as for the first rebuild.
        if meta.legacy_sha256.as_ref() == Some(expected) {
            return Err(HachiError::LegacyDigest {
                version: pin.version.clone(),
                recorded: expected.clone(),
                actual,
            });
        }
        return Err(HachiError::IntegrityMismatch {
            version: pin.version.clone(),
            expected: expected.clone(),
            actual,
        });
    }

    Ok(Lookup::Verified { stack, meta })
}

/// A field of cache metadata as a diagnostic shows it: as stored (`stored`) when `valid`, that is
/// when it holds what the field must hold (a repository URL without credentials, a version, a
/// hex commit ID or digest), and otherwise only what it should have been. A malformed field may
/// hold a credential written there by mistake, so it never reaches CLI or MCP output.
fn shown_meta_field(stored: &str, valid: bool, what: &str) -> String {
    if valid {
        stored.to_string()
    } else {
        format!("<not a valid {what}>")
    }
}

/// The repository URL of cache metadata as a diagnostic shows it: masked as [`redact_repo_url`]
/// masks it, when what is left without the masked user information is a valid repository URL
/// (an older release could record one with credentials), and otherwise not at all.
fn shown_meta_repo(stored: &str) -> String {
    let masked = redact_repo_url(stored);
    let valid = validate_repo_url(&masked.replace("<redacted>@", "")).is_ok();
    shown_meta_field(&masked, valid, "repository URL")
}

/// Whether `text` is a SHA-256 digest in hex: exactly 64 hex digits.
fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The text of the entry's metadata file, read through the handle of the `.meta` directory; the
/// file must be a regular, read-only file.
fn read_meta(entry: &EntryPaths) -> Result<String> {
    let meta_dir = Dir::open(&entry.meta_dir)?;
    let (file, len) = meta_dir.open_file(&entry.meta_name)?.ok_or_else(|| {
        HachiError::StackTree(format!(
            "cache metadata {} is not a regular file",
            entry.meta_path.display()
        ))
    })?;
    if dir::is_writable(&file).map_err(|e| HachiError::io(&entry.meta_path, e))? {
        return Err(writable_entry(&entry.meta_path));
    }
    read_text_capped(file, len, &entry.meta_path, MAX_META_BYTES)
}

/// Open the entry's `stack/` directory, which must be the only entry of `<version_dir>`.
///
/// The pre-0.9.0 `--config-root <version_dir>` gate fallback reads `<version_dir>` itself, so
/// anything beside `stack/` there would be inspected without ever being hashed.
fn open_published_stack(entry: &EntryPaths) -> Result<Dir> {
    let version_dir = Dir::open(&entry.version_dir)?;
    if version_dir.is_writable()? {
        return Err(writable_entry(&entry.version_dir));
    }
    for name in version_dir.entry_names()? {
        if name != "stack" {
            return Err(HachiError::StackTree(format!(
                "cache entry {} holds '{}' beside stack/, which the export never writes",
                entry.version_dir.display(),
                name.to_string_lossy()
            )));
        }
    }
    version_dir.open_dir("stack")?.ok_or_else(|| {
        HachiError::StackTree(format!(
            "cache entry {} has no stack/ directory",
            entry.version_dir.display()
        ))
    })
}

/// Resolve a consumer repository's active stack tree (honoring `HACHI_LOCAL_PATH`,
/// `hachi.toml`, and legacy `stack/`).
///
/// The resolution keeps the directories it opened (see `pin::load_pin_source`): the
/// configuration directory every product and configuration read goes through, and the stack root
/// it checked, so a query reads exactly the roots the resolution found.
pub fn resolve_stack(repo_root: &Path, offline_flag: bool) -> Result<ResolvedStack> {
    resolve_stack_with(repo_root, offline_flag, false)
}

/// Require an existing verified pin and lock. Even an offline lookup would otherwise
/// create a missing lock file in the stack cache.
pub(crate) fn resolve_stack_read_only(repo_root: &Path) -> Result<ResolvedStack> {
    resolve_stack_with(repo_root, true, true)
}

// Keep the caller's spelling of the repo root (for example /tmp on macOS).
// The directory handle's diagnostic path canonicalizes the parent.
fn app_path(repo_root: &Path, config: Option<&Dir>) -> PathBuf {
    match config.and_then(|dir| dir.path().file_name()) {
        Some(name) => repo_root.join(name),
        None => pin::resolve_config_dir(repo_root),
    }
}

fn resolve_stack_with(
    repo_root: &Path,
    offline_flag: bool,
    read_only: bool,
) -> Result<ResolvedStack> {
    let PinLookup { config, source } = pin::load_pin_source(repo_root)?;
    let app_dir = config.map(Arc::new);
    let app_root = app_path(repo_root, app_dir.as_deref());
    match source {
        PinSource::LocalOverride {
            path,
            stack,
            manifest,
        } => {
            let md_ver = stack_version_in_dir(&stack);
            let version = manifest
                .as_ref()
                .map(|m| format!("{}+local", m.version))
                .or_else(|| md_ver.map(|v| format!("v{v}+local")))
                .unwrap_or_else(|| "local".to_string());
            Ok(ResolvedStack {
                repo_root: repo_root.to_path_buf(),
                app_root,
                stack_root: path,
                mode: ResolutionMode::LocalOverride,
                version,
                repo_url: manifest.as_ref().map(|m| m.repo.clone()),
                // Never propagate a stale manifest sha256 when overriding locally.
                sha256: None,
                cache_version_dir: None,
                cache_lease: None,
                app_dir,
                stack_dir: Arc::new(stack),
            })
        }
        PinSource::Manifest { pin } => {
            let cached = ensure_cached_with(&pin, offline_flag, read_only)?;
            resolved_from_cached(repo_root, &pin, cached, app_dir)
        }
        PinSource::LegacySubtree { stack_root, stack } => {
            let version = stack_version_in_dir(&stack)
                .map(|v| format!("v{v} (legacy subtree)"))
                .unwrap_or_else(|| "legacy-subtree".to_string());
            Ok(ResolvedStack {
                repo_root: repo_root.to_path_buf(),
                app_root,
                stack_root,
                mode: ResolutionMode::LegacySubtree,
                version,
                repo_url: None,
                sha256: None,
                cache_version_dir: None,
                cache_lease: None,
                app_dir,
                stack_dir: Arc::new(stack),
            })
        }
    }
}

/// The resolved stack of the consumer repository `repo_root` pinned by `pin`, served from the
/// verified cache entry `cached`, whose lease it keeps until its last use. `app_dir` is the
/// repository's configuration directory as already opened, if any.
pub(crate) fn resolved_from_cached(
    repo_root: &Path,
    pin: &HachiPin,
    cached: CachedEntry,
    app_dir: Option<Arc<Dir>>,
) -> Result<ResolvedStack> {
    let stack_dir = Arc::new(cached.lease.stack_dir().try_clone()?);
    Ok(ResolvedStack {
        repo_root: repo_root.to_path_buf(),
        app_root: app_path(repo_root, app_dir.as_deref()),
        stack_root: cached.stack_root,
        mode: ResolutionMode::CachedPin,
        version: pin.version.clone(),
        repo_url: Some(pin.repo.clone()),
        sha256: Some(cached.meta.sha256),
        cache_version_dir: Some(cached.version_dir),
        cache_lease: Some(cached.lease),
        app_dir,
        stack_dir,
    })
}

fn git_base_command() -> Command {
    let mut cmd = Command::new("git");
    clear_git_repo_env(&mut cmd);
    cmd.args([
        "-c",
        "protocol.allow=never",
        "-c",
        "protocol.https.allow=always",
        "-c",
        "protocol.http.allow=always",
        "-c",
        "protocol.ssh.allow=always",
        "-c",
        "protocol.git.allow=always",
        "-c",
        "protocol.file.allow=always",
        "-c",
        "core.autocrlf=false",
        "-c",
        "core.eol=lf",
        "-c",
        "core.symlinks=false",
        "-c",
        "submodule.recurse=false",
    ])
    .env("GIT_TERMINAL_PROMPT", "0")
    .env("SSH_ASKPASS_REQUIRE", "never");

    let has_ssh_cmd = env::var("GIT_SSH_COMMAND")
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    if !has_ssh_cmd {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    cmd
}

/// The lowercase commit ID when `version` is a full git object ID (40 or 64 hex digits).
///
/// Such a pin names one immutable commit. It is fetched by object ID, never through a remote
/// branch or tag that merely shares its spelling, and the resolved commit must equal it.
pub(crate) fn pinned_commit_id(version: &str) -> Option<String> {
    (matches!(version.len(), 40 | 64) && version.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| version.to_ascii_lowercase())
}

/// Fetch `version` from `repo` into the `fetch` directory of the held stage `stage`, validate the
/// commit's tree, and export its files into the held directory `export`; return the resolved
/// commit ID.
///
/// No checkout runs. Each file is written from its committed blob, so no smudge filter (Git LFS
/// included), end-of-line conversion, `ident` expansion or hook configured on this machine can
/// change the exported bytes: the same commit always exports the same tree and digest.
fn git_export_version(repo: &str, version: &str, stage: &Dir, export: &Dir) -> Result<String> {
    let repo = validate_repo_url(repo)?;
    let version = validate_version_ref(version)?;
    let timeout = timeout_from_env(ENV_GIT_TIMEOUT_SECS, DEFAULT_TIMEOUT_SECS);
    // Git takes the repository by path.
    let fetch_dir = stage.path().join("fetch");

    let commit = match pinned_commit_id(&version) {
        // `git clone --branch` would follow a remote ref spelled like the object ID.
        Some(expected) => {
            let rev = fetch_commit(&repo, &expected, &fetch_dir, timeout)?;
            let commit = rev_parse_commit(&fetch_dir, &rev, timeout)?;
            if commit != expected {
                return Err(HachiError::CommitMismatch {
                    expected,
                    actual: commit,
                    location: format!("repository '{}'", redact_repo_url(&repo)),
                });
            }
            commit
        }
        None => {
            clone_branch_or_tag(&repo, &version, &fetch_dir, timeout)?;
            rev_parse_commit(&fetch_dir, "HEAD", timeout)?
        }
    };

    let blobs = list_tree_blobs(&fetch_dir, &commit, timeout, MAX_EXPORT_BYTES)?;
    // The export's spool files are created through the fetched repository's handle, opened
    // through the held stage.
    let fetch = stage.open_dir("fetch")?.ok_or_else(|| {
        HachiError::StackTree(format!(
            "the fetched repository {} disappeared from its staging directory",
            fetch_dir.display()
        ))
    })?;
    export_blobs(&fetch, &blobs, export, timeout, MAX_SPOOL_BYTES)?;
    Ok(commit)
}

/// Shallow-clone, without a working tree, the branch or tag named exactly `version`.
///
/// `git clone --branch` matches only `refs/heads/<version>` and `refs/tags/<version>`, so an
/// abbreviated commit ID or any other revision expression is refused, never resolved.
fn clone_branch_or_tag(
    repo: &str,
    version: &str,
    fetch_dir: &Path,
    timeout: Duration,
) -> Result<()> {
    let mut cmd = git_base_command();
    cmd.args([
        "clone",
        "--quiet",
        "--depth",
        "1",
        "--no-checkout",
        "--branch",
        version,
        "--",
        repo,
    ])
    .arg(fetch_dir);
    let out = run_scoped_command(&mut cmd, timeout, MAX_OUTPUT_BYTES, |e| {
        HachiError::Git(format!("failed to spawn git: {e}"))
    })?;
    if out.timed_out {
        return Err(HachiError::Git(format!(
            "git clone timed out after {}s",
            timeout.as_secs()
        )));
    }
    if !out.status.success() {
        return Err(HachiError::Git(format!(
            "could not fetch '{version}' from '{}' as a branch or tag (a version is a tag, a branch or a full 40- or 64-digit commit ID; abbreviated commit IDs are not accepted): {}",
            redact_git_diagnostic(repo, repo),
            redact_git_diagnostic(String::from_utf8_lossy(&out.stderr).trim(), repo)
        )));
    }
    Ok(())
}

/// Fetch the commit `commit` (a full object ID) into a fresh repository at `fetch_dir` and return
/// the revision expression that names it.
///
/// The repository is created with the object format the ID implies (40 hex digits: SHA-1, 64:
/// SHA-256), never this machine's default (`GIT_DEFAULT_HASH`, `init.defaultObjectFormat`), which
/// need not match the remote's.
fn fetch_commit(repo: &str, commit: &str, fetch_dir: &Path, timeout: Duration) -> Result<String> {
    fs::create_dir_all(fetch_dir).map_err(|e| HachiError::io(fetch_dir, e))?;
    let object_format = if commit.len() == 64 {
        "--object-format=sha256"
    } else {
        "--object-format=sha1"
    };
    run_git(
        fetch_dir,
        repo,
        &["init", "--quiet", object_format],
        timeout,
    )?;
    run_git(
        fetch_dir,
        repo,
        &["remote", "add", "--", "origin", repo],
        timeout,
    )?;

    // Try a direct shallow fetch of the commit first; fall back to fetching every branch and tag
    // for servers (and local file:// repos) that refuse unadvertised object fetches.
    let mut fetch_cmd = git_base_command();
    fetch_cmd
        .current_dir(fetch_dir)
        .args(["fetch", "--quiet", "--depth", "1", "origin", "--", commit]);
    let shallow = run_scoped_command(&mut fetch_cmd, timeout, MAX_OUTPUT_BYTES, |e| {
        HachiError::Git(format!("failed to spawn git fetch: {e}"))
    })?;
    if shallow.timed_out {
        return Err(HachiError::Git(format!(
            "git fetch timed out after {}s",
            timeout.as_secs()
        )));
    }
    if shallow.status.success() {
        return Ok("FETCH_HEAD".to_string());
    }

    run_git(
        fetch_dir,
        repo,
        &["fetch", "--quiet", "--tags", "origin"],
        timeout,
    )?;
    Ok(commit.to_string())
}

/// Resolve `rev` to the full ID of the commit it names (peeling annotated tags).
fn rev_parse_commit(repo_dir: &Path, rev: &str, timeout: Duration) -> Result<String> {
    let mut cmd = git_base_command();
    cmd.current_dir(repo_dir)
        .args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("{rev}^{{commit}}"));
    let out = run_scoped_command(&mut cmd, timeout, MAX_OUTPUT_BYTES, |e| {
        HachiError::Git(format!("failed to run git rev-parse: {e}"))
    })?;
    if out.timed_out {
        return Err(HachiError::Git(format!(
            "git rev-parse timed out after {}s",
            timeout.as_secs()
        )));
    }
    let resolved = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match pinned_commit_id(&resolved) {
        Some(commit) if out.status.success() => Ok(commit),
        _ => Err(HachiError::Git(format!(
            "revision '{rev}' does not resolve to a commit: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))),
    }
}

/// One file of the tree being exported.
#[derive(Debug)]
struct TreeBlob {
    oid: String,
    /// Mode 100755; only Unix records it (as the exported file's mode).
    executable: bool,
    /// The tree path: `/`-separated components, each accepted by [`unportable_component`].
    path: String,
    /// The blob's size in bytes, as the listing gave it.
    size: u64,
}

/// List the files of `commit`'s tree to export.
///
/// Entries that must never reach the cache are refused before anything is written: git-committed
/// symlinks (mode 120000), submodule gitlinks (mode 160000), any other entry that is not a file,
/// paths that are not valid UTF-8, path components that are not one portable file name (see
/// [`unportable_component`]), two paths a case-insensitive file system would store as one (see
/// [`check_case_collisions`]), and files that together take more than `max_total_bytes` (the
/// export passes [`MAX_EXPORT_BYTES`]). Paths the export leaves out (see [`excluded_from_export`])
/// are dropped.
fn list_tree_blobs(
    repo_dir: &Path,
    commit: &str,
    timeout: Duration,
    max_total_bytes: u64,
) -> Result<Vec<TreeBlob>> {
    let mut cmd = git_base_command();
    cmd.current_dir(repo_dir)
        .args(["ls-tree", "-r", "-l", "-z", "--full-tree", commit]);
    let out = run_scoped_command(&mut cmd, timeout, MAX_LS_TREE_BYTES, |e| {
        HachiError::Git(format!("failed to run git ls-tree: {e}"))
    })?;
    if out.timed_out {
        return Err(HachiError::Git(format!(
            "git ls-tree timed out after {}s",
            timeout.as_secs()
        )));
    }
    if !out.status.success() {
        return Err(HachiError::Git(format!(
            "git ls-tree {commit} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    if out.stdout_truncated {
        return Err(HachiError::Git(
            "git ls-tree output exceeded safety cap; refusing unverified tree".to_string(),
        ));
    }

    let mut blobs = Vec::new();
    let mut total: u64 = 0;
    for entry in out.stdout.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        // `<mode> SP <type> SP <object> SP <size> TAB <path>`, the size padded with spaces.
        let Some(tab) = entry.iter().position(|&b| b == b'\t') else {
            return Err(HachiError::Git(
                "malformed `git ls-tree` entry; refusing unverified tree".to_string(),
            ));
        };
        let (fields, path_bytes) = (&entry[..tab], &entry[tab + 1..]);
        let shown = String::from_utf8_lossy(path_bytes);
        if fields.starts_with(b"120000 ") {
            return Err(HachiError::PathEscape(format!(
                "refusing to cache git-committed symlink '{shown}'"
            )));
        }
        if fields.starts_with(b"160000 ") {
            return Err(HachiError::PathEscape(format!(
                "refusing to cache git submodule/gitlink '{shown}'"
            )));
        }
        let Ok(path) = std::str::from_utf8(path_bytes) else {
            return Err(HachiError::PathEscape(format!(
                "refusing to cache non-UTF-8 path '{shown}'"
            )));
        };
        let mut parts = fields.split(|&b| b == b' ').filter(|part| !part.is_empty());
        let (Some(mode), Some(kind), Some(oid), Some(size), None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return Err(HachiError::Git(format!(
                "malformed `git ls-tree` entry for '{path}'; refusing unverified tree"
            )));
        };
        if kind != b"blob" || !mode.starts_with(b"100") {
            return Err(HachiError::PathEscape(format!(
                "refusing to cache '{path}': not a regular file in the tree"
            )));
        }
        let oid = std::str::from_utf8(oid)
            .ok()
            .and_then(pinned_commit_id)
            .ok_or_else(|| {
                HachiError::Git(format!(
                    "malformed object ID for '{path}' in `git ls-tree`; refusing unverified tree"
                ))
            })?;
        let size = std::str::from_utf8(size)
            .ok()
            .and_then(|size| size.parse::<u64>().ok())
            .ok_or_else(|| {
                HachiError::Git(format!(
                    "malformed object size for '{path}' in `git ls-tree`; refusing unverified tree"
                ))
            })?;

        let mut parent = String::new();
        let mut excluded = false;
        for component in path.split('/') {
            if let Some(problem) = unportable_component(component) {
                return Err(HachiError::PathEscape(format!(
                    "refusing to cache unsafe tree path {path:?}: its component {component:?} is {problem}"
                )));
            }
            excluded |= excluded_from_export(&parent, component);
            if !parent.is_empty() {
                parent.push('/');
            }
            parent.push_str(component);
        }
        if excluded {
            continue;
        }
        // Refused before any blob is written, so an oversized tree never fills the cache volume.
        total = total.saturating_add(size);
        if total > max_total_bytes {
            return Err(HachiError::StackTree(format!(
                "refusing to cache commit {commit}: its files take more than {max_total_bytes} bytes, the limit for one cache entry"
            )));
        }
        blobs.push(TreeBlob {
            oid,
            executable: mode == b"100755",
            path: path.to_string(),
            size,
        });
    }
    check_case_collisions(&blobs)?;
    Ok(blobs)
}

/// Why `name` cannot be exported as one ordinary file name on every platform, if it cannot.
///
/// The export writes each tree path component as exactly one file name. A name that a platform
/// would read as more than that (a separator `/` or `\`, a drive or stream colon; see
/// [`dir::component_problem`]), would map to a device (`CON`, `nul.txt`, `COM1`), would be
/// refused by Windows (a control character or one of `* ? " < > |`) or would silently change (a
/// trailing dot or space, which Windows drops) is refused on every platform, so a pinned version
/// exports the same tree, or fails, wherever it is fetched.
fn unportable_component(name: &str) -> Option<&'static str> {
    if let Some(problem) = dir::component_problem(name) {
        return Some(problem);
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Some(
            "not a portable file name (it holds a control character or one of * ? \" < > |)",
        );
    }
    if name.ends_with(['.', ' ']) {
        return Some("not a portable file name (Windows drops a trailing '.' or space)");
    }
    // Windows reserves a device name with any extension (`nul.tar.gz`), and with trailing spaces.
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    if is_windows_device_name(stem) {
        return Some("a reserved Windows device name");
    }
    None
}

/// `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM0`-`COM9` and `LPT0`-`LPT9` (also with a
/// superscript digit), in any letter case.
fn is_windows_device_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    ["COM", "LPT"].iter().any(|prefix| {
        upper.strip_prefix(prefix).is_some_and(|rest| {
            let mut chars = rest.chars();
            matches!(
                (chars.next(), chars.next()),
                (Some(c), None) if c.is_ascii_digit() || matches!(c, '¹' | '²' | '³')
            )
        })
    })
}

/// Refuse two tree paths that a case-insensitive file system would store as one.
///
/// Every directory and file path of the export is compared under Unicode full case folding (see
/// [`case_fold`]), whatever this machine's file system does: APFS and NTFS would merge
/// `Docs/A.md` and `docs/B.md` into one directory, or `README.md` and `readme.md` (or `ß.md` and
/// `SS.md`) into one file, so such a tree is refused everywhere rather than exported differently,
/// or with a different digest, on different machines.
///
/// The paths are kept as a tree of their components: each component is stored once, under its
/// parent and its folded name, so memory grows with the size of the listing however deep its
/// paths are. A full path is rebuilt only to name it in a diagnostic.
fn check_case_collisions(blobs: &[TreeBlob]) -> Result<()> {
    /// One directory or file of the tree; node 0 is the root.
    struct Node {
        parent: usize,
        spelling: String,
        is_dir: bool,
    }
    let path_of = |nodes: &[Node], parent: usize, last: &str| {
        let mut parts = vec![last];
        let mut id = parent;
        while id != 0 {
            parts.push(&nodes[id].spelling);
            id = nodes[id].parent;
        }
        parts.reverse();
        parts.join("/")
    };

    let mut nodes = vec![Node {
        parent: 0,
        spelling: String::new(),
        is_dir: true,
    }];
    // (parent node, folded component) -> node.
    let mut children: HashMap<(usize, String), usize> = HashMap::new();
    for blob in blobs {
        let mut parent = 0;
        let mut components = blob.path.split('/').peekable();
        while let Some(component) = components.next() {
            let is_dir = components.peek().is_some();
            let key = (parent, case_fold(component));
            let Some(&id) = children.get(&key) else {
                let id = nodes.len();
                nodes.push(Node {
                    parent,
                    spelling: component.to_string(),
                    is_dir,
                });
                children.insert(key, id);
                parent = id;
                continue;
            };
            let node = &nodes[id];
            if node.spelling != component {
                let other = path_of(&nodes, node.parent, &node.spelling);
                let spelled = path_of(&nodes, parent, component);
                return Err(HachiError::StackTree(format!(
                    "refusing to cache tree paths {other:?} and {spelled:?}: they differ only in letter case, so a case-insensitive file system (macOS, Windows) would store them as one"
                )));
            }
            if !(node.is_dir && is_dir) {
                let spelled = path_of(&nodes, parent, component);
                return Err(HachiError::StackTree(format!(
                    "refusing to cache tree path {spelled:?}: the tree holds it twice, or both as a file and as a directory"
                )));
            }
            parent = id;
        }
    }
    Ok(())
}

/// Longest `git cat-file --batch` header line accepted (`<64-hex oid> blob <size>\n`).
const MAX_BATCH_HEADER_BYTES: u64 = 256;

/// Largest total size (1 GiB) of the files one cache export writes: the expanded bytes of every
/// blob of the pinned tree, which [`list_tree_blobs`] refuses to exceed before anything is written.
const MAX_EXPORT_BYTES: u64 = 1024 * 1024 * 1024;

/// Most blob bytes (64 MiB) one `git cat-file --batch` run spools before they are copied into the
/// export; a larger blob is spooled alone (see [`export_blobs`]).
const MAX_SPOOL_BYTES: u64 = 64 * 1024 * 1024;

/// Write each of `blobs` into the held export directory `export`, byte for byte as committed.
///
/// The blobs are read from the fetched repository (held open as `fetch`) by `git cat-file
/// --batch` runs, each streaming the next blobs, up to `max_spool_bytes` of them (a larger one
/// alone; the export passes [`MAX_SPOOL_BYTES`]), into a spool file there, which is then copied
/// out entry by entry and emptied for the next run. Memory stays bounded by a copy buffer, and
/// the disk the export takes besides the tree itself by one run's blobs, whatever the tree's size
/// (which [`list_tree_blobs`] bounds). Every directory and file of the export is created relative
/// to its held parent directory, never by path (see [`ExportTree`]).
fn export_blobs(
    fetch: &Dir,
    blobs: &[TreeBlob],
    export: &Dir,
    timeout: Duration,
    max_spool_bytes: u64,
) -> Result<()> {
    const REQUESTS: &str = "hachi-export-requests";
    const CONTENTS: &str = "hachi-export-contents";
    let (requests_path, contents_path) = (fetch.path().join(REQUESTS), fetch.path().join(CONTENTS));
    let mut requests = fetch.create_file(REQUESTS, false)?;
    let mut contents = fetch.create_file(CONTENTS, false)?;
    let mut tree = ExportTree::new(export);
    for run in spool_runs(blobs, max_spool_bytes) {
        // Every run starts from empty files, so the spool never holds more than one run.
        for (file, path) in [
            (&mut requests, &requests_path),
            (&mut contents, &contents_path),
        ] {
            file.set_len(0)
                .and_then(|()| file.rewind())
                .map_err(|e| HachiError::io(path, e))?;
        }
        {
            use std::io::Write as _;
            let mut writer = std::io::BufWriter::new(&mut requests);
            run.iter()
                .try_for_each(|blob| writeln!(writer, "{}", blob.oid))
                .and_then(|()| writer.flush())
                .map_err(|e| HachiError::io(&requests_path, e))?;
        }
        // The child reads and writes through copies of the two handles, which share their file
        // positions: both start at the beginning.
        requests
            .rewind()
            .map_err(|e| HachiError::io(&requests_path, e))?;
        let input = requests
            .try_clone()
            .map_err(|e| HachiError::io(&requests_path, e))?;
        let output = contents
            .try_clone()
            .map_err(|e| HachiError::io(&contents_path, e))?;
        let mut cmd = git_base_command();
        cmd.current_dir(fetch.path()).args(["cat-file", "--batch"]);
        check_cancelled()?;
        let out = run_command_with_files(
            &mut cmd,
            input,
            output,
            timeout,
            MAX_OUTPUT_BYTES,
            CancelScope::current().as_deref(),
        )
        .map_err(|e| HachiError::Git(format!("failed to run git cat-file: {e}")))?;
        if out.cancelled {
            return Err(HachiError::Cancelled);
        }
        if out.timed_out {
            return Err(HachiError::Git(format!(
                "git cat-file timed out after {}s",
                timeout.as_secs()
            )));
        }
        if !out.status.success() {
            return Err(HachiError::Git(format!(
                "git cat-file --batch failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        contents
            .rewind()
            .map_err(|e| HachiError::io(&contents_path, e))?;
        copy_out(
            run,
            &mut BufReader::new(&contents),
            &contents_path,
            &mut tree,
        )?;
    }
    Ok(())
}

/// `blobs` in consecutive runs of at most `max_bytes` blob bytes each; a larger blob makes a run
/// of its own.
fn spool_runs(blobs: &[TreeBlob], max_bytes: u64) -> impl Iterator<Item = &[TreeBlob]> {
    let mut rest = blobs;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut bytes: u64 = 0;
        let end = rest
            .iter()
            .position(|blob| {
                bytes = bytes.saturating_add(blob.size);
                bytes > max_bytes
            })
            .map_or(rest.len(), |past| past.max(1));
        let (run, tail) = rest.split_at(end);
        rest = tail;
        Some(run)
    })
}

/// Copy the blobs of one `git cat-file --batch` run, spooled in order in `contents` (the file at
/// `shown`), into the export, each checked against what the listing said about it.
fn copy_out(
    run: &[TreeBlob],
    contents: &mut BufReader<&File>,
    shown: &Path,
    tree: &mut ExportTree,
) -> Result<()> {
    let malformed = |oid: &str| {
        HachiError::Git(format!(
            "unexpected `git cat-file --batch` output for object {oid}; refusing the export"
        ))
    };
    let mut header = Vec::new();
    for blob in run {
        header.clear();
        contents
            .by_ref()
            .take(MAX_BATCH_HEADER_BYTES)
            .read_until(b'\n', &mut header)
            .map_err(|e| HachiError::io(shown, e))?;
        // The listing's size, so a run never writes more than the export was allowed.
        let listed = std::str::from_utf8(&header)
            .ok()
            .and_then(|line| line.strip_suffix('\n'))
            .is_some_and(|line| {
                let mut fields = line.split(' ');
                matches!(
                    (fields.next(), fields.next(), fields.next(), fields.next()),
                    (Some(oid), Some("blob"), Some(size), None)
                        if oid == blob.oid && size.parse::<u64>().ok() == Some(blob.size)
                )
            });
        if !listed {
            return Err(malformed(&blob.oid));
        }
        let mut file = tree.create_file(&blob.path, blob.executable)?;
        let copied = std::io::copy(&mut contents.by_ref().take(blob.size), &mut file)
            .map_err(|e| HachiError::io(tree.root.path().join(&blob.path), e))?;
        let mut separator = [0u8; 1];
        if copied != blob.size
            || contents.read_exact(&mut separator).is_err()
            || separator != *b"\n"
        {
            return Err(malformed(&blob.oid));
        }
    }
    let trailing = contents.fill_buf().map_err(|e| HachiError::io(shown, e))?;
    if !trailing.is_empty() {
        return Err(HachiError::Git(
            "unexpected trailing `git cat-file --batch` output; refusing the export".to_string(),
        ));
    }
    Ok(())
}

/// The export's directories, created and held open while files are created in them, so every
/// directory and file of the export is created relative to its held parent, never by a path: a
/// directory on the way that is replaced meanwhile (in a shared cache others may write to) cannot
/// redirect a write.
///
/// `git ls-tree -r` lists a directory's files together, so only the directories along the path of
/// the file created last are kept open; one listed again later is reopened through its held
/// parent.
struct ExportTree<'a> {
    root: &'a Dir,
    /// The open directories below `root` on the current path, outermost first, with their names.
    open: Vec<(String, Dir)>,
    /// The tree path of every directory this export created.
    created: HashSet<String>,
}

impl<'a> ExportTree<'a> {
    fn new(root: &'a Dir) -> Self {
        Self {
            root,
            open: Vec::new(),
            created: HashSet::new(),
        }
    }

    /// Create the file at the tree path `rel` (its mode records `executable` on Unix), with the
    /// directories on its way.
    ///
    /// The path is built one validated component at a time (each is exactly one file name, see
    /// [`unportable_component`]), never by interpreting `rel` as a native path. Each directory is
    /// created once per spelling; finding one this export did not create, or a file already at
    /// `rel`, means the file system merged two spellings (for example by Unicode normalization),
    /// which is refused rather than written into.
    fn create_file(&mut self, rel: &str, executable: bool) -> Result<File> {
        let mut components: Vec<&str> = rel.split('/').collect();
        let name = components.pop().unwrap_or_default();
        let kept = self
            .open
            .iter()
            .zip(&components)
            .take_while(|((open, _), component)| open == *component)
            .count();
        self.open.truncate(kept);
        for depth in kept..components.len() {
            let component = components[depth];
            let tree_path = components[..=depth].join("/");
            let parent = self.open.last().map_or(self.root, |(_, dir)| dir);
            let dir = if self.created.contains(&tree_path) {
                parent.open_dir(component)?.ok_or_else(|| {
                    HachiError::StackTree(format!(
                        "export directory '{tree_path}' changed while the export wrote into it"
                    ))
                })?
            } else {
                let dir = parent
                    .create_dir(component, false)
                    .map_err(|err| collision_if_taken(err, rel))?;
                self.created.insert(tree_path);
                dir
            };
            self.open.push((component.to_string(), dir));
        }
        let parent = self.open.last().map_or(self.root, |(_, dir)| dir);
        #[cfg(unix)]
        let created = parent.create_file_with_mode(name, if executable { 0o755 } else { 0o644 });
        #[cfg(not(unix))]
        let created = {
            let _ = executable;
            parent.create_file(name, false)
        };
        created.map_err(|err| collision_if_taken(err, rel))
    }
}

/// `err`, or the collision of the tree path `rel` when it says an entry was already there.
fn collision_if_taken(err: HachiError, rel: &str) -> HachiError {
    match err {
        HachiError::Io { source, .. } if source.kind() == std::io::ErrorKind::AlreadyExists => {
            collision(rel)
        }
        other => other,
    }
}

fn collision(rel: &str) -> HachiError {
    HachiError::StackTree(format!(
        "tree path '{rel}' collides with another path of the same tree on this file system"
    ))
}

fn run_git(dir: &Path, repo: &str, args: &[&str], timeout: Duration) -> Result<()> {
    let shown_args = redact_git_diagnostic(&args.join(" "), repo);
    let mut cmd = git_base_command();
    cmd.current_dir(dir).args(args);
    let out = run_scoped_command(&mut cmd, timeout, MAX_OUTPUT_BYTES, |e| {
        HachiError::Git(format!("failed to spawn git {shown_args}: {e}"))
    })?;
    if out.timed_out {
        return Err(HachiError::Git(format!(
            "git {shown_args} timed out after {}s",
            timeout.as_secs()
        )));
    }
    if !out.status.success() {
        return Err(HachiError::Git(format!(
            "git {shown_args} exited with {}: {}",
            out.status,
            redact_git_diagnostic(String::from_utf8_lossy(&out.stderr).trim(), repo)
        )));
    }
    Ok(())
}

/// `diagnostic` (a git command line, or what git printed) with every spelling of `repo` that git
/// can print masked as [`redact_repo_url`] masks the URL itself.
///
/// Git reads a `scheme://` URL percent-decoded (`%41` as `A`), so a user name, path, query or
/// fragment reaches its messages, and those of the SSH client it runs, in either spelling. Of a
/// `file://` URL git prints only the path, whatever host the URL names. An SSH user name is
/// printed beside the host, which an IPv6 literal reaches without its brackets. An SCP-style
/// remote (`[user@]host:path`) is never decoded.
fn redact_git_diagnostic(diagnostic: &str, repo: &str) -> String {
    let mut out = diagnostic.replace(repo, &redact_repo_url(repo));
    let Some((scheme, rest)) = repo.split_once("://") else {
        if let Some((authority, _)) = pin::split_scp_remote(repo) {
            mask_ssh_user(&mut out, authority);
        }
        return out;
    };
    let decoded = git_url_decoded(rest);
    for spelling in [rest, decoded.as_str()] {
        if scheme.eq_ignore_ascii_case("file") {
            let path = spelling.find('/').map_or("", |slash| &spelling[slash..]);
            for shown in [spelling, path] {
                if !shown.is_empty() {
                    let prefix = format!("{scheme}://");
                    let masked = redact_repo_url(&format!("{prefix}{shown}"));
                    out = out.replace(shown, masked.strip_prefix(&prefix).unwrap_or(&masked));
                }
            }
        } else if let Some(authority) = spelling.split('/').next() {
            mask_ssh_user(&mut out, authority);
        }
    }
    out
}

/// Mask the user name of `authority` (`[user@]host[:port]`) wherever `out` shows it beside the
/// host: with the port, without it, and for an IPv6 literal also without its brackets, as git
/// hands it to SSH. The user name runs to the last `@`, where SSH ends it.
fn mask_ssh_user(out: &mut String, authority: &str) {
    let Some((user, host)) = authority
        .rsplit_once('@')
        .filter(|(user, _)| !user.is_empty())
    else {
        return;
    };
    mask_standalone_ssh_username(out, user);
    let mut mask = |host: &str| {
        *out = out.replace(&format!("{user}@{host}"), &format!("<redacted>@{host}"));
    };
    mask(host);
    if host.starts_with('[') {
        if let Some(close) = host.find(']') {
            mask(&host[..=close]);
            mask(&host[1..close]);
        }
    } else if let Some((bare_host, _)) = host.rsplit_once(':') {
        mask(bare_host);
    }
}

/// Mask SSH user names OpenSSH prints outside `user@host` spellings in auth diagnostics.
fn mask_standalone_ssh_username(out: &mut String, user: &str) {
    if user.is_empty() {
        return;
    }
    for (before, after) in [
        (" as '", "'"),
        (" as \"", "\""),
        (" user '", "'"),
        (" user \"", "\""),
        (" for '", "'"),
        (" for \"", "\""),
    ] {
        let mut cursor = 0;
        while let Some(rel) = out[cursor..].find(before) {
            let at = cursor + rel;
            let value_start = at + before.len();
            if out[value_start..].starts_with(user) {
                let value_end = value_start + user.len();
                if out[value_end..].starts_with(after) {
                    out.replace_range(value_start..value_end, "<redacted>");
                    cursor = value_start + "<redacted>".len();
                    continue;
                }
            }
            cursor = value_start;
        }
    }
}

/// `text` percent-decoded as git decodes a URL: `%` and two hex digits stand for that byte,
/// except `%00`, which stays as it is, like every other character. Bytes that are not UTF-8 read
/// as git's output is read, lossily.
fn git_url_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let escaped = bytes
            .get(at + 1..at + 3)
            .filter(|hex| byte == b'%' && hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            .filter(|&value| value != 0);
        match escaped {
            Some(value) => {
                decoded.push(value);
                at += 3;
            }
            None => {
                decoded.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Remove the fetched repository from the stage and confirm the stage holds only the export.
///
/// Publication renames the whole stage to the cache entry, and the pre-0.9.0 `--config-root
/// <version_dir>` fallback walks that entry, so a repository that could not be removed must stop
/// the publication instead of riding along beside `stack/`. The repository is removed through
/// the held `stage` handle (see [`Dir::remove_tree`]), never by path: a stage renamed away and
/// replaced (by a symlink, say) meanwhile cannot turn the removal to another `fetch` directory.
fn discard_fetch_dir(stage: &Dir) -> Result<()> {
    stage.remove_tree("fetch")?;
    for name in stage.entry_names()? {
        if name != "stack" {
            return Err(HachiError::StackTree(format!(
                "staging directory {} holds '{}' beside the export; refusing to publish it",
                stage.path().display(),
                name.to_string_lossy()
            )));
        }
    }
    Ok(())
}

/// Remove every write permission of `root` and of everything below it (see
/// [`Dir::make_read_only`]), each directory once everything inside it is done.
///
/// `root` must be a directory, not a symlink. Every directory below it is opened and listed
/// through the handle of the directory holding it, and every entry is changed through a handle
/// opened without following a symlink, so nothing outside the tree is ever reached: a symlink
/// inside is left alone, and a directory swapped for a symlink meanwhile is refused. A file with
/// other names (hard links), which the export never creates, is refused rather than changed or
/// left writable (see [`Dir::make_file_read_only`]), so publication stops there.
pub fn set_read_only_recursive(root: &Path) -> Result<()> {
    make_tree_read_only(&Dir::open(root)?)
}

fn make_tree_read_only(dir: &Dir) -> Result<()> {
    for raw in dir.entry_names()? {
        let name = utf8_component(&raw, dir.path())?;
        match dir.kind(name)? {
            Some(EntryKind::Dir) => {
                if let Some(sub) = dir.open_dir(name)? {
                    make_tree_read_only(&sub)?;
                }
            }
            Some(EntryKind::File) => {
                require_read_only(&dir.path().join(name), dir.make_file_read_only(name)?)?;
            }
            // A symlink is never followed, and a FIFO, socket or device never opened.
            Some(EntryKind::Symlink | EntryKind::Other) | None => {}
        }
    }
    require_read_only(dir.path(), dir.make_read_only()?)
}

/// Make the directory at `path` (never a symlink) read-only itself (see [`Dir::make_read_only`]).
fn make_dir_read_only(path: &Path) -> Result<()> {
    require_read_only(path, Dir::open(path)?.make_read_only()?)
}

/// Make the regular file `name` of the directory at `dir` read-only (see
/// [`Dir::make_file_read_only`]).
#[cfg(any(not(unix), test))]
fn make_file_read_only(dir: &Path, name: &str) -> Result<()> {
    require_read_only(&dir.join(name), Dir::open(dir)?.make_file_read_only(name)?)
}

/// Refuse a cache path that is still writable once its write permissions were removed.
fn require_read_only(path: &Path, read_only: bool) -> Result<()> {
    if read_only {
        return Ok(());
    }
    Err(HachiError::StackTree(format!(
        "cannot make cache path '{}' read-only: its file system does not enforce permission bits (for example FAT/exFAT); move HACHI_CACHE_DIR to a file system that supports read-only permissions",
        path.display()
    )))
}

/// Move whatever occupies an entry's version directory to `backup` and remove it there (or
/// remove it in place when it cannot be moved).
///
/// Only a directory found there is made writable first, because moving a directory updates its
/// `..` entry on macOS and the BSDs, which needs write permission on it. A file there, possibly a
/// hard link whose other name lies outside the cache, never has its permissions changed (see
/// [`remove_read_only_tree`]), and a symlink is never followed.
fn move_aside(version_dir: &Path, backup: &Path) {
    if fs::symlink_metadata(version_dir).is_err() {
        return;
    }
    // `Dir::open` opens nothing but a directory, never through a symlink.
    if let Ok(dir) = Dir::open(version_dir) {
        let _ = dir.make_writable();
    }
    if fs::rename(version_dir, backup).is_ok() {
        let _ = remove_read_only_tree(backup);
    } else {
        let _ = remove_read_only_tree(version_dir);
    }
}

/// Delete a (potentially read-only) tree, or a single file, without following symlinks.
///
/// Delegates to [`dir::remove_tree`] uniformly across Unix and Windows so every directory is
/// walked through opened directory handles, multi-hard-link read-only files are deleted via
/// `FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE` without changing their other hard links,
/// and symlinks (or Windows junctions) are removed without following their targets.
pub fn remove_read_only_tree(root: &Path) -> Result<()> {
    dir::remove_tree(root)
}

/// An advisory lock held on an open lock file until dropped (the kernel also releases it when the
/// process ends).
pub(crate) struct OsLockGuard {
    file: File,
}

impl Drop for OsLockGuard {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn ensure_non_symlink_dir(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(HachiError::PathEscape(format!(
                    "symlink refused in cache at '{}'",
                    path.display()
                )));
            }
            if !meta.is_dir() {
                return Err(HachiError::InvalidManifest(format!(
                    "expected directory in cache at '{}'",
                    path.display()
                )));
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path).map_err(|e| HachiError::io(path, e))
        }
        Err(err) => Err(HachiError::io(path, err)),
    }
}

/// Open the lock file at `path` for locking: read-write, creating it if needed, when `writable`,
/// otherwise read-only (which still carries a shared lock).
///
/// A symlink is never followed. On Unix the file is opened without blocking
/// (`O_NOFOLLOW | O_NONBLOCK`) and must then be a regular file on the opened descriptor, so a
/// FIFO, device or socket at the lock path is refused before any lock call could block on it.
pub(crate) fn open_lock_file(path: &Path, writable: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    if writable {
        options.write(true).create(true).truncate(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: open a symlink itself, never its target.
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// Take an exclusive lock on the lock file at `path` (see [`open_lock_file`]), waiting for it.
pub(crate) fn lock_file_exclusive(path: &Path) -> Result<OsLockGuard> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(HachiError::PathEscape(format!(
            "symlink refused at lock '{}'",
            path.display()
        )));
    }
    let file = open_lock_file(path, true).map_err(|e| HachiError::io(path, e))?;
    wait_for_lock(file, path, false)
}

/// The lock file of the cache entry `key` of the cache at `base`: `.locks/<key>.lock`.
fn lock_file_path(base: &Path, key: &str) -> PathBuf {
    base.join(".locks").join(format!("{key}.lock"))
}

/// Whether anything of the cache entry `key` is there: its version directory, its metadata file
/// or its lock file, each looked at without following a symlink. A path that cannot be looked at
/// counts as there, so the locked lookup that follows reports why.
fn entry_or_lock_present(base: &Path, key: &str, entry: &EntryPaths) -> bool {
    [
        entry.version_dir.as_path(),
        entry.meta_path.as_path(),
        &lock_file_path(base, key),
    ]
    .iter()
    .any(|path| {
        !matches!(fs::symlink_metadata(path), Err(err) if err.kind() == std::io::ErrorKind::NotFound)
    })
}

/// Acquire an OS-level exclusive advisory lock (automatically released by the kernel on crash/exit).
fn acquire_os_lock(base: &Path, key: &str) -> Result<OsLockGuard> {
    ensure_non_symlink_dir(&base.join(".locks"))?;
    lock_file_exclusive(&lock_file_path(base, key))
}

/// Acquire a shared OS advisory lock for concurrent cache readers.
///
/// Refuses symlinks on `.locks` or the lock file itself, and a lock file that is not a regular
/// file (see [`open_lock_file`]). A lock file this reader may not write is opened read-only, which
/// still takes a shared lock, so a cache pre-warmed together with its `.locks/<key>.lock` files
/// and then mounted read-only locks as usual. Any failure to open or take the lock is an error,
/// offline as well: a read-only mount does not make the cache behind it immutable (another mount
/// of the same tree can be writable, and a `hachi` process there can repair the entry), so
/// verifying or reading an entry without the lock could meet a tree replaced mid-read.
fn acquire_shared_os_lock(base: &Path, key: &str) -> Result<OsLockGuard> {
    acquire_shared_lock_with(base, key, true, &open_lock_file)
}

/// [`acquire_shared_os_lock`] with the lock file opened by `open` (injectable for tests).
fn acquire_shared_lock_with(
    base: &Path,
    key: &str,
    create: bool,
    open: &dyn Fn(&Path, bool) -> std::io::Result<File>,
) -> Result<OsLockGuard> {
    let locks_dir = base.join(".locks");
    match fs::symlink_metadata(&locks_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(HachiError::PathEscape(format!(
                    "symlink refused in cache at '{}'",
                    locks_dir.display()
                )));
            }
            if !meta.is_dir() {
                return Err(HachiError::InvalidManifest(format!(
                    "expected directory in cache at '{}'",
                    locks_dir.display()
                )));
            }
        }
        Err(err) if create && err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(&locks_dir).map_err(|e| HachiError::io(&locks_dir, e))?;
        }
        Err(err) => return Err(HachiError::io(&locks_dir, err)),
    }
    let lock_path = lock_file_path(base, key);
    if let Ok(meta) = fs::symlink_metadata(&lock_path)
        && meta.file_type().is_symlink()
    {
        return Err(HachiError::PathEscape(format!(
            "symlink refused in cache lock '{}'",
            lock_path.display()
        )));
    }
    if !create {
        let file = open(&lock_path, false).map_err(|e| HachiError::io(&lock_path, e))?;
        return wait_for_lock(file, &lock_path, true);
    }
    let file = match open(&lock_path, true) {
        Ok(f) => f,
        // A lock file this reader may not write still carries a shared lock.
        Err(err) => match open(&lock_path, false) {
            Ok(f) => f,
            // Report the more telling failure: a lock path that is no regular file at all.
            Err(read_err) => {
                let shown = if read_err.kind() == std::io::ErrorKind::InvalidInput {
                    read_err
                } else {
                    err
                };
                return Err(HachiError::io(&lock_path, shown));
            }
        },
    };
    wait_for_lock(file, &lock_path, true)
}

/// Only cancellable callers need to poll. Other callers can sleep in the kernel as usual.
fn wait_for_lock(file: File, path: &Path, shared: bool) -> Result<OsLockGuard> {
    if let Some(flag) = CancelScope::current() {
        loop {
            if flag.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(HachiError::Cancelled);
            }
            let result = if shared {
                file.try_lock_shared()
            } else {
                file.try_lock()
            };
            match result {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
                Err(fs::TryLockError::Error(err)) => return Err(HachiError::io(path, err)),
            }
        }
    } else {
        if shared {
            file.lock_shared()
        } else {
            file.lock()
        }
        .map_err(|e| HachiError::io(path, e))?;
    }
    Ok(OsLockGuard { file })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn scratch(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = env::temp_dir().join(format!(
            "hachi-cache-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn write(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, content).expect("write");
    }

    /// The digest exactly as earlier releases computed it (whole files read into memory, sorted
    /// by full path), so a streamed digest can be checked against the `sha256` already recorded
    /// in pins.
    fn digest_as_previously_computed(files: &[(&str, &str)]) -> String {
        let mut sorted = files.to_vec();
        sorted.sort();
        let mut hasher = Sha256::new();
        for (rel, content) in sorted {
            hasher.update(b"F\0");
            hasher.update(rel.as_bytes());
            hasher.update(b"\0");
            hasher.update(content.len().to_string().as_bytes());
            hasher.update(b"\0");
            hasher.update(content.as_bytes());
            hasher.update(b"\n");
        }
        hex_encode(&hasher.finalize())
    }

    fn blob(path: &str) -> TreeBlob {
        TreeBlob {
            oid: "0".repeat(40),
            executable: false,
            path: path.to_string(),
            size: 0,
        }
    }

    #[test]
    fn the_default_cache_root_falls_back_to_the_windows_profile_folders() {
        fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
            let pairs: Vec<(String, OsString)> = pairs
                .iter()
                .map(|&(key, value)| (key.to_string(), OsString::from(value)))
                .collect();
            move |name| {
                pairs
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone())
            }
        }
        let root = |pairs: &[(&str, &str)], windows: bool| {
            default_cache_root(env(pairs), windows).expect("a root")
        };
        // Native Windows sets neither HOME nor XDG_CACHE_HOME.
        let profile: &[(&str, &str)] = &[
            ("LOCALAPPDATA", r"C:\Users\me\AppData\Local"),
            ("USERPROFILE", r"C:\Users\me"),
        ];
        assert_eq!(
            root(profile, true),
            Path::new(r"C:\Users\me\AppData\Local").join("hachi")
        );
        assert_eq!(
            root(
                &[("LOCALAPPDATA", " "), ("USERPROFILE", r"C:\Users\me")],
                true
            ),
            Path::new(r"C:\Users\me").join(".cache").join("hachi")
        );
        // The portable variables still come first, in their order.
        let portable: [(&[(&str, &str)], &str); 3] = [
            (
                &[("HOME", "/home/me"), ("LOCALAPPDATA", "C:")],
                "/home/me/.cache/hachi",
            ),
            (
                &[("XDG_CACHE_HOME", "/xdg"), ("HOME", "/home/me")],
                "/xdg/hachi",
            ),
            (
                &[(ENV_CACHE_DIR, " /custom "), ("XDG_CACHE_HOME", "/xdg")],
                "/custom",
            ),
        ];
        for (pairs, expected) in portable {
            assert_eq!(root(pairs, true), Path::new(expected));
            assert_eq!(root(pairs, false), Path::new(expected));
        }
        // Elsewhere the Windows folders are never consulted.
        let err = default_cache_root(env(profile), false).expect_err("no portable variable");
        assert!(err.to_string().contains("HACHI_CACHE_DIR"), "{err}");
        let err = default_cache_root(env(&[("USERPROFILE", "")]), true).expect_err("blank");
        assert!(err.to_string().contains("USERPROFILE"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_cache_override_takes_precedence_over_fallbacks() {
        use std::os::unix::ffi::OsStrExt;

        let override_dir = OsStr::from_bytes(b"/custom-\xff");
        let var = |name: &str| match name {
            ENV_CACHE_DIR => Some(override_dir.to_owned()),
            "XDG_CACHE_HOME" => Some(OsString::from("/xdg")),
            _ => None,
        };
        let root = default_cache_root(var, false).expect("a root");
        assert_eq!(root.as_os_str(), override_dir);
    }

    #[test]
    fn streamed_digest_matches_the_recorded_digest_format() {
        let root = scratch("digest");
        let big = "x".repeat(200 * 1024 + 7);
        // `a.txt`, `a-b` and `ab` sort around the directory `a/` differently by name than by full
        // path; the walk must still hash in full-path order.
        let files = [
            ("STACK.md", "Stack version 0.10.0.\n"),
            ("_cross_target/a.toml", "a = 1\n"),
            ("a.txt", "dot\n"),
            ("a-b", "dash\n"),
            ("a/b/c.toml", "nested\n"),
            ("ab", "letters\n"),
            ("empty.txt", ""),
            ("rust-backend/big.toml", big.as_str()),
        ];
        for (rel, content) in files {
            write(&root.join(rel), content);
        }
        let expected = digest_as_previously_computed(&files);
        assert_eq!(
            compute_tree_sha256(&root).expect("working digest"),
            expected
        );
        assert_eq!(
            exported_tree_sha256(&root).expect("exported digest"),
            expected
        );
        remove_read_only_tree(&root).expect("cleanup");
    }

    #[test]
    fn a_published_tree_refuses_what_the_export_never_writes() {
        let root = scratch("published");
        write(&root.join("_cross_target/a.toml"), "a = 1\n");
        let clean = exported_tree_sha256(&root).expect("clean digest");
        for junk in [
            "rust-backend/code-structures/__pycache__/evil.toml",
            "rust-backend/.DS_Store",
            "_cross_target/.git/config",
            "cli/target/debug/hachi",
        ] {
            write(&root.join(junk), "unhashed");
            let err = exported_tree_sha256(&root).expect_err("published tree with junk");
            assert!(err.to_string().contains("never writes"), "{junk}: {err}");
            // A working checkout skips the same entry, as the export does.
            assert_eq!(compute_tree_sha256(&root).expect("working digest"), clean);
            remove_read_only_tree(&root.join(junk)).expect("remove junk");
        }
        remove_read_only_tree(&root).expect("cleanup");
    }

    #[test]
    fn a_published_tree_refuses_empty_directories_and_a_published_entry_siblings() {
        let base = scratch("published-shape");
        let stack = base.join("v0.10.0-0123456789abcdef/stack");
        write(&stack.join("_cross_target/a.toml"), "a = 1\n");
        let clean = exported_tree_sha256(&stack).expect("clean digest");

        // An empty directory (here one that could hide `comment-structures/x` behind
        // `code-structures/x`) is never written by the export.
        fs::create_dir_all(stack.join("rust-backend/code-structures/normal")).expect("mkdir");
        let err = exported_tree_sha256(&stack).expect_err("empty directory");
        assert!(err.to_string().contains("empty directory"), "{err}");
        assert_eq!(compute_tree_sha256(&stack).expect("working digest"), clean);
        remove_read_only_tree(&stack.join("rust-backend")).expect("remove");

        let entry = EntryPaths::new(&base, "v0.10.0-0123456789abcdef");
        // The entry's directory is published read-only; a writable one may have changed since.
        let err = open_published_stack(&entry).expect_err("a writable entry directory");
        assert!(err.to_string().contains("read-only"), "{err}");
        make_dir_read_only(&entry.version_dir).expect("publish read-only");
        assert!(open_published_stack(&entry).is_ok());
        Dir::open(&entry.version_dir)
            .and_then(|dir| dir.make_writable())
            .expect("open up");
        write(&entry.version_dir.join("extra.toml"), "beside stack/");
        make_dir_read_only(&entry.version_dir).expect("read-only again");
        let err = open_published_stack(&entry).expect_err("sibling of stack/");
        assert!(err.to_string().contains("beside stack/"), "{err}");
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[test]
    fn tree_components_must_be_portable_single_file_names() {
        for good in [
            "STACK.md",
            "rust-backend",
            "a b.toml",
            ".hidden",
            "console.toml",
            "com10",
            "lpt",
            "aux-notes.md",
            "naïve.md",
        ] {
            assert_eq!(unportable_component(good), None, "{good}");
        }
        for bad in [
            "",
            ".",
            "..",
            "a\\b.toml",
            "..\\..\\escape",
            "C:",
            "C:evil",
            "file.toml:stream",
            "a*b",
            "what?",
            "quote\"d",
            "<tag>",
            "pipe|d",
            "tab\there",
            "trailing.",
            "trailing ",
            "CON",
            "con",
            "nul.txt",
            "NUL.tar.gz",
            "aux",
            "Prn.md",
            "COM1",
            "com9.toml",
            "LPT1",
            "lpt0",
            "COM¹",
            "CON .txt",
            "conin$",
        ] {
            assert!(unportable_component(bad).is_some(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn tree_paths_differing_only_in_case_are_refused_before_export() {
        let ok = [
            blob("Docs/A.md"),
            blob("Docs/B.md"),
            blob("docs-extra/C.md"),
        ];
        check_case_collisions(&ok).expect("distinct paths");
        for colliding in [
            vec![blob("Docs/A.md"), blob("docs/B.md")],
            vec![blob("README.md"), blob("readme.md")],
            vec![blob("a"), blob("A/b")],
            vec![blob("a"), blob("a/b")],
            vec![blob("Straße/x"), blob("STRASSE/y")],
            vec![blob("ΣΑΣ/x"), blob("σας/y")],
        ] {
            let err = check_case_collisions(&colliding).expect_err("collision");
            assert!(err.to_string().contains("refusing to cache"), "{err}");
        }
    }

    #[test]
    fn names_equal_under_full_case_folding_collide_whatever_the_file_system() {
        // `ß` and `ẞ` fold to `ss` like `SS`; the long s folds to `s`; all three sigmas to `σ`.
        for (a, b) in [
            ("ß.md", "ẞ.md"),
            ("ß.md", "SS.md"),
            ("ẞ.md", "SS.md"),
            ("ẞ.md", "ss.md"),
            ("ſ.md", "s.md"),
            ("ſ.md", "S.md"),
            ("Σ.md", "σ.md"),
            ("Σ.md", "ς.md"),
            ("σ.md", "ς.md"),
            ("İ.md", "i\u{307}.md"),
        ] {
            let err = check_case_collisions(&[blob(a), blob(b)])
                .expect_err(&format!("{a} and {b} fold alike"));
            let text = err.to_string();
            assert!(text.contains("differ only in letter case"), "{text}");
            // Both paths are named (as quoted, escaped strings).
            assert!(
                text.contains(&format!("{a:?}")) && text.contains(&format!("{b:?}")),
                "{text}"
            );
        }
        // Directories fold the same way: the first colliding component is named.
        let err = check_case_collisions(&[blob("docs/ẞ/a.md"), blob("docs/SS/b.md")])
            .expect_err("directories that fold alike");
        let text = err.to_string();
        assert!(
            text.contains("\"docs/ẞ\"") && text.contains("\"docs/SS\""),
            "{text}"
        );
        // Full case folding keeps the dot of `İ`, so it does not fold to a plain `i`, nor does
        // the dotless `ı`.
        for (a, b) in [("İ.md", "i.md"), ("ı.md", "i.md"), ("ı.md", "I.md")] {
            check_case_collisions(&[blob(a), blob(b)])
                .unwrap_or_else(|err| panic!("{a} and {b}: {err}"));
        }
    }

    #[test]
    fn deep_paths_are_compared_component_by_component() {
        // Thousands of components: each is stored once, so this stays linear in the path length.
        let deep = vec!["d"; 5_000].join("/");
        let mut blobs = vec![blob(&format!("{deep}/a.md")), blob(&format!("{deep}/b.md"))];
        check_case_collisions(&blobs).expect("distinct leaves");
        blobs.push(blob(&format!("{deep}/A.md")));
        let err = check_case_collisions(&blobs).expect_err("collision at depth");
        let text = err.to_string();
        assert!(
            text.contains(&format!("{deep}/a.md")),
            "the first path is named in full"
        );
        assert!(
            text.contains(&format!("{deep}/A.md")),
            "the second path is named in full"
        );
    }

    #[test]
    fn export_files_are_created_through_held_directories_and_never_merged() {
        use std::io::Write as _;

        let base = scratch("export-tree");
        let root = base.join("stack");
        fs::create_dir_all(&root).expect("mkdir");
        let held = Dir::open(&root).expect("open the export");
        let mut tree = ExportTree::new(&held);
        tree.create_file("a/b/c.toml", false)
            .expect("c")
            .write_all(b"c")
            .expect("write c");
        assert_eq!(
            fs::read_to_string(root.join("a/b/c.toml")).expect("read"),
            "c"
        );
        // A second file in the same directories reuses them, and a directory the listing names
        // again after another one is reopened through its held parent.
        tree.create_file("a/b/d.toml", false).expect("same dirs");
        tree.create_file("a/z.toml", false).expect("a parent");
        tree.create_file("e/f.toml", false).expect("a sibling");
        tree.create_file("a/b/g.toml", false)
            .expect("a directory listed again");
        // A directory, or a file, this export did not create (here made behind its back) is a
        // collision.
        fs::create_dir_all(root.join("x")).expect("mkdir");
        let err = tree
            .create_file("x/y.toml", false)
            .expect_err("merged directory");
        assert!(err.to_string().contains("collides"), "{err}");
        let err = tree
            .create_file("a/b/c.toml", false)
            .expect_err("merged file");
        assert!(err.to_string().contains("collides"), "{err}");

        // The export's path is replaced by another directory: the files keep going into the
        // directories the export holds, never to the path.
        fs::rename(&root, base.join("moved")).expect("move the export away");
        fs::create_dir_all(root.join("a/b")).expect("a decoy at the old path");
        tree.create_file("a/b/h.toml", false)
            .expect("into the held directory");
        tree.create_file("new/i.toml", false)
            .expect("a new directory");
        assert!(base.join("moved/a/b/h.toml").is_file());
        assert!(base.join("moved/new/i.toml").is_file());
        assert!(!root.join("a/b/h.toml").exists() && !root.join("new").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = tree.create_file("run.sh", true).expect("an executable");
            let mode = file.metadata().expect("stat").permissions().mode();
            assert_eq!(mode & 0o100, 0o100, "{mode:o}");
            let plain = tree.create_file("plain.txt", false).expect("a plain file");
            let mode = plain.metadata().expect("stat").permissions().mode();
            assert_eq!(mode & 0o111, 0, "{mode:o}");
        }
        remove_read_only_tree(&base).expect("cleanup");
    }

    /// Run git with `args` in `repo` (none of the caller's repository context), fed `input`; its
    /// standard output, trimmed.
    fn git_in(repo: &Path, args: &[&str], input: &[u8]) -> String {
        use std::io::Write as _;
        use std::process::Stdio;

        let mut cmd = Command::new("git");
        clear_git_repo_env(&mut cmd);
        let mut child = cmd
            .current_dir(repo)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn git");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input)
            .expect("write to git");
        let out = child.wait_with_output().expect("wait for git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .expect("UTF-8")
            .trim()
            .to_string()
    }

    #[test]
    fn an_export_is_bounded_and_spooled_in_runs_through_held_directories() {
        let base = scratch("export-runs");
        let repo = base.join("fetch");
        fs::create_dir_all(&repo).expect("mkdir");
        git_in(&repo, &["init", "--quiet"], b"");
        let blob = |bytes: &[u8]| git_in(&repo, &["hash-object", "-w", "--stdin"], bytes);
        let tree = |entries: String| git_in(&repo, &["mktree"], entries.as_bytes());
        let files: [(&str, &[u8]); 5] = [
            ("a.txt", b"aaaa"),
            ("dir/b.txt", b"bb"),
            ("dir/sub/c.sh", b"#!/bin/sh\n"),
            ("dir/sub/d.txt", b""),
            ("e.txt", b"0123456789"),
        ];
        let [a, b, c, d, e] = files.map(|(_, bytes)| blob(bytes));
        let sub = tree(format!("100755 blob {c}\tc.sh\n100644 blob {d}\td.txt\n"));
        let dir = tree(format!("100644 blob {b}\tb.txt\n040000 tree {sub}\tsub\n"));
        let root = tree(format!(
            "100644 blob {a}\ta.txt\n040000 tree {dir}\tdir\n100644 blob {e}\te.txt\n"
        ));
        let timeout = Duration::from_secs(60);

        // The files' total size is bounded before anything is written.
        let total = 4 + 2 + 10 + 10;
        let blobs = list_tree_blobs(&repo, &root, timeout, total).expect("exactly the limit");
        let err = list_tree_blobs(&repo, &root, timeout, total - 1).expect_err("one byte over");
        assert!(
            err.to_string()
                .contains(&format!("more than {} bytes", total - 1)),
            "{err}"
        );
        assert_eq!(
            blobs
                .iter()
                .map(|blob| (blob.path.as_str(), blob.size, blob.executable))
                .collect::<Vec<_>>(),
            [
                ("a.txt", 4, false),
                ("dir/b.txt", 2, false),
                ("dir/sub/c.sh", 10, true),
                ("dir/sub/d.txt", 0, false),
                ("e.txt", 10, false),
            ]
        );

        // Five blob bytes per spooled run: every blob is still written as committed.
        let exported = base.join("stack");
        fs::create_dir_all(&exported).expect("mkdir");
        let export = Dir::open(&exported).expect("open the export");
        let fetch = Dir::open(&repo).expect("open the repository");
        export_blobs(&fetch, &blobs, &export, timeout, 5).expect("export");
        for (path, bytes) in files {
            assert_eq!(fs::read(exported.join(path)).expect(path), bytes, "{path}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &str| {
                fs::metadata(exported.join(path))
                    .expect("stat")
                    .permissions()
                    .mode()
            };
            assert_eq!(mode("dir/sub/c.sh") & 0o100, 0o100);
            assert_eq!(mode("a.txt") & 0o111, 0);
        }
        // The spool held one run at a time: only the last blob is left in it.
        assert_eq!(
            fs::metadata(repo.join("hachi-export-contents"))
                .expect("the spool")
                .len(),
            u64::try_from(format!("{e} blob 10\n").len() + 10 + 1).expect("fits")
        );
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[test]
    fn spooled_runs_hold_at_most_their_share_of_blob_bytes() {
        let sized = |size: u64| TreeBlob { size, ..blob("f") };
        let blobs: Vec<TreeBlob> = [1, MAX_SPOOL_BYTES - 1, 1, MAX_SPOOL_BYTES * 3, 0, 5]
            .into_iter()
            .map(sized)
            .collect();
        let runs: Vec<Vec<u64>> = spool_runs(&blobs, MAX_SPOOL_BYTES)
            .map(|run| run.iter().map(|blob| blob.size).collect())
            .collect();
        assert_eq!(
            runs,
            [
                vec![1, MAX_SPOOL_BYTES - 1],
                vec![1],
                vec![MAX_SPOOL_BYTES * 3],
                vec![0, 5],
            ]
        );
        assert_eq!(spool_runs(&[], MAX_SPOOL_BYTES).count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_in_a_tree_is_refused_without_blocking() {
        use std::os::unix::ffi::OsStrExt;

        let root = scratch("fifo");
        write(&root.join("_cross_target/a.toml"), "a = 1\n");
        let fifo = root.join("_cross_target/b.toml");
        let c_path = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("path");
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);

        let published = root.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(exported_tree_sha256(&published).map_err(|e| e.to_string()));
        });
        let err = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("hashing blocked on a FIFO")
            .expect_err("a FIFO is not a regular file");
        assert!(err.contains("not a regular file"), "{err}");
        // A file the walk classified as regular and that was swapped for a FIFO before it is
        // opened is refused by the open itself, which looks first, never blocks and checks the
        // opened descriptor.
        let (tx, rx) = std::sync::mpsc::channel();
        let dir = root.join("_cross_target");
        std::thread::spawn(move || {
            let opened = Dir::open(&dir)
                .and_then(|dir| dir.open_file("b.toml"))
                .map(|found| found.is_some())
                .map_err(|e| e.to_string());
            let _ = tx.send(opened);
        });
        let opened = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("opening a swapped-in FIFO blocked")
            .expect("no error");
        assert!(!opened, "a FIFO was opened as a file");
        remove_read_only_tree(&root).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_swapped_for_a_symlink_mid_hash_never_redirects_the_digest() {
        use std::os::unix::fs::symlink;
        use std::sync::atomic::AtomicBool;

        let base = scratch("hash-swap");
        let root = base.join("root");
        let outside = base.join("outside");
        write(&root.join("_cross_target/a.toml"), "a = 1\n");
        write(&root.join("sub/file.toml"), "inside");
        write(&outside.join("file.toml"), "outside");
        // The digest a walk that followed the swapped-in symlink would produce.
        let escaped_tree = base.join("escaped");
        write(&escaped_tree.join("_cross_target/a.toml"), "a = 1\n");
        write(&escaped_tree.join("sub/file.toml"), "outside");
        let escaped = exported_tree_sha256(&escaped_tree).expect("escaped digest");

        let stop = Arc::new(AtomicBool::new(false));
        let swapper = {
            let (stop, root, outside) = (Arc::clone(&stop), root.clone(), outside.clone());
            std::thread::spawn(move || {
                // Parked outside the hashed tree, so the walk sees `sub` as a directory, a
                // symlink, or missing.
                let (sub, parked) = (root.join("sub"), root.with_file_name("sub-parked"));
                while !stop.load(Ordering::Relaxed) {
                    fs::rename(&sub, &parked).expect("park the directory");
                    symlink(&outside, &sub).expect("swap in a symlink");
                    std::thread::yield_now();
                    fs::remove_file(&sub).expect("remove the symlink");
                    fs::rename(&parked, &sub).expect("restore the directory");
                }
            })
        };
        let mut verified = 0;
        for _ in 0..500 {
            if let Ok(digest) = exported_tree_sha256(&root) {
                assert_ne!(digest, escaped, "a digest covered bytes outside the tree");
                verified += 1;
            }
        }
        stop.store(true, Ordering::Relaxed);
        swapper.join().expect("swapper");
        assert!(verified > 0, "the tree was never hashed");
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[test]
    fn a_cache_whose_lock_cannot_be_opened_is_never_read_unlocked() {
        let base = scratch("lock");
        let key = "v0.10.0-0123456789abcdef";
        // Opening the lock fails however it is attempted, as on a read-only mount without the
        // lock file: there is no unlocked fallback, offline or online.
        let refuse = |_: &Path, _: bool| -> std::io::Result<File> {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        };
        let err = acquire_shared_lock_with(&base, key, true, &refuse)
            .err()
            .expect("read without the lock");
        assert!(err.to_string().contains(".lock"), "{err}");
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[test]
    fn cancellation_interrupts_shared_and_exclusive_cache_lock_waits() {
        use std::sync::{atomic::AtomicBool, mpsc};
        let base = scratch("lock-cancel");
        for shared in [true, false] {
            let held = acquire_os_lock(&base, "busy").unwrap();
            let flag = Arc::new(AtomicBool::new(false));
            let (tx, rx) = mpsc::channel();
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let _scope = CancelScope::enter(flag.clone());
                    let result = if shared {
                        acquire_shared_os_lock(&base, "busy")
                    } else {
                        acquire_os_lock(&base, "busy")
                    };
                    tx.send(result.map(drop)).unwrap();
                });
                let waiting = rx.recv_timeout(Duration::from_millis(100));
                flag.store(true, Ordering::SeqCst);
                let outcome = rx.recv_timeout(Duration::from_secs(2));
                drop(held);
                assert!(matches!(waiting, Err(mpsc::RecvTimeoutError::Timeout)));
                assert!(
                    matches!(outcome, Ok(Err(HachiError::Cancelled))),
                    "{outcome:?}"
                );
            });
        }
        remove_read_only_tree(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_file_this_reader_may_not_write_still_takes_a_shared_lock() {
        use std::os::unix::fs::PermissionsExt;

        // SAFETY: reads the effective user ID only.
        if unsafe { libc::geteuid() } == 0 {
            return; // root opens the file for writing whatever its mode
        }
        // A cache pre-warmed with its lock file, then made read-only (as a read-only mount is).
        let base = scratch("lock-ro");
        let key = "v0.10.0-0123456789abcdef";
        fs::create_dir_all(base.join(".locks")).expect("mkdir .locks");
        let lock = base.join(".locks").join(format!("{key}.lock"));
        fs::write(&lock, "").expect("lock file");
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o444)).expect("chmod");
        let guard = acquire_shared_os_lock(&base, key).expect("a shared lock on a read-only file");
        // Another reader shares it; a writer cannot take it meanwhile.
        let second = acquire_shared_os_lock(&base, key).expect("a second shared lock");
        let probe = File::open(&lock).expect("open");
        assert!(probe.try_lock().is_err(), "an exclusive lock was granted");
        drop((guard, second));
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_at_the_lock_path_is_refused_without_blocking() {
        use std::os::unix::ffi::OsStrExt;

        let base = scratch("lock-fifo");
        let key = "v0.10.0-0123456789abcdef";
        fs::create_dir_all(base.join(".locks")).expect("mkdir .locks");
        let fifo = base.join(".locks").join(format!("{key}.lock"));
        let c_path = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("path");
        // Read-only, so a writable open fails and the read-only fallback is exercised too.
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o444) }, 0);

        let (tx, rx) = std::sync::mpsc::channel();
        let shared_base = base.clone();
        std::thread::spawn(move || {
            let result = acquire_shared_os_lock(&shared_base, key).map(|_| ());
            let _ = tx.send(result.map_err(|e| e.to_string()));
        });
        let err = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("taking a lock blocked on a FIFO")
            .expect_err("a FIFO is not a lock file");
        assert!(err.contains("not a regular file"), "{err}");
        let exclusive = lock_file_exclusive(&fifo)
            .err()
            .expect("exclusive on a FIFO");
        assert!(
            exclusive.to_string().contains("not a regular file")
                || exclusive.to_string().contains("denied"),
            "{exclusive}"
        );
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[test]
    fn the_stage_is_published_only_without_the_fetched_repository() {
        let stage = scratch("stage");
        write(&stage.join("stack/_cross_target/a.toml"), "a = 1\n");
        write(&stage.join("fetch/.git/HEAD"), "ref: refs/heads/main\n");
        let held = Dir::open(&stage).expect("open the stage");
        discard_fetch_dir(&held).expect("discard");
        assert!(!stage.join("fetch").exists());

        write(&stage.join("stray/file"), "x");
        let err = discard_fetch_dir(&held).expect_err("stray entry");
        assert!(err.to_string().contains("refusing to publish"), "{err}");
        remove_read_only_tree(&stage).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn discarding_the_fetched_repository_never_follows_a_swapped_stage() {
        let base = scratch("stage-swap");
        let staging = base.join(".staging");
        let stage = staging.join("tag");
        write(&stage.join("stack/_cross_target/a.toml"), "a = 1\n");
        write(&stage.join("fetch/.git/HEAD"), "ref: refs/heads/main\n");
        let victim = base.join("victim");
        write(&victim.join("fetch/important.txt"), "important");
        let held = Dir::open(&stage).expect("open the stage");
        // Another user of a shared cache renames the stage away and leaves a symlink to a
        // directory of the victim's in its place.
        let moved = staging.join("moved");
        fs::rename(&stage, &moved).expect("move the stage away");
        std::os::unix::fs::symlink(&victim, &stage).expect("symlink");

        let result = discard_fetch_dir(&held);
        assert_eq!(
            fs::read_to_string(victim.join("fetch/important.txt")).ok(),
            Some("important".to_string()),
            "a fetch directory outside the held stage was removed"
        );
        result.expect("discard the held stage's repository");
        assert!(
            fs::symlink_metadata(moved.join("fetch")).is_err(),
            "the held stage's repository is still there"
        );
        assert!(moved.join("stack/_cross_target/a.toml").is_file());
        assert_eq!(
            fs::read_link(&stage).expect("the symlink is left alone"),
            victim
        );
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[test]
    fn stale_staging_cleanup_matches_only_the_given_key_and_numeric_suffixes() {
        let root = scratch("staging-cleanup");
        let key = "version-digest";
        let stale = [
            "version-digest-123-456",
            "old-version-digest-123-456",
            "meta-version-digest-123-456.json",
        ];
        let unrelated = [
            "version-digest-extra-123-456",
            "old-version-digest-extra-123-456",
            "meta-version-digest-extra-123-456.json",
            "version-digest--456",
            "old-version-digest-123-",
            "meta-version-digest-１２３-456.json",
            "version-digest-123-456-789",
            "meta-version-digest-123-456.json.bak",
        ];
        for name in stale.into_iter().chain(unrelated) {
            write(&root.join(name), "staging contents");
        }

        remove_stale_staging_entries(&Dir::open(&root).expect("open staging"), key)
            .expect("purge stale staging entries");

        for name in stale {
            assert!(!root.join(name).exists(), "{name} was retained");
        }
        for name in unrelated {
            assert!(root.join(name).is_file(), "{name} was removed");
        }
        remove_read_only_tree(&root).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn a_fetched_repository_that_cannot_be_removed_stops_the_publication() {
        use std::os::unix::fs::PermissionsExt;

        // SAFETY: reads the effective user ID only.
        if unsafe { libc::geteuid() } == 0 {
            return; // root ignores the directory permissions this relies on
        }
        let stage = scratch("stage-stuck");
        write(&stage.join("stack/_cross_target/a.toml"), "a = 1\n");
        write(&stage.join("fetch/.git/HEAD"), "ref: refs/heads/main\n");
        fs::set_permissions(&stage, fs::Permissions::from_mode(0o555)).expect("chmod stage");
        let result = discard_fetch_dir(&Dir::open(&stage).expect("open the stage"));
        fs::set_permissions(&stage, fs::Permissions::from_mode(0o755)).expect("restore stage");
        assert!(result.is_err(), "a failed cleanup must not be ignored");
        remove_read_only_tree(&stage).expect("cleanup");
    }

    #[test]
    fn only_a_full_object_id_is_a_commit_pin() {
        assert_eq!(
            pinned_commit_id("9E00638D04A867EA7A223D7266542EFF1E5E1D8B").as_deref(),
            Some("9e00638d04a867ea7a223d7266542eff1e5e1d8b")
        );
        assert_eq!(pinned_commit_id(&"a".repeat(64)), Some("a".repeat(64)));
        for not_an_id in [
            "v0.10.0".to_string(),
            "main".to_string(),
            "9e00638".to_string(),
            "a".repeat(39),
            "a".repeat(41),
            "a".repeat(63),
            "g".repeat(40),
        ] {
            assert_eq!(pinned_commit_id(&not_an_id), None, "{not_an_id}");
        }
    }

    #[test]
    fn metadata_without_an_export_format_is_a_legacy_entry() {
        let legacy: CacheMeta = serde_json::from_str(
            r#"{"repo":"file:///r","version":"v0.10.0","resolved_commit":"c","sha256":"s","fetched_at_unix":1}"#,
        )
        .expect("legacy metadata parses");
        assert_eq!(legacy.export_format, 0);
        assert_ne!(legacy.export_format, EXPORT_FORMAT);
        assert_eq!(legacy.legacy_sha256, None);
    }

    #[test]
    fn a_rebuilt_entry_keeps_the_digest_an_earlier_release_recorded() {
        let rebuilt = CacheMeta {
            repo: "file:///r".to_string(),
            version: "v0.10.0".to_string(),
            resolved_commit: "c".to_string(),
            sha256: "b".repeat(64),
            fetched_at_unix: 1,
            export_format: EXPORT_FORMAT,
            legacy_sha256: Some("a".repeat(64)),
        };
        let json = serde_json::to_string(&rebuilt).expect("json");
        let read: CacheMeta = serde_json::from_str(&json).expect("parse");
        assert_eq!(read.legacy_sha256, rebuilt.legacy_sha256);
        // Without one, nothing is written.
        let plain = CacheMeta {
            legacy_sha256: None,
            ..rebuilt
        };
        assert!(
            !serde_json::to_string(&plain)
                .expect("json")
                .contains("legacy_sha256")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_published_tree_must_be_read_only_throughout() {
        use std::os::unix::fs::PermissionsExt;

        let root = scratch("read-only");
        write(&root.join("_cross_target/a.toml"), "a = 1\n");
        write(&root.join("rust-backend/b.toml"), "b = 1\n");
        let digest = exported_tree_sha256(&root).expect("export digest");
        set_read_only_recursive(&root).expect("publish read-only");
        let published = || tree_sha256_of(&Dir::open(&root).expect("open"), TreeKind::Published);
        assert_eq!(published().expect("published digest"), digest);
        for (writable, mode) in [
            (root.join("rust-backend/b.toml"), 0o644),
            (root.join("rust-backend"), 0o755),
            (root.clone(), 0o755),
        ] {
            let read_only = fs::metadata(&writable).expect("stat").permissions().mode();
            fs::set_permissions(&writable, fs::Permissions::from_mode(mode)).expect("chmod");
            let err = published().expect_err("a writable entry was verified");
            assert!(err.to_string().contains("read-only"), "{writable:?}: {err}");
            fs::set_permissions(&writable, fs::Permissions::from_mode(read_only)).expect("restore");
        }
        assert_eq!(published().expect("published digest"), digest);
        remove_read_only_tree(&root).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_path_components_are_refused_not_lossily_converted() {
        use std::os::unix::ffi::OsStrExt;

        let within = Path::new("stack");
        assert_eq!(
            utf8_component(OsStr::new("rules.toml"), within).expect("valid name"),
            "rules.toml"
        );
        // A lossy conversion would turn both names into the same "bad-\u{fffd}.toml".
        for raw in [&b"bad-\xff.toml"[..], &b"bad-\xfe.toml"[..]] {
            let err = utf8_component(OsStr::from_bytes(raw), within).expect_err("refused");
            assert!(err.to_string().contains("non-UTF-8"), "unexpected: {err}");
        }
    }

    #[test]
    fn git_diagnostics_mask_repository_urls_in_arguments_and_stderr() {
        for (url, masked, secrets) in [
            (
                "ssh://deploy-user@example.invalid/team/hachi.git",
                "ssh://<redacted>@example.invalid/team/hachi.git",
                &["deploy-user"][..],
            ),
            (
                "file:///srv/releases/hachi.git?sig=TOKEN123#frag456",
                "file:///srv/releases/hachi.git?<redacted>",
                &["TOKEN123", "frag456"][..],
            ),
        ] {
            let diagnostic = format!("git remote add -- origin {url}: fatal: '{url}' failed");
            let shown = redact_git_diagnostic(&diagnostic, url);
            assert!(shown.contains(masked), "{shown}");
            assert!(!shown.contains(url), "{shown}");
            for secret in secrets {
                assert!(!shown.contains(secret), "{shown}");
            }
        }

        let file_stderr = redact_git_diagnostic(
            "fatal: '/srv/releases/hachi.git?sig=TOKEN123#frag456' does not appear to be a git repository",
            "file:///srv/releases/hachi.git?sig=TOKEN123#frag456",
        );
        assert!(
            file_stderr.contains("/srv/releases/hachi.git?<redacted>"),
            "{file_stderr}"
        );
        assert!(!file_stderr.contains("TOKEN123"), "{file_stderr}");
        assert!(!file_stderr.contains("frag456"), "{file_stderr}");

        let ssh_stderr = redact_git_diagnostic(
            "deploy-user@example.invalid: Permission denied",
            "ssh://deploy-user@example.invalid:2222/team/hachi.git",
        );
        assert!(
            ssh_stderr.contains("<redacted>@example.invalid"),
            "{ssh_stderr}"
        );
        assert!(!ssh_stderr.contains("deploy-user"), "{ssh_stderr}");
    }

    #[test]
    fn git_diagnostics_mask_openssh_standalone_usernames() {
        let repo = "ssh://deploy-user@example.invalid/team/hachi.git";
        let stderr = "Authenticating to 'example.invalid' as 'deploy-user': Permission denied";
        let shown = redact_git_diagnostic(stderr, repo);
        assert!(shown.contains("as '<redacted>'"), "{shown}");
        assert!(!shown.contains("deploy-user"), "{shown}");
    }

    #[test]
    fn git_diagnostics_mask_file_urls_and_the_paths_git_prints() {
        let path = "/tmp/releases/hachi.git";
        for prefix in ["file://LOCALHOST", "FILE://"] {
            let repo = format!("{prefix}{path}?sig=TOKEN123");
            let rest = repo.split_once("://").expect("file URL").1;
            let diagnostic = format!("fatal: '{repo}' '{rest}' '{path}?sig=TOKEN123'");
            let masked = format!("{path}?<redacted>");
            let masked_rest = rest.replace(&format!("{path}?sig=TOKEN123"), &masked);
            assert_eq!(
                redact_git_diagnostic(&diagnostic, &repo),
                format!("fatal: '{prefix}{masked}' '{masked_rest}' '{masked}'")
            );
        }
    }

    #[test]
    fn git_diagnostics_mask_bracketed_and_unbracketed_ssh_userinfo() {
        for (repo, hosts) in [
            (
                "ssh://deploy-user@[::1]:2222/team/hachi.git",
                &["[::1]:2222", "[::1]", "::1"][..],
            ),
            (
                "ssh://deploy-user@[::1]/team/hachi.git",
                &["[::1]", "::1"][..],
            ),
            (
                "deploy-user@example.invalid:team/hachi.git",
                &["example.invalid"][..],
            ),
            ("deploy-user@[::1]:team/hachi.git", &["[::1]", "::1"][..]),
        ] {
            for host in hosts {
                let stderr = format!("deploy-user@{host}: Permission denied");
                assert_eq!(
                    redact_git_diagnostic(&stderr, repo),
                    format!("<redacted>@{host}: Permission denied"),
                    "{repo}"
                );
            }
        }
    }

    #[test]
    fn git_diagnostics_mask_the_decoded_and_host_free_spellings_git_prints() {
        // Git decodes `%XX` in a URL and prints a file URL's path without its host.
        for (repo, printed, masked) in [
            (
                "file:///srv/releases/h%61chi.git?sig=T%4FKEN123#fr%61g456",
                "/srv/releases/hachi.git?sig=TOKEN123#frag456",
                "/srv/releases/hachi.git?<redacted>",
            ),
            (
                "file://example.invalid/srv/hachi.git?sig=TOKEN123",
                "/srv/hachi.git?sig=TOKEN123",
                "/srv/hachi.git?<redacted>",
            ),
            (
                "file://LOCALHOST/srv/m%69ssing.git?sig=T%4FKEN123",
                "/srv/missing.git?sig=TOKEN123",
                "/srv/missing.git?<redacted>",
            ),
        ] {
            let stderr = format!(
                "fatal: '{printed}' does not appear to be a git repository\nfatal: '{repo}'"
            );
            let shown = redact_git_diagnostic(&stderr, repo);
            assert!(shown.contains(&format!("'{masked}'")), "{repo}: {shown}");
            for secret in ["TOKEN123", "T%4FKEN123", "frag456", "fr%61g456"] {
                assert!(!shown.contains(secret), "{repo}: {shown}");
            }
        }

        // SSH receives the decoded user name, and prints it beside the host.
        for (repo, printed) in [
            (
                "ssh://deploy%2Duser@[::1]/team/hachi.git",
                "deploy-user@::1: Permission denied",
            ),
            (
                "ssh://deploy%2Duser@example.invalid:2222/team/hachi.git",
                "deploy-user@example.invalid: Permission denied",
            ),
            (
                "ssh://deploy%40ops@example.invalid/team/hachi.git",
                "deploy@ops@example.invalid: Permission denied",
            ),
        ] {
            let shown = redact_git_diagnostic(&format!("{printed}\n{repo}"), repo);
            assert!(shown.starts_with("<redacted>@"), "{repo}: {shown}");
            assert!(!shown.contains("deploy"), "{repo}: {shown}");
        }

        // Exactly git's decoding: `%00`, a lone `%`, non-hex digits and `+` stay as written.
        assert_eq!(
            git_url_decoded("a%00b%zz%4%41+%e2%82%ac%"),
            "a%00b%zz%4A+\u{20ac}%"
        );
        assert_eq!(git_url_decoded("bad%FFbyte"), "bad\u{fffd}byte");
    }

    #[test]
    fn cache_metadata_mismatches_mask_scp_user_names() {
        let base = scratch("meta-mismatch");
        let key = "v0.10.0-0123456789abcdef";
        let entry = EntryPaths::new(&base, key);
        write(&entry.stack_dir.join("_cross_target/a.toml"), "a = 1\n");
        let cached = CacheMeta {
            repo: "cached-user@example.invalid:team/hachi.git".to_string(),
            version: "v0.10.0".to_string(),
            resolved_commit: "c".repeat(40),
            sha256: "a".repeat(64),
            fetched_at_unix: 1,
            export_format: EXPORT_FORMAT,
            legacy_sha256: None,
        };
        write(
            &entry.meta_path,
            &serde_json::to_string(&cached).expect("json"),
        );
        make_file_read_only(&entry.meta_dir, &entry.meta_name).expect("read-only metadata");
        let pin = HachiPin {
            repo: "pinned-user@example.invalid:team/hachi.git".to_string(),
            version: "v0.10.0".to_string(),
            sha256: None,
        };
        let err = match load_existing(&entry, &pin, true) {
            Err(err) => err.to_string(),
            Ok(_) => panic!("a mismatching entry was served"),
        };
        assert!(err.contains("cache metadata mismatch"), "{err}");
        assert!(
            err.contains("<redacted>@example.invalid:team/hachi.git"),
            "{err}"
        );
        assert!(
            !err.contains("cached-user") && !err.contains("pinned-user"),
            "{err}"
        );
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[test]
    fn offline_cache_diagnostics_never_quote_a_malformed_metadata_field() {
        const SECRET: &str = "ghp_cacheMetadataSecret0123456789";
        let base = scratch("meta-malformed");
        let entry = EntryPaths::new(&base, "v0.10.0-0123456789abcdef");
        write(&entry.stack_dir.join("_cross_target/a.toml"), "a = 1\n");
        // A published entry is read-only throughout, so its digest is checked too.
        set_read_only_recursive(&entry.version_dir).expect("read-only entry");
        let repo = "https://example.invalid/team/hachi.git";
        let commit = "c".repeat(40);
        let write_meta = |text: &str| {
            remove_read_only_tree(&entry.meta_path).expect("remove the previous metadata");
            write(&entry.meta_path, text);
            make_file_read_only(&entry.meta_dir, &entry.meta_name).expect("read-only metadata");
        };
        let meta = |repo: &str, version: &str, resolved_commit: &str, sha256: &str| {
            serde_json::to_string(&CacheMeta {
                repo: repo.to_string(),
                version: version.to_string(),
                resolved_commit: resolved_commit.to_string(),
                sha256: sha256.to_string(),
                fetched_at_unix: 1,
                export_format: EXPORT_FORMAT,
                legacy_sha256: None,
            })
            .expect("json")
        };
        let pin = |version: &str| HachiPin {
            repo: repo.to_string(),
            version: version.to_string(),
            sha256: None,
        };
        let digest = "a".repeat(64);
        for (text, pinned, expected) in [
            (
                meta(SECRET, "v0.10.0", &commit, &digest),
                "v0.10.0",
                "<not a valid repository URL>",
            ),
            (
                meta(repo, &format!("v1 {SECRET}"), &commit, &digest),
                "v0.10.0",
                "<not a valid version>",
            ),
            (
                meta(repo, &commit, SECRET, &digest),
                commit.as_str(),
                "<not a valid commit ID>",
            ),
            (
                meta(repo, "v0.10.0", &commit, SECRET),
                "v0.10.0",
                "<not a valid sha256 digest>",
            ),
            (
                format!(
                    "{{\"repo\":\"{repo}\",\"version\":\"v0.10.0\",\"resolved_commit\":\"{commit}\",\"sha256\":\"{digest}\",\"fetched_at_unix\":\"{SECRET}\"}}"
                ),
                "v0.10.0",
                "corrupt cache metadata",
            ),
        ] {
            write_meta(&text);
            let err = match load_existing(&entry, &pin(pinned), true) {
                Err(err) => err.to_string(),
                Ok(_) => panic!("a mismatching entry was served for {expected}"),
            };
            assert!(err.contains(expected), "expected {expected:?} in: {err}");
            assert!(!err.contains(SECRET), "leaked: {err}");
        }
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn moving_an_entry_aside_never_changes_a_hard_linked_files_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let base = scratch("move-aside");
        let outside = base.join("outside.toml");
        write(&outside, "kept = true\n");
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o444)).expect("chmod");
        let version_dir = base.join("v0.10.0-0123456789abcdef");
        fs::hard_link(&outside, &version_dir).expect("hard link");
        move_aside(&version_dir, &base.join("old-entry"));
        assert!(
            fs::symlink_metadata(&version_dir).is_err(),
            "still in place"
        );
        assert!(fs::symlink_metadata(base.join("old-entry")).is_err());
        let mode = fs::metadata(&outside).expect("stat").permissions().mode() & 0o7777;
        assert_eq!(mode, 0o444, "the other name of the hard link changed");
        assert_eq!(fs::read_to_string(&outside).expect("read"), "kept = true\n");

        // A read-only directory there is made writable, moved aside and removed.
        write(&version_dir.join("stack/_cross_target/a.toml"), "a = 1\n");
        set_read_only_recursive(&version_dir).expect("read-only entry");
        move_aside(&version_dir, &base.join("old-entry"));
        assert!(fs::symlink_metadata(&version_dir).is_err());
        assert!(fs::symlink_metadata(base.join("old-entry")).is_err());
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o644)).expect("chmod");
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn staging_refuses_a_hard_linked_file_and_leaves_its_other_name_unchanged() {
        use std::os::unix::fs::PermissionsExt;

        let base = scratch("read-only-hardlink");
        let outside = base.join("outside.toml");
        fs::write(&outside, "kept = true\n").expect("write");
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o644)).expect("chmod");
        let tree = base.join("tree");
        write(&tree.join("_cross_target/a.toml"), "a = 1\n");
        fs::hard_link(&outside, tree.join("_cross_target/link.toml")).expect("hard link");
        let mode = || fs::metadata(&outside).expect("stat").permissions().mode() & 0o7777;

        // The export never creates a second name: its digest refuses the tree at once, and so
        // does the read-only conversion, without reporting the file read-only or changing it.
        let err = exported_tree_sha256(&tree).expect_err("a hard link in the export");
        assert!(
            err.to_string().contains("which the export never creates"),
            "{err}"
        );
        let err = set_read_only_recursive(&tree).expect_err("a hard link in the export");
        assert!(err.to_string().contains("names (hard links)"), "{err}");
        assert_eq!(mode(), 0o644, "the file outside the tree changed mode");
        remove_read_only_tree(&tree).expect("cleanup");

        // A published file that gains another name later (a deduplicating backup tool, say)
        // stays read-only through every name, so the published tree still verifies.
        write(&tree.join("_cross_target/a.toml"), "a = 1\n");
        let digest = exported_tree_sha256(&tree).expect("export digest");
        set_read_only_recursive(&tree).expect("publish read-only");
        fs::hard_link(tree.join("_cross_target/a.toml"), base.join("backup.toml"))
            .expect("hard link");
        let published = tree_sha256_of(&Dir::open(&tree).expect("open"), TreeKind::Published);
        assert_eq!(published.expect("published digest"), digest);
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn staging_metadata_is_created_exclusively_without_following_links() {
        use std::os::unix::fs::symlink;

        let base = scratch("staging-meta");
        let staging = base.join(".staging");
        fs::create_dir_all(&staging).expect("mkdir staging");
        let outside = base.join("outside-sentinel");
        fs::write(&outside, "before\n").expect("write sentinel");
        let link_name = "meta-test-1-2.json";
        symlink(&outside, staging.join(link_name)).expect("metadata symlink");
        let staging_dir = Dir::open(&staging).expect("open staging");
        let err = staging_dir
            .create_file(link_name, false)
            .expect_err("must not truncate through a symlink");
        assert!(
            matches!(err, HachiError::Io { .. }),
            "expected exclusive creation failure, got {err}"
        );
        assert_eq!(
            fs::read_to_string(&outside).expect("sentinel unchanged"),
            "before\n"
        );
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn read_only_conversion_never_follows_a_symlink_at_or_below_its_root() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let base = scratch("read-only-symlinks");
        let outside = base.join("outside");
        write(&outside.join("victim.toml"), "x = 1\n");
        let mode = |path: &Path| fs::metadata(path).expect("stat").permissions().mode() & 0o777;
        let before = (mode(&outside), mode(&outside.join("victim.toml")));

        // A symlink as the root is refused before anything is listed or changed.
        let link_root = base.join("link-root");
        symlink(&outside, &link_root).expect("symlink root");
        let err = set_read_only_recursive(&link_root).expect_err("a symlinked root");
        assert!(err.to_string().contains("symlink"), "{err}");
        assert_eq!((mode(&outside), mode(&outside.join("victim.toml"))), before);

        // Inside the tree a symlink is left alone, and what it points to is never changed.
        let tree = base.join("tree");
        write(&tree.join("own.toml"), "own = 1\n");
        symlink(&outside, tree.join("linked-dir")).expect("symlink dir");
        symlink(outside.join("victim.toml"), tree.join("linked-file")).expect("symlink file");
        set_read_only_recursive(&tree).expect("read-only tree");
        assert_eq!((mode(&outside), mode(&outside.join("victim.toml"))), before);
        assert_eq!(mode(&tree.join("own.toml")) & 0o222, 0);
        assert_eq!(mode(&tree) & 0o222, 0);
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_acl_entry_that_allows_writing_makes_a_published_entry_writable() {
        let chmod_acl = |entry: &str, path: &Path| {
            let status = std::process::Command::new("/bin/chmod")
                .args(["+a", entry])
                .arg(path)
                .status()
                .expect("chmod");
            assert!(status.success(), "chmod +a {entry}");
        };
        let root = scratch("acl-read-only");
        write(&root.join("_cross_target/a.toml"), "a = 1\n");
        // An entry allowing writes that the tree had before publication is removed with the
        // permission bits.
        chmod_acl(
            "group:everyone allow write",
            &root.join("_cross_target/a.toml"),
        );
        set_read_only_recursive(&root).expect("publish read-only");
        let published = || tree_sha256_of(&Dir::open(&root).expect("open"), TreeKind::Published);
        let digest = published().expect("read-only throughout");

        // One added afterwards, to a file or a directory, grants writing despite the bits.
        for (path, entry) in [
            (
                root.join("_cross_target/a.toml"),
                "group:everyone allow append",
            ),
            (root.join("_cross_target"), "group:everyone allow add_file"),
        ] {
            chmod_acl(entry, &path);
            let err = published().expect_err("an ACL that allows writing was verified");
            assert!(err.to_string().contains("writable"), "{path:?}: {err}");
            set_read_only_recursive(&root).expect("read-only again");
            assert_eq!(published().expect("verified"), digest);
        }
        // A deny entry grants nothing.
        chmod_acl(
            "group:everyone deny write",
            &root.join("_cross_target/a.toml"),
        );
        assert_eq!(published().expect("verified"), digest);
        remove_read_only_tree(&root).expect("cleanup");
    }

    #[cfg(windows)]
    #[test]
    fn a_read_only_directory_keeps_no_dacl_entry_that_allows_writing() {
        let root = scratch("dacl-read-only");
        write(&root.join("_cross_target/a.toml"), "a = 1\n");
        set_read_only_recursive(&root).expect("publish read-only");
        let dir = Dir::open(&root.join("_cross_target")).expect("open");
        assert!(
            !dir.is_writable().expect("DACL"),
            "a directory still grants writing"
        );
        assert!(
            fs::write(root.join("_cross_target/new.toml"), "x").is_err(),
            "a file was created in a read-only directory"
        );
        let published = tree_sha256_of(&Dir::open(&root).expect("open"), TreeKind::Published);
        assert!(published.is_ok(), "{published:?}");
        dir.make_writable().expect("writable again");
        assert!(dir.is_writable().expect("DACL"));
        remove_read_only_tree(&root).expect("cleanup");
        assert!(fs::symlink_metadata(&root).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_stale_directory_symlink_is_removed_as_a_directory_without_following_it() {
        let base = scratch("dir-symlink");
        let outside = base.join("outside");
        write(&outside.join("keep.toml"), "keep = true\n");
        let link = base.join("v0.10.0-0123456789abcdef-1-2");
        if std::os::windows::fs::symlink_dir(&outside, &link).is_err() {
            // Creating a symlink needs Developer Mode or a privilege on this machine.
            remove_read_only_tree(&base).expect("cleanup");
            return;
        }
        remove_read_only_tree(&link).expect("remove the directory symlink");
        assert!(fs::symlink_metadata(&link).is_err());
        assert!(outside.join("keep.toml").is_file());
        remove_read_only_tree(&base).expect("cleanup");
    }

    #[test]
    fn publication_refuses_permissions_that_remain_writable() {
        let root = scratch("unsupported-permissions");
        let file = root.join("stack.toml");
        write(&file, "x = 1\n");
        let opened = File::open(&file).expect("open");
        let writable = dir::is_writable(&opened).expect("stat");
        let err = require_read_only(&file, !writable).expect_err("still writable");
        let text = err.to_string();
        assert!(
            text.contains("file system")
                && text.contains("permission bits")
                && text.contains("FAT/exFAT")
                && text.contains(ENV_CACHE_DIR),
            "{text}"
        );
        make_file_read_only(&root, "stack.toml").expect("make read-only");
        assert!(
            !dir::is_writable(&opened).expect("stat"),
            "verified read-only"
        );
        remove_read_only_tree(&root).expect("cleanup");
    }
}
