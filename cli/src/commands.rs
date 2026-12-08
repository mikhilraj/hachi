use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::cache::{
    compute_tree_sha256, ensure_cached, pinned_commit_id, resolve_stack, resolved_from_cached,
};
use crate::error::{HachiError, Result};
use crate::gates::{GateOutput, run_check_config, run_repo_script};
use crate::pin::{
    CONFIG_DIR_NAME, DEFAULT_STACK_REPO, ENV_LOCAL_PATH, HachiPin, MANIFEST_FILE_NAME,
    absolutize_path, atomic_write_no_symlink, confine_repo_subpath, discover_repo_root,
    manifest_is_present, manifest_path, normalize_sha256, parse_stack_version_from_md,
    read_manifest, read_regular_capped, validate_repo_url, validate_version_ref, write_manifest,
};
use crate::query::safe_join_under;

/// Safety cap when reading a stack's `STACK.md` for upgrade notes.
const MAX_STACK_MD_BYTES: u64 = 2 * 1024 * 1024;

/// Default pinned tag written by `hachi init` when `--version` is not supplied.
pub fn default_init_version() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}

/// Initialize `.code-generation-config/hachi.toml` and starter `config/` + `product/` templates.
pub fn cmd_init(
    repo_dir: &Path,
    version: Option<String>,
    repo_url: Option<String>,
    force: bool,
    offline: bool,
) -> Result<i32> {
    // Do NOT walk upward into an enclosing parent git repo during `init`: initialize the exact
    // target directory requested by the caller.
    let abs_target = absolutize_path(repo_dir)?;
    let (repo_root, mpath) = if fs::symlink_metadata(&abs_target).is_ok() {
        let root = fs::canonicalize(&abs_target).map_err(|e| HachiError::io(&abs_target, e))?;
        let _ = confine_repo_subpath(&root, &[CONFIG_DIR_NAME])?;
        let mp = confine_repo_subpath(&root, &[CONFIG_DIR_NAME, MANIFEST_FILE_NAME])?;
        (root, mp)
    } else {
        let mp = manifest_path(&abs_target);
        (abs_target, mp)
    };

    // A symlink or other non-regular entry at the manifest path is refused even with `--force`.
    // This early check only avoids a needless fetch; it is repeated under the init lock below.
    if manifest_is_present(&mpath)? && !force {
        return Err(HachiError::AlreadyExists(format!(
            "{} already exists (pass --force to overwrite)",
            mpath.display()
        )));
    }

    let repo_str = validate_repo_url(&repo_url.unwrap_or_else(|| DEFAULT_STACK_REPO.to_string()))?;
    let local_override = env::var(ENV_LOCAL_PATH)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    // A cached stack's lease is kept until the templates are copied, so the tree they come from
    // is exactly the one whose digest the pin records.
    let (stack_root, pin, _lease) = if let Some(local) = local_override {
        let local_abs = absolutize_path(Path::new(&local))?;
        let local_path = fs::canonicalize(&local_abs).map_err(|_| {
            HachiError::NotFound(format!("{ENV_LOCAL_PATH}='{local}' does not exist"))
        })?;
        if !local_path.join("_cross_target").is_dir() {
            return Err(HachiError::InvalidManifest(format!(
                "{ENV_LOCAL_PATH}='{}' is missing _cross_target/",
                local_path.display()
            )));
        }
        let ver_raw = version.unwrap_or_else(|| {
            parse_stack_version_from_md(&local_path)
                .map(|v| format!("v{v}"))
                .unwrap_or_else(default_init_version)
        });
        let ver = validate_version_ref(&ver_raw)?;
        let pin = HachiPin {
            repo: repo_str,
            version: ver,
            sha256: None,
        };
        (local_path, pin, None)
    } else {
        let ver = validate_version_ref(&version.unwrap_or_else(default_init_version))?;
        let probe_pin = HachiPin {
            repo: repo_str.clone(),
            version: ver.clone(),
            sha256: None,
        };
        let cached = ensure_cached(&probe_pin, offline)?;
        let pin = HachiPin {
            repo: repo_str,
            version: ver,
            sha256: Some(cached.meta.sha256),
        };
        (cached.stack_root, pin, Some(cached.lease))
    };

    // Validate template directories exist before mutating the repository.
    let mut template_sources = Vec::new();
    for layer in ["config", "product"] {
        let src = safe_join_under(&stack_root, &format!("templates/{layer}"))?;
        if !src.is_dir() {
            return Err(HachiError::NotFound(format!(
                "stack templates missing directory {}",
                src.display()
            )));
        }
        template_sources.push((layer, src));
    }

    if !repo_root.exists() {
        fs::create_dir_all(&repo_root).map_err(|e| HachiError::io(&repo_root, e))?;
    }
    // From here to the pin's publication, one `init` at a time owns this destination: two runs
    // (for example of two versions) would otherwise both pass the manifest check and mix their
    // templates under one pin. The check is repeated under the lock.
    let _init_lock = lock_init_destination(&repo_root)?;
    let cfg_dir = confine_repo_subpath(&repo_root, &[CONFIG_DIR_NAME])?;
    let mpath = confine_repo_subpath(&repo_root, &[CONFIG_DIR_NAME, MANIFEST_FILE_NAME])?;
    if manifest_is_present(&mpath)? && !force {
        return Err(HachiError::AlreadyExists(format!(
            "{} already exists (another `hachi init` published it first; pass --force to overwrite)",
            mpath.display()
        )));
    }
    let mut layers = Vec::new();
    for (layer, src) in template_sources {
        let dst = confine_repo_subpath(&repo_root, &[CONFIG_DIR_NAME, layer])?;
        layers.push((src, dst));
    }

    // Check every destination of both layers before the first write, then copy, and publish
    // `hachi.toml` last: a failed `init` leaves no pin behind, so a plain retry (without
    // `--force`, which would also overwrite existing templates) works.
    let mut copied_files = 0usize;
    let mut skipped_files = 0usize;
    for pass in [TemplatePass::Preflight, TemplatePass::Copy] {
        if pass == TemplatePass::Copy {
            fs::create_dir_all(&cfg_dir).map_err(|e| HachiError::io(&cfg_dir, e))?;
        }
        for (src, dst) in &layers {
            copy_template_dir(src, dst, force, pass, &mut copied_files, &mut skipped_files)?;
        }
    }
    write_manifest(&mpath, &pin)?;

    println!("Initialized {}", mpath.display());
    println!("  repo:    {}", pin.repo);
    println!("  version: {}", pin.version);
    if let Some(sha) = &pin.sha256 {
        println!("  sha256:  {sha}");
    }
    println!(
        "  templates: {copied_files} file(s) copied, {skipped_files} existing file(s) preserved"
    );
    println!();
    println!("Next steps:");
    println!("  1. Run `hachi check --todo` and complete each onboarding step.");
    println!("  2. Run `hachi boundaries`, `hachi module-files`, and `hachi rename --check`.");
    Ok(0)
}

/// The exclusive lock that serializes `hachi init` runs on one destination.
#[cfg(unix)]
type InitLock = fs::File;
#[cfg(not(unix))]
type InitLock = crate::cache::OsLockGuard;

/// The lock file that serializes `hachi init` runs on platforms that cannot lock a directory,
/// kept inside the destination's configuration directory.
#[cfg(not(unix))]
const INIT_LOCK_FILE_NAME: &str = ".hachi-init.lock";

/// Take the [`InitLock`] for `repo_root`; it is released when dropped (or when the process ends).
///
/// The lock lives at the destination, so every `init` of one directory takes the same lock,
/// whatever cache directory (`HACHI_CACHE_DIR`) each caller uses. On Unix the destination
/// directory itself is locked (`flock` on its descriptor), so nothing is written into the
/// repository. Other platforms cannot lock a directory: there a persistent lock file,
/// `.code-generation-config/.hachi-init.lock`, is created in the destination and locked.
fn lock_init_destination(repo_root: &Path) -> Result<InitLock> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let dir = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(repo_root)
            .map_err(|e| HachiError::io(repo_root, e))?;
        dir.lock().map_err(|e| HachiError::io(repo_root, e))?;
        Ok(dir)
    }
    #[cfg(not(unix))]
    {
        let cfg_dir = confine_repo_subpath(repo_root, &[CONFIG_DIR_NAME])?;
        fs::create_dir_all(&cfg_dir).map_err(|e| HachiError::io(&cfg_dir, e))?;
        let lock_path = confine_repo_subpath(repo_root, &[CONFIG_DIR_NAME, INIT_LOCK_FILE_NAME])?;
        crate::cache::lock_file_exclusive(&lock_path)
    }
}

/// Ensure the pinned stack version is cached locally (and print cache path + tree SHA-256).
pub fn cmd_fetch(
    repo_dir: &Path,
    offline: bool,
    print_sha256: bool,
    print_root: bool,
) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;

    if print_root {
        println!("{}", resolved.stack_root.display());
        return Ok(0);
    }

    let sha = match &resolved.sha256 {
        Some(existing) => existing.clone(),
        None => compute_tree_sha256(&resolved.stack_root)?,
    };

    if print_sha256 {
        println!("{sha}");
        return Ok(0);
    }

    println!("Stack ready ({:?}):", resolved.mode);
    println!("  version: {}", resolved.version);
    println!("  root:    {}", resolved.stack_root.display());
    println!("  sha256:  {sha}");
    Ok(0)
}

/// Run `check_config.py` against the consumer repo using the resolved stack.
pub fn cmd_check(
    repo_dir: &Path,
    todo: bool,
    all: bool,
    binds: Option<&str>,
    offline: bool,
) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let out = run_check_config(&resolved, todo, all, binds, offline)?;
    emit_gate_output(&out);
    Ok(out.exit_code)
}

/// Run `repo-scripts/check_boundaries.sh` with `HACHI_STACK_ROOT`.
pub fn cmd_boundaries(repo_dir: &Path, offline: bool) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let out = run_repo_script(&resolved, "boundaries", "check_boundaries.sh", &[])?;
    emit_gate_output(&out);
    Ok(out.exit_code)
}

/// Run `repo-scripts/check_module_files.sh` with `HACHI_STACK_ROOT`.
pub fn cmd_module_files(repo_dir: &Path, offline: bool) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let out = run_repo_script(&resolved, "module-files", "check_module_files.sh", &[])?;
    emit_gate_output(&out);
    Ok(out.exit_code)
}

/// Run `repo-scripts/rename.sh` (with optional `--check`) and `HACHI_STACK_ROOT`.
pub fn cmd_rename(repo_dir: &Path, check: bool, offline: bool) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let args: &[&str] = if check { &["--check"] } else { &[] };
    let gate = if check { "rename-check" } else { "rename" };
    let out = run_repo_script(&resolved, gate, "rename.sh", args)?;
    emit_gate_output(&out);
    Ok(out.exit_code)
}

/// Upgrade `.code-generation-config/hachi.toml` to `target_version`, print upgrade notes, and run `--todo`.
pub fn cmd_upgrade(
    repo_dir: &Path,
    target_version: &str,
    explicit_sha256: Option<&str>,
    no_check: bool,
    offline: bool,
) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let mpath = confine_repo_subpath(&repo_root, &[CONFIG_DIR_NAME, MANIFEST_FILE_NAME])?;
    if !manifest_is_present(&mpath)? {
        return Err(HachiError::NotFound(format!(
            "cannot upgrade: {} does not exist (legacy subtree repos should migrate via `hachi init`)",
            mpath.display()
        )));
    }

    let old_pin = read_manifest(&mpath)?;
    // Inspect the previously pinned stack directly (ignoring HACHI_LOCAL_PATH) so local dev
    // overrides never mask the real previous version when computing upgrade notes.
    let old_version = previous_stack_version(&old_pin, offline);

    // Only an omitted `--sha256` means "no expected digest": an empty one (an unset CI variable)
    // fails instead of silently disabling the check.
    let requested_sha = explicit_sha256.map(normalize_sha256).transpose()?;

    let clean_target = validate_version_ref(target_version)?;
    let candidate_pin = HachiPin {
        repo: old_pin.repo.clone(),
        version: clean_target,
        sha256: requested_sha.clone(),
    };

    // Fetch and verify before mutating hachi.toml so a bad version leaves the repo untouched.
    let cached = ensure_cached(&candidate_pin, offline)?;
    let new_pin = HachiPin {
        repo: old_pin.repo.clone(),
        version: candidate_pin.version.clone(),
        sha256: if requested_sha.is_some() || old_pin.sha256.is_some() {
            Some(cached.meta.sha256.clone())
        } else {
            None
        },
    };
    write_manifest(&mpath, &new_pin)?;

    let new_version =
        stack_md_version(&cached.stack_root).or_else(|| parse_release_tag(&new_pin.version));
    let from_label = old_version.map_or_else(|| old_pin.version.clone(), |v| v.to_string());
    let to_label = new_version.map_or_else(|| new_pin.version.clone(), |v| v.to_string());

    println!(
        "Upgraded {} from {} to {}",
        mpath.display(),
        old_pin.version,
        new_pin.version
    );
    if let Some(sha) = &new_pin.sha256 {
        println!("  sha256: {sha}");
    }

    let stack_md = safe_join_under(&cached.stack_root, "STACK.md")
        .ok()
        .and_then(|path| read_regular_capped(&path, MAX_STACK_MD_BYTES).ok());
    let notes = stack_md
        .as_deref()
        .map(|md| upgrade_notes_between(md, old_version, new_version))
        .unwrap_or_default();
    // An unknown previous version is disclosed whether or not any section is listed: the
    // notes could not be narrowed to it.
    if old_version.is_none() {
        let coverage = match (&stack_md, notes.is_empty()) {
            (None, _) => "the new stack has no readable STACK.md to take upgrade notes from",
            (Some(_), true) => "no STACK.md upgrade section can apply",
            (Some(_), false) => "every upgrade section that may apply is listed",
        };
        println!();
        println!(
            "note: the stack version behind the previous pin '{}' could not be determined; {coverage}.",
            old_pin.version
        );
    }
    if !notes.is_empty() {
        println!();
        println!("=== STACK.md upgrade notes ({from_label} -> {to_label}) ===");
        for section in notes {
            println!();
            println!("{section}");
        }
        println!();
        println!("=== end upgrade notes ===");
    }

    if no_check {
        return Ok(0);
    }

    println!();
    // The verified entry's lease is kept until the check has run over it.
    let resolved = resolved_from_cached(&repo_root, &new_pin, cached);
    let out = run_check_config(&resolved, true, false, None, offline)?;
    emit_gate_output(&out);
    Ok(out.exit_code)
}

/// The stack version `old_pin` resolved to, when it can be determined.
///
/// The cache is consulted first, without network access. A full commit-ID pin that is not cached
/// is then resolved in the requested online/offline mode: its label says nothing about the stack
/// version, and the commit it names is immutable. A cold branch pin is not fetched, because the
/// branch tip fetched now need not be the tree the repository last used. Without a cached
/// `STACK.md` the version is taken only from a strict release tag (`v0.9.0`, see
/// [`parse_release_tag`]), never from a branch named like a version or a date (`2026.12.07`,
/// `2026.12-maintenance`).
fn previous_stack_version(old_pin: &HachiPin, offline: bool) -> Option<SemVer> {
    let entry = ensure_cached(old_pin, true).or_else(|miss| {
        if pinned_commit_id(&old_pin.version).is_some() {
            ensure_cached(old_pin, offline)
        } else {
            Err(miss)
        }
    });
    entry
        .ok()
        .and_then(|cached| stack_md_version(&cached.stack_root))
        .or_else(|| parse_release_tag(&old_pin.version))
}

/// The `Stack version X.Y.Z` the stack at `stack_root` declares in its `STACK.md`.
fn stack_md_version(stack_root: &Path) -> Option<SemVer> {
    parse_stack_version_from_md(stack_root).and_then(|v| parse_numeric_version(&v))
}

fn emit_gate_output(out: &GateOutput) {
    if !out.stdout.is_empty() {
        print!("{}", out.stdout);
    }
    if !out.stderr.is_empty() {
        eprint!("{}", out.stderr);
    }
    if out.stdout_truncated || out.stderr_truncated {
        if !out.stderr.is_empty() && !out.stderr.ends_with('\n') {
            eprintln!();
        }
        let which = match (out.stdout_truncated, out.stderr_truncated) {
            (true, true) => "stdout and stderr",
            (true, false) => "stdout",
            (false, true) => "stderr",
            (false, false) => unreachable!(),
        };
        eprintln!(
            "hachi: warning: gate '{}' {which} output exceeded capture limit and was truncated",
            out.gate
        );
    }
}

/// One pass of `copy_template_dir` over a template tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TemplatePass {
    /// Validate every source and destination entry without writing anything.
    Preflight,
    /// Validate again and write.
    Copy,
}

/// Copy the template tree `src` into `dst`, preserving existing files unless `force`.
///
/// Refuses symlinks on either side, a non-directory where a directory must go, and a
/// non-regular entry where a file must go. `TemplatePass::Preflight` performs exactly these
/// checks and writes nothing.
fn copy_template_dir(
    src: &Path,
    dst: &Path,
    force: bool,
    pass: TemplatePass,
    copied: &mut usize,
    skipped: &mut usize,
) -> Result<()> {
    match fs::symlink_metadata(dst) {
        Ok(dst_meta) if dst_meta.file_type().is_symlink() => {
            return Err(HachiError::PathEscape(format!(
                "refusing to write templates through symlink directory {}",
                dst.display()
            )));
        }
        Ok(dst_meta) if !dst_meta.is_dir() => {
            return Err(HachiError::AlreadyExists(format!(
                "{} exists and is not a directory; move it aside and rerun `hachi init`",
                dst.display()
            )));
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(HachiError::io(dst, err)),
    }
    if pass == TemplatePass::Copy {
        fs::create_dir_all(dst).map_err(|e| HachiError::io(dst, e))?;
    }
    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(src).map_err(|e| HachiError::io(src, e))? {
        entries.push(entry.map_err(|e| HachiError::io(src, e))?.path());
    }
    entries.sort();

    for src_path in entries {
        let name = src_path
            .file_name()
            .ok_or_else(|| HachiError::InvalidManifest("empty filename".to_string()))?;
        if matches!(name.to_str(), Some(".DS_Store" | "__pycache__")) {
            continue;
        }
        let dst_path = dst.join(name);
        let meta = fs::symlink_metadata(&src_path).map_err(|e| HachiError::io(&src_path, e))?;
        if meta.file_type().is_symlink() {
            return Err(HachiError::PathEscape(format!(
                "refusing to copy symlink template {}",
                src_path.display()
            )));
        }
        if meta.is_dir() {
            copy_template_dir(&src_path, &dst_path, force, pass, copied, skipped)?;
        } else if meta.is_file() {
            match fs::symlink_metadata(&dst_path) {
                Ok(dst_meta) if dst_meta.file_type().is_symlink() => {
                    return Err(HachiError::PathEscape(format!(
                        "refusing to overwrite symlink {}",
                        dst_path.display()
                    )));
                }
                Ok(dst_meta) if !dst_meta.is_file() => {
                    return Err(HachiError::AlreadyExists(format!(
                        "{} exists and is not a regular file; move it aside and rerun `hachi init`",
                        dst_path.display()
                    )));
                }
                Ok(_) if !force => {
                    if pass == TemplatePass::Copy {
                        *skipped += 1;
                    }
                    continue;
                }
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(HachiError::io(&dst_path, err)),
            }
            if pass == TemplatePass::Copy {
                let bytes = fs::read(&src_path).map_err(|e| HachiError::io(&src_path, e))?;
                atomic_write_no_symlink(&dst_path, &bytes)?;
                *copied += 1;
            }
        }
    }
    Ok(())
}

/// Extract `## Upgrading from ...` sections from `STACK.md` covering `old_version` -> `new_version`.
///
/// Each endpoint counts as a version only when it is a release tag (`v0.9.0`, see
/// [`parse_release_tag`]) or a canonical numeric version as `STACK.md` declares one (`0.9.0`); a
/// commit ID or branch name leaves it unknown. An unknown endpoint cannot narrow the range, so
/// every section the other endpoint does not rule out is returned: omitting a migration step is
/// worse than listing one that no longer applies.
pub fn extract_upgrade_notes(stack_md: &str, old_version: &str, new_version: &str) -> Vec<String> {
    let version = |label: &str| parse_release_tag(label).or_else(|| parse_numeric_version(label));
    upgrade_notes_between(stack_md, version(old_version), version(new_version))
}

/// The `## Upgrading from ...` sections of `stack_md` between two possibly unknown versions.
///
/// An unknown old version is bounded by nothing below, an unknown new version by nothing above.
fn upgrade_notes_between(stack_md: &str, old: Option<SemVer>, new: Option<SemVer>) -> Vec<String> {
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut current_header: Option<String> = None;
    let mut current_body = String::new();

    for line in stack_md.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            if let Some(hdr) = current_header.take() {
                sections.push((hdr, current_body.trim_end().to_string()));
                current_body.clear();
            }
            if let Some(from_ver) = rest.strip_prefix("Upgrading from ") {
                current_header = Some(from_ver.trim().to_string());
                current_body.push_str(line);
                current_body.push('\n');
            }
        } else if current_header.is_some() {
            current_body.push_str(line);
            current_body.push('\n');
        }
    }
    if let Some(hdr) = current_header.take() {
        sections.push((hdr, current_body.trim_end().to_string()));
    }

    let parsed_sections: Vec<(Option<HeadingVersion>, &str)> = sections
        .iter()
        .map(|(from_ver, body)| (parse_heading_version(from_ver), body.as_str()))
        .collect();
    let headings: Vec<HeadingVersion> = parsed_sections.iter().filter_map(|(v, _)| *v).collect();
    let before_new =
        |heading: HeadingVersion| new.is_none_or(|new_v| heading.strictly_before(new_v));
    let fallback_patch = old.and_then(|old_v| fallback_patch(&headings, old_v, new));
    // A heading that names no version is listed only when an endpoint is unknown too.
    let any_unknown = old.is_none() || new.is_none();

    parsed_sections
        .iter()
        .filter(|(section, _)| match section {
            Some(heading) => {
                old.is_none_or(|old_v| heading.matches_or_after(old_v, fallback_patch))
                    && before_new(*heading)
            }
            None => any_unknown,
        })
        .map(|(_, body)| (*body).to_string())
        .collect()
}

/// The patch heading that stands in for `old`'s missing one when the upgrade leaves `old`'s minor
/// series (an unknown `new` may).
///
/// Upgrading from a patch (e.g. 0.8.1) that has no exact, later or wildcard heading in its minor
/// series falls back ONLY to the highest patch heading below it in that series (e.g. 0.8.0),
/// never pulling in stale earlier patch headings when a newer patch heading (e.g. 0.6.2) exists.
fn fallback_patch(headings: &[HeadingVersion], old: SemVer, new: Option<SemVer>) -> Option<u32> {
    let leaves_series = new.is_none_or(|new_v| (new_v.major, new_v.minor) > (old.major, old.minor));
    if !leaves_series {
        return None;
    }
    let in_series = |heading: &&HeadingVersion| {
        heading.major == old.major
            && heading.minor == old.minor
            && new.is_none_or(|new_v| heading.strictly_before(new_v))
    };
    if headings
        .iter()
        .filter(in_series)
        .any(|heading| heading.patch.is_none_or(|patch| patch >= old.patch))
    {
        return None;
    }
    headings
        .iter()
        .filter(in_series)
        .filter_map(|heading| heading.patch.filter(|&patch| patch < old.patch))
        .max()
}

/// A complete release version `MAJOR.MINOR.PATCH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SemVer {
    major: u32,
    minor: u32,
    patch: u32,
}

impl std::fmt::Display for SemVer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// The version a pin's git ref names, inferred only from a strict release tag:
/// `vMAJOR.MINOR.PATCH` (see [`parse_numeric_version`]) and nothing more.
///
/// A branch or tag without the `v` (`2026.12.07`), with a leading zero (`v2026.12.07`) or with
/// anything around the numbers (`2026.12-maintenance`, `v0.9.0-rc1`), and a commit ID, name no
/// version.
fn parse_release_tag(label: &str) -> Option<SemVer> {
    label.strip_prefix('v').and_then(parse_numeric_version)
}

/// A canonical numeric version, `MAJOR.MINOR.PATCH`, as `STACK.md` declares one: three decimal
/// numbers without a sign or a leading zero (`0` itself excepted).
fn parse_numeric_version(text: &str) -> Option<SemVer> {
    let mut numbers = text.split('.').map(|part| {
        let canonical = !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'));
        if canonical {
            part.parse::<u32>().ok()
        } else {
            None
        }
    });
    match (
        numbers.next(),
        numbers.next(),
        numbers.next(),
        numbers.next(),
    ) {
        (Some(Some(major)), Some(Some(minor)), Some(Some(patch)), None) => Some(SemVer {
            major,
            minor,
            patch,
        }),
        _ => None,
    }
}

/// The version of an `## Upgrading from <version>` heading; `x` as the patch (`0.4.x`) covers
/// every patch of that minor series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HeadingVersion {
    major: u32,
    minor: u32,
    patch: Option<u32>,
}

impl HeadingVersion {
    fn matches_or_after(self, old: SemVer, fallback_patch: Option<u32>) -> bool {
        if self.major != old.major {
            return self.major > old.major;
        }
        if self.minor != old.minor {
            return self.minor > old.minor;
        }
        self.patch
            .is_none_or(|sp| sp >= old.patch || fallback_patch == Some(sp))
    }

    fn strictly_before(self, target: SemVer) -> bool {
        if self.major != target.major {
            return self.major < target.major;
        }
        if self.minor != target.minor {
            return self.minor < target.minor;
        }
        self.patch.is_some_and(|sp| sp < target.patch)
    }
}

fn parse_heading_version(raw: &str) -> Option<HeadingVersion> {
    let trimmed = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let core = trimmed
        .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == 'x' || c == 'X'))
        .next()?;
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() < 2 {
        return None;
    }
    let major = parts[0].parse::<u32>().ok()?;
    let minor = parts[1].parse::<u32>().ok()?;
    let patch = if parts.len() >= 3 {
        if parts[2].eq_ignore_ascii_case("x") {
            None
        } else {
            Some(parts[2].parse::<u32>().ok()?)
        }
    } else {
        Some(0)
    };
    Some(HeadingVersion {
        major,
        minor,
        patch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(major: u32, minor: u32, patch: u32) -> Option<SemVer> {
        Some(SemVer {
            major,
            minor,
            patch,
        })
    }

    #[test]
    fn only_a_strict_release_tag_names_a_pins_version() {
        assert_eq!(parse_release_tag("v0.9.0"), v(0, 9, 0));
        assert_eq!(parse_release_tag("v0.10.2"), v(0, 10, 2));
        assert_eq!(parse_release_tag("v10.0.0"), v(10, 0, 0));
        for not_a_release in [
            "2026.12.07",
            "v2026.12.07",
            "v01.2.3",
            "1.2.3",
            "V0.10.2",
            "2026.12-maintenance",
            "2026.12",
            "v0.9",
            "v0.9.0-rc1",
            "v0.9.0.1",
            "0.9.x",
            "release-0.9.0",
            "main",
            "9e00638d04a867ea7a223d7266542eff1e5e1d8b",
            "",
            "v",
            "v+1.2.3",
            "v1..3",
        ] {
            assert_eq!(parse_release_tag(not_a_release), None, "{not_a_release}");
        }
    }

    #[test]
    fn stack_md_versions_are_canonical_numbers() {
        assert_eq!(parse_numeric_version("0.10.0"), v(0, 10, 0));
        for bad in [
            "v0.10.0", "0.10", "00.1.0", "0.010.0", "0.1.0.0", "0.1.x", "+1.2.3", "1.2.3 ",
        ] {
            assert_eq!(parse_numeric_version(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_branch_named_like_a_version_or_a_date_leaves_the_range_open() {
        let md = "## Upgrading from 0.6.0\n\nSix.\n\n## Upgrading from 0.7.0\n\nSeven.\n";
        for branch in ["2026.12-maintenance", "2026.12.07"] {
            // Read as 2026.12.0 or 2026.12.7 the branch would rule out every section.
            let notes =
                upgrade_notes_between(md, parse_release_tag(branch), parse_release_tag("v0.8.0"));
            assert_eq!(notes.len(), 2, "{branch}: {notes:?}");
        }
    }

    #[test]
    fn an_unknown_destination_keeps_the_preceding_patch_fallback() {
        let md = "## Upgrading from 0.6.2\n\nSix-two.\n\n## Upgrading from 0.8.0\n\nEight.\n";
        let from = v(0, 8, 1);
        let known = upgrade_notes_between(md, from, v(0, 10, 0));
        let unknown = upgrade_notes_between(md, from, None);
        assert_eq!(known, unknown);
        assert_eq!(unknown.len(), 1, "{unknown:?}");
        assert!(unknown[0].contains("Eight."));
        // Within the old version's own series no earlier patch heading applies.
        assert!(upgrade_notes_between(md, from, v(0, 8, 2)).is_empty());
    }
}
