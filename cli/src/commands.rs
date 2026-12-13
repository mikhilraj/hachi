use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::Path;
use std::sync::Arc;

use crate::cache::{
    ensure_cached, pinned_commit_id, resolve_stack, resolved_from_cached, working_tree_sha256,
};
use crate::dir::{Dir, EntryKind};
use crate::error::{HachiError, Result};
use crate::gates::{GateOutput, run_check_config, run_repo_script};
use crate::pin::{
    CONFIG_DIR_NAME, DEFAULT_STACK_REPO, ENV_LOCAL_PATH, HachiPin, MANIFEST_FILE_NAME,
    absolutize_path, atomic_copy_in, atomic_write_in, create_manifest_in, create_new_in,
    discover_repo_root, local_path_override, normalize_sha256, read_manifest_at,
    read_manifest_document_at, read_text_capped, redact_repo_url, stack_version_in_dir,
    validate_repo_url, validate_version_ref, write_manifest_in, write_manifest_preserving_in,
};

/// Safety cap when reading a stack's `STACK.md` for upgrade notes.
const MAX_STACK_MD_BYTES: u64 = 2 * 1024 * 1024;

/// Default pinned tag written by `hachi init` when `--version` is not supplied.
pub fn default_init_version() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}

/// Initialize `.code-generation-config/hachi.toml` and starter `config/` + `product/` templates.
///
/// The templates are read from the stack through directory handles (for a cached pin, the very
/// tree whose digest the pin records), each file from a descriptor verified to be a regular
/// file, never by path. The destination is written the same way: the repository directory is
/// opened once, and every directory below it is opened (or created) relative to its held parent,
/// with every file created and renamed into place relative to its held directory (see
/// [`atomic_copy_in`]).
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
    let repo_root = if fs::symlink_metadata(&abs_target).is_ok() {
        fs::canonicalize(&abs_target).map_err(|e| HachiError::io(&abs_target, e))?
    } else {
        abs_target
    };
    let manifest_shown = repo_root.join(CONFIG_DIR_NAME).join(MANIFEST_FILE_NAME);

    // A symlink or other non-regular entry at the manifest path is refused even with `--force`.
    // This early check only avoids a needless fetch; it is repeated under the init lock below.
    if fs::symlink_metadata(&repo_root).is_ok() {
        let repo = Dir::open(&repo_root)?;
        if manifest_exists_for_init(&repo, force)? && !force {
            return Err(HachiError::AlreadyExists(format!(
                "{} already exists (pass --force to overwrite)",
                manifest_shown.display()
            )));
        }
    }

    let repo_str = validate_repo_url(&repo_url.unwrap_or_else(|| DEFAULT_STACK_REPO.to_string()))?;

    // A cached stack's lease is kept until the templates are copied, so the tree they come from
    // is exactly the one whose digest the pin records.
    let (stack, pin, _lease) = if let Some(local) = local_path_override() {
        let local_abs = absolutize_path(&local)?;
        let local_path = fs::canonicalize(&local_abs).map_err(|_| {
            HachiError::NotFound(format!(
                "{ENV_LOCAL_PATH}='{}' does not exist",
                local.display()
            ))
        })?;
        let stack = Dir::open(&local_path)?;
        if stack.open_dir("_cross_target")?.is_none() {
            return Err(HachiError::InvalidManifest(format!(
                "{ENV_LOCAL_PATH}='{}' is missing _cross_target/",
                local_path.display()
            )));
        }
        let ver_raw = version.unwrap_or_else(|| {
            stack_version_in_dir(&stack)
                .map(|v| format!("v{v}"))
                .unwrap_or_else(default_init_version)
        });
        let ver = validate_version_ref(&ver_raw)?;
        let pin = HachiPin {
            repo: repo_str,
            version: ver,
            sha256: None,
        };
        (stack, pin, None)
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
        (
            cached.lease.stack_dir().try_clone()?,
            pin,
            Some(cached.lease),
        )
    };

    // Validate template directories exist before mutating the repository.
    let mut template_sources = Vec::new();
    for layer in ["config", "product"] {
        let src = stack.walk(&["templates", layer])?.ok_or_else(|| {
            HachiError::NotFound(format!(
                "stack templates missing directory {}",
                stack.path().join("templates").join(layer).display()
            ))
        })?;
        template_sources.push((layer, src));
    }

    if !repo_root.exists() {
        fs::create_dir_all(&repo_root).map_err(|e| HachiError::io(&repo_root, e))?;
    }
    let repo = Dir::open(&repo_root)?;
    // From here to the pin's publication, one `init` at a time owns this destination: two runs
    // (for example of two versions) would otherwise both pass the manifest check and mix their
    // templates under one pin. The check is repeated under the lock.
    let _init_lock = lock_init_destination(&repo, &repo_root)?;
    if manifest_exists_for_init(&repo, force)? && !force {
        return Err(HachiError::AlreadyExists(format!(
            "{} already exists (another `hachi init` published it first; pass --force to overwrite)",
            manifest_shown.display()
        )));
    }

    // Stage every source template in memory first: an unreadable or changing template fails here,
    // before any destination template or pin is replaced.
    let mut staged_layers = Vec::new();
    for (layer, src) in &template_sources {
        staged_layers.push((*layer, stage_template_tree(src)?));
    }

    // Check every destination of both layers before the first write, then copy, and publish
    // `hachi.toml` last: a failed `init` leaves no pin behind, so a plain retry (without
    // `--force`, which would also overwrite existing templates) works. Whatever the copy wrote is
    // removed or put back when any later step fails, so a failed `init` never leaves a mix of two
    // versions' templates behind either.
    for (layer, entries) in &staged_layers {
        let config = destination_dir(&repo, CONFIG_DIR_NAME, TemplatePass::Preflight)?;
        let dst = match &config {
            Some(config) => destination_dir(config, layer, TemplatePass::Preflight)?,
            None => None,
        };
        preflight_template_dir(entries, dst.as_ref(), force)?;
    }
    let mut copied_files = 0usize;
    let mut skipped_files = 0usize;
    let mut journal = InitJournal::new();
    let copied = (|| -> Result<()> {
        let config =
            destination_dir(&repo, CONFIG_DIR_NAME, TemplatePass::Copy)?.ok_or_else(|| {
                HachiError::NotFound(format!(
                    "{} disappeared while `hachi init` wrote into it",
                    repo_root.join(CONFIG_DIR_NAME).display()
                ))
            })?;
        for (layer, entries) in &staged_layers {
            let dst = destination_dir(&config, layer, TemplatePass::Copy)?.ok_or_else(|| {
                HachiError::NotFound(format!(
                    "{} disappeared while `hachi init` wrote into it",
                    config.path().join(layer).display()
                ))
            })?;
            copy_staged_template_dir(
                entries,
                &dst,
                force,
                &mut journal,
                &mut copied_files,
                &mut skipped_files,
            )?;
        }
        // Publish through a fresh look at `.code-generation-config/`, and only while it is still
        // the directory the templates were written into: an external replacement while `init` ran
        // must not receive this pin while the repository's current directory keeps another.
        let current = repo.open_dir(CONFIG_DIR_NAME)?.ok_or_else(|| {
            HachiError::NotFound(format!(
                "{} disappeared while `hachi init` wrote into it",
                repo_root.join(CONFIG_DIR_NAME).display()
            ))
        })?;
        if !config.is_same_dir(&current)? {
            return Err(HachiError::InvalidManifest(format!(
                "{} was replaced while `hachi init` ran; nothing was published: rerun `hachi init`",
                repo_root.join(CONFIG_DIR_NAME).display()
            )));
        }
        publish_init_manifest(&current, &pin, force)
    })();
    if let Err(err) = copied {
        let incomplete = journal.roll_back();
        if incomplete.is_empty() {
            return Err(err);
        }
        return Err(HachiError::StackTree(format!(
            "{err}; rolling the failed `hachi init` back was incomplete: {}",
            incomplete.join("; ")
        )));
    }

    println!("Initialized {}", manifest_shown.display());
    println!("  repo:    {}", redact_repo_url(&pin.repo));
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

/// The pin manifest of the repository opened as `repo`, if there is one (opened through its
/// `.code-generation-config/` handle; see [`read_manifest_at`]).
fn manifest_in(repo: &Dir) -> Result<Option<HachiPin>> {
    match repo.open_dir(CONFIG_DIR_NAME)? {
        Some(config) => read_manifest_at(&config, MANIFEST_FILE_NAME),
        None => Ok(None),
    }
}

/// Check an existing init destination, parsing it only when its contents must be preserved.
fn manifest_exists_for_init(repo: &Dir, force: bool) -> Result<bool> {
    if !force {
        return Ok(manifest_in(repo)?.is_some());
    }
    let Some(config) = repo.open_dir(CONFIG_DIR_NAME)? else {
        return Ok(false);
    };
    let path = config.path().join(MANIFEST_FILE_NAME);
    match config.kind(MANIFEST_FILE_NAME)? {
        None => Ok(false),
        Some(EntryKind::File) => Ok(true),
        Some(EntryKind::Symlink) => Err(HachiError::PathEscape(format!(
            "refusing to overwrite symlinked manifest '{}'",
            path.display()
        ))),
        Some(EntryKind::Dir | EntryKind::Other) => Err(HachiError::InvalidManifest(format!(
            "{} exists but is not a regular file",
            path.display()
        ))),
    }
}

/// Publish `hachi init`'s pin manifest in the destination's configuration directory `config`.
///
/// With `force` an existing manifest is replaced (see [`write_manifest_in`]). Without it the
/// manifest is only ever created, all the way to the final write: one that appeared after the
/// checks above (an editor saving it, say, which the init lock does not hold off) is refused and
/// kept as it is, never replaced (see [`create_manifest_in`]).
fn publish_init_manifest(config: &Dir, pin: &HachiPin, force: bool) -> Result<()> {
    if force {
        return write_manifest_in(config, MANIFEST_FILE_NAME, pin);
    }
    create_manifest_in(config, MANIFEST_FILE_NAME, pin).map_err(|err| match err {
        HachiError::AlreadyExists(_) => HachiError::AlreadyExists(format!(
            "{} appeared while `hachi init` ran and is kept as it is; pass --force to overwrite it",
            config.path().join(MANIFEST_FILE_NAME).display()
        )),
        other => other,
    })
}

/// Write the template file `name` of the destination directory `dst` from `source`; return
/// whether it was written (`false`: a file there is kept).
///
/// With `force` a regular file there is replaced (see [`atomic_copy_in`]). Without it the file is
/// only ever created, all the way to the final write: a regular file that appeared after the
/// destination was checked is kept, as one found by the check would be, and anything else there
/// is refused; nothing is ever replaced (see [`create_new_in`]).
fn publish_template(dst: &Dir, name: &str, source: &mut dyn Read, force: bool) -> Result<bool> {
    if force {
        return atomic_copy_in(dst, name, source).map(|()| true);
    }
    match create_new_in(dst, name, source) {
        Ok(()) => Ok(true),
        Err(HachiError::AlreadyExists(_)) if dst.kind(name)? == Some(EntryKind::File) => Ok(false),
        Err(err) => Err(err),
    }
}

/// The destination directory `name` below the held directory `parent`, opened without following
/// a symlink: `Ok(None)` when it does not exist yet (only while `pass` is the preflight, which
/// writes nothing; the copy creates it). A symlink, or anything else that is no directory, is
/// refused.
fn destination_dir(parent: &Dir, name: &str, pass: TemplatePass) -> Result<Option<Dir>> {
    let path = parent.path().join(name);
    match parent.kind(name)? {
        Some(EntryKind::Symlink) => Err(HachiError::PathEscape(format!(
            "refusing to write templates through symlink directory {}",
            path.display()
        ))),
        Some(EntryKind::File | EntryKind::Other) => Err(HachiError::AlreadyExists(format!(
            "{} exists and is not a directory; move it aside and rerun `hachi init`",
            path.display()
        ))),
        Some(EntryKind::Dir) => parent.open_dir(name),
        None if pass == TemplatePass::Preflight => Ok(None),
        None => parent.create_dir(name, false).map(Some),
    }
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

/// Take the [`InitLock`] for the destination opened as `repo` (at `repo_root`); it is released
/// when dropped (or when the process ends).
///
/// The lock lives at the destination, so every `init` of one directory takes the same lock,
/// whatever cache directory (`HACHI_CACHE_DIR`) each caller uses. On Unix the destination
/// directory itself is locked (`flock` on a new open of the held directory), so nothing is
/// written into the repository. Other platforms cannot lock a directory: there a persistent lock
/// file, `.code-generation-config/.hachi-init.lock`, is created in the destination and locked.
fn lock_init_destination(repo: &Dir, repo_root: &Path) -> Result<InitLock> {
    #[cfg(unix)]
    {
        let _ = repo_root;
        repo.lock_exclusive()
    }
    #[cfg(not(unix))]
    {
        let _ = repo;
        let cfg_dir = crate::pin::confine_repo_subpath(repo_root, &[CONFIG_DIR_NAME])?;
        fs::create_dir_all(&cfg_dir).map_err(|e| HachiError::io(&cfg_dir, e))?;
        let lock_path =
            crate::pin::confine_repo_subpath(repo_root, &[CONFIG_DIR_NAME, INIT_LOCK_FILE_NAME])?;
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
        None => working_tree_sha256(&resolved.stack_dir)?,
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
///
/// The manifest is read and rewritten through the repository's `.code-generation-config/`
/// directory, opened once without following a symlink. It is rewritten under the destination
/// lock `hachi init` takes, and only when it still holds the pin read before the fetch.
pub fn cmd_upgrade(
    repo_dir: &Path,
    target_version: &str,
    explicit_sha256: Option<&str>,
    no_check: bool,
    offline: bool,
) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let manifest_shown = repo_root.join(CONFIG_DIR_NAME).join(MANIFEST_FILE_NAME);
    let not_found = || {
        HachiError::NotFound(format!(
            "cannot upgrade: {} does not exist (legacy subtree repos should migrate via `hachi init`)",
            manifest_shown.display()
        ))
    };
    let repo = Dir::open(&repo_root)?;
    let config = repo.open_dir(CONFIG_DIR_NAME)?.ok_or_else(not_found)?;
    let old_pin = read_manifest_at(&config, MANIFEST_FILE_NAME)?.ok_or_else(not_found)?;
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
    let config = {
        // The pin is replaced under the destination lock `hachi init` takes (see
        // `lock_init_destination`), and only while it is still the pin read before the fetch:
        // otherwise this upgrade would undo the pin (and the templates) another `hachi init` or
        // `hachi upgrade` published meanwhile.
        let _lock = lock_init_destination(&repo, &repo_root)?;
        // The configuration directory opened before the fetch may have been moved away and a new
        // one put in its place while this upgrade waited for the lock. Open it again from the held
        // repository and check that it is still the directory the pin was read from; writing the
        // pin through the old handle would report success while the repository's current
        // `.code-generation-config/` kept its own pin.
        let current = repo.open_dir(CONFIG_DIR_NAME)?.ok_or_else(|| {
            HachiError::InvalidManifest(format!(
                "{} disappeared while `hachi upgrade` fetched '{}'; nothing was written: rerun `hachi upgrade` against the pin now in place",
                manifest_shown.display(),
                new_pin.version
            ))
        })?;
        if !config.is_same_dir(&current)? {
            return Err(HachiError::InvalidManifest(format!(
                "{} was replaced while `hachi upgrade` fetched '{}' (the configuration directory is no longer the one the pin was read from); nothing was written: rerun `hachi upgrade` against the pin now in place",
                manifest_shown.display(),
                new_pin.version
            )));
        }
        let changed = || {
            HachiError::InvalidManifest(format!(
                "{} changed while `hachi upgrade` fetched '{}' (another `hachi init` or `hachi upgrade` wrote it); nothing was written: rerun `hachi upgrade` against the pin now in place",
                manifest_shown.display(),
                new_pin.version
            ))
        };
        let Some(current_manifest) = read_manifest_document_at(&current, MANIFEST_FILE_NAME)?
        else {
            return Err(changed());
        };
        if current_manifest.pin != old_pin {
            return Err(changed());
        }
        // Only the pin's own keys are rewritten: every other key and table the manifest holds
        // (`[hachi].owner`, `[automation]`, ...) is kept as it was read under the lock.
        write_manifest_preserving_in(
            &current,
            MANIFEST_FILE_NAME,
            &new_pin,
            &current_manifest.document,
        )?;
        current
    };

    let new_version =
        stack_md_version(cached.lease.stack_dir()).or_else(|| parse_release_tag(&new_pin.version));
    let from_label = old_version.map_or_else(|| old_pin.version.clone(), |v| v.to_string());
    let to_label = new_version.map_or_else(|| new_pin.version.clone(), |v| v.to_string());

    println!(
        "Upgraded {} from {} to {}",
        manifest_shown.display(),
        old_pin.version,
        new_pin.version
    );
    if let Some(sha) = &new_pin.sha256 {
        println!("  sha256: {sha}");
    }

    let stack_md = read_stack_md(cached.lease.stack_dir());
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
    let resolved = resolved_from_cached(&repo_root, &new_pin, cached, Some(Arc::new(config)))?;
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
        .and_then(|cached| stack_md_version(cached.lease.stack_dir()))
        .or_else(|| parse_release_tag(&old_pin.version))
}

/// The `Stack version X.Y.Z` the opened stack root `stack` declares in its `STACK.md`.
fn stack_md_version(stack: &Dir) -> Option<SemVer> {
    stack_version_in_dir(stack).and_then(|v| parse_numeric_version(&v))
}

/// The text of the `STACK.md` in the opened stack root `stack`, if it has a readable one.
fn read_stack_md(stack: &Dir) -> Option<String> {
    let (file, len) = stack.open_file("STACK.md").ok()??;
    read_text_capped(
        file,
        len,
        &stack.path().join("STACK.md"),
        MAX_STACK_MD_BYTES,
    )
    .ok()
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

/// One pass over a template tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TemplatePass {
    /// Validate every destination entry without writing anything.
    Preflight,
    /// Validate again and write.
    Copy,
}

/// One entry of a template tree staged in memory before `hachi init` writes anything.
enum StagedTemplate {
    Dir {
        name: String,
        entries: Vec<StagedTemplate>,
    },
    File {
        name: String,
        bytes: Vec<u8>,
    },
}

/// Stage the template tree `src` in memory, reading every file in full through a descriptor
/// verified to be a regular file (see [`Dir::open_file`]), never by path.
///
/// An unreadable template, or one that changes while it is read, fails the staging: `hachi init`
/// then writes nothing, so it cannot leave a repository holding a mix of two versions' templates.
fn stage_template_tree(src: &Dir) -> Result<Vec<StagedTemplate>> {
    let mut names = Vec::new();
    for raw in src.entry_names()? {
        let name = raw.into_string().map_err(|raw| {
            HachiError::PathEscape(format!(
                "refusing to copy template {}: its name is not UTF-8",
                src.path().join(raw).display()
            ))
        })?;
        if !matches!(name.as_str(), ".DS_Store" | "__pycache__") {
            names.push(name);
        }
    }
    names.sort();

    let mut entries = Vec::new();
    for name in names {
        let src_path = src.path().join(&name);
        match src.kind(&name)? {
            Some(EntryKind::Symlink) => {
                return Err(HachiError::PathEscape(format!(
                    "refusing to copy symlink template {}",
                    src_path.display()
                )));
            }
            Some(EntryKind::Dir) => {
                let sub = src
                    .open_dir(&name)?
                    .ok_or_else(|| template_changed(&src_path))?;
                entries.push(StagedTemplate::Dir {
                    name,
                    entries: stage_template_tree(&sub)?,
                });
            }
            Some(EntryKind::File) => {
                let (file, len) = src
                    .open_file(&name)?
                    .ok_or_else(|| template_changed(&src_path))?;
                let bytes = read_exact_to_end(file, len, &src_path)?;
                entries.push(StagedTemplate::File { name, bytes });
            }
            // A FIFO, socket or device is no template.
            Some(EntryKind::Other) | None => {}
        }
    }
    Ok(entries)
}

fn template_changed(path: &Path) -> HachiError {
    HachiError::StackTree(format!(
        "template {} changed while it was being copied",
        path.display()
    ))
}

/// The bytes of the opened file `file`, exactly as many as it held when it was opened.
fn read_exact_to_end(file: File, len: u64, path: &Path) -> Result<Vec<u8>> {
    let mut source = ExactLength::new(file, len);
    let mut bytes = Vec::new();
    let read = source.read_to_end(&mut bytes);
    if source.changed {
        return Err(template_changed(path));
    }
    read.map_err(|err| HachiError::io(path, err))?;
    Ok(bytes)
}

/// Check that the template file `name` may be written into the held directory `dst`; `false`
/// means a regular file there is preserved (no `force`).
fn check_template_destination(dst: &Dir, name: &str, force: bool) -> Result<bool> {
    let dst_path = dst.path().join(name);
    match dst.kind(name)? {
        Some(EntryKind::Symlink) => Err(HachiError::PathEscape(format!(
            "refusing to overwrite symlink {}",
            dst_path.display()
        ))),
        Some(EntryKind::Dir | EntryKind::Other) => Err(HachiError::AlreadyExists(format!(
            "{} exists and is not a regular file; move it aside and rerun `hachi init`",
            dst_path.display()
        ))),
        Some(EntryKind::File) if !force => Ok(false),
        Some(EntryKind::File) | None => Ok(true),
    }
}

/// Check every destination of the staged entries below `dst` (`None` while the destination does
/// not exist yet) without writing anything.
fn preflight_template_dir(
    entries: &[StagedTemplate],
    dst: Option<&Dir>,
    force: bool,
) -> Result<()> {
    for entry in entries {
        match entry {
            StagedTemplate::Dir { name, entries } => {
                let dst_sub = match dst {
                    Some(dst) => destination_dir(dst, name, TemplatePass::Preflight)?,
                    None => None,
                };
                preflight_template_dir(entries, dst_sub.as_ref(), force)?;
            }
            StagedTemplate::File { name, .. } => {
                let Some(dst) = dst else {
                    // The destination does not exist yet: nothing to collide with.
                    continue;
                };
                check_template_destination(dst, name, force)?;
            }
        }
    }
    Ok(())
}

/// Write the staged template entries below the held destination directory `dst`, preserving
/// existing files unless `force`, and record every write in `journal` so a later failure can undo
/// it.
fn copy_staged_template_dir<'a>(
    entries: &'a [StagedTemplate],
    dst: &Dir,
    force: bool,
    journal: &mut InitJournal<'a>,
    copied: &mut usize,
    skipped: &mut usize,
) -> Result<()> {
    for entry in entries {
        match entry {
            StagedTemplate::Dir { name, entries } => {
                let dst_sub = destination_dir(dst, name, TemplatePass::Copy)?.ok_or_else(|| {
                    HachiError::NotFound(format!(
                        "destination directory {} disappeared while `hachi init` wrote into it",
                        dst.path().join(name).display()
                    ))
                })?;
                copy_staged_template_dir(entries, &dst_sub, force, journal, copied, skipped)?;
            }
            StagedTemplate::File { name, bytes } => {
                if !check_template_destination(dst, name, force)? {
                    *skipped += 1;
                    continue;
                }
                // What a forced replacement is about to erase, kept so a later failure can put it
                // back.
                let original = if force && dst.kind(name)? == Some(EntryKind::File) {
                    let dst_path = dst.path().join(name);
                    let (file, len) = dst.open_file(name)?.ok_or_else(|| {
                        HachiError::NotFound(format!(
                            "{} disappeared while `hachi init` read it",
                            dst_path.display()
                        ))
                    })?;
                    Some(read_exact_to_end(file, len, &dst_path)?)
                } else {
                    None
                };
                let written = publish_template(dst, name, &mut bytes.as_slice(), force)?;
                if written {
                    journal.record(dst, name, bytes.as_slice(), original)?;
                    *copied += 1;
                } else {
                    *skipped += 1;
                }
            }
        }
    }
    Ok(())
}

/// The files one `hachi init` copy wrote, so a failure can remove or restore them.
#[derive(Default)]
struct InitJournal<'a> {
    dirs: Vec<JournalDir<'a>>,
}

struct JournalDir<'a> {
    dir: Dir,
    files: Vec<JournalFile<'a>>,
}

struct JournalFile<'a> {
    name: String,
    /// Exactly the bytes this run wrote there.
    written: &'a [u8],
    /// What the file held before this run replaced it (`None` when this run created it).
    original: Option<Vec<u8>>,
}

impl<'a> InitJournal<'a> {
    fn new() -> Self {
        Self { dirs: Vec::new() }
    }

    /// Record the file `name` that this run has just written into `dir`.
    fn record(
        &mut self,
        dir: &Dir,
        name: &str,
        written: &'a [u8],
        original: Option<Vec<u8>>,
    ) -> Result<()> {
        for entry in &mut self.dirs {
            if entry.dir.is_same_dir(dir)? {
                entry.files.push(JournalFile {
                    name: name.to_string(),
                    written,
                    original,
                });
                return Ok(());
            }
        }
        self.dirs.push(JournalDir {
            dir: dir.try_clone()?,
            files: vec![JournalFile {
                name: name.to_string(),
                written,
                original,
            }],
        });
        Ok(())
    }

    /// Remove every file this run created and put back every file it replaced, newest write
    /// first, but only while the entry still holds exactly what this run wrote (a file someone
    /// else changed meanwhile is left as it is). Returns a description of each file that was not
    /// undone.
    fn roll_back(self) -> Vec<String> {
        let mut problems = Vec::new();
        for dir in self.dirs.into_iter().rev() {
            for file in dir.files.into_iter().rev() {
                let path = dir.dir.path().join(&file.name);
                match file_still_holds(&dir.dir, &file.name, file.written) {
                    Ok(true) => {
                        let undone = match &file.original {
                            None => dir.dir.remove_file(&file.name),
                            Some(original) => atomic_write_in(&dir.dir, &file.name, original),
                        };
                        if let Err(err) = undone {
                            problems.push(format!("{}: {err}", path.display()));
                        }
                    }
                    Ok(false) => match dir.dir.kind(&file.name) {
                        // Gone already: nothing left to remove or restore.
                        Ok(None) => {}
                        Ok(Some(_)) => problems.push(format!(
                            "{} was changed by another writer after `hachi init` wrote it; left as it is",
                            path.display()
                        )),
                        Err(err) => problems.push(format!("{}: {err}", path.display())),
                    },
                    Err(err) => problems.push(format!("{}: {err}", path.display())),
                }
            }
        }
        problems
    }
}

/// Whether the regular file `name` of `dir` still holds exactly `bytes`.
fn file_still_holds(dir: &Dir, name: &str, bytes: &[u8]) -> Result<bool> {
    let path = dir.path().join(name);
    let Some((file, len)) = dir.open_file(name)? else {
        return Ok(false);
    };
    if len != bytes.len() as u64 {
        return Ok(false);
    }
    let mut reader = BufReader::new(file);
    let mut buf = [0u8; 64 * 1024];
    let mut offset = 0usize;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(HachiError::io(&path, err)),
        };
        if n == 0 {
            return Ok(offset == bytes.len());
        }
        if offset + n > bytes.len() || buf[..n] != bytes[offset..offset + n] {
            return Ok(false);
        }
        offset += n;
    }
}

/// The bytes of an opened file, exactly as many as it held when it was opened.
///
/// A file that turns out shorter, or longer, changed after it was opened: reading it then fails
/// and sets `changed`, so a copy of it is refused rather than written as a mix of two versions.
struct ExactLength {
    file: File,
    left: u64,
    changed: bool,
}

impl ExactLength {
    fn new(file: File, len: u64) -> Self {
        Self {
            file,
            left: len,
            changed: false,
        }
    }
}

impl Read for ExactLength {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        // With nothing left to read, one more byte means the file grew.
        let want = usize::try_from(self.left).map_or(buf.len(), |left| left.min(buf.len()));
        let n = self.file.read(&mut buf[..want.max(1)])?;
        match (self.left, n) {
            (0, 0) => Ok(0),
            (0, _) | (_, 0) => {
                self.changed = true;
                Err(io::Error::other("the file changed while it was read"))
            }
            _ => {
                self.left -= n as u64;
                Ok(n)
            }
        }
    }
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

    #[test]
    fn rolling_back_a_failed_init_removes_creates_and_restores_replaced_files() {
        let base = std::env::temp_dir().join(format!(
            "hachi-init-journal-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&base).expect("scratch dir");
        let dst = Dir::open(&base).expect("open");
        let mut journal = InitJournal::new();

        // A file this run created.
        fs::write(base.join("created.toml"), b"new").expect("write created");
        journal
            .record(&dst, "created.toml", b"new", None)
            .expect("record created");
        // A file this run replaced, with its previous bytes kept.
        fs::write(base.join("replaced.toml"), b"old").expect("write old");
        fs::write(base.join("replaced.toml"), b"new").expect("replace");
        journal
            .record(&dst, "replaced.toml", b"new", Some(b"old".to_vec()))
            .expect("record replaced");
        // A file another writer changed after this run wrote it: left as it is.
        fs::write(base.join("changed.toml"), b"new").expect("write changed");
        journal
            .record(&dst, "changed.toml", b"new", None)
            .expect("record changed");
        fs::write(base.join("changed.toml"), b"theirs").expect("another writer");
        // A file that is gone already needs no undo.
        fs::write(base.join("gone.toml"), b"new").expect("write gone");
        journal
            .record(&dst, "gone.toml", b"new", None)
            .expect("record gone");
        fs::remove_file(base.join("gone.toml")).expect("remove gone");

        let problems = journal.roll_back();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("changed.toml"), "{problems:?}");
        assert!(!base.join("created.toml").exists());
        assert_eq!(fs::read(base.join("replaced.toml")).expect("read"), b"old");
        assert_eq!(
            fs::read(base.join("changed.toml")).expect("read"),
            b"theirs"
        );
        assert!(!base.join("gone.toml").exists());
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn without_force_init_never_replaces_a_file_that_appeared_after_its_checks() {
        let base = std::env::temp_dir().join(format!(
            "hachi-commands-create-only-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&base).expect("scratch dir");
        let dst = Dir::open(&base).expect("open");
        // Each file is put in place after the destination was checked, as an editor could.
        fs::write(base.join("project.toml"), "the editor's").expect("write");
        assert!(
            !publish_template(&dst, "project.toml", &mut &b"template"[..], false)
                .expect("kept as found")
        );
        assert_eq!(
            fs::read_to_string(base.join("project.toml")).expect("read"),
            "the editor's"
        );
        fs::create_dir(base.join("taken-dir")).expect("mkdir");
        let err = publish_template(&dst, "taken-dir", &mut &b"template"[..], false)
            .expect_err("not a regular file");
        assert!(matches!(err, HachiError::AlreadyExists(_)), "{err}");
        assert!(publish_template(&dst, "new.toml", &mut &b"template"[..], false).expect("new"));
        assert_eq!(
            fs::read_to_string(base.join("new.toml")).expect("read"),
            "template"
        );

        let pin = HachiPin {
            repo: DEFAULT_STACK_REPO.to_string(),
            version: "v0.10.0".to_string(),
            sha256: None,
        };
        fs::write(base.join(MANIFEST_FILE_NAME), "# the editor's pin\n").expect("write");
        let err = publish_init_manifest(&dst, &pin, false).expect_err("a manifest appeared");
        assert!(
            matches!(&err, HachiError::AlreadyExists(message) if message.contains("--force")),
            "{err}"
        );
        assert_eq!(
            fs::read_to_string(base.join(MANIFEST_FILE_NAME)).expect("read"),
            "# the editor's pin\n"
        );
        // `--force` replaces both.
        publish_init_manifest(&dst, &pin, true).expect("forced");
        assert!(
            fs::read_to_string(base.join(MANIFEST_FILE_NAME))
                .expect("read")
                .contains("version = \"v0.10.0\"")
        );
        assert!(
            publish_template(&dst, "project.toml", &mut &b"template"[..], true).expect("forced")
        );
        assert_eq!(
            fs::read_to_string(base.join("project.toml")).expect("read"),
            "template"
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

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

    #[test]
    fn a_copied_file_keeps_exactly_the_length_it_was_opened_with() {
        let dir = std::env::temp_dir().join(format!("hachi-exact-length-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("template.toml");
        fs::write(&path, b"0123456789").expect("write");
        // As long as when it was opened; then shorter (it shrank) and longer (it grew) now.
        for (opened_len, intact) in [(10, true), (20, false), (4, false), (0, false)] {
            let mut source = ExactLength::new(File::open(&path).expect("open"), opened_len);
            let mut copy = Vec::new();
            let copied = io::copy(&mut source, &mut copy);
            assert_eq!(copied.is_ok(), intact, "{opened_len}");
            assert_eq!(source.changed, !intact, "{opened_len}");
            if intact {
                assert_eq!(copy, b"0123456789");
            }
        }
        fs::remove_dir_all(&dir).expect("cleanup");
    }
}
