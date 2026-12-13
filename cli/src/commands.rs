use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::cache::{
    ensure_cached, pinned_commit_id, resolve_stack, resolved_from_cached, working_tree_sha256,
};
use crate::dir::{Dir, EntryIdentity, EntryKind};
use crate::error::{HachiError, Result};
use crate::gates::{GateOutput, run_check_config, run_repo_script};
use sha2::{Digest, Sha256};

use crate::pin::{
    CONFIG_DIR_NAME, DEFAULT_STACK_REPO, ENV_LOCAL_PATH, HachiPin, MANIFEST_FILE_NAME,
    absolutize_path, atomic_copy_in_with_identity, atomic_write_in, atomic_write_in_with_identity,
    create_manifest_in, create_new_in, create_new_in_with_identity, discover_repo_root,
    local_path_override, normalize_sha256, read_manifest_at, read_manifest_document_at,
    read_text_capped, redact_repo_url, stack_version_in_dir, validate_repo_url,
    validate_version_ref, write_manifest_in, write_manifest_preserving_in,
};

/// Safety cap when reading a stack's `STACK.md` for upgrade notes.
const MAX_STACK_MD_BYTES: u64 = 2 * 1024 * 1024;

/// Marker written inside `.code-generation-config/` before the first template of an `init` and
/// removed only after its pin is published. Its presence without a completed pin means an
/// earlier `init` ended (for example on a termination signal, which runs no rollback) with
/// templates that may be partial, so a later plain `init` must not preserve them silently.
const INIT_IN_PROGRESS_FILE_NAME: &str = ".hachi-init-incomplete";

static ROLLBACK_NONCE: AtomicU64 = AtomicU64::new(0);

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
/// [`atomic_copy_in_with_identity`]).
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
    // An `init` that ended on a termination signal runs no rollback and leaves its marker
    // behind. Preserving whatever templates it managed to write would mix its version's files
    // with this run's under this run's pin, so a plain retry refuses instead.
    refuse_incomplete_init(&repo, force)?;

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
            Some(config) => destination_dir(&config.dir, layer, TemplatePass::Preflight)?,
            None => None,
        };
        preflight_template_dir(entries, dst.as_ref().map(|found| &found.dir), force)?;
    }
    // Every template file of this version, by its journal-relative components: a forced
    // recovery removes owned files of the interrupted run that are not in this set.
    let new_template_files = staged_file_rels(&staged_layers);
    let mut copied_files = 0usize;
    let mut skipped_files = 0usize;
    let mut journal = InitJournal::new(repo.try_clone()?);
    let copied = (|| -> Result<()> {
        let config_found = destination_dir(&repo, CONFIG_DIR_NAME, TemplatePass::Copy)?
            .ok_or_else(|| {
                HachiError::NotFound(format!(
                    "{} disappeared while `hachi init` wrote into it",
                    repo_root.join(CONFIG_DIR_NAME).display()
                ))
            })?;
        let config_created = config_found.created;
        let config = config_found.dir;
        let config_rel = vec![CONFIG_DIR_NAME.to_string()];
        if config_created {
            journal.record_created_dir(&config_rel, &config)?;
        } else {
            journal.record_dir(&config_rel, &config)?;
        }
        // Before the first template: a process ended by a signal from here on leaves this
        // marker behind, so the next plain `init` refuses rather than preserving templates
        // whose version it cannot know (see `refuse_incomplete_init`). A stale marker this
        // forced recovery replaces is read first: the files it lists as owned by the
        // interrupted run are removed below when this version has no such template.
        let previous_marker = write_init_marker(&config, &config_rel, &pin, force, &mut journal)?;
        for (layer, entries) in &staged_layers {
            let dst_found =
                destination_dir(&config, layer, TemplatePass::Copy)?.ok_or_else(|| {
                    HachiError::NotFound(format!(
                        "{} disappeared while `hachi init` wrote into it",
                        config.path().join(layer).display()
                    ))
                })?;
            let dst_created = dst_found.created;
            let dst = dst_found.dir;
            let mut layer_rel = vec![CONFIG_DIR_NAME.to_string(), (*layer).to_string()];
            if dst_created {
                journal.record_created_dir(&layer_rel, &dst)?;
            } else {
                journal.record_dir(&layer_rel, &dst)?;
            }
            copy_staged_template_dir(
                entries,
                &dst,
                &mut layer_rel,
                force,
                &mut journal,
                &mut copied_files,
                &mut skipped_files,
            )?;
        }
        // A forced recovery leaves no template of the interrupted run beside this version's
        // pin: owned files the stale marker listed (or, for a marker without such a list,
        // the regular files found in the template directories) that this version does not
        // have are removed now, before the pin is published and the marker cleared.
        remove_retired_owned_files(&repo, &previous_marker, &new_template_files, &mut journal)?;
        // Publish through a fresh look at the destination, and only while every directory and
        // template file this run wrote or preserved is still the one it is under: a layer (or
        // `config/project.toml`) replaced while the other layer copied must not receive this
        // pin beside files this run never put there.
        let current = revalidate_after_copy(&repo, &journal)?;
        publish_init_manifest(&current, &pin, force)?;
        // The pin is published: nothing past this point may undo the templates. The journal
        // is disarmed first, before the marker is cleared or any warning is printed, so a
        // failure there (a closed stderr included) can never roll a completed init back.
        journal.commit();
        // A marker that cannot be taken back (it was replaced meanwhile) is disclosed but
        // does not undo the completed initialization.
        report_marker_problems(&journal.clear_marker());
        Ok(())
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

/// Refuse a plain `init` over the leftovers of one that never finished (see
/// [`INIT_IN_PROGRESS_FILE_NAME`]). With `force` every staged template is rewritten, so a
/// leftover marker is the recovery path rather than a refusal.
fn refuse_incomplete_init(repo: &Dir, force: bool) -> Result<()> {
    let Some(config) = repo.open_dir(CONFIG_DIR_NAME)? else {
        return Ok(());
    };
    let path = config.path().join(INIT_IN_PROGRESS_FILE_NAME);
    match config.kind(INIT_IN_PROGRESS_FILE_NAME)? {
        None => Ok(()),
        Some(EntryKind::File) if force => Ok(()),
        Some(EntryKind::File) => Err(HachiError::InvalidManifest(format!(
            "a previous `hachi init` did not finish ({} is present); its templates may be incomplete or from another version and are not preserved under a new pin: rerun `hachi init --force` to overwrite them, or remove {} and rerun",
            path.display(),
            config.path().display()
        ))),
        Some(EntryKind::Symlink) => Err(HachiError::PathEscape(format!(
            "refusing to treat symlinked initialization marker '{}' as an incomplete `hachi init`",
            path.display()
        ))),
        Some(EntryKind::Dir | EntryKind::Other) => Err(HachiError::InvalidManifest(format!(
            "{} exists but is not a regular file",
            path.display()
        ))),
    }
}

/// One template file an interrupted `init` recorded in its marker as its own: where it wrote
/// it (journal-relative components below the repository), the written file's identity, and the
/// digest of the bytes it wrote.
struct OwnedMarkerFile {
    rel: Vec<String>,
    identity: EntryIdentity,
    sha256: String,
}

/// What the marker a forced recovery replaced said about the interrupted run's files.
struct PreviousMarker {
    owned: Vec<OwnedMarkerFile>,
    /// A marker was present but listed no owned files: it predates the list (or its run ended
    /// before its first template), so recovery falls back to what the template directories
    /// hold (see [`remove_retired_owned_files`]).
    legacy: bool,
}

/// The SHA-256 of `bytes` as lowercase hex.
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

/// The marker text for `version` and the files written so far: the version line, then one
/// `owned <device> <inode> <sha256> <relative path>` line per written file, the path joined
/// with `/` and last so a name holding spaces stays in one piece. The journal rewrites the
/// marker with this text, atomically, as each template is published, so a run ended by a
/// signal leaves a list of exactly the files it owned.
fn render_init_marker(version: &str, files: &[JournalFile<'_>]) -> Vec<u8> {
    let mut text = format!("version = \"{version}\"\n");
    for file in files {
        text.push_str(&format!(
            "owned {} {} {} {}\n",
            file.identity.volume(),
            file.identity.index(),
            sha256_hex(file.written),
            file.rel.join("/")
        ));
    }
    text.into_bytes()
}

/// The owned files a previous marker's bytes list (see [`render_init_marker`]), and whether it
/// carried any `owned` line at all. A malformed `owned` line, or one naming a path outside
/// the template directories, refuses recovery: ownership must be certain before a file is
/// removed on a marker's say-so.
fn parse_init_marker(bytes: &[u8], path: &Path) -> Result<(Vec<OwnedMarkerFile>, bool)> {
    let malformed = |line: &str| {
        HachiError::InvalidManifest(format!(
            "refusing recovery: the initialization marker {} holds a malformed owned-file line ({line:?}); remove {} and its templates by hand, then rerun `hachi init --force`",
            path.display(),
            path.display()
        ))
    };
    let text = std::str::from_utf8(bytes).map_err(|_| malformed(""))?;
    let mut owned = Vec::new();
    let mut saw_owned = false;
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("owned ") else {
            continue;
        };
        saw_owned = true;
        let mut fields = rest.splitn(4, ' ');
        let (Some(volume), Some(index), Some(sha256), Some(rel_text)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(malformed(line));
        };
        let (Ok(volume), Ok(index)) = (volume.parse::<u64>(), index.parse::<u64>()) else {
            return Err(malformed(line));
        };
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(malformed(line));
        }
        let rel: Vec<String> = rel_text.split('/').map(str::to_string).collect();
        let under_templates = rel.len() >= 3
            && rel[0] == CONFIG_DIR_NAME
            && matches!(rel[1].as_str(), "config" | "product")
            && rel
                .iter()
                .all(|part| crate::dir::component_problem(part).is_none());
        if !under_templates {
            return Err(malformed(line));
        }
        owned.push(OwnedMarkerFile {
            rel,
            identity: EntryIdentity::new(volume, index),
            sha256: sha256.to_ascii_lowercase(),
        });
    }
    Ok((owned, saw_owned))
}

/// Write this run's in-progress marker into `config` and record it in `journal`, keeping any
/// stale marker a forced recovery replaces so a failed recovery restores the warning it
/// found. Returns what that stale marker recorded (see [`PreviousMarker`]). The identity
/// recorded is the new marker's staging identity, read from its descriptor before
/// publication, never a lookup of the destination afterwards.
fn write_init_marker(
    config: &Dir,
    config_rel: &[String],
    pin: &HachiPin,
    force: bool,
    journal: &mut InitJournal<'_>,
) -> Result<PreviousMarker> {
    let written = render_init_marker(&pin.version, &[]);
    let path = config.path().join(INIT_IN_PROGRESS_FILE_NAME);
    let mut previous = PreviousMarker {
        owned: Vec::new(),
        legacy: false,
    };
    let (original, identity) = match config.kind(INIT_IN_PROGRESS_FILE_NAME)? {
        None => {
            let identity = create_new_in_with_identity(
                config,
                INIT_IN_PROGRESS_FILE_NAME,
                &mut written.as_slice(),
            )?;
            (None, identity)
        }
        Some(EntryKind::File) if force => {
            let (file, len) = config
                .open_file(INIT_IN_PROGRESS_FILE_NAME)?
                .ok_or_else(|| {
                    HachiError::NotFound(format!(
                        "{} disappeared while `hachi init` read it",
                        path.display()
                    ))
                })?;
            let previous_bytes = read_exact_to_end(file, len, &path)?;
            let (owned, saw_owned) = parse_init_marker(&previous_bytes, &path)?;
            previous = PreviousMarker {
                owned,
                legacy: !saw_owned,
            };
            let identity =
                atomic_write_in_with_identity(config, INIT_IN_PROGRESS_FILE_NAME, &written)?;
            (Some(previous_bytes), identity)
        }
        Some(EntryKind::File) => {
            return Err(HachiError::InvalidManifest(format!(
                "a previous `hachi init` did not finish ({} is present); its templates may be incomplete or from another version and are not preserved under a new pin: rerun `hachi init --force` to overwrite them, or remove {} and rerun",
                path.display(),
                config.path().display()
            )));
        }
        Some(EntryKind::Symlink) => {
            return Err(HachiError::PathEscape(format!(
                "refusing to overwrite symlinked initialization marker '{}'",
                path.display()
            )));
        }
        Some(EntryKind::Dir | EntryKind::Other) => {
            return Err(HachiError::InvalidManifest(format!(
                "{} exists but is not a regular file",
                path.display()
            )));
        }
    };
    let mut rel = config_rel.to_vec();
    rel.push(INIT_IN_PROGRESS_FILE_NAME.to_string());
    journal.set_marker(
        rel,
        pin.version.clone(),
        config.try_clone()?,
        written,
        original,
        identity,
    );
    Ok(previous)
}

/// Every template file of the staged layers, by its journal-relative components below the
/// repository (`.code-generation-config/<layer>/...`).
fn staged_file_rels(staged_layers: &[(&str, Vec<StagedTemplate>)]) -> HashSet<Vec<String>> {
    fn collect(entries: &[StagedTemplate], rel: &mut Vec<String>, out: &mut HashSet<Vec<String>>) {
        for entry in entries {
            match entry {
                StagedTemplate::Dir { name, entries } => {
                    rel.push(name.clone());
                    collect(entries, rel, out);
                    rel.pop();
                }
                StagedTemplate::File { name, .. } => {
                    rel.push(name.clone());
                    out.insert(rel.clone());
                    rel.pop();
                }
            }
        }
    }
    let mut out = HashSet::new();
    for (layer, entries) in staged_layers {
        let mut rel = vec![CONFIG_DIR_NAME.to_string(), (*layer).to_string()];
        collect(entries, &mut rel, &mut out);
    }
    out
}

/// Remove the templates an interrupted `init` owned that this version no longer has, so a
/// forced recovery never publishes the new pin beside a retired file of the old version.
///
/// Files the stale marker listed are removed only while they are still, by identity and by
/// content digest, exactly the files that run wrote; anything else there (replaced, edited, a
/// symlink, a directory) refuses recovery with the file left as it is. A marker without such
/// a list (see [`PreviousMarker::legacy`]) cannot prove ownership, so recovery instead
/// removes the regular files found in the template directories that this version does not
/// have: a plain retry already refused to preserve any of them under a new pin, and `--force`
/// is the directed recovery from that refusal. Every removal is journaled, so a later failure
/// of this run puts the file back.
fn remove_retired_owned_files(
    root: &Dir,
    previous: &PreviousMarker,
    new_files: &HashSet<Vec<String>>,
    journal: &mut InitJournal<'_>,
) -> Result<()> {
    for owned in &previous.owned {
        if new_files.contains(&owned.rel) {
            continue;
        }
        remove_owned_file(
            root,
            &owned.rel,
            Some((owned.identity, owned.sha256.as_str())),
            journal,
        )?;
    }
    if previous.legacy {
        let mut found = Vec::new();
        for layer in ["config", "product"] {
            let rel = vec![CONFIG_DIR_NAME.to_string(), layer.to_string()];
            let Some(dir) = open_rel_dir(root, &rel)? else {
                continue;
            };
            collect_template_files(&dir, &mut rel.clone(), &mut found)?;
        }
        for rel in found {
            if !new_files.contains(&rel) {
                remove_owned_file(root, &rel, None, journal)?;
            }
        }
    }
    Ok(())
}

/// The journal-relative components of every regular file below the held directory `dir` (at
/// `rel`), gathered through directory handles; symlinks and other non-regular entries are
/// left alone and never followed.
fn collect_template_files(
    dir: &Dir,
    rel: &mut Vec<String>,
    out: &mut Vec<Vec<String>>,
) -> Result<()> {
    let mut names = Vec::new();
    for raw in dir.entry_names()? {
        // A name that is not UTF-8 cannot be a journal-relative component; it is no template
        // this code wrote, so it is left as it is.
        if let Ok(name) = raw.into_string() {
            names.push(name);
        }
    }
    names.sort();
    for name in names {
        match dir.kind(&name)? {
            Some(EntryKind::File) => {
                rel.push(name);
                out.push(rel.clone());
                rel.pop();
            }
            Some(EntryKind::Dir) => {
                let Some(sub) = dir.open_dir(&name)? else {
                    continue;
                };
                rel.push(name);
                let outcome = collect_template_files(&sub, rel, out);
                rel.pop();
                outcome?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Remove one retired owned file at `rel` below `root`, journaling its bytes so a rollback can
/// put it back. With `expected`, the file there must still be the interrupted run's file by
/// identity and digest; without it, it must still be a regular file. The entry is captured by
/// one atomic no-replace rename first, so what is verified and removed is that captured
/// entry, never whatever a pathname names after a separate check; a file that fails
/// verification is put back and recovery is refused. A file (or directory) already gone needs
/// no removal.
fn remove_owned_file(
    root: &Dir,
    rel: &[String],
    expected: Option<(EntryIdentity, &str)>,
    journal: &mut InitJournal<'_>,
) -> Result<()> {
    let path = rel_path(root, rel);
    let refuse = |why: String| {
        HachiError::InvalidManifest(format!(
            "refusing recovery: {why}; nothing was published: remove {} and the stale templates by hand, then rerun `hachi init --force`",
            path.display()
        ))
    };
    let (parent_rel, name) = rel.split_at(rel.len() - 1);
    let name = &name[0];
    let Some(parent) = open_rel_dir(root, parent_rel)? else {
        return Ok(());
    };
    match parent.kind(name)? {
        None => return Ok(()),
        Some(EntryKind::File) => {}
        Some(EntryKind::Symlink) => {
            return Err(refuse(format!(
                "{} is a symlink, not a template the interrupted `hachi init` wrote",
                path.display()
            )));
        }
        Some(EntryKind::Dir | EntryKind::Other) => {
            return Err(refuse(format!(
                "{} is not a regular file, not a template the interrupted `hachi init` wrote",
                path.display()
            )));
        }
    }
    let capture = capture_entry(&parent, name).map_err(|err| {
        refuse(format!(
            "{} could not be captured for removal ({err}) and is left as it is",
            path.display()
        ))
    })?;
    let captured_path = parent.path().join(&capture);
    let verified = (|| -> Result<Option<Vec<u8>>> {
        if parent.kind(&capture)? != Some(EntryKind::File) {
            return Ok(None);
        }
        let Some((file, len)) = parent.open_file(&capture)? else {
            return Ok(None);
        };
        if let Some((identity, sha256)) = expected {
            let found =
                crate::dir::file_identity(&file).map_err(|e| HachiError::io(&captured_path, e))?;
            if found != identity {
                return Ok(None);
            }
            let bytes = read_exact_to_end(file, len, &captured_path)?;
            if sha256_hex(&bytes) != sha256 {
                return Ok(None);
            }
            Ok(Some(bytes))
        } else {
            Ok(Some(read_exact_to_end(file, len, &captured_path)?))
        }
    })();
    let bytes = match verified {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return match restore_captured(&parent, &capture, name) {
                Ok(()) => Err(refuse(format!(
                    "{} was changed after the interrupted `hachi init` wrote it and is left as it is",
                    path.display()
                ))),
                Err(err) => Err(refuse(format!(
                    "{} was changed after the interrupted `hachi init` wrote it and could not be put back from {} ({err})",
                    path.display(),
                    captured_path.display()
                ))),
            };
        }
        Err(err) => {
            let _ = restore_captured(&parent, &capture, name);
            return Err(err);
        }
    };
    parent.remove_file(&capture).map_err(|err| {
        refuse(format!(
            "{} could not be removed from {} ({err})",
            path.display(),
            captured_path.display()
        ))
    })?;
    journal.record_removed(rel, bytes);
    Ok(())
}

/// Disclose marker-cleanup problems on stderr after a completed init (see
/// [`InitJournal::clear_marker`]).
fn report_marker_problems(problems: &[String]) {
    write_marker_problems(&mut io::stderr(), problems);
}

/// [`report_marker_problems`] to `out`. A write failure (a closed stderr, say) is ignored:
/// diagnostics must never panic, least of all after the pin is published.
fn write_marker_problems(out: &mut dyn Write, problems: &[String]) {
    for problem in problems {
        let _ = writeln!(
            out,
            "hachi: warning: the initialization marker could not be removed: {problem}"
        );
    }
}

/// The current `.code-generation-config/` to publish the pin into, after checking that every
/// destination directory and every written or preserved template file `journal` recorded is
/// still, by identity, the entry this run used. A directory or file replaced or removed while
/// another layer copied fails here, before anything is published.
fn revalidate_after_copy(repo: &Dir, journal: &InitJournal<'_>) -> Result<Dir> {
    let shown = repo.path().join(CONFIG_DIR_NAME);
    let current = repo.open_dir(CONFIG_DIR_NAME)?.ok_or_else(|| {
        HachiError::NotFound(format!(
            "{} disappeared while `hachi init` wrote into it",
            shown.display()
        ))
    })?;
    let replaced = |path: &Path| {
        HachiError::InvalidManifest(format!(
            "{} was replaced while `hachi init` ran; nothing was published: rerun `hachi init`",
            path.display()
        ))
    };
    let mut dir_rels: Vec<&Vec<String>> = journal.dirs.keys().collect();
    dir_rels.sort();
    for rel in dir_rels {
        let expected = journal.dirs[rel];
        let path = rel_path(repo, rel);
        let opened = open_rel_dir(repo, rel)?.ok_or_else(|| {
            HachiError::NotFound(format!(
                "{} disappeared while `hachi init` wrote into it",
                path.display()
            ))
        })?;
        if opened.identity()? != expected {
            return Err(replaced(&path));
        }
    }
    for (rel, expected) in journal
        .files
        .iter()
        .map(|file| (&file.rel, file.identity))
        .chain(
            journal
                .preserved
                .iter()
                .map(|file| (&file.rel, file.identity)),
        )
    {
        let path = rel_path(repo, rel);
        let (parent_rel, name) = rel.split_at(rel.len() - 1);
        let parent = open_rel_dir(repo, parent_rel)?.ok_or_else(|| {
            HachiError::NotFound(format!(
                "{} disappeared while `hachi init` wrote into it",
                path.display()
            ))
        })?;
        let actual = parent.file_identity(&name[0])?.ok_or_else(|| {
            HachiError::NotFound(format!(
                "{} disappeared while `hachi init` wrote into it",
                path.display()
            ))
        })?;
        if actual != expected {
            return Err(replaced(&path));
        }
    }
    Ok(current)
}

/// The directory at the components `rel` below the held directory `root`, reopened one
/// component at a time from `root`.
fn open_rel_dir(root: &Dir, rel: &[String]) -> Result<Option<Dir>> {
    if rel.is_empty() {
        return root.try_clone().map(Some);
    }
    let components: Vec<&str> = rel.iter().map(String::as_str).collect();
    root.walk(&components)
}

/// The path of the components `rel` below `root`, for diagnostics.
fn rel_path(root: &Dir, rel: &[String]) -> PathBuf {
    rel.iter()
        .fold(root.path().to_path_buf(), |path, part| path.join(part))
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

/// Write the template file `name` of the destination directory `dst` from `source`.
///
/// With `force` a regular file there is replaced (see [`atomic_copy_in_with_identity`]).
/// Without it the file is only ever created, all the way to the final write: a regular file
/// that appeared after the destination was checked is kept, as one found by the check would
/// be, and anything else there is refused; nothing is ever replaced (see
/// [`create_new_in_with_identity`]). A written file is reported with its staging identity,
/// read from its descriptor before publication; a kept file as `None`.
fn publish_template(
    dst: &Dir,
    name: &str,
    source: &mut dyn Read,
    force: bool,
) -> Result<Option<EntryIdentity>> {
    if force {
        return atomic_copy_in_with_identity(dst, name, source).map(Some);
    }
    match create_new_in_with_identity(dst, name, source) {
        Ok(identity) => Ok(Some(identity)),
        Err(HachiError::AlreadyExists(_)) if dst.kind(name)? == Some(EntryKind::File) => Ok(None),
        Err(err) => Err(err),
    }
}

/// A destination directory and whether this call created it.
struct DestinationDir {
    dir: Dir,
    created: bool,
}

/// The destination directory `name` below the held directory `parent`, opened without following
/// a symlink: `Ok(None)` when it does not exist yet (only while `pass` is the preflight, which
/// writes nothing; the copy creates it). A symlink, or anything else that is no directory, is
/// refused.
fn destination_dir(parent: &Dir, name: &str, pass: TemplatePass) -> Result<Option<DestinationDir>> {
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
        Some(EntryKind::Dir) => Ok(parent.open_dir(name)?.map(|dir| DestinationDir {
            dir,
            created: false,
        })),
        None if pass == TemplatePass::Preflight => Ok(None),
        None => parent
            .create_dir(name, false)
            .map(|dir| Some(DestinationDir { dir, created: true })),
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
    // Best-effort only: a closed stderr must never panic the process over diagnostics.
    let mut stderr = io::stderr();
    if !out.stderr.is_empty() {
        let _ = write!(stderr, "{}", out.stderr);
    }
    if out.stdout_truncated || out.stderr_truncated {
        if !out.stderr.is_empty() && !out.stderr.ends_with('\n') {
            let _ = writeln!(stderr);
        }
        let which = match (out.stdout_truncated, out.stderr_truncated) {
            (true, true) => "stdout and stderr",
            (true, false) => "stdout",
            (false, true) => "stderr",
            (false, false) => unreachable!(),
        };
        let _ = writeln!(
            stderr,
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
                preflight_template_dir(entries, dst_sub.as_ref().map(|found| &found.dir), force)?;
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

/// Write the staged template entries below the held destination directory `dst` (at the
/// journal-relative components `rel`), preserving existing files unless `force`, and record
/// every write, preserved file and visited directory in `journal` by relative path and
/// identity only, so a later failure can undo the writes and a later check can tell a replaced
/// destination from the one this run used, without holding a descriptor per directory.
fn copy_staged_template_dir<'a>(
    entries: &'a [StagedTemplate],
    dst: &Dir,
    rel: &mut Vec<String>,
    force: bool,
    journal: &mut InitJournal<'a>,
    copied: &mut usize,
    skipped: &mut usize,
) -> Result<()> {
    for entry in entries {
        match entry {
            StagedTemplate::Dir { name, entries } => {
                let dst_found =
                    destination_dir(dst, name, TemplatePass::Copy)?.ok_or_else(|| {
                        HachiError::NotFound(format!(
                            "destination directory {} disappeared while `hachi init` wrote into it",
                            dst.path().join(name).display()
                        ))
                    })?;
                let created = dst_found.created;
                let dst_sub = dst_found.dir;
                rel.push(name.clone());
                if created {
                    journal.record_created_dir(rel, &dst_sub)?;
                } else {
                    journal.record_dir(rel, &dst_sub)?;
                }
                let outcome = copy_staged_template_dir(
                    entries, &dst_sub, rel, force, journal, copied, skipped,
                );
                rel.pop();
                outcome?;
            }
            StagedTemplate::File { name, bytes } => {
                if !check_template_destination(dst, name, force)? {
                    record_preserved(dst, name, rel, journal)?;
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
                // The identity recorded is the staging identity `publish_template` read from
                // the staging descriptor before publication: a lookup of the destination
                // now could name a file another writer put there in between, and both the
                // pre-publication revalidation and a rollback would then vouch for (or
                // remove) that other writer's file.
                let staging_identity = publish_template(dst, name, &mut bytes.as_slice(), force)?;
                if let Some(identity) = staging_identity {
                    rel.push(name.clone());
                    journal.record(rel, identity, bytes.as_slice(), original);
                    rel.pop();
                    // The marker lists this file as owned before the next template is
                    // published, so an interrupted run leaves an exact ownership record.
                    journal.sync_marker()?;
                    *copied += 1;
                } else {
                    record_preserved(dst, name, rel, journal)?;
                    *skipped += 1;
                }
            }
        }
    }
    Ok(())
}

/// Record the existing file `name` of `dst`, kept by this run, so the pre-publication check
/// can tell that the file the pin is published beside is still that file.
fn record_preserved(
    dst: &Dir,
    name: &str,
    rel: &mut Vec<String>,
    journal: &mut InitJournal<'_>,
) -> Result<()> {
    let path = dst.path().join(name);
    let identity = dst.file_identity(name)?.ok_or_else(|| {
        HachiError::NotFound(format!(
            "{} disappeared while `hachi init` preserved it",
            path.display()
        ))
    })?;
    rel.push(name.to_string());
    journal.record_preserved(rel, identity);
    rel.pop();
    Ok(())
}

/// What one `hachi init` copy wrote, kept, and created, so a failure can remove or restore it.
///
/// Only the root directory is held open. Every other directory is recorded as its components
/// below that root plus its identity, in a hash map keyed by those components, and reopened
/// from the root only for the step that needs it: holding one descriptor per written directory
/// (and comparing each new one against all of them) failed a wide template tree under a small
/// descriptor limit. A journal that is dropped while still armed rolls itself back, so an
/// unwinding failure undoes the writes too; a completed `init` disarms it with
/// [`InitJournal::commit`].
struct InitJournal<'a> {
    root: Dir,
    armed: bool,
    files: Vec<JournalFile<'a>>,
    preserved: Vec<JournalPreserved>,
    /// Retired files of an interrupted run that this recovery removed, kept so a rollback
    /// can put them back.
    removed: Vec<JournalRemovedFile>,
    dirs: HashMap<Vec<String>, EntryIdentity>,
    created_dirs: Vec<JournalDirRecord>,
    created_dir_keys: HashSet<Vec<String>>,
    marker: Option<JournalMarker>,
}

struct JournalFile<'a> {
    rel: Vec<String>,
    /// Exactly the bytes this run wrote there.
    written: &'a [u8],
    /// What the file held before this run replaced it (`None` when this run created it).
    original: Option<Vec<u8>>,
    /// The file as this run wrote it.
    identity: EntryIdentity,
}

struct JournalPreserved {
    rel: Vec<String>,
    identity: EntryIdentity,
}

struct JournalDirRecord {
    rel: Vec<String>,
    identity: EntryIdentity,
}

struct JournalRemovedFile {
    rel: Vec<String>,
    /// Exactly the bytes the removed file held.
    bytes: Vec<u8>,
}

struct JournalMarker {
    rel: Vec<String>,
    /// This run's pinned version, as written on the marker's first line.
    version: String,
    /// The marker's directory, held so the marker can be rewritten in place (see
    /// [`InitJournal::sync_marker`]) without resolving its path again.
    dir: Dir,
    written: Vec<u8>,
    original: Option<Vec<u8>>,
    identity: EntryIdentity,
}

impl<'a> InitJournal<'a> {
    fn new(root: Dir) -> Self {
        Self {
            root,
            armed: true,
            files: Vec::new(),
            preserved: Vec::new(),
            removed: Vec::new(),
            dirs: HashMap::new(),
            created_dirs: Vec::new(),
            created_dir_keys: HashSet::new(),
            marker: None,
        }
    }

    /// Record a destination directory this run visited.
    fn record_dir(&mut self, rel: &[String], dir: &Dir) -> Result<()> {
        let identity = dir.identity()?;
        self.dirs.entry(rel.to_vec()).or_insert(identity);
        Ok(())
    }

    /// Record a destination directory this run created, so a rollback can remove it again
    /// once it is empty.
    fn record_created_dir(&mut self, rel: &[String], dir: &Dir) -> Result<()> {
        let identity = dir.identity()?;
        self.dirs.entry(rel.to_vec()).or_insert(identity);
        if self.created_dir_keys.insert(rel.to_vec()) {
            self.created_dirs.push(JournalDirRecord {
                rel: rel.to_vec(),
                identity,
            });
        }
        Ok(())
    }

    /// Record the file at `rel` that this run has just written.
    fn record(
        &mut self,
        rel: &[String],
        identity: EntryIdentity,
        written: &'a [u8],
        original: Option<Vec<u8>>,
    ) {
        self.files.push(JournalFile {
            rel: rel.to_vec(),
            written,
            original,
            identity,
        });
    }

    /// Record the existing file at `rel` that this run preserved.
    fn record_preserved(&mut self, rel: &[String], identity: EntryIdentity) {
        self.preserved.push(JournalPreserved {
            rel: rel.to_vec(),
            identity,
        });
    }

    /// Record a retired file at `rel` that this recovery removed, with the bytes it held.
    fn record_removed(&mut self, rel: &[String], bytes: Vec<u8>) {
        self.removed.push(JournalRemovedFile {
            rel: rel.to_vec(),
            bytes,
        });
    }

    fn set_marker(
        &mut self,
        rel: Vec<String>,
        version: String,
        dir: Dir,
        written: Vec<u8>,
        original: Option<Vec<u8>>,
        identity: EntryIdentity,
    ) {
        self.marker = Some(JournalMarker {
            rel,
            version,
            dir,
            written,
            original,
            identity,
        });
    }

    /// Rewrite the marker, atomically, so it lists every file written so far as owned by
    /// this run (see [`render_init_marker`]). Called as each template is published, so a
    /// run ended by a signal leaves the list behind with the templates. The marker's
    /// recorded bytes and identity follow the rewrite, whose identity again comes from its
    /// staging descriptor before publication.
    fn sync_marker(&mut self) -> Result<()> {
        let Some(marker) = &mut self.marker else {
            return Ok(());
        };
        let rendered = render_init_marker(&marker.version, &self.files);
        let identity =
            atomic_write_in_with_identity(&marker.dir, INIT_IN_PROGRESS_FILE_NAME, &rendered)?;
        marker.written = rendered;
        marker.identity = identity;
        Ok(())
    }

    /// Take this run's marker back after its pin is published, identity-checked like a
    /// rollback; returns why that could not be done, if it could not.
    fn clear_marker(&mut self) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(marker) = self.marker.take() {
            roll_back_file(
                &self.root,
                &self.dirs,
                &marker.rel,
                &marker.written,
                None,
                marker.identity,
                &mut problems,
            );
        }
        problems
    }

    /// This run finished: dropping the journal must not undo it.
    fn commit(&mut self) {
        self.armed = false;
    }

    /// Remove every file this run created and put back every file it replaced, newest write
    /// first, then remove the directories it created that are empty again, deepest first.
    /// Returns a description of each entry that was not undone.
    fn roll_back(mut self) -> Vec<String> {
        self.armed = false;
        self.roll_back_inner()
    }

    fn roll_back_inner(&mut self) -> Vec<String> {
        let mut problems = Vec::new();
        for file in std::mem::take(&mut self.files).into_iter().rev() {
            roll_back_file(
                &self.root,
                &self.dirs,
                &file.rel,
                file.written,
                file.original.as_deref(),
                file.identity,
                &mut problems,
            );
        }
        for removed in std::mem::take(&mut self.removed).into_iter().rev() {
            restore_removed_file(&self.root, &removed, &mut problems);
        }
        // The marker is taken back only when every template step above succeeded. While any
        // of them failed, the destination may still hold a mix of two versions' templates,
        // so the marker stays on disk and a later plain `init` keeps refusing (see
        // `refuse_incomplete_init`) instead of preserving that mix under a new pin.
        let rollback_complete = problems.is_empty();
        if rollback_complete && let Some(marker) = self.marker.take() {
            roll_back_file(
                &self.root,
                &self.dirs,
                &marker.rel,
                &marker.written,
                marker.original.as_deref(),
                marker.identity,
                &mut problems,
            );
        }
        let mut created = std::mem::take(&mut self.created_dirs);
        created.sort_by_key(|dir| std::cmp::Reverse(dir.rel.len()));
        for dir in created {
            remove_created_dir(&self.root, &dir, &mut problems);
        }
        problems
    }
}

impl Drop for InitJournal<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.armed = false;
            let _ = self.roll_back_inner();
        }
    }
}

/// Put back one retired file a recovery removed, recording in `problems` why it was left
/// out. The file is created only while its name is still free, so a file another writer put
/// there meanwhile is never replaced.
fn restore_removed_file(root: &Dir, removed: &JournalRemovedFile, problems: &mut Vec<String>) {
    let path = rel_path(root, &removed.rel);
    let (parent_rel, name) = removed.rel.split_at(removed.rel.len() - 1);
    let name = &name[0];
    let parent = match open_rel_dir(root, parent_rel) {
        Ok(Some(parent)) => parent,
        Ok(None) => {
            problems.push(format!(
                "{} could not be put back: its directory is gone",
                path.display()
            ));
            return;
        }
        Err(err) => {
            problems.push(format!("{}: {err}", path.display()));
            return;
        }
    };
    match create_new_in(&parent, name, &mut removed.bytes.as_slice()) {
        Ok(()) => {}
        Err(HachiError::AlreadyExists(_)) => problems.push(format!(
            "{} was replaced by another writer while `hachi init` rolled back; left as it is",
            path.display()
        )),
        Err(err) => problems.push(format!("{}: {err}", path.display())),
    }
}

/// Undo one journaled file at `rel` below `root`, recording in `problems` why it was left.
///
/// The entry at `rel` is first renamed, in one atomic step, to a name unique to this rollback.
/// What is verified and then removed (or replaced by `original`) is that captured entry, never
/// whatever a pathname happens to name after a separate content check: a file another writer
/// put at `rel` meanwhile, even one holding the same bytes under a new identity, is put back
/// where it was and left as it is.
fn roll_back_file(
    root: &Dir,
    dirs: &HashMap<Vec<String>, EntryIdentity>,
    rel: &[String],
    written: &[u8],
    original: Option<&[u8]>,
    identity: EntryIdentity,
    problems: &mut Vec<String>,
) {
    let path = rel_path(root, rel);
    let (parent_rel, name) = rel.split_at(rel.len() - 1);
    let name = &name[0];
    let parent = match open_rel_dir(root, parent_rel) {
        Ok(Some(parent)) => parent,
        // Gone already: nothing left to remove or restore.
        Ok(None) => return,
        Err(err) => {
            problems.push(format!("{}: {err}", path.display()));
            return;
        }
    };
    if let Some(expected) = dirs.get(parent_rel) {
        match parent.identity() {
            Ok(actual) if actual == *expected => {}
            Ok(_) => {
                problems.push(format!(
                    "{}'s directory was replaced after `hachi init` wrote it; left as it is",
                    path.display()
                ));
                return;
            }
            Err(err) => {
                problems.push(format!("{}: {err}", path.display()));
                return;
            }
        }
    }
    match parent.kind(name) {
        Ok(None) => return,
        Ok(Some(_)) => {}
        Err(err) => {
            problems.push(format!("{}: {err}", path.display()));
            return;
        }
    }
    let capture = match capture_entry(&parent, name) {
        Ok(capture) => capture,
        Err(err) => {
            if matches!(&err, HachiError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound)
            {
                return;
            }
            problems.push(format!("{}: {err}", path.display()));
            return;
        }
    };
    let captured_path = parent.path().join(&capture);
    let ours = match parent.kind(&capture) {
        Ok(Some(EntryKind::File)) => match parent.open_file(&capture) {
            Ok(Some((file, len))) => match crate::dir::file_identity(&file) {
                Ok(found) if found == identity => {
                    opened_file_holds(file, len, written, &captured_path).unwrap_or(false)
                }
                _ => false,
            },
            _ => false,
        },
        _ => false,
    };
    if !ours {
        match restore_captured(&parent, &capture, name) {
            Ok(()) => problems.push(format!(
                "{} was changed by another writer after `hachi init` wrote it; left as it is",
                path.display()
            )),
            Err(err) => problems.push(format!(
                "{} was changed by another writer after `hachi init` wrote it and could not be put back from {}: {err}",
                path.display(),
                captured_path.display()
            )),
        }
        return;
    }
    // The captured entry is exactly the file this run wrote.
    match original {
        None => {
            if let Err(err) = parent.remove_file(&capture) {
                problems.push(format!("{}: {err}", path.display()));
            }
        }
        // The previous bytes are written over the captured file, which carries the replaced
        // file's access control, and only then renamed back without replacing anything: a
        // file another writer put at `name` meanwhile stays, with the previous contents kept
        // at the capture path for recovery.
        Some(original) => match atomic_write_in(&parent, &capture, original) {
            Ok(()) => {
                if let Err(err) = restore_captured(&parent, &capture, name) {
                    problems.push(format!(
                        "{} was replaced by another writer while `hachi init` rolled back; its previous contents are kept at {}: {err}",
                        path.display(),
                        captured_path.display()
                    ));
                }
            }
            Err(err) => {
                let _ = restore_captured(&parent, &capture, name);
                problems.push(format!("{}: {err}", path.display()));
            }
        },
    }
}

/// Rename the entry `name` of `parent` to a fresh capture name, without replacing anything
/// already at that name, and return the capture name.
///
/// Only the one atomic no-replace rename is used. Where the file system has none
/// (`Unsupported`), the capture fails and the entry is left exactly where it is: checking
/// that the capture name is free and then renaming plainly could replace an entry another
/// writer creates in between, which is the very outcome the capture exists to prevent.
fn capture_entry(parent: &Dir, name: &str) -> Result<String> {
    for _ in 0..128 {
        let capture = format!(
            ".hachi-rollback-{}-{}",
            std::process::id(),
            ROLLBACK_NONCE.fetch_add(1, Ordering::Relaxed)
        );
        match parent.rename_new(name, parent, &capture) {
            Ok(()) => return Ok(capture),
            Err(HachiError::Io { source, .. }) if source.kind() == io::ErrorKind::AlreadyExists => {
                continue;
            }
            Err(err) => return Err(err),
        }
    }
    Err(HachiError::io(
        parent.path().join(name),
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "no free rollback capture name",
        ),
    ))
}

/// Put an entry captured by [`roll_back_file`] back at `name` without replacing anything
/// another writer has since put there. Only the one atomic no-replace rename is used, for
/// the reason [`capture_entry`] gives: where it is missing, the captured entry stays at its
/// capture path for recovery and the caller reports that, instead of a checked-then-plain
/// rename that could replace a file created in between.
fn restore_captured(parent: &Dir, capture: &str, name: &str) -> Result<()> {
    parent.rename_new(capture, parent, name)
}

/// Remove one directory this run created, at `record.rel` below `root`, when it is still that
/// directory and empty again; a directory another writer replaced or filled is left as it is.
/// Like a file, it is captured by an atomic rename first, so the directory removed is the one
/// whose identity and emptiness were checked.
fn remove_created_dir(root: &Dir, record: &JournalDirRecord, problems: &mut Vec<String>) {
    let path = rel_path(root, &record.rel);
    let (parent_rel, name) = record.rel.split_at(record.rel.len() - 1);
    let name = &name[0];
    let parent = match open_rel_dir(root, parent_rel) {
        Ok(Some(parent)) => parent,
        Ok(None) => return,
        Err(err) => {
            problems.push(format!("{}: {err}", path.display()));
            return;
        }
    };
    match parent.kind(name) {
        Ok(None) => return,
        Ok(Some(_)) => {}
        Err(err) => {
            problems.push(format!("{}: {err}", path.display()));
            return;
        }
    }
    let capture = match capture_entry(&parent, name) {
        Ok(capture) => capture,
        Err(err) => {
            if !matches!(&err, HachiError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound)
            {
                problems.push(format!("{}: {err}", path.display()));
            }
            return;
        }
    };
    let captured_path = parent.path().join(&capture);
    let mut leave_problem = None;
    let removable = match parent.open_dir(&capture) {
        Ok(Some(opened)) => match opened.identity() {
            Ok(actual) if actual == record.identity => match opened.entry_names() {
                Ok(names) => names.is_empty(),
                Err(err) => {
                    leave_problem = Some(format!("{}: {err}", path.display()));
                    false
                }
            },
            Ok(_) => {
                leave_problem = Some(format!(
                    "{} was replaced after `hachi init` created it; left as it is",
                    path.display()
                ));
                false
            }
            Err(err) => {
                leave_problem = Some(format!("{}: {err}", path.display()));
                false
            }
        },
        // Something other than the created directory is captured: it is another writer's.
        Ok(None) => {
            leave_problem = Some(format!(
                "{} was replaced after `hachi init` created it; left as it is",
                path.display()
            ));
            false
        }
        Err(err) => {
            leave_problem = Some(format!("{}: {err}", path.display()));
            false
        }
    };
    if removable {
        if let Err(err) = parent.remove_dir(&capture)
            && !matches!(&err, HachiError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound)
        {
            problems.push(format!("{}: {err}", path.display()));
        }
        return;
    }
    match restore_captured(&parent, &capture, name) {
        Ok(()) => {
            if let Some(problem) = leave_problem {
                problems.push(problem);
            }
        }
        Err(err) => problems.push(format!(
            "{} could not be put back from {}: {err}",
            path.display(),
            captured_path.display()
        )),
    }
}

/// Whether the opened file `file` (shown as `path`) still holds exactly `bytes`.
fn opened_file_holds(file: File, len: u64, bytes: &[u8], path: &Path) -> Result<bool> {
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
            Err(err) => return Err(HachiError::io(path, err)),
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

    fn journal_scratch(label: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "hachi-init-journal-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).expect("scratch dir");
        base
    }

    fn identity_of(dir: &Dir, name: &str) -> EntryIdentity {
        dir.file_identity(name)
            .expect("identity")
            .expect("a regular file")
    }

    #[test]
    fn rolling_back_a_failed_init_removes_creates_and_restores_replaced_files() {
        let base = journal_scratch("basic");
        let dst = Dir::open(&base).expect("open");
        let mut journal = InitJournal::new(dst.try_clone().expect("clone root"));

        // A file this run created.
        fs::write(base.join("created.toml"), b"new").expect("write created");
        journal.record(
            &["created.toml".to_string()],
            identity_of(&dst, "created.toml"),
            b"new",
            None,
        );
        // A file this run replaced, with its previous bytes kept.
        fs::write(base.join("replaced.toml"), b"old").expect("write old");
        fs::write(base.join("replaced.toml"), b"new").expect("replace");
        journal.record(
            &["replaced.toml".to_string()],
            identity_of(&dst, "replaced.toml"),
            b"new",
            Some(b"old".to_vec()),
        );
        // A file another writer changed after this run wrote it: left as it is.
        fs::write(base.join("changed.toml"), b"new").expect("write changed");
        journal.record(
            &["changed.toml".to_string()],
            identity_of(&dst, "changed.toml"),
            b"new",
            None,
        );
        fs::write(base.join("changed.toml"), b"theirs").expect("another writer");
        // A file that is gone already needs no undo.
        fs::write(base.join("gone.toml"), b"new").expect("write gone");
        journal.record(
            &["gone.toml".to_string()],
            identity_of(&dst, "gone.toml"),
            b"new",
            None,
        );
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
    fn rollback_never_deletes_a_concurrently_replaced_file() {
        let base = journal_scratch("replaced-concurrently");
        let dst = Dir::open(&base).expect("open");
        let mut journal = InitJournal::new(dst.try_clone().expect("clone root"));

        // Replaced atomically with the very same bytes but a new identity, as a writer racing
        // the check-then-remove gap would: a content check alone would delete it.
        fs::write(base.join("same.toml"), b"new").expect("write same");
        let written_identity = identity_of(&dst, "same.toml");
        journal.record(&["same.toml".to_string()], written_identity, b"new", None);
        fs::write(base.join("staging.toml"), b"new").expect("write staging");
        let replacement_identity = identity_of(&dst, "staging.toml");
        assert_ne!(replacement_identity, written_identity);
        fs::rename(base.join("staging.toml"), base.join("same.toml")).expect("replace same");

        // Replaced atomically with different bytes.
        fs::write(base.join("different.toml"), b"new").expect("write different");
        journal.record(
            &["different.toml".to_string()],
            identity_of(&dst, "different.toml"),
            b"new",
            Some(b"old".to_vec()),
        );
        fs::write(base.join("staging2.toml"), b"theirs").expect("write staging2");
        let different_replacement = identity_of(&dst, "staging2.toml");
        fs::rename(base.join("staging2.toml"), base.join("different.toml"))
            .expect("replace different");

        let problems = journal.roll_back();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems.iter().any(|problem| problem.contains("same.toml")),
            "{problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|problem| problem.contains("different.toml")),
            "{problems:?}"
        );
        assert_eq!(fs::read(base.join("same.toml")).expect("read"), b"new");
        assert_eq!(
            identity_of(&dst, "same.toml"),
            replacement_identity,
            "the other writer's replacement was deleted or swapped"
        );
        assert_eq!(
            fs::read(base.join("different.toml")).expect("read"),
            b"theirs"
        );
        assert_eq!(identity_of(&dst, "different.toml"), different_replacement);
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn dropping_an_armed_journal_rolls_its_writes_back() {
        let base = journal_scratch("drop");
        let dst = Dir::open(&base).expect("open");
        fs::write(base.join("created.toml"), b"new").expect("write");
        let mut journal = InitJournal::new(dst.try_clone().expect("clone root"));
        journal.record(
            &["created.toml".to_string()],
            identity_of(&dst, "created.toml"),
            b"new",
            None,
        );
        drop(journal);
        assert!(!base.join("created.toml").exists());
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn rollback_removes_created_directories_across_many_directories() {
        let base = journal_scratch("many-dirs");
        let dst = Dir::open(&base).expect("open");
        let mut journal = InitJournal::new(dst.try_clone().expect("clone root"));
        // Eighty directories, each opened only while its file is recorded: the journal keeps
        // components and identities, never a descriptor per directory.
        for index in 0..80 {
            let name = format!("slot-{index:02}");
            let sub = dst.create_dir(&name, false).expect("create slot");
            journal
                .record_created_dir(std::slice::from_ref(&name), &sub)
                .expect("record slot");
            fs::write(base.join(&name).join("file.txt"), b"new").expect("write file");
            let identity = identity_of(&sub, "file.txt");
            journal.record(&[name, "file.txt".to_string()], identity, b"new", None);
        }
        // A nested created directory is removed before its parent.
        let parent = dst
            .open_dir("slot-00")
            .expect("open slot")
            .expect("slot exists");
        let nested = parent.create_dir("nested", false).expect("create nested");
        journal
            .record_created_dir(&["slot-00".to_string(), "nested".to_string()], &nested)
            .expect("record nested");
        drop(nested);
        drop(parent);
        assert!(base.join("slot-79/file.txt").is_file());

        let problems = journal.roll_back();
        assert!(problems.is_empty(), "{problems:?}");
        for index in 0..80 {
            assert!(
                !base.join(format!("slot-{index:02}")).exists(),
                "slot-{index:02} was left behind"
            );
        }
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn revalidation_refuses_a_template_layer_replaced_after_copying() {
        let base = journal_scratch("revalidate-layer");
        let cfg = base.join(CONFIG_DIR_NAME);
        fs::create_dir_all(cfg.join("config")).expect("mkdir config layer");
        fs::create_dir_all(cfg.join("product")).expect("mkdir product layer");
        fs::write(cfg.join("config/project.toml"), b"[project]\n").expect("write project");
        fs::write(cfg.join("product/product.toml"), b"[targets]\n").expect("write product");
        let repo = Dir::open(&base).expect("open repo");
        let mut journal = InitJournal::new(repo.try_clone().expect("clone root"));
        let config = repo
            .open_dir(CONFIG_DIR_NAME)
            .expect("open config")
            .expect("config exists");
        journal
            .record_dir(&[CONFIG_DIR_NAME.to_string()], &config)
            .expect("record config");
        for layer in ["config", "product"] {
            let dst = config
                .open_dir(layer)
                .expect("open layer")
                .expect("layer exists");
            journal
                .record_dir(&[CONFIG_DIR_NAME.to_string(), layer.to_string()], &dst)
                .expect("record layer");
            let file = if layer == "config" {
                "project.toml"
            } else {
                "product.toml"
            };
            let bytes: &'static [u8] = if layer == "config" {
                b"[project]\n"
            } else {
                b"[targets]\n"
            };
            journal.record(
                &[
                    CONFIG_DIR_NAME.to_string(),
                    layer.to_string(),
                    file.to_string(),
                ],
                identity_of(&dst, file),
                bytes,
                None,
            );
        }
        revalidate_after_copy(&repo, &journal).expect("still as copied");

        // The whole `config/` layer, `project.toml` included, is swapped while the product
        // layer would be copying.
        fs::rename(cfg.join("config"), cfg.join("config-moved")).expect("move layer away");
        fs::create_dir(cfg.join("config")).expect("replacement layer");
        let err = revalidate_after_copy(&repo, &journal).expect_err("replaced layer");
        assert!(err.to_string().contains("was replaced"), "{err}");
        assert!(
            !cfg.join(MANIFEST_FILE_NAME).exists(),
            "no pin may be published against the replacement"
        );
        journal.commit();
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn an_incomplete_init_marker_refuses_a_plain_retry_only() {
        let base = journal_scratch("incomplete-marker");
        let cfg = base.join(CONFIG_DIR_NAME);
        fs::create_dir_all(cfg.join("config")).expect("mkdir");
        fs::write(cfg.join("config/project.toml"), b"partial").expect("partial template");
        fs::write(cfg.join(INIT_IN_PROGRESS_FILE_NAME), b"version = \"v1\"\n")
            .expect("write marker");
        let repo = Dir::open(&base).expect("open repo");
        let err = refuse_incomplete_init(&repo, false).expect_err("plain retry refused");
        assert!(err.to_string().contains("did not finish"), "{err}");
        assert!(err.to_string().contains("--force"), "{err}");
        refuse_incomplete_init(&repo, true).expect("forced recovery proceeds");
        fs::remove_file(cfg.join(INIT_IN_PROGRESS_FILE_NAME)).expect("remove marker");
        refuse_incomplete_init(&repo, false).expect("no marker, no refusal");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn the_journal_records_the_staging_identity_and_rejects_a_replaced_template() {
        let base = journal_scratch("staging-identity-journal");
        let cfg = base.join(CONFIG_DIR_NAME);
        fs::create_dir_all(cfg.join("config")).expect("mkdir");
        let repo = Dir::open(&base).expect("open repo");
        let config = repo
            .open_dir(CONFIG_DIR_NAME)
            .expect("open config")
            .expect("config exists");
        let layer = config
            .open_dir("config")
            .expect("open layer")
            .expect("layer exists");
        let mut journal = InitJournal::new(repo.try_clone().expect("clone root"));
        journal
            .record_dir(&[CONFIG_DIR_NAME.to_string()], &config)
            .expect("record config");
        journal
            .record_dir(&[CONFIG_DIR_NAME.to_string(), "config".to_string()], &layer)
            .expect("record layer");
        // The marker this run owns, so each published template is listed in it as owned.
        let marker_bytes = render_init_marker("v2.0.0", &[]);
        fs::write(cfg.join(INIT_IN_PROGRESS_FILE_NAME), &marker_bytes).expect("write marker");
        journal.set_marker(
            vec![
                CONFIG_DIR_NAME.to_string(),
                INIT_IN_PROGRESS_FILE_NAME.to_string(),
            ],
            "v2.0.0".to_string(),
            config.try_clone().expect("clone config"),
            marker_bytes,
            None,
            identity_of(&config, INIT_IN_PROGRESS_FILE_NAME),
        );
        // Published through the staging descriptor: the identity recorded is the staging
        // file's, taken before its rename into place.
        let identity = publish_template(&layer, "project.toml", &mut &b"template"[..], false)
            .expect("publish")
            .expect("written, not preserved");
        journal.record(
            &[
                CONFIG_DIR_NAME.to_string(),
                "config".to_string(),
                "project.toml".to_string(),
            ],
            identity,
            b"template",
            None,
        );
        journal.sync_marker().expect("sync marker");
        let (owned, saw_owned) = parse_init_marker(
            &fs::read(cfg.join(INIT_IN_PROGRESS_FILE_NAME)).expect("read marker"),
            Path::new("marker"),
        )
        .expect("parse marker");
        assert!(saw_owned);
        assert_eq!(owned.len(), 1);
        assert_eq!(
            owned[0].rel,
            [
                CONFIG_DIR_NAME.to_string(),
                "config".to_string(),
                "project.toml".to_string()
            ]
        );
        assert_eq!(owned[0].identity, identity);
        assert_eq!(owned[0].sha256, sha256_hex(b"template"));
        revalidate_after_copy(&repo, &journal).expect("still as copied");

        // Another writer replaces the published template, same bytes, new identity: the
        // staging identity recorded above rejects it, and a rollback leaves it in place.
        fs::write(cfg.join("config/staging.toml"), b"template").expect("write replacement");
        fs::rename(
            cfg.join("config/staging.toml"),
            cfg.join("config/project.toml"),
        )
        .expect("replace template");
        let err = revalidate_after_copy(&repo, &journal).expect_err("replaced template");
        assert!(err.to_string().contains("was replaced"), "{err}");
        let problems = journal.roll_back();
        assert!(
            problems
                .iter()
                .any(|problem| problem.contains("project.toml")),
            "{problems:?}"
        );
        assert_eq!(
            fs::read(cfg.join("config/project.toml")).expect("read replacement"),
            b"template"
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn an_incomplete_rollback_keeps_the_marker_and_a_plain_retry_still_refuses() {
        let setup = |label: &str| {
            let base = journal_scratch(label);
            let cfg = base.join(CONFIG_DIR_NAME);
            fs::create_dir_all(cfg.join("config")).expect("mkdir");
            fs::write(cfg.join("config/project.toml"), b"template").expect("write template");
            let marker_bytes = render_init_marker("v2.0.0", &[]);
            fs::write(cfg.join(INIT_IN_PROGRESS_FILE_NAME), &marker_bytes).expect("write marker");
            let repo = Dir::open(&base).expect("open repo");
            let config = repo
                .open_dir(CONFIG_DIR_NAME)
                .expect("open config")
                .expect("config exists");
            let layer = config
                .open_dir("config")
                .expect("open layer")
                .expect("layer exists");
            let mut journal = InitJournal::new(repo.try_clone().expect("clone root"));
            journal.set_marker(
                vec![
                    CONFIG_DIR_NAME.to_string(),
                    INIT_IN_PROGRESS_FILE_NAME.to_string(),
                ],
                "v2.0.0".to_string(),
                config.try_clone().expect("clone config"),
                marker_bytes,
                None,
                identity_of(&config, INIT_IN_PROGRESS_FILE_NAME),
            );
            journal.record(
                &[
                    CONFIG_DIR_NAME.to_string(),
                    "config".to_string(),
                    "project.toml".to_string(),
                ],
                identity_of(&layer, "project.toml"),
                b"template",
                None,
            );
            (base, cfg, repo, journal)
        };

        // The template cannot be rolled back (another writer changed it): the marker stays,
        // so the leftover templates are never silently preserved by a plain retry.
        let (base, cfg, repo, journal) = setup("incomplete-rollback-marker");
        fs::write(cfg.join("config/project.toml"), b"theirs").expect("another writer");
        let problems = journal.roll_back();
        assert!(
            !problems.is_empty(),
            "the changed template was not reported"
        );
        assert!(
            cfg.join(INIT_IN_PROGRESS_FILE_NAME).exists(),
            "an incomplete rollback removed the recovery marker: {problems:?}"
        );
        let err = refuse_incomplete_init(&repo, false).expect_err("plain retry refused");
        assert!(err.to_string().contains("did not finish"), "{err}");
        refuse_incomplete_init(&repo, true).expect("forced recovery proceeds");
        fs::remove_dir_all(&base).expect("cleanup");

        // A complete rollback takes the marker back with the templates.
        let (base, cfg, repo, journal) = setup("complete-rollback-marker");
        let problems = journal.roll_back();
        assert!(problems.is_empty(), "{problems:?}");
        assert!(!cfg.join("config/project.toml").exists());
        assert!(!cfg.join(INIT_IN_PROGRESS_FILE_NAME).exists());
        refuse_incomplete_init(&repo, false).expect("no marker, no refusal");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_completed_init_survives_a_closed_stderr_while_its_marker_is_cleared() {
        struct ClosedStderr;
        impl Write for ClosedStderr {
            fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            }
        }

        let base = journal_scratch("closed-stderr-after-pin");
        let cfg = base.join(CONFIG_DIR_NAME);
        fs::create_dir_all(cfg.join("config")).expect("mkdir");
        fs::write(cfg.join("config/project.toml"), b"template").expect("write template");
        let marker_bytes = render_init_marker("v2.0.0", &[]);
        fs::write(cfg.join(INIT_IN_PROGRESS_FILE_NAME), &marker_bytes).expect("write marker");
        let repo = Dir::open(&base).expect("open repo");
        let config = repo
            .open_dir(CONFIG_DIR_NAME)
            .expect("open config")
            .expect("config exists");
        let layer = config
            .open_dir("config")
            .expect("open layer")
            .expect("layer exists");
        let mut journal = InitJournal::new(repo.try_clone().expect("clone root"));
        journal.set_marker(
            vec![
                CONFIG_DIR_NAME.to_string(),
                INIT_IN_PROGRESS_FILE_NAME.to_string(),
            ],
            "v2.0.0".to_string(),
            config.try_clone().expect("clone config"),
            marker_bytes,
            None,
            identity_of(&config, INIT_IN_PROGRESS_FILE_NAME),
        );
        journal.record(
            &[
                CONFIG_DIR_NAME.to_string(),
                "config".to_string(),
                "project.toml".to_string(),
            ],
            identity_of(&layer, "project.toml"),
            b"template",
            None,
        );
        // The pin is published: disarm first, as `cmd_init` does, then clear the marker.
        // The marker was replaced meanwhile, so clearing reports a problem, and reporting
        // it to a closed stderr neither panics nor undoes the copied template.
        fs::write(
            cfg.join(INIT_IN_PROGRESS_FILE_NAME),
            b"someone else's marker",
        )
        .expect("replace marker");
        journal.commit();
        let problems = journal.clear_marker();
        assert!(!problems.is_empty(), "the replaced marker was not reported");
        write_marker_problems(&mut ClosedStderr, &problems);
        drop(journal);
        assert_eq!(
            fs::read(cfg.join("config/project.toml")).expect("template kept"),
            b"template"
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn forced_recovery_removes_a_retired_owned_template_listed_in_the_marker() {
        let retired_rel = vec![
            CONFIG_DIR_NAME.to_string(),
            "config".to_string(),
            "retired.toml".to_string(),
        ];
        let kept_rel = vec![
            CONFIG_DIR_NAME.to_string(),
            "config".to_string(),
            "project.toml".to_string(),
        ];
        let new_files: HashSet<Vec<String>> = [kept_rel.clone()].into_iter().collect();

        // Still exactly the interrupted run's file: removed, and a rollback puts it back.
        let base = journal_scratch("retired-owned-removal");
        let cfg = base.join(CONFIG_DIR_NAME);
        fs::create_dir_all(cfg.join("config")).expect("mkdir");
        fs::write(cfg.join("config/retired.toml"), b"retired").expect("write retired");
        fs::write(cfg.join("config/project.toml"), b"v2").expect("write kept");
        let repo = Dir::open(&base).expect("open repo");
        let layer = repo
            .walk(&[CONFIG_DIR_NAME, "config"])
            .expect("walk")
            .expect("layer exists");
        let previous = PreviousMarker {
            owned: vec![OwnedMarkerFile {
                rel: retired_rel.clone(),
                identity: identity_of(&layer, "retired.toml"),
                sha256: sha256_hex(b"retired"),
            }],
            legacy: false,
        };
        let mut journal = InitJournal::new(repo.try_clone().expect("clone root"));
        remove_retired_owned_files(&repo, &previous, &new_files, &mut journal)
            .expect("remove retired");
        assert!(!cfg.join("config/retired.toml").exists());
        assert_eq!(
            fs::read(cfg.join("config/project.toml")).expect("kept stays"),
            b"v2"
        );
        journal.commit();
        drop(journal);
        fs::remove_dir_all(&base).expect("cleanup");

        // Changed since that run wrote it: recovery refuses and the file is left as it is.
        let base = journal_scratch("retired-owned-changed");
        let cfg = base.join(CONFIG_DIR_NAME);
        fs::create_dir_all(cfg.join("config")).expect("mkdir");
        fs::write(cfg.join("config/retired.toml"), b"retired").expect("write retired");
        fs::write(cfg.join("config/project.toml"), b"v2").expect("write kept");
        let repo = Dir::open(&base).expect("open repo");
        let layer = repo
            .walk(&[CONFIG_DIR_NAME, "config"])
            .expect("walk")
            .expect("layer exists");
        let previous = PreviousMarker {
            owned: vec![OwnedMarkerFile {
                rel: retired_rel,
                identity: identity_of(&layer, "retired.toml"),
                sha256: sha256_hex(b"retired"),
            }],
            legacy: false,
        };
        fs::write(cfg.join("config/retired.toml"), b"edited").expect("edit retired");
        let mut journal = InitJournal::new(repo.try_clone().expect("clone root"));
        let err = remove_retired_owned_files(&repo, &previous, &new_files, &mut journal)
            .expect_err("a changed retired file");
        assert!(err.to_string().contains("refusing recovery"), "{err}");
        assert_eq!(
            fs::read(cfg.join("config/retired.toml")).expect("left as it is"),
            b"edited"
        );
        journal.commit();
        drop(journal);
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
            publish_template(&dst, "project.toml", &mut &b"template"[..], false)
                .expect("kept as found")
                .is_none()
        );
        assert_eq!(
            fs::read_to_string(base.join("project.toml")).expect("read"),
            "the editor's"
        );
        fs::create_dir(base.join("taken-dir")).expect("mkdir");
        let err = publish_template(&dst, "taken-dir", &mut &b"template"[..], false)
            .expect_err("not a regular file");
        assert!(matches!(err, HachiError::AlreadyExists(_)), "{err}");
        assert!(
            publish_template(&dst, "new.toml", &mut &b"template"[..], false)
                .expect("new")
                .is_some()
        );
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
            publish_template(&dst, "project.toml", &mut &b"template"[..], true)
                .expect("forced")
                .is_some()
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
