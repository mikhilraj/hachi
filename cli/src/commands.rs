use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::cache::{
    ensure_cached, pinned_commit_id, resolve_stack, resolved_from_cached, working_tree_sha256,
};
use crate::casefold::{case_fold, name_key as template_name_key};
use crate::dir::{Dir, EntryIdentity, EntryKind};
use crate::error::{HachiError, Result};
use crate::gates::{GateOutput, run_check_config, run_repo_script};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::pin::{
    DEFAULT_STACK_REPO, ENV_LOCAL_PATH, HachiPin, MANIFEST_FILE_NAME, Publication, absolutize_path,
    config_dir_name, create_manifest_in, discover_repo_root, local_path_override, normalize_sha256,
    publish_in, read_manifest_at, read_manifest_document_at, read_text_capped, redact_repo_url,
    stack_version_in_dir, temp_name, validate_repo_url, validate_version_ref, write_manifest_in,
    write_manifest_preserving_in,
};

/// Safety cap when reading a stack's `STACK.md` for upgrade notes.
const MAX_STACK_MD_BYTES: u64 = 2 * 1024 * 1024;

/// Marker written inside the config directory before the first template of an `init` and
/// removed only after its pin is published. Its presence without a completed pin means an
/// earlier `init` ended (for example on a termination signal, which runs no rollback) with
/// templates that may be partial, so a later plain `init` must not preserve them silently.
const INIT_IN_PROGRESS_FILE_NAME: &str = ".hachi-init-incomplete";

/// Default pinned tag written by `hachi init` when `--version` is not supplied.
pub fn default_init_version() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}

/// Initialize `hachi.toml` and starter `config/` + `product/` templates.
///
/// The templates are read from the stack through directory handles (for a cached pin, the very
/// tree whose digest the pin records), each file from a descriptor verified to be a regular
/// file, never by path. The destination is written the same way: the repository directory is
/// opened once, and every directory below it is opened (or created) relative to its held parent,
/// with every file created and renamed into place relative to its held directory (see
/// [`publish_in`]).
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
    let config_name = config_dir_name(&repo_root);
    let manifest_shown = repo_root.join(config_name).join(MANIFEST_FILE_NAME);

    // A symlink or other non-regular entry at the manifest path is refused even with `--force`.
    // This early check only avoids a needless fetch; it is repeated under the init lock below.
    if fs::symlink_metadata(&repo_root).is_ok() {
        let repo = Dir::open(&repo_root)?;
        if manifest_exists_for_init(&repo, config_name, force)? && !force {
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
    if config_name != config_dir_name(&repo_root) {
        return Err(HachiError::InvalidManifest(
            "configuration directory changed during init".into(),
        ));
    }
    if manifest_exists_for_init(&repo, config_name, force)? && !force {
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
        let config = destination_dir(&repo, config_name, TemplatePass::Preflight)?;
        let dst = match &config {
            Some(config) => destination_dir(&config.dir, layer, TemplatePass::Preflight)?,
            None => None,
        };
        preflight_template_dir(entries, dst.as_ref().map(|found| &found.dir), force)?;
    }
    let mut copied_files = 0usize;
    let mut skipped_files = 0usize;
    let mut journal = InitJournal::new(repo.try_clone()?);
    let copied = (|| -> Result<()> {
        let config_found =
            destination_dir(&repo, config_name, TemplatePass::Copy)?.ok_or_else(|| {
                HachiError::NotFound(format!(
                    "{} disappeared while `hachi init` wrote into it",
                    repo_root.join(config_name).display()
                ))
            })?;
        let config_created = config_found.created;
        let config = config_found.dir;
        let config_rel = vec![config_name.to_string()];
        if config_created {
            journal.record_created_dir(&config_rel, &config)?;
        } else {
            journal.record_dir(&config_rel, &config)?;
        }
        // Carry all earlier ownership records forward before making any new writes.
        write_init_marker(&config, &pin.version, force, &mut journal)?;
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
            let mut layer_rel = vec![config_name.to_string(), (*layer).to_string()];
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
        remove_retired_owned_files(&mut journal)?;
        // Publish through a fresh look at the destination, and only while every directory and
        // template file this run wrote or preserved is still the one it is under: a layer (or
        // `config/project.toml`) replaced while the other layer copied must not receive this
        // pin beside files this run never put there.
        let current = revalidate_after_copy(&repo, &journal)?;
        publish_init_manifest(&current, &pin, force, journal.marker.as_mut())?;
        // The pin is published: nothing past this point may undo the templates. The journal
        // is disarmed first, before the marker is cleared or any warning is printed, so a
        // failure there (a closed stderr included) can never roll a completed init back.
        report_marker_problems(&journal.commit());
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

    // A closed output pipe must not turn a committed initialization into a failure.
    let mut stdout = io::stdout();
    let _ = writeln!(stdout, "Initialized {}", manifest_shown.display());
    let _ = writeln!(stdout, "  repo:    {}", redact_repo_url(&pin.repo));
    let _ = writeln!(stdout, "  version: {}", pin.version);
    if let Some(sha) = &pin.sha256 {
        let _ = writeln!(stdout, "  sha256:  {sha}");
    }
    let _ = writeln!(
        stdout,
        "  templates: {copied_files} file(s) copied, {skipped_files} existing file(s) preserved"
    );
    let _ = writeln!(stdout);
    let _ = writeln!(stdout, "Next steps:");
    let _ = writeln!(
        stdout,
        "  1. Run `hachi check --todo` and complete each onboarding step."
    );
    let _ = writeln!(
        stdout,
        "  2. Run `hachi boundaries`, `hachi module-files`, and `hachi rename --check`."
    );
    Ok(0)
}

/// Check an existing init destination, parsing it only when its contents must be preserved.
fn manifest_exists_for_init(repo: &Dir, config_name: &str, force: bool) -> Result<bool> {
    let Some(config) = repo.open_dir(config_name)? else {
        return Ok(false);
    };
    if !force {
        return Ok(read_manifest_at(&config, MANIFEST_FILE_NAME)?.is_some());
    }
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
    let Some(config) = repo.open_dir(config_dir_name(repo.path()))? else {
        return Ok(());
    };
    let path = config.path().join(INIT_IN_PROGRESS_FILE_NAME);
    match config.kind(INIT_IN_PROGRESS_FILE_NAME)? {
        None => Ok(()),
        Some(EntryKind::File) if force => Ok(()),
        Some(EntryKind::File) => Err(HachiError::InvalidManifest(format!(
            "a previous `hachi init` did not finish ({} is present). Review the incomplete templates and rerun `hachi init --force` to overwrite them",
            path.display()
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

/// One possible publication. If a replacement is interrupted, either the old or the new
/// identity can still be at the same path. Keep both until the pin is published.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnedMarkerFile {
    rel: Vec<String>,
    identity: EntryIdentity,
    sha256: String,
    /// A backup and its destination share the same parent. Preserve the actual
    /// directory entry spelling, which can differ from the incoming template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restore_as: Option<String>,
    /// A holding name that can be retired without restoring an original.
    /// Older markers used the same names for both kinds of file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    retired: bool,
    /// The backup immediately preceding this publication, until rollback
    /// withdraws the destination claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replaces: Option<String>,
}

impl OwnedMarkerFile {
    fn retire_backup(&mut self) {
        if self.restore_as.take().is_some() {
            self.retired = true;
        }
    }
}

fn is_retired_name(name: &str) -> bool {
    crate::pin::is_init_artifact(name)
        && case_fold(&name.to_uppercase()).starts_with(".hachi-retired-")
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InitMarker {
    version: String,
    owned: Vec<OwnedMarkerFile>,
    /// Identifies publication if interrupted between the pin rename and cleanup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pin: Option<EntryIdentity>,
    /// Durable before the first backup unlink. A later pin save is immaterial.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    committed: bool,
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl InitMarker {
    fn has_backups(&self) -> bool {
        self.owned.iter().any(|file| file.restore_as.is_some())
    }

    /// A publication intent stores destination and staging records consecutively.
    /// If the staged inode is still there, drop just its prospective destination
    /// before persisting the retry marker. The staged file may move during cleanup.
    fn resolve_staged_intents(&mut self, root: &Dir) -> Result<()> {
        let mut records = std::mem::take(&mut self.owned).into_iter().peekable();
        while let Some(dest) = records.next() {
            let parent = &dest.rel[..dest.rel.len() - 1];
            if dest.restore_as.is_none()
                && let Some(staged) = records.peek()
                && staged.identity == dest.identity
                && staged.sha256 == dest.sha256
                && let Some(parts) = staged.rel.strip_prefix(parent)
                && crate::pin::is_staging_path(parts)
                && let Some((name, dirs)) = staged.rel.split_last()
                && let Some(dir) = open_rel_dir(root, dirs)?
                && file_matches(&dir, name, staged.identity, &staged.sha256)?
            {
                continue;
            }
            self.owned.push(dest);
        }
        Ok(())
    }

    fn persist(&self, dir: &Dir, replace: bool) -> Result<(Vec<u8>, EntryIdentity)> {
        let bytes = serde_json::to_vec(self).map_err(|err| {
            HachiError::InvalidManifest(format!("cannot encode the initialization marker: {err}"))
        })?;
        let identity = publish_in(
            dir,
            INIT_IN_PROGRESS_FILE_NAME,
            &mut bytes.as_slice(),
            replace,
            Publication::Durable,
        )?;
        Ok((bytes, identity))
    }
}

/// Older versions wrote a version header followed by zero or more space-delimited records.
/// A version alone grants no ownership. Never infer any records from directory contents.
fn parse_legacy_marker(text: &str) -> Option<InitMarker> {
    let mut lines = text.split_terminator('\n');
    let version = lines
        .next()?
        .strip_prefix("version = \"")?
        .strip_suffix('"')?;
    let mut owned = Vec::new();
    for line in lines {
        let mut fields = line.strip_prefix("owned ")?.splitn(4, ' ');
        let volume = fields.next()?.parse().ok()?;
        let index = fields.next()?.parse().ok()?;
        let sha256 = fields.next()?.to_string();
        let rel = fields.next()?.split('/').map(str::to_string).collect();
        owned.push(OwnedMarkerFile {
            rel,
            identity: EntryIdentity::new(volume, index),
            sha256,
            restore_as: None,
            retired: false,
            replaces: None,
        });
    }
    Some(InitMarker {
        version: version.to_string(),
        owned,
        pin: None,
        committed: false,
    })
}

fn parse_init_marker(bytes: &[u8], path: &Path) -> Result<InitMarker> {
    let malformed = || {
        HachiError::InvalidManifest(format!(
            "refusing recovery: invalid initialization marker {}. Inspect the templates and move the marker aside before rerunning `hachi init --force`",
            path.display()
        ))
    };
    let mut marker: InitMarker = if bytes.starts_with(b"version = ") {
        parse_legacy_marker(std::str::from_utf8(bytes).map_err(|_| malformed())?)
            .ok_or_else(malformed)?
    } else {
        // Serde also accepts structs as positional sequences. Only named fields can
        // confer ownership, including inside each record and its file identity.
        let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| malformed())?;
        if value.get("pin").is_some_and(|pin| !pin.is_object()) {
            return Err(malformed());
        }
        let owned = value
            .as_object()
            .and_then(|marker| marker.get("owned"))
            .and_then(serde_json::Value::as_array)
            .ok_or_else(malformed)?;
        for record in owned {
            if !record
                .as_object()
                .and_then(|file| file.get("identity"))
                .is_some_and(serde_json::Value::is_object)
                || ["restore_as", "replaces"]
                    .iter()
                    .any(|key| record.get(key).is_some_and(|value| !value.is_string()))
            {
                return Err(malformed());
            }
        }
        // Deserialize the original bytes so duplicate keys are still rejected.
        drop(value);
        serde_json::from_slice(bytes).map_err(|_| malformed())?
    };
    validate_version_ref(&marker.version).map_err(|_| malformed())?;
    if marker.committed && marker.pin.is_none() {
        return Err(malformed());
    }
    for file in &mut marker.owned {
        let rel = &file.rel;
        if rel.len() < 3
            || path.parent().and_then(Path::file_name) != Some(rel[0].as_ref())
            || !crate::pin::is_config_dir_name(&rel[0])
            || !matches!(rel[1].as_str(), "config" | "product")
            || rel
                .iter()
                .any(|part| crate::dir::component_problem(part).is_some())
            || file.sha256.len() != 64
            || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(malformed());
        }
        file.sha256.make_ascii_lowercase();
        let backup = rel.last().expect("validated path");
        if let Some(name) = &file.restore_as {
            if file.retired
                || !backup.starts_with(".hachi-retired-")
                || !crate::pin::is_init_artifact(backup)
                || crate::dir::component_problem(name).is_some()
                || template_name_key(name) == template_name_key(backup)
                || file.replaces.is_some()
            {
                return Err(malformed());
            }
        } else if file.retired != is_retired_name(backup) {
            if file.retired {
                return Err(malformed());
            }
            return Err(HachiError::InvalidManifest(format!(
                "refusing recovery: invalid initialization marker {}. The backup {} has no restore destination and may be the only copy of an original file. Inspect the backup and marker before retrying",
                path.display(),
                rel.join("/")
            )));
        }
    }
    for (index, file) in marker.owned.iter().enumerate() {
        if let Some(backup) = &file.replaces {
            let Some(previous) = marker.owned[..index].last() else {
                return Err(malformed());
            };
            let (name, parent) = file.rel.split_last().expect("validated path");
            if previous.rel.split_last() != Some((backup, parent))
                || previous.restore_as.as_deref().map(template_name_key)
                    != Some(template_name_key(name))
            {
                return Err(malformed());
            }
        }
    }
    Ok(marker)
}

/// Start a new marker without dropping any uncommitted ownership. Keep the previous
/// records separately so a complete rollback can restore just those records.
fn write_init_marker(
    config: &Dir,
    version: &str,
    force: bool,
    journal: &mut InitJournal,
) -> Result<()> {
    let path = config.path().join(INIT_IN_PROGRESS_FILE_NAME);
    let previous = match config.kind(INIT_IN_PROGRESS_FILE_NAME)? {
        None => None,
        Some(EntryKind::File) if force => {
            let (file, len) = config
                .open_file(INIT_IN_PROGRESS_FILE_NAME)?
                .ok_or_else(|| {
                    HachiError::NotFound(format!(
                        "{} disappeared while `hachi init` read it",
                        path.display()
                    ))
                })?;
            let identity =
                crate::dir::file_identity(&file).map_err(|e| HachiError::io(&path, e))?;
            let bytes = read_exact_to_end(file, len, &path)?;
            let mut marker = parse_init_marker(&bytes, &path)?;
            marker.resolve_staged_intents(&journal.root)?;
            // Finish the interrupted run before taking ownership for this one.
            // A recovery failure must leave its latest marker in place.
            let mut recovery = InitJournal::new(journal.root.try_clone()?);
            recovery.armed = false;
            recovery.marker = Some(JournalMarker {
                data: marker,
                dir: config.try_clone()?,
                written: bytes,
                previous: None,
                identity,
            });
            recovery.restore_originals()?;
            Some(recovery.marker.take().expect("recovery marker").data)
        }
        Some(EntryKind::File) => {
            return Err(HachiError::InvalidManifest(format!(
                "a previous `hachi init` did not finish ({} is present). Rerun `hachi init --force` to overwrite its templates",
                path.display()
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
    let dir = config.try_clone()?;
    let data = InitMarker {
        version: version.to_string(),
        pin: None,
        committed: false,
        owned: previous
            .as_ref()
            .map(|marker| marker.owned.clone())
            .unwrap_or_default(),
    };
    let (written, identity) = data.persist(&dir, previous.is_some())?;
    journal.marker = Some(JournalMarker {
        data,
        dir,
        written,
        previous,
        identity,
    });
    Ok(())
}

/// Resolve the spelling of a file already opened or statted by `name`. An exact entry
/// always wins, even when a second, separately named hard link has the same identity.
/// Only accept a different spelling when the directory and both lookups agree.
fn stored_file_name(dir: &Dir, name: &str, identity: EntryIdentity) -> Result<String> {
    let mut exact = false;
    let mut alternatives = Vec::new();
    let folded = template_name_key(name);
    dir.for_each_entry(&mut |raw| {
        if raw == name {
            exact = true;
        } else if !exact
            && let Ok(other) = raw.into_string()
            && template_name_key(&other) == folded
        {
            alternatives.push(other);
        }
        Ok(())
    })?;
    // If the requested entry vanished during the scan, a remaining hard link
    // must never be mistaken for its spelling.
    if dir.file_identity(name)? != Some(identity) {
        return Err(template_changed(&dir.path().join(name)));
    }
    if exact {
        return Ok(name.to_string());
    }
    if identity == EntryIdentity::new(0, 0) {
        return Err(template_changed(&dir.path().join(name)));
    }
    let mut matched = None;
    for other in alternatives {
        if dir.kind(&other)? != Some(EntryKind::File)
            || dir.file_identity(&other)? != Some(identity)
        {
            continue;
        }
        if matched.is_some() {
            return Err(HachiError::InvalidManifest(format!(
                "ambiguous template spelling for {}",
                dir.path().join(name).display()
            )));
        }
        matched = Some(other);
    }
    matched.ok_or_else(|| template_changed(&dir.path().join(name)))
}

/// A marker path identifies a directory entry, not all links to the same inode.
fn template_entry(root: &Dir, rel: &[String]) -> Result<Option<(EntryIdentity, String)>> {
    let (name, parent_rel) = rel.split_last().expect("validated template path");
    let Some(parent) = open_rel_dir(root, parent_rel)? else {
        return Ok(None);
    };
    let Some(stored) = existing_template_name(&parent, name)? else {
        return Ok(None);
    };
    Ok(Some((parent.identity()?, stored)))
}

fn existing_template_name(parent: &Dir, name: &str) -> Result<Option<String>> {
    if parent.kind(name)?.is_none() {
        return Ok(None);
    }
    let identity = parent.file_identity(name)?.ok_or_else(|| {
        HachiError::InvalidManifest(format!(
            "refusing recovery: {} is no longer a regular file",
            parent.path().join(name).display()
        ))
    })?;
    stored_file_name(parent, name, identity).map(Some)
}

/// Group all possible publications by the live entry before moving any file. Two
/// interrupted writes can leave competing spellings in either order in the marker.
fn remove_retired_owned_files(journal: &mut InitJournal) -> Result<()> {
    let marker = journal
        .marker
        .as_ref()
        .expect("marker installed before copying");
    let Some(previous) = &marker.previous else {
        return Ok(());
    };
    let incoming: HashSet<_> = journal
        .destinations()
        .map(|(rel, _)| {
            let (name, parent) = rel.split_last().expect("template path");
            (journal.dirs[parent], name.clone())
        })
        .collect();
    // Use one relative path per parent, including when directory names changed case.
    let mut parents = HashMap::new();
    let mut retired = BTreeMap::<_, Vec<_>>::new();
    for owned in &previous.owned {
        let Some(entry) = template_entry(&journal.root, &owned.rel)? else {
            continue;
        };
        if incoming.contains(&entry) {
            continue;
        }
        let (parent, name) = entry;
        let parent_rel = parents.entry(parent).or_insert_with(|| {
            let rel = &owned.rel[..owned.rel.len() - 1];
            journal.dirs.entry(rel.to_vec()).or_insert(parent);
            rel
        });
        let mut rel = parent_rel.to_vec();
        rel.push(name);
        retired
            .entry(rel)
            .or_default()
            .push((owned.identity, owned.sha256.clone()));
    }
    for (rel, candidates) in retired {
        remove_owned_file(journal, rel, &candidates)?;
    }
    Ok(())
}

/// Capture the original inode until commit. Record the holding name too, so a second
/// interruption cannot strand a retired file between its rename and the pin publication.
fn remove_owned_file(
    journal: &mut InitJournal,
    rel: Vec<String>,
    candidates: &[(EntryIdentity, String)],
) -> Result<()> {
    let path = rel_path(&journal.root, &rel);
    let refuse = || {
        HachiError::InvalidManifest(format!(
            "refusing recovery: {} was changed after the interrupted `hachi init` wrote it. Move it aside before rerunning `hachi init --force`",
            path.display()
        ))
    };
    let (name, parent_rel) = rel.split_last().expect("validated template path");
    let parent = reopen_recorded_dir(&journal.root, &journal.dirs, parent_rel)?;
    if parent.kind(name)?.is_none() {
        return Ok(());
    }
    let identity = parent.file_identity(name)?.ok_or_else(refuse)?;
    if !candidates.iter().any(|(id, _)| *id == identity) {
        return Err(refuse());
    }
    let sha256 = file_digest(&parent, name, identity)?.ok_or_else(refuse)?;
    if !candidates
        .iter()
        .any(|(id, digest)| *id == identity && *digest == sha256)
    {
        return Err(refuse());
    }
    let capture = temp_name("retired");
    let mut captured_rel = parent_rel.to_vec();
    captured_rel.push(capture.clone());
    journal.record_intent(&captured_rel, identity, &sha256, &[])?;
    parent.rename_new(name, &parent, &capture)?;
    // A concurrent save may have won the race to the original name. Return whatever
    // was actually captured before refusing recovery, without clobbering a later save.
    let verified = file_matches(&parent, &capture, identity, &sha256);
    if !matches!(verified, Ok(true)) && restore_captured(&parent, &capture, name).is_ok() {
        return Err(verified.err().unwrap_or_else(refuse));
    }
    journal.removed.push(HeldFile {
        captured_rel,
        name: name.clone(),
        identity,
        sha256,
    });
    if !verified? {
        return Err(refuse());
    }
    Ok(())
}

/// Disclose marker-cleanup problems on stderr after a completed init (see
/// [`InitJournal::commit`]).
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

/// The current config directory to publish the pin into, after checking that every
/// destination directory and every written or preserved template file `journal` recorded is
/// still, by identity, the entry this run used. A directory or file replaced or removed while
/// another layer copied fails here, before anything is published.
fn revalidate_after_copy(repo: &Dir, journal: &InitJournal) -> Result<Dir> {
    let config_name = journal.config_name();
    let shown = repo.path().join(config_name);
    let current = repo.open_dir(config_name)?.ok_or_else(|| {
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
    revalidate_directories(repo, &journal.dirs)?;
    for (rel, expected) in journal.destinations() {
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

fn revalidate_directories(repo: &Dir, dirs: &HashMap<Vec<String>, EntryIdentity>) -> Result<()> {
    let mut dir_rels: Vec<&Vec<String>> = dirs.keys().collect();
    dir_rels.sort();
    for rel in dir_rels {
        reopen_recorded_dir(repo, dirs, rel)?;
    }
    Ok(())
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
fn publish_init_manifest(
    config: &Dir,
    pin: &HachiPin,
    force: bool,
    marker: Option<&mut JournalMarker>,
) -> Result<()> {
    if force {
        if let Some(marker) = marker.filter(|m| m.data.has_backups()) {
            // A stop after the pin rename but before cleanup must never undo a
            // committed replacement, even when reinitializing the same version.
            return write_manifest_in(
                config,
                MANIFEST_FILE_NAME,
                pin,
                Publication::Journaled(&mut |identity, _| {
                    marker.data.pin = Some(identity);
                    marker.save()
                }),
            );
        }
        return write_manifest_in(config, MANIFEST_FILE_NAME, pin, Publication::Normal);
    }
    create_manifest_in(config, MANIFEST_FILE_NAME, pin).map_err(|err| match err {
        HachiError::AlreadyExists(_) => HachiError::AlreadyExists(format!(
            "{} appeared while `hachi init` ran and is kept as it is; pass --force to overwrite it",
            config.path().join(MANIFEST_FILE_NAME).display()
        )),
        other => other,
    })
}

/// Run the ownership write on the staged descriptor's identity before either rename.
/// A regular file that wins a create-only race is preserved.
fn publish_template(
    dst: &Dir,
    name: &str,
    source: &mut dyn Read,
    force: bool,
    record: &mut dyn FnMut(EntryIdentity, &[&str]) -> Result<()>,
) -> Result<Option<EntryIdentity>> {
    match publish_in(dst, name, source, force, Publication::Journaled(record)) {
        Ok(identity) => Ok(Some(identity)),
        Err(HachiError::AlreadyExists(_)) if !force && dst.kind(name)? == Some(EntryKind::File) => {
            Ok(None)
        }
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
/// file, `.hachi-init.lock`, is created in the destination and locked.
fn lock_init_destination(repo: &Dir, repo_root: &Path) -> Result<InitLock> {
    #[cfg(unix)]
    {
        let _ = repo_root;
        repo.lock_exclusive()
    }
    #[cfg(not(unix))]
    {
        let _ = repo;
        let config_name = config_dir_name(repo_root);
        let cfg_dir = crate::pin::confine_repo_subpath(repo_root, &[config_name])?;
        fs::create_dir_all(&cfg_dir).map_err(|e| HachiError::io(&cfg_dir, e))?;
        let lock_path =
            crate::pin::confine_repo_subpath(repo_root, &[config_name, INIT_LOCK_FILE_NAME])?;
        crate::cache::lock_file_exclusive(&lock_path)
    }
}

/// Display the same local policy or findings that the MCP tool returns.
pub fn cmd_check_commits(
    repo: &Path,
    guidelines: bool,
    message: Option<&str>,
    base: Option<&str>,
    count: u64,
    format: &str,
) -> Result<i32> {
    let root = discover_repo_root(repo)?;
    let result = crate::commits::check(&root, guidelines, message, base, count)?;
    write_output(&mut io::stdout().lock(), "stdout", |out| {
        if format == "json" {
            writeln!(out, "{result}")?;
        } else if guidelines {
            let rules = &result["guidelines"];
            writeln!(out, "Conventional Commits")?;
            for (key, value) in rules.as_object().unwrap() {
                if let Some(text) = value.as_str() {
                    writeln!(out, "{key} = {text}")?;
                } else {
                    writeln!(out, "{key} = {value}")?;
                }
            }
        } else {
            let violations = result["violations"].as_array().unwrap();
            for v in violations {
                writeln!(
                    out,
                    "{}  {}",
                    v["commit"].as_str().unwrap_or("message"),
                    v["message"].as_str().unwrap()
                )?;
            }
            writeln!(
                out,
                "Checked {} commit messages, {} violations",
                result["checked"],
                violations.len()
            )?;
        }
        Ok(())
    })?;
    Ok(i32::from(result["valid"] == false))
}

/// Export a product tree, or print the same report without publishing it.
pub fn cmd_export(options: crate::export::Export) -> Result<i32> {
    let report = options.run()?;
    writeln!(io::stdout().lock(), "{report}").map_err(|e| HachiError::io("stdout", e))?;
    Ok(0)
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
        write_fetch_root(&mut io::stdout().lock(), &resolved.stack_root)?;
        return Ok(0);
    }

    let sha = match &resolved.sha256 {
        Some(existing) => existing.clone(),
        None => working_tree_sha256(&resolved.stack_dir)?,
    };

    let output = if print_sha256 {
        sha
    } else {
        format!(
            "Stack ready ({:?}):\n  version: {}\n  root:    {}\n  sha256:  {sha}",
            resolved.mode,
            resolved.version,
            resolved.stack_root.display()
        )
    };
    write_fetch_line(&mut io::stdout().lock(), output.as_bytes())?;
    Ok(0)
}

fn write_fetch_root(out: &mut dyn Write, path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        write_fetch_line(out, path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    write_fetch_line(out, path.to_string_lossy().as_bytes())
}

fn write_fetch_line(out: &mut dyn Write, bytes: &[u8]) -> Result<()> {
    write_output(out, "stdout", |out| {
        out.write_all(bytes)?;
        out.write_all(b"\n")
    })
}

fn write_output(
    out: &mut dyn Write,
    stream: &str,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> Result<()> {
    match write(out).and_then(|()| out.flush()) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(err) => Err(HachiError::io(stream, err)),
    }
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
    emit_gate_output(&out)
}

/// Run `repo-scripts/check_boundaries.sh` with `HACHI_STACK_ROOT`.
pub fn cmd_boundaries(repo_dir: &Path, offline: bool) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let out = run_repo_script(&resolved, "boundaries", "check_boundaries.sh", &[])?;
    emit_gate_output(&out)
}

/// Run `repo-scripts/check_module_files.sh` with `HACHI_STACK_ROOT`.
pub fn cmd_module_files(repo_dir: &Path, offline: bool) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let out = run_repo_script(&resolved, "module-files", "check_module_files.sh", &[])?;
    emit_gate_output(&out)
}

/// Run `repo-scripts/rename.sh` (with optional `--check`) and `HACHI_STACK_ROOT`.
pub fn cmd_rename(repo_dir: &Path, check: bool, offline: bool) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let args: &[&str] = if check { &["--check"] } else { &[] };
    let gate = if check { "rename-check" } else { "rename" };
    let out = run_repo_script(&resolved, gate, "rename.sh", args)?;
    emit_gate_output(&out)
}

/// Upgrade `hachi.toml` to `target_version`, print upgrade notes, and run `--todo`.
///
/// The manifest is read and rewritten through the repository's config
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
    let config_name = config_dir_name(&repo_root);
    let manifest_shown = repo_root.join(config_name).join(MANIFEST_FILE_NAME);
    let not_found = || {
        HachiError::NotFound(format!(
            "cannot upgrade: {} does not exist (legacy subtree repos should migrate via `hachi init`)",
            manifest_shown.display()
        ))
    };
    let repo = Dir::open(&repo_root)?;
    let config = repo.open_dir(config_name)?.ok_or_else(not_found)?;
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
        // config directory kept its own pin.
        let current = repo.open_dir(config_name)?.ok_or_else(|| {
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

    // Keep running the requested check even if the reader stops during the upgrade notes.
    let mut stdout = io::stdout();
    let _ = writeln!(
        stdout,
        "Upgraded {} from {} to {}",
        manifest_shown.display(),
        old_pin.version,
        new_pin.version
    );
    if let Some(sha) = &new_pin.sha256 {
        let _ = writeln!(stdout, "  sha256: {sha}");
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
        let _ = writeln!(stdout);
        let _ = writeln!(
            stdout,
            "note: the stack version behind the previous pin '{}' could not be determined; {coverage}.",
            old_pin.version
        );
    }
    if !notes.is_empty() {
        let _ = writeln!(stdout);
        let _ = writeln!(
            stdout,
            "=== STACK.md upgrade notes ({from_label} -> {to_label}) ==="
        );
        for section in notes {
            let _ = writeln!(stdout);
            let _ = writeln!(stdout, "{section}");
        }
        let _ = writeln!(stdout);
        let _ = writeln!(stdout, "=== end upgrade notes ===");
    }

    if no_check {
        return Ok(0);
    }

    let _ = writeln!(stdout);
    // The verified entry's lease is kept until the check has run over it.
    let resolved = resolved_from_cached(&repo_root, &new_pin, cached, Some(Arc::new(config)))?;
    let out = run_check_config(&resolved, true, false, None, offline)?;
    emit_gate_output(&out)
}

/// The stack version `old_pin` resolved to, when it can be determined.
///
/// A strict release tag takes precedence because historical releases can share
/// a stale `STACK.md` header. For other pins consult the cache, fetching only
/// immutable commit IDs on a miss. A branch tip may have moved since last use.
fn previous_stack_version(old_pin: &HachiPin, offline: bool) -> Option<SemVer> {
    if let Some(version) = parse_release_tag(&old_pin.version) {
        return Some(version);
    }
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

fn emit_gate_output(out: &GateOutput) -> Result<i32> {
    // Still deliver the gate's diagnostics if stdout fails.
    let stdout = write_output(&mut io::stdout().lock(), "stdout", |stream| {
        stream.write_all(out.stdout.as_bytes())
    });
    write_output(&mut io::stderr().lock(), "stderr", |stderr| {
        stderr.write_all(out.stderr.as_bytes())?;
        if !out.stdout_truncated && !out.stderr_truncated {
            return Ok(());
        }
        if !out.stderr.is_empty() && !out.stderr.ends_with('\n') {
            writeln!(stderr)?;
        }
        let which = match (out.stdout_truncated, out.stderr_truncated) {
            (true, true) => "stdout and stderr",
            (true, false) => "stdout",
            (false, true) => "stderr",
            (false, false) => unreachable!(),
        };
        writeln!(
            stderr,
            "hachi: warning: gate '{}' {which} output exceeded capture limit and was truncated",
            out.gate
        )
    })?;
    stdout?;
    Ok(out.exit_code)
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
        sha256: String,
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
                let sha256 = sha256_hex(&bytes);
                entries.push(StagedTemplate::File {
                    name,
                    bytes,
                    sha256,
                });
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
fn copy_staged_template_dir(
    entries: &[StagedTemplate],
    dst: &Dir,
    rel: &mut Vec<String>,
    force: bool,
    journal: &mut InitJournal,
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
            StagedTemplate::File {
                name,
                bytes,
                sha256,
            } => {
                if !check_template_destination(dst, name, force)? {
                    record_preserved(dst, name, rel, journal)?;
                    *skipped += 1;
                    continue;
                }
                rel.push(name.clone());
                let replacing = force && dst.kind(name)? == Some(EntryKind::File);
                if replacing {
                    journal.hold_original(dst, rel)?;
                }
                let published = publish_template(
                    dst,
                    name,
                    &mut bytes.as_slice(),
                    replacing,
                    &mut |identity, staging| {
                        journal.record_intent(rel, identity, sha256, staging)?;
                        if let Some(held) = &journal.pending
                            && (dst.file_identity(held.capture())? != Some(held.identity)
                                || !file_matches(dst, name, held.identity, &held.sha256)?)
                        {
                            return Err(template_changed(&dst.path().join(name)));
                        }
                        Ok(())
                    },
                )?;
                if force && published.is_none() {
                    return Err(template_changed(&dst.path().join(name)));
                }
                if let Some(identity) = published {
                    let original = journal.pending.take();
                    journal.record(rel, identity, sha256.clone(), original);
                    if replacing {
                        journal.finish_replacement(dst, rel, identity, sha256)?;
                    }
                }
                rel.pop();
                if published.is_some() {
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
    journal: &mut InitJournal,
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
/// The root and marker directories are held open. Every other directory is recorded as its components
/// below that root plus its identity, in a hash map keyed by those components, and reopened
/// from the root only for the step that needs it: holding one descriptor per written directory
/// (and comparing each new one against all of them) failed a wide template tree under a small
/// descriptor limit. A journal that is dropped while still armed rolls itself back, so an
/// unwinding failure undoes the writes too; a completed `init` disarms it with
/// [`InitJournal::commit`].
struct InitJournal {
    root: Dir,
    armed: bool,
    /// Until the rename succeeds, undo only the extra link, never the destination.
    pending: Option<HeldFile>,
    files: Vec<JournalFile>,
    preserved: Vec<JournalPreserved>,
    /// Retired files of an interrupted run that this recovery removed, kept so a rollback
    /// can put them back.
    removed: Vec<HeldFile>,
    dirs: HashMap<Vec<String>, EntryIdentity>,
    created_dirs: Vec<JournalDirRecord>,
    created_dir_keys: HashSet<Vec<String>>,
    marker: Option<JournalMarker>,
}

struct JournalFile {
    rel: Vec<String>,
    sha256: String,
    /// The original inode (`None` when this run created the file).
    original: Option<HeldFile>,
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

struct HeldFile {
    captured_rel: Vec<String>,
    name: String,
    identity: EntryIdentity,
    sha256: String,
}

impl HeldFile {
    fn capture(&self) -> &str {
        self.captured_rel.last().expect("capture path")
    }

    /// Check the file that will occupy the destination at this step of rollback.
    /// A missing backup is safe only if the original is already in place.
    fn check_restore(
        &self,
        parent: &Dir,
        at: &str,
        publication: Option<&OwnedMarkerFile>,
    ) -> Result<Option<EntryIdentity>> {
        let conflict = || {
            HachiError::InvalidManifest(format!(
                "refusing recovery: cannot safely restore {} from {}. Inspect both files before retrying",
                parent.path().join(&self.name).display(),
                parent.path().join(self.capture()).display()
            ))
        };
        let current = parent.file_identity(at)?;
        if current.is_none() && parent.kind(at)?.is_some() {
            return Err(conflict());
        }
        if (current != Some(self.identity) || parent.kind(self.capture())?.is_some())
            && !file_matches(parent, self.capture(), self.identity, &self.sha256)?
        {
            return Err(conflict());
        }
        if let Some(identity) = current
            && identity != self.identity
        {
            let file = publication.ok_or_else(conflict)?;
            if identity != file.identity || !file_matches(parent, at, identity, &file.sha256)? {
                return Err(conflict());
            }
        }
        Ok(current)
    }

    fn restore(&self, parent: &Dir) -> Result<()> {
        if parent.file_identity(self.capture())? != Some(self.identity) {
            return Err(HachiError::InvalidManifest(format!(
                "{} disappeared or was replaced",
                parent.path().join(self.capture()).display()
            )));
        }
        restore_captured(parent, self.capture(), &self.name)
    }
}

struct JournalMarker {
    data: InitMarker,
    dir: Dir,
    written: Vec<u8>,
    previous: Option<InitMarker>,
    identity: EntryIdentity,
}

impl JournalMarker {
    fn save(&mut self) -> Result<()> {
        self.verify()?;
        (self.written, self.identity) = self.data.persist(&self.dir, true)?;
        Ok(())
    }

    /// The replacement is now at its recorded rollback name. Withdraw only its
    /// destination claim before putting a possibly unowned consumer file there.
    fn release_destination(&mut self, rel: &[String], identity: EntryIdentity) -> Result<()> {
        let index = self
            .data
            .owned
            .iter()
            .rposition(|entry| entry.rel == rel && entry.identity == identity)
            .expect("recorded publication");
        let entry = self.data.owned.remove(index);
        if let Err(err) = self.save() {
            self.data.owned.insert(index, entry);
            return Err(err);
        }
        Ok(())
    }

    fn verify(&self) -> Result<()> {
        if !file_matches(
            &self.dir,
            INIT_IN_PROGRESS_FILE_NAME,
            self.identity,
            &sha256_hex(&self.written),
        )? {
            return Err(HachiError::InvalidManifest(
                "the initialization marker was changed during initialization".into(),
            ));
        }
        Ok(())
    }
}

fn is_config_root(rel: &[String]) -> bool {
    matches!(rel, [name] if crate::pin::is_config_dir_name(name))
}

impl InitJournal {
    fn config_name(&self) -> &str {
        &self
            .dirs
            .keys()
            .find(|rel| is_config_root(rel))
            .expect("recorded config root")[0]
    }

    fn destinations(&self) -> impl Iterator<Item = (&Vec<String>, EntryIdentity)> {
        self.files
            .iter()
            .map(|file| (&file.rel, file.identity))
            .chain(self.preserved.iter().map(|file| (&file.rel, file.identity)))
    }

    /// Replay replacements in reverse order. Only the backup belongs to the
    /// journal; any older claim on the original name must stand on its own.
    fn restore_originals(&mut self) -> Result<()> {
        let marker = self.marker.as_ref().expect("recovery marker");
        marker.verify()?;
        let committed = marker.data.committed
            || (marker.data.pin.is_some()
                && marker.data.pin == marker.dir.file_identity(MANIFEST_FILE_NAME)?);
        if !committed && marker.data.has_backups() {
            // Validate the entire rollback before moving a file or rewriting the
            // marker. A later replacement can cover an earlier one at the same
            // directory entry, including under a different spelling.
            let records = &marker.data.owned;
            let mut restored = HashMap::new();
            let mut vacant = HashMap::new();
            let mut sources = HashSet::new();
            let mut pending = Vec::new();
            for (index, backup) in records.iter().enumerate().rev() {
                let Some(name) = &backup.restore_as else {
                    continue;
                };
                let original = HeldFile {
                    captured_rel: backup.rel.clone(),
                    name: name.clone(),
                    identity: backup.identity,
                    sha256: backup.sha256.clone(),
                };
                let publication = records.get(index + 1).filter(|f| f.replaces.is_some());
                let (capture, dirs) = backup.rel.split_last().expect("backup path");
                let parent = reopen_recorded_dir(&self.root, &self.dirs, dirs)?;
                let dir_id = parent.identity()?;
                if !sources.insert((dir_id, capture)) {
                    return Err(HachiError::InvalidManifest(format!(
                        "refusing recovery: multiple restores claim the same backup {}",
                        parent.path().join(capture).display()
                    )));
                }
                self.dirs.entry(dirs.to_vec()).or_insert(dir_id);
                let stored = existing_template_name(&parent, name)?;
                // Rollback captures the publication by its incoming spelling.
                // A matching key alone cannot authorize moving a separate entry.
                if let Some(published) = publication.and_then(|file| file.rel.last())
                    && published != name
                    && existing_template_name(&parent, published)? != stored
                {
                    return Err(HachiError::InvalidManifest(format!(
                        "refusing recovery: '{published}' and '{name}' refer to different entries in {}",
                        parent.path().display()
                    )));
                }
                if stored.is_none() {
                    // Without a live entry we cannot disambiguate spellings
                    // without writing. Include volumes that compare uppercase.
                    let key = (dir_id, template_name_key(name).to_uppercase());
                    if let Some(other) = vacant.insert(key, name)
                        && other != name
                    {
                        return Err(HachiError::InvalidManifest(format!(
                            "refusing recovery: ambiguous restore destinations '{other}' and '{name}' in {}",
                            parent.path().display()
                        )));
                    }
                }
                let entry = (dir_id, stored.unwrap_or_else(|| name.clone()));
                let at = restored.get(&entry).copied().unwrap_or(name);
                if original.check_restore(&parent, at, publication)? != Some(original.identity) {
                    restored.insert(entry, capture);
                }
                pending.push((index, original, publication.cloned()));
            }
            // Releasing a destination removes only the record after its backup,
            // so the indices of earlier records stay valid.
            for (index, original, publication) in pending {
                self.restore_original(&original, publication.as_ref())?;
                self.marker.as_mut().expect("recovery marker").data.owned[index].retire_backup();
            }
        }
        // Only redundant links and committed backups can now be retired.
        let data = &mut self.marker.as_mut().expect("recovery marker").data;
        data.pin = None;
        data.committed = false;
        for file in &mut data.owned {
            file.retire_backup();
            file.replaces = None;
        }
        Ok(())
    }

    fn restore_original(
        &mut self,
        original: &HeldFile,
        publication: Option<&OwnedMarkerFile>,
    ) -> Result<()> {
        let (_, dirs) = original.captured_rel.split_last().expect("backup path");
        let parent = reopen_recorded_dir(&self.root, &self.dirs, dirs)?;
        let current = original.check_restore(&parent, &original.name, publication)?;
        if let Some(identity) = current
            && identity != original.identity
        {
            // Rollback had not reached this replacement yet. Use the same
            // journaled capture and no-replace restore as a live rollback.
            let file = publication.expect("verified replacement");
            let mut problems = Vec::new();
            roll_back_file(
                self,
                &file.rel,
                &file.sha256,
                Some(original),
                identity,
                &mut problems,
            );
            if !problems.is_empty() {
                return Err(HachiError::InvalidManifest(problems.join("; ")));
            }
            return Ok(());
        }
        // The replacement was never published, was already captured, or the
        // original was already restored. Withdraw the claim before any rename.
        if let Some(file) = publication {
            self.marker
                .as_mut()
                .expect("recovery marker")
                .release_destination(&file.rel, file.identity)?;
        }
        if current.is_none() {
            original.restore(&parent)?;
        }
        Ok(())
    }

    /// Preserve the inode under an exclusive, journaled name while the original
    /// stays at its destination until the atomic replacement. Only the new name
    /// belongs to this run, even when the original has other hard links.
    fn hold_original(&mut self, parent: &Dir, rel: &[String]) -> Result<()> {
        let (name, dirs) = rel.split_last().expect("template path");
        let changed = || template_changed(&parent.path().join(name));
        let identity = parent.file_identity(name)?.ok_or_else(changed)?;
        let stored = stored_file_name(parent, name, identity)?;
        let sha256 = file_digest(parent, name, identity)?.ok_or_else(changed)?;
        let capture = temp_name("retired");
        let mut captured_rel = dirs.to_vec();
        captured_rel.push(capture.clone());
        let marker = self.marker.as_mut().expect("marker before replacement");
        marker.data.owned.push(OwnedMarkerFile {
            rel: captured_rel.clone(),
            identity,
            sha256: sha256.clone(),
            restore_as: Some(stored.clone()),
            retired: false,
            replaces: None,
        });
        marker.save()?;
        parent.hard_link(name, &capture)?;
        self.pending = Some(HeldFile {
            captured_rel,
            name: stored,
            identity,
            sha256,
        });
        Ok(())
    }

    fn new(root: Dir) -> Self {
        Self {
            root,
            armed: true,
            pending: None,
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
        sha256: String,
        original: Option<HeldFile>,
    ) {
        self.files.push(JournalFile {
            rel: rel.to_vec(),
            sha256,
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

    /// Persist intent separately from the undo list. A failed rename has nothing to undo.
    fn record_intent(
        &mut self,
        rel: &[String],
        identity: EntryIdentity,
        sha256: &str,
        staging: &[&str],
    ) -> Result<()> {
        let marker = self
            .marker
            .as_mut()
            .expect("marker installed before copying");
        marker.data.owned.push(OwnedMarkerFile {
            rel: rel.to_vec(),
            identity,
            sha256: sha256.to_string(),
            restore_as: None,
            retired: is_retired_name(rel.last().expect("owned file")),
            replaces: self.pending.as_ref().map(|held| held.capture().to_string()),
        });
        // Until the rename, these bytes are still at the staging path. Persist
        // both alternatives atomically. The next write no longer needs that
        // temporary name, so keep only the destination in the running journal.
        if !staging.is_empty() {
            let mut staged = rel[..rel.len() - 1].to_vec();
            staged.extend(staging.iter().map(|part| part.to_string()));
            marker.data.owned.push(OwnedMarkerFile {
                rel: staged,
                identity,
                sha256: sha256.to_string(),
                restore_as: None,
                retired: false,
                replaces: None,
            });
        }
        let persisted = marker.save();
        if !staging.is_empty() {
            marker.data.owned.pop();
        }
        persisted
    }

    /// A forced retry must be able to retire the file even if this process stops
    /// immediately after the rename. The marker itself is removed after we take it.
    fn capture_file(
        &mut self,
        parent: &Dir,
        rel: &[String],
        identity: EntryIdentity,
        sha256: &str,
    ) -> Result<String> {
        let (name, parent_rel) = rel.split_last().expect("journaled file path");
        capture_entry(parent, name, |capture| {
            if self.marker.is_some() {
                let mut held = parent_rel.to_vec();
                held.push(capture.to_string());
                self.record_intent(&held, identity, sha256, &[])?;
            }
            Ok(())
        })
    }

    /// A case-insensitive volume can retain the old directory entry's spelling.
    /// If needed, reinsert the published inode at the vacant name.
    fn finish_replacement(
        &mut self,
        parent: &Dir,
        rel: &[String],
        identity: EntryIdentity,
        sha256: &str,
    ) -> Result<()> {
        let name = rel.last().expect("template name");
        if stored_file_name(parent, name, identity)? == *name {
            return Ok(());
        }
        let capture = self.capture_file(parent, rel, identity, sha256)?;
        let verified = file_matches(parent, &capture, identity, sha256);
        restore_captured(parent, &capture, name)?;
        if !verified? {
            return Err(HachiError::InvalidManifest(format!(
                "{} was replaced while correcting its spelling",
                parent.path().join(name).display()
            )));
        }
        Ok(())
    }

    fn finish_marker(&mut self, restore: bool, problems: &mut Vec<String>) {
        let Some(marker) = self.marker.take() else {
            return;
        };
        if restore && let Some(previous) = &marker.previous {
            // Keep the warning continuously visible, even if rollback itself is interrupted.
            let restored = (|| -> Result<()> {
                marker.verify()?;
                previous.persist(&marker.dir, true)?;
                Ok(())
            })();
            if let Err(err) = restored {
                problems.push(err.to_string());
            }
            return;
        }
        roll_back_file(
            self,
            &[
                self.config_name().to_string(),
                INIT_IN_PROGRESS_FILE_NAME.to_string(),
            ],
            &sha256_hex(&marker.written),
            None,
            marker.identity,
            problems,
        );
    }

    /// The capture is already under a unique, recorded name. Keep it there until
    /// unlink so an interrupted cleanup always leaves a path the next run knows.
    fn unlink_held(&self, removed: &HeldFile) -> Result<()> {
        let (capture, parent_rel) = removed.captured_rel.split_last().expect("capture path");
        let parent = reopen_recorded_dir(&self.root, &self.dirs, parent_rel)?;
        if parent.kind(capture)?.is_none() {
            return Ok(());
        }
        if !file_matches(&parent, capture, removed.identity, &removed.sha256)?
            || parent.file_identity(capture)? != Some(removed.identity)
        {
            return Err(HachiError::InvalidManifest(format!(
                "{} was changed during cleanup; left as it is",
                parent.path().join(capture).display()
            )));
        }
        parent.remove_file(capture)
    }

    /// Disarm first. Cleanup failures after pin publication leave the marker for recovery.
    fn commit(&mut self) -> Vec<String> {
        self.armed = false;
        if let Some(marker) = &mut self.marker
            && marker.data.pin.is_some()
        {
            marker.data.committed = true;
            if let Err(err) = marker.save() {
                return vec![err.to_string()];
            }
        }
        let mut problems = Vec::new();
        for removed in self
            .removed
            .iter()
            .chain(self.files.iter().filter_map(|file| file.original.as_ref()))
        {
            if let Err(err) = self.unlink_held(removed) {
                problems.push(err.to_string());
            }
        }
        if problems.is_empty() {
            self.finish_marker(false, &mut problems);
        }
        problems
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
        if let Some(held) = self.pending.take()
            && let Err(err) = self.unlink_held(&held)
        {
            problems.push(err.to_string());
        }
        for file in std::mem::take(&mut self.files).into_iter().rev() {
            roll_back_file(
                self,
                &file.rel,
                &file.sha256,
                file.original.as_ref(),
                file.identity,
                &mut problems,
            );
        }
        for removed in std::mem::take(&mut self.removed).into_iter().rev() {
            if let Err(err) = restore_removed_file(&self.root, &self.dirs, &removed) {
                problems.push(format!(
                    "{} could not be restored from {}: {err}",
                    removed.name,
                    rel_path(&self.root, &removed.captured_rel).display()
                ));
            }
        }
        // Validate even empty or preserved directories before clearing the marker. A moved
        // layer may come back after this rollback with the interrupted templates inside.
        if let Err(err) = revalidate_directories(&self.root, &self.dirs) {
            problems.push(err.to_string());
        }
        let mut created = std::mem::take(&mut self.created_dirs);
        created.sort_by_key(|dir| std::cmp::Reverse(dir.rel.len()));
        for dir in created.iter().filter(|dir| !is_config_root(&dir.rel)) {
            remove_created_dir(self, dir, &mut problems);
        }
        if problems.is_empty() {
            self.finish_marker(true, &mut problems);
        }
        if problems.is_empty()
            && let Some(config) = created.iter().find(|dir| is_config_root(&dir.rel))
        {
            remove_created_dir(self, config, &mut problems);
        }
        problems
    }
}

impl Drop for InitJournal {
    fn drop(&mut self) {
        if self.armed {
            self.armed = false;
            let _ = self.roll_back_inner();
        }
    }
}

/// Reopen a destination only if it is still the directory we wrote into.
fn reopen_recorded_dir(
    root: &Dir,
    dirs: &HashMap<Vec<String>, EntryIdentity>,
    rel: &[String],
) -> Result<Dir> {
    let parent = open_rel_dir(root, rel)?.ok_or_else(|| {
        HachiError::NotFound(format!(
            "{} disappeared while `hachi init` ran",
            rel_path(root, rel).display()
        ))
    })?;
    if let Some(expected) = dirs.get(rel)
        && parent.identity()? != *expected
    {
        return Err(HachiError::InvalidManifest(format!(
            "{} was replaced while `hachi init` ran",
            parent.path().display()
        )));
    }
    Ok(parent)
}

fn restore_removed_file(
    root: &Dir,
    dirs: &HashMap<Vec<String>, EntryIdentity>,
    removed: &HeldFile,
) -> Result<()> {
    let (_, parent_rel) = removed.captured_rel.split_last().expect("capture path");
    let parent = reopen_recorded_dir(root, dirs, parent_rel)?;
    removed.restore(&parent)
}

/// Undo one journaled file at `rel` below `root`, recording in `problems` why it was left.
///
/// The entry at `rel` is first renamed, in one atomic step, to a name unique to this rollback.
/// What is verified and then removed is that captured entry, never
/// whatever a pathname happens to name after a separate content check: a file another writer
/// put at `rel` meanwhile, even one holding the same bytes under a new identity, is put back
/// where it was and left as it is.
fn roll_back_file(
    journal: &mut InitJournal,
    rel: &[String],
    sha256: &str,
    original: Option<&HeldFile>,
    identity: EntryIdentity,
    problems: &mut Vec<String>,
) {
    let path = rel_path(&journal.root, rel);
    let (name, parent_rel) = rel.split_last().expect("journaled file path");
    let parent = match reopen_recorded_dir(&journal.root, &journal.dirs, parent_rel) {
        Ok(parent) => parent,
        Err(err) => {
            problems.push(format!("{}: {err}", path.display()));
            return;
        }
    };
    let capture = match journal.capture_file(&parent, rel, identity, sha256) {
        Ok(capture) => capture,
        Err(HachiError::Io { source, .. })
            if original.is_none()
                && source.kind() == io::ErrorKind::NotFound
                && matches!(parent.kind(name), Ok(None)) =>
        {
            return;
        }
        Err(err) => {
            problems.push(format!("{}: {err}", path.display()));
            return;
        }
    };
    let captured_path = parent.path().join(&capture);
    let ours = file_matches(&parent, &capture, identity, sha256).unwrap_or(false);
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
    // Keep the capture unchanged until unlink, even when restoring an older file.
    if let Some(original) = original {
        if let Some(marker) = &mut journal.marker
            && let Err(err) = marker.release_destination(rel, identity)
        {
            let _ = restore_captured(&parent, &capture, name);
            problems.push(format!("{}: {err}", path.display()));
            return;
        }
        if let Err(err) = original.restore(&parent) {
            problems.push(format!(
                "{} could not be restored from {}: {err}",
                path.display(),
                parent.path().join(original.capture()).display()
            ));
            return;
        }
        // A later undo can move this same entry again (case-only aliases).
        // The next marker write must not request a second restore of this link.
        if let Some(marker) = &mut journal.marker
            && let Some(backup) = marker
                .data
                .owned
                .iter_mut()
                .rfind(|f| f.rel == original.captured_rel)
        {
            backup.retire_backup();
        }
        if !matches!(file_matches(&parent, &capture, identity, sha256), Ok(true)) {
            problems.push(format!(
                "{} changed during rollback",
                captured_path.display()
            ));
            return;
        }
    }
    if let Err(err) = parent.remove_file(&capture) {
        problems.push(format!("{}: {err}", path.display()));
    }
}

/// Rename the entry `name` of `parent` to a fresh capture name, without replacing anything
/// already at that name, and return the capture name.
///
/// Only the one atomic no-replace rename is used. Where the file system has none
/// (`Unsupported`), the capture fails and the entry is left exactly where it is: checking
/// that the capture name is free and then renaming plainly could replace an entry another
/// writer creates in between, which is the very outcome the capture exists to prevent.
fn capture_entry(
    parent: &Dir,
    name: &str,
    mut before_rename: impl FnMut(&str) -> Result<()>,
) -> Result<String> {
    for _ in 0..128 {
        let capture = temp_name("rollback");
        before_rename(&capture)?;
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
fn remove_created_dir(
    journal: &InitJournal,
    record: &JournalDirRecord,
    problems: &mut Vec<String>,
) {
    let path = rel_path(&journal.root, &record.rel);
    let (name, parent_rel) = record.rel.split_last().expect("created directory path");
    let parent = match reopen_recorded_dir(&journal.root, &journal.dirs, parent_rel) {
        Ok(parent) => parent,
        Err(err) => {
            problems.push(format!("{}: {err}", path.display()));
            return;
        }
    };
    let capture = match capture_entry(&parent, name, |_| Ok(())) {
        Ok(capture) => capture,
        Err(err) => {
            problems.push(format!("{}: {err}", path.display()));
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

/// Check both ownership fields against one open descriptor.
fn file_matches(dir: &Dir, name: &str, identity: EntryIdentity, sha256: &str) -> Result<bool> {
    Ok(file_digest(dir, name, identity)?.as_deref() == Some(sha256))
}

fn file_digest(dir: &Dir, name: &str, identity: EntryIdentity) -> Result<Option<String>> {
    let Some((file, len)) = dir.open_file(name)? else {
        return Ok(None);
    };
    let path = dir.path().join(name);
    if crate::dir::file_identity(&file).map_err(|e| HachiError::io(&path, e))? != identity {
        return Ok(None);
    }
    let mut digest = Sha256::new();
    io::copy(&mut ExactLength::new(file, len), &mut digest)
        .map_err(|e| HachiError::io(&path, e))?;
    Ok(Some(format!("{:x}", digest.finalize())))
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

pub(crate) fn is_release_tag(label: &str) -> bool {
    parse_release_tag(label).is_some()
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
    use crate::pin::CONFIG_DIR_NAME;

    #[cfg(unix)]
    #[test]
    fn fetch_root_preserves_non_utf8_path_bytes() {
        use std::os::unix::ffi::OsStringExt;

        let path = PathBuf::from(std::ffi::OsString::from_vec(b"/stack-\xff".to_vec()));
        let mut output = Vec::new();
        write_fetch_root(&mut output, &path).expect("write path");
        assert_eq!(output, b"/stack-\xff\n");
    }

    #[test]
    fn fetch_ignores_only_broken_pipes() {
        struct FailingOutput(io::ErrorKind);

        impl Write for FailingOutput {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                match self.0 {
                    io::ErrorKind::WriteZero => Ok(0),
                    kind => Err(kind.into()),
                }
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        write_fetch_line(&mut FailingOutput(io::ErrorKind::BrokenPipe), b"output")
            .expect("closed pipe");
        for kind in [io::ErrorKind::Other, io::ErrorKind::WriteZero] {
            let err = write_fetch_line(&mut FailingOutput(kind), b"output").expect_err("write");
            assert!(matches!(err, HachiError::Io { source, .. } if source.kind() == kind));
        }
    }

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

    fn held_original(dir: &Dir, name: &str) -> HeldFile {
        let capture = temp_name("retired");
        fs::write(dir.path().join(&capture), b"old").expect("held original");
        HeldFile {
            identity: identity_of(dir, &capture),
            captured_rel: vec![capture],
            name: name.into(),
            sha256: sha256_hex(b"old"),
        }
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
            sha256_hex(b"new"),
            None,
        );
        // A file this run replaced, with its original inode kept.
        fs::write(base.join("replaced.toml"), b"new").expect("replace");
        journal.record(
            &["replaced.toml".to_string()],
            identity_of(&dst, "replaced.toml"),
            sha256_hex(b"new"),
            Some(held_original(&dst, "replaced.toml")),
        );
        // A file another writer changed after this run wrote it: left as it is.
        fs::write(base.join("changed.toml"), b"new").expect("write changed");
        journal.record(
            &["changed.toml".to_string()],
            identity_of(&dst, "changed.toml"),
            sha256_hex(b"new"),
            None,
        );
        fs::write(base.join("changed.toml"), b"theirs").expect("another writer");
        // A file that is gone already needs no undo.
        fs::write(base.join("gone.toml"), b"new").expect("write gone");
        journal.record(
            &["gone.toml".to_string()],
            identity_of(&dst, "gone.toml"),
            sha256_hex(b"new"),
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
        journal.record(
            &["same.toml".to_string()],
            written_identity,
            sha256_hex(b"new"),
            None,
        );
        fs::write(base.join("staging.toml"), b"new").expect("write staging");
        let replacement_identity = identity_of(&dst, "staging.toml");
        assert_ne!(replacement_identity, written_identity);
        fs::rename(base.join("staging.toml"), base.join("same.toml")).expect("replace same");

        // Replaced atomically with different bytes.
        fs::write(base.join("different.toml"), b"new").expect("write different");
        journal.record(
            &["different.toml".to_string()],
            identity_of(&dst, "different.toml"),
            sha256_hex(b"new"),
            Some(held_original(&dst, "different.toml")),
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
            sha256_hex(b"new"),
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
            journal.record(
                &[name, "file.txt".to_string()],
                identity,
                sha256_hex(b"new"),
                None,
            );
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
                sha256_hex(bytes),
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

    fn begin_copy(base: &Path, version: &str, force: bool) -> InitJournal {
        let cfg = base.join(CONFIG_DIR_NAME);
        fs::create_dir_all(cfg.join("config")).expect("mkdir");
        let mut journal = InitJournal::new(Dir::open(base).expect("open repo"));
        let config = Dir::open(&cfg).expect("open config");
        journal
            .record_dir(&[CONFIG_DIR_NAME.into()], &config)
            .expect("record config");
        write_init_marker(&config, version, force, &mut journal).expect("write marker");
        journal
    }

    fn copy_config(
        journal: &mut InitJournal,
        entries: &[StagedTemplate],
        force: bool,
    ) -> Result<()> {
        let mut rel = vec![CONFIG_DIR_NAME.to_string(), "config".to_string()];
        let layer = open_rel_dir(&journal.root, &rel)?.expect("config layer");
        journal.record_dir(&rel, &layer)?;
        copy_staged_template_dir(entries, &layer, &mut rel, force, journal, &mut 0, &mut 0)
    }

    fn template(name: &str, bytes: &[u8]) -> StagedTemplate {
        StagedTemplate::File {
            name: name.to_string(),
            bytes: bytes.to_vec(),
            sha256: sha256_hex(bytes),
        }
    }

    fn read_marker(base: &Path) -> InitMarker {
        let path = base.join(CONFIG_DIR_NAME).join(INIT_IN_PROGRESS_FILE_NAME);
        parse_init_marker(&fs::read(&path).expect("read marker"), &path).expect("parse marker")
    }

    // A terminated process runs neither rollback nor post-publication cleanup.
    fn interrupt(mut journal: InitJournal) {
        journal.armed = false;
    }

    fn publish_recovery_pin(journal: &mut InitJournal) -> Dir {
        let config = revalidate_after_copy(&journal.root, journal).expect("revalidate");
        let pin = HachiPin {
            repo: DEFAULT_STACK_REPO.to_string(),
            version: "v2.0.0".into(),
            sha256: None,
        };
        publish_init_manifest(&config, &pin, true, journal.marker.as_mut()).expect("publish");
        config
    }

    fn finish_recovery(mut journal: InitJournal) {
        let config = publish_recovery_pin(&mut journal);
        let problems = journal.commit();
        assert!(problems.is_empty(), "{problems:?}");
        assert!(!config.path().join(INIT_IN_PROGRESS_FILE_NAME).exists());
    }

    fn replace_pair(base: &Path) -> (InitJournal, Dir) {
        let mut journal = begin_copy(base, "v2.0.0", true);
        let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
        fs::write(layer.path().join("a.toml"), b"original a").expect("first original");
        fs::write(layer.path().join("b.toml"), b"original b").expect("second original");
        copy_config(
            &mut journal,
            &[template("a.toml", b"new a"), template("b.toml", b"new b")],
            true,
        )
        .expect("replace both");
        (journal, layer)
    }

    fn assert_recovery_refused(base: &Path) {
        let config = Dir::open(&base.join(CONFIG_DIR_NAME)).expect("config");
        let path = config.path().join(INIT_IN_PROGRESS_FILE_NAME);
        let marker = fs::read(&path).expect("marker");
        let mut retry = InitJournal::new(Dir::open(base).expect("repo"));
        let err = write_init_marker(&config, "v3", true, &mut retry).expect_err("unsafe retry");
        assert!(err.to_string().contains("refusing recovery"), "{err}");
        assert!(retry.roll_back().is_empty());
        assert_eq!(fs::read(path).expect("unchanged marker"), marker);
    }

    #[test]
    fn the_journal_records_the_staging_identity_and_rejects_a_replaced_template() {
        let base = journal_scratch("staging-identity-journal");
        let cfg = base.join(CONFIG_DIR_NAME);
        let mut journal = begin_copy(&base, "v2.0.0", false);
        let repo = Dir::open(&base).expect("open repo");
        let layer = Dir::open(&cfg.join("config")).expect("layer");
        copy_config(
            &mut journal,
            &[template("project.toml", b"template")],
            false,
        )
        .expect("copy");
        let identity = identity_of(&layer, "project.toml");
        let owned = read_marker(&base).owned;
        assert_eq!(owned.len(), 2);
        assert_eq!(owned[1].identity, identity);
        assert!(crate::pin::is_init_artifact(&owned[1].rel[2]));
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
            let mut journal = begin_copy(&base, "v2.0.0", false);
            let repo = Dir::open(&base).expect("open repo");
            copy_config(
                &mut journal,
                &[template("project.toml", b"template")],
                false,
            )
            .expect("copy");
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
        let mut journal = begin_copy(&base, "v2.0.0", false);
        copy_config(
            &mut journal,
            &[template("project.toml", b"template")],
            false,
        )
        .expect("copy");
        // The pin is published: disarm first, as `cmd_init` does, then clear the marker.
        // The marker was replaced meanwhile, so clearing reports a problem, and reporting
        // it to a closed stderr neither panics nor undoes the copied template.
        fs::write(
            cfg.join(INIT_IN_PROGRESS_FILE_NAME),
            b"someone else's marker",
        )
        .expect("replace marker");
        let problems = journal.commit();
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
    fn ownership_is_on_disk_before_each_creation_or_replacement() {
        let base = journal_scratch("intent");
        let mut journal = begin_copy(&base, "v1.0.0", false);
        let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
        let name = "retired.toml";
        let path = layer.path().join(name);
        let rel = [CONFIG_DIR_NAME.to_string(), "config".into(), name.into()];
        for (index, bytes) in [b"first", b"other"].into_iter().enumerate() {
            let digest = sha256_hex(bytes);
            let identity = publish_template(
                &layer,
                name,
                &mut bytes.as_slice(),
                index > 0,
                &mut |id, staging| {
                    journal.record_intent(&rel, id, &digest, staging)?;
                    let owned = read_marker(&base).owned;
                    assert_eq!(owned.len(), index + 2);
                    let staged = &owned[index + 1];
                    assert_eq!(staged.rel[2..], *staging);
                    assert_eq!(staged.identity, id);
                    assert_eq!(staged.sha256, digest);
                    assert_eq!(
                        fs::read(rel_path(&journal.root, &staged.rel)).expect("staged"),
                        bytes
                    );
                    assert_eq!(owned[index].identity, id);
                    assert_eq!(owned[index].rel, rel);
                    assert_eq!(owned[index].sha256, digest);
                    if index == 0 {
                        assert!(!path.exists());
                    } else {
                        assert_eq!(fs::read(&path).expect("still first"), b"first");
                    }
                    Ok(())
                },
            )
            .expect("publish")
            .expect("written");
            assert_eq!(identity_of(&layer, name), identity);
        }
        // No post-rename updates. The next run can still retire the published file.
        interrupt(journal);
        let mut retry = begin_copy(&base, "v2.0.0", true);
        remove_retired_owned_files(&mut retry).expect("retire");
        finish_recovery(retry);
        assert!(!path.exists());
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn recovery_removes_only_the_recorded_staging_file() {
        let base = journal_scratch("staging-retry");
        let mut first = begin_copy(&base, "v1", false);
        copy_config(&mut first, &[template("old.toml", b"old")], false).expect("copy");
        let owned = read_marker(&base).owned;
        let dest = rel_path(&first.root, &owned[0].rel);
        let staged = rel_path(&first.root, &owned[1].rel);
        // Recreate the instant between persisting the intent and renaming the
        // staged inode. A similarly named consumer file is outside that intent.
        fs::rename(&dest, &staged).expect("restore pre-rename state");
        let consumer = staged.with_file_name(temp_name("tmp"));
        fs::hard_link(&staged, &consumer).expect("independent consumer link");
        interrupt(first);

        let mut retry = begin_copy(&base, "v2", true);
        remove_retired_owned_files(&mut retry).expect("retire staging file");
        finish_recovery(retry);
        assert!(!dest.exists());
        assert!(!staged.exists());
        assert_eq!(fs::read(consumer).expect("consumer link"), b"old");
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn recovery_preserves_the_consumer_when_a_replacement_never_published() {
        let base = journal_scratch("unpublished-replacement");
        let mut first = begin_copy(&base, "v1", true);
        let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
        let name = "old.toml";
        fs::write(layer.path().join(name), b"consumer").expect("original");
        let original = identity_of(&layer, name);
        let rel = [CONFIG_DIR_NAME.into(), "config".into(), name.into()];
        first.hold_original(&layer, &rel).expect("hold original");
        assert_eq!(
            read_marker(&base).owned[0].restore_as.as_deref(),
            Some(name)
        );
        let stage_name = temp_name("stage");
        let stage = layer.create_dir(&stage_name, true).expect("stage");
        let staged = stage.path().join("replacement");
        fs::write(&staged, b"new").expect("staged");
        first
            .record_intent(
                &rel,
                identity_of(&stage, "replacement"),
                &sha256_hex(b"new"),
                &[&stage_name, "replacement"],
            )
            .expect("intent before rename");
        interrupt(first);

        let mut retry = begin_copy(&base, "v2", true);
        remove_retired_owned_files(&mut retry).expect("retire only the staged file");
        assert!(!staged.exists());
        // After the capture the evidence is no longer at the staging path.
        interrupt(retry);
        let mut retry = begin_copy(&base, "v3", true);
        remove_retired_owned_files(&mut retry).expect("finish cleanup");
        finish_recovery(retry);
        assert_eq!(identity_of(&layer, name), original);
        assert_eq!(
            fs::read(layer.path().join(name)).expect("original"),
            b"consumer"
        );
        assert_eq!(stage.entry_names().expect("stage").len(), 0);
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn failed_marker_updates_never_publish_templates() {
        for force in [false, true] {
            let base = journal_scratch("marker-write-failure");
            let mut journal = begin_copy(&base, "v1.0.0", force);
            let cfg = base.join(CONFIG_DIR_NAME);
            let path = cfg.join("config/project.toml");
            if force {
                fs::write(&path, b"original").expect("write");
            }
            let marker = cfg.join(INIT_IN_PROGRESS_FILE_NAME);
            fs::remove_file(&marker).expect("remove marker");
            fs::create_dir(&marker).expect("obstruct marker");
            copy_config(&mut journal, &[template("project.toml", b"new")], force)
                .expect_err("cannot record intent");
            assert!(journal.files.is_empty());
            if force {
                assert_eq!(fs::read(&path).expect("original"), b"original");
            } else {
                assert!(!path.exists());
            }
            drop(journal);
            fs::remove_dir_all(base).expect("cleanup");
        }
    }

    #[test]
    fn rollback_before_publication_only_removes_the_verified_backup() {
        for edited in [false, true] {
            let base = journal_scratch("unpublished-backup");
            let mut journal = begin_copy(&base, "v1", true);
            let cfg = base.join(CONFIG_DIR_NAME);
            let layer = Dir::open(&cfg.join("config")).expect("layer");
            let name = "project.toml";
            let path = layer.path().join(name);
            fs::write(&path, b"original").expect("original");
            let rel = [CONFIG_DIR_NAME.into(), "config".into(), name.into()];
            journal.record_dir(&rel[..2], &layer).expect("record layer");
            journal.hold_original(&layer, &rel).expect("link backup");
            let held = rel_path(
                &journal.root,
                &journal.pending.as_ref().expect("backup").captured_rel,
            );
            if edited {
                fs::write(&path, b"edited").expect("concurrent edit");
            }
            assert_eq!(journal.roll_back().is_empty(), !edited);
            assert_eq!(held.exists(), edited);
            assert_eq!(cfg.join(INIT_IN_PROGRESS_FILE_NAME).exists(), edited);
            assert_eq!(
                fs::read_to_string(&path).expect("consumer file"),
                if edited { "edited" } else { "original" }
            );
            fs::remove_dir_all(base).expect("cleanup");
        }
    }

    #[test]
    fn forced_retry_restores_consumer_files_when_rollback_stops_between_renames() {
        for released in [false, true] {
            let base = journal_scratch("interrupted-restore");
            let mut failed = begin_copy(&base, "v1", true);
            let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
            let path = layer.path().join("Local.toml");
            fs::write(&path, b"consumer").expect("original");
            let before = identity_of(&layer, "Local.toml");
            let name = if layer.path().join("local.toml").exists() {
                "local.toml"
            } else {
                "Local.toml"
            };
            let linked = layer.path().join("linked.toml");
            fs::hard_link(&path, &linked).expect("consumer link");
            fs::create_dir(layer.path().join("blocked")).expect("obstruct later write");
            copy_config(
                &mut failed,
                &[
                    template("linked.toml", b"first"),
                    template(name, b"second"),
                    template("blocked", b"later"),
                ],
                true,
            )
            .expect_err("later write must fail");
            let file = failed.files.pop().expect("last replacement");
            failed
                .capture_file(&layer, &file.rel, file.identity, &file.sha256)
                .expect("capture replacement");
            if released {
                failed
                    .marker
                    .as_mut()
                    .expect("marker")
                    .release_destination(&file.rel, file.identity)
                    .expect("withdraw destination");
            }
            assert!(!path.exists());
            interrupt(failed);
            fs::remove_dir(layer.path().join("blocked")).expect("unblock");

            // The new version omits both names. Recovery must finish even the
            // replacement that rollback had not reached before it stopped.
            let mut retry = begin_copy(&base, "v2", true);
            copy_config(&mut retry, &[template("new.toml", b"new")], true).expect("retry");
            remove_retired_owned_files(&mut retry).expect("retire");
            finish_recovery(retry);
            assert_eq!(fs::read(&path).expect("restored"), b"consumer");
            assert_eq!(identity_of(&layer, "Local.toml"), before);
            assert_eq!(identity_of(&layer, "linked.toml"), before);
            let mut names = layer.entry_names().expect("names");
            names.sort();
            assert_eq!(names, ["Local.toml", "linked.toml", "new.toml"]);
            fs::remove_dir_all(base).expect("cleanup");
        }
    }

    #[test]
    fn recovery_refuses_untagged_backups_on_both_sides_of_destination_release() {
        for released in [false, true] {
            let base = journal_scratch("untagged-backups");
            let (mut failed, layer) = replace_pair(&base);
            let file = failed.files.pop().expect("second replacement");
            let captured = failed
                .capture_file(&layer, &file.rel, file.identity, &file.sha256)
                .expect("capture replacement");
            if released {
                failed
                    .marker
                    .as_mut()
                    .expect("marker")
                    .release_destination(&file.rel, file.identity)
                    .expect("withdraw destination");
            }
            let first = failed.files[0]
                .original
                .as_ref()
                .expect("first backup")
                .capture()
                .to_owned();
            let second = file.original.as_ref().expect("second backup").capture();
            interrupt(failed);

            // Older records contained only the path, inode and digest, even
            // when the holding name was the sole remaining consumer original.
            let marker = read_marker(&base);
            let records: Vec<_> = marker
                .owned
                .iter()
                .map(|f| {
                    serde_json::json!({
                        "rel": f.rel, "identity": f.identity, "sha256": f.sha256
                    })
                })
                .collect();
            let prior = serde_json::json!({"version": marker.version, "owned": records});
            fs::write(
                base.join(CONFIG_DIR_NAME).join(INIT_IN_PROGRESS_FILE_NAME),
                prior.to_string(),
            )
            .expect("write prior marker");

            assert_recovery_refused(&base);
            assert_eq!(
                fs::read(layer.path().join(first)).expect("first backup"),
                b"original a"
            );
            assert_eq!(
                fs::read(layer.path().join(second)).expect("second backup"),
                b"original b"
            );
            assert_eq!(
                fs::read(layer.path().join("a.toml")).expect("untouched"),
                b"new a"
            );
            assert!(!layer.path().join("b.toml").exists());
            assert_eq!(identity_of(&layer, &captured), file.identity);
            fs::remove_dir_all(base).expect("cleanup");
        }
    }

    #[test]
    fn recovery_checks_all_originals_before_undoing_any_replacement() {
        for conflict in ["missing-backup", "changed-backup", "changed-destination"] {
            let base = journal_scratch(conflict);
            let (failed, layer) = replace_pair(&base);
            let first = failed.files[0].original.as_ref().expect("first backup");
            let second = failed.files[1].original.as_ref().expect("second backup");
            let path = layer.path().join(if conflict == "changed-destination" {
                "a.toml"
            } else {
                first.capture()
            });
            let saved = base.join("saved");
            fs::rename(&path, &saved).expect("move aside");
            if conflict != "missing-backup" {
                fs::copy(&saved, &path).expect("same bytes under a new inode");
            }
            let a = identity_of(&layer, "a.toml");
            let b = identity_of(&layer, "b.toml");
            let backup = second.capture().to_owned();
            let original = second.identity;
            interrupt(failed);

            assert_recovery_refused(&base);
            assert_eq!(identity_of(&layer, "a.toml"), a);
            assert_eq!(identity_of(&layer, "b.toml"), b);
            assert_eq!(identity_of(&layer, &backup), original);
            fs::rename(saved, path).expect("resolve conflict");
            let retry = begin_copy(&base, "v3", true);
            assert_eq!(
                fs::read(layer.path().join("a.toml")).expect("restored"),
                b"original a"
            );
            assert_eq!(
                fs::read(layer.path().join("b.toml")).expect("restored"),
                b"original b"
            );
            finish_recovery(retry);
            fs::remove_dir_all(base).expect("cleanup");
        }
    }

    #[test]
    fn recovery_refuses_ambiguous_vacant_destinations_before_any_restore() {
        for (first, second) in [("a.toml", "A.toml"), ("café.toml", "cafe\u{301}.toml")] {
            for released in [false, true] {
                let base = journal_scratch("ambiguous-destinations");
                let mut failed = begin_copy(&base, "v1", true);
                let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
                // Two independent originals now claim a vacant name. Reverse
                // replay would undo the unrelated replacement between them.
                for name in [first, "unrelated.toml", second] {
                    fs::write(layer.path().join(name), name).expect("original");
                    copy_config(&mut failed, &[template(name, b"replacement")], true)
                        .expect("replace");
                    if name == "unrelated.toml" {
                        continue;
                    }
                    let file = failed.files.pop().expect("replacement");
                    failed
                        .capture_file(&layer, &file.rel, file.identity, &file.sha256)
                        .expect("capture");
                    if released {
                        failed
                            .marker
                            .as_mut()
                            .expect("marker")
                            .release_destination(&file.rel, file.identity)
                            .expect("release");
                    }
                }
                interrupt(failed);
                let entries = || {
                    layer
                        .entry_names()
                        .expect("entries")
                        .into_iter()
                        .map(|name| {
                            let id = identity_of(&layer, name.to_str().expect("file name"));
                            (name, id)
                        })
                        .collect::<BTreeMap<_, _>>()
                };
                let before = entries();
                assert_recovery_refused(&base);
                assert_eq!(entries(), before);
                fs::remove_dir_all(base).expect("cleanup");
            }
        }
    }

    #[test]
    fn recovery_refuses_two_restores_from_one_backup() {
        let base = journal_scratch("duplicate-backup");
        let (mut first, layer) = replace_pair(&base);
        let marker = first.marker.as_mut().expect("marker");
        let mut duplicate = marker.data.owned[0].clone();
        duplicate.restore_as = Some("other.toml".into());
        marker.data.owned.push(duplicate);
        marker.save().expect("write conflicting claims");
        interrupt(first);

        assert_recovery_refused(&base);
        assert!(!layer.path().join("other.toml").exists());
        assert_eq!(
            fs::read(layer.path().join("a.toml")).expect("first"),
            b"new a"
        );
        assert_eq!(
            fs::read(layer.path().join("b.toml")).expect("second"),
            b"new b"
        );
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn recovery_checks_repeated_replacements_in_reverse_order() {
        let base = journal_scratch("repeated-entry");
        let (mut first, layer) = replace_pair(&base);
        let name = if layer.path().join("A.toml").exists() {
            "A.toml"
        } else {
            "a.toml"
        };
        copy_config(&mut first, &[template(name, b"newer")], true).expect("replace again");
        interrupt(first);

        let retry = begin_copy(&base, "v3", true);
        assert_eq!(
            fs::read(layer.path().join("a.toml")).expect("first"),
            b"original a"
        );
        assert_eq!(
            fs::read(layer.path().join("b.toml")).expect("second"),
            b"original b"
        );
        finish_recovery(retry);
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn cleanup_keeps_every_backup_if_the_commit_cannot_be_recorded() {
        let base = journal_scratch("blocked-cleanup");
        let (mut first, layer) = replace_pair(&base);
        let config = publish_recovery_pin(&mut first);
        let marker = config.path().join(INIT_IN_PROGRESS_FILE_NAME);
        fs::write(&marker, b"changed").expect("obstruct marker update");
        assert!(!first.commit().is_empty());
        assert_eq!(fs::read(marker).expect("changed marker"), b"changed");
        for file in &first.files {
            let original = file.original.as_ref().expect("original");
            assert_eq!(identity_of(&layer, original.capture()), original.identity);
            assert_eq!(identity_of(&layer, &original.name), file.identity);
        }
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn recovery_keeps_committed_replacements_after_partial_cleanup_and_pin_resave() {
        let base = journal_scratch("resaved-pin");
        let (mut first, layer) = replace_pair(&base);
        let config = publish_recovery_pin(&mut first);
        let pin = config.path().join(MANIFEST_FILE_NAME);
        let published = identity_of(&config, MANIFEST_FILE_NAME);
        let a = first.files[0].identity;
        let b = first.files[1].identity;
        let backup = |i: usize| {
            layer
                .path()
                .join(first.files[i].original.as_ref().expect("backup").capture())
        };
        let (removed, remaining) = (backup(0), backup(1));
        // Stop cleanup at the second unlink, then return its original inode.
        let saved = base.join("saved");
        fs::rename(&remaining, &saved).expect("move backup");
        fs::copy(&saved, &remaining).expect("block second unlink");
        assert!(!first.commit().is_empty());
        assert!(!removed.exists());
        assert!(read_marker(&base).committed);
        fs::rename(saved, &remaining).expect("return backup");

        let edited = config.path().join("edited");
        fs::copy(&pin, &edited).expect("copy pin");
        fs::rename(edited, &pin).expect("atomic save");
        assert_ne!(identity_of(&config, MANIFEST_FILE_NAME), published);
        let mut retry = begin_copy(&base, "v3", true);
        assert_eq!(identity_of(&layer, "a.toml"), a);
        assert_eq!(identity_of(&layer, "b.toml"), b);
        copy_config(
            &mut retry,
            &[template("a.toml", b"next"), template("b.toml", b"next")],
            true,
        )
        .expect("copy next templates");
        remove_retired_owned_files(&mut retry).expect("finish cleanup");
        finish_recovery(retry);
        assert_eq!(layer.entry_names().expect("layer").len(), 2);
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn retry_keeps_a_concurrent_save_and_the_unrestored_backup() {
        let base = journal_scratch("restore-conflict");
        let mut failed = begin_copy(&base, "v1", true);
        let config = Dir::open(&base.join(CONFIG_DIR_NAME)).expect("config");
        let layer = config.open_dir("config").expect("open").expect("layer");
        let path = layer.path().join("local.toml");
        fs::write(&path, b"consumer").expect("original");
        let before = identity_of(&layer, "local.toml");
        copy_config(&mut failed, &[template("local.toml", b"new")], true).expect("replace");
        let file = failed.files.pop().expect("replacement");
        failed
            .capture_file(&layer, &file.rel, file.identity, &file.sha256)
            .expect("capture");
        let backup = file.original.expect("backup");
        interrupt(failed);

        fs::write(&path, b"new").expect("concurrent save with same bytes");
        let saved = identity_of(&layer, "local.toml");
        let mut blocked = InitJournal::new(Dir::open(&base).expect("repo"));
        write_init_marker(&config, "v2", true, &mut blocked).expect_err("concurrent save");
        assert!(blocked.roll_back().is_empty());
        assert_eq!(identity_of(&layer, "local.toml"), saved);
        assert_eq!(identity_of(&layer, backup.capture()), before);
        assert!(config.path().join(INIT_IN_PROGRESS_FILE_NAME).exists());

        fs::remove_file(&path).expect("clear conflict");
        let mut retry = begin_copy(&base, "v2", true);
        assert_eq!(identity_of(&layer, "local.toml"), before);
        remove_retired_owned_files(&mut retry).expect("retire");
        finish_recovery(retry);
        assert_eq!(layer.entry_names().expect("layer"), ["local.toml"]);
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn interrupted_cleanup_does_not_undo_a_committed_replacement() {
        let base = journal_scratch("committed-replacement");
        let mut first = begin_copy(&base, "v2.0.0", true);
        let layer = base.join(CONFIG_DIR_NAME).join("config");
        let path = layer.join("local.toml");
        fs::write(&path, b"consumer").expect("original");
        copy_config(&mut first, &[template("local.toml", b"new")], true).expect("replace");
        publish_recovery_pin(&mut first);
        interrupt(first);

        let mut retry = begin_copy(&base, "v3", true);
        assert_eq!(fs::read(&path).expect("committed template"), b"new");
        remove_retired_owned_files(&mut retry).expect("retire");
        finish_recovery(retry);
        assert_eq!(fs::read_dir(layer).expect("layer").count(), 0);
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn interrupted_rollback_does_not_claim_the_restored_consumer_file() {
        let base = journal_scratch("restored-consumer");
        let mut failed = begin_copy(&base, "v1", true);
        let layer = base.join(CONFIG_DIR_NAME).join("config");
        let path = layer.join("local.toml");
        fs::write(&path, b"consumer").expect("original");
        copy_config(&mut failed, &[template("local.toml", b"new")], true).expect("replace");
        let file = failed.files.pop().expect("replacement");
        let mut problems = Vec::new();
        roll_back_file(
            &mut failed,
            &file.rel,
            &file.sha256,
            file.original.as_ref(),
            file.identity,
            &mut problems,
        );
        assert!(problems.is_empty(), "{problems:?}");
        interrupt(failed);

        let mut retry = begin_copy(&base, "v2", true);
        remove_retired_owned_files(&mut retry).expect("retire");
        finish_recovery(retry);
        assert_eq!(fs::read(&path).expect("consumer"), b"consumer");
        assert_eq!(fs::read_dir(layer).expect("layer").count(), 1);
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn interrupted_template_rollback_leaves_only_recorded_files_for_retry() {
        let base = journal_scratch("interrupted-template-rollback");
        let mut first = begin_copy(&base, "v1", false);
        copy_config(&mut first, &[template("shared.toml", b"old")], false).expect("copy");
        interrupt(first);

        let mut failed = begin_copy(&base, "v2", true);
        let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
        copy_config(
            &mut failed,
            &[
                template("new.toml", b"new"),
                template("shared.toml", b"updated"),
            ],
            true,
        )
        .expect("copy");
        // Stop before either unlink, including after restoring the previous template.
        while let Some(file) = failed.files.pop() {
            let capture = failed
                .capture_file(&layer, &file.rel, file.identity, &file.sha256)
                .expect("capture");
            if let Some(original) = &file.original {
                original.restore(&layer).expect("restore original");
            }
            let mut held = file.rel;
            *held.last_mut().expect("template name") = capture.clone();
            assert!(read_marker(&base).owned.iter().any(|entry| {
                entry.rel == held && entry.identity == file.identity && entry.sha256 == file.sha256
            }));
            assert!(file_matches(&layer, &capture, file.identity, &file.sha256).expect("held"));
        }
        interrupt(failed);
        assert_eq!(
            fs::read(layer.path().join("shared.toml")).expect("restored"),
            b"old"
        );
        assert_eq!(fs::read_dir(layer.path()).expect("layer").count(), 3);

        let mut retry = begin_copy(&base, "v3", true);
        remove_retired_owned_files(&mut retry).expect("retire all three files");
        finish_recovery(retry);
        assert_eq!(fs::read_dir(layer.path()).expect("layer").count(), 0);
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn rollback_does_not_capture_a_template_if_its_marker_cannot_be_updated() {
        let base = journal_scratch("blocked-rollback");
        let mut journal = begin_copy(&base, "v1", false);
        copy_config(&mut journal, &[template("project.toml", b"new")], false).expect("copy");
        let cfg = base.join(CONFIG_DIR_NAME);
        let marker = cfg.join(INIT_IN_PROGRESS_FILE_NAME);
        fs::write(&marker, b"edited").expect("change marker");
        assert!(!journal.roll_back().is_empty());
        assert_eq!(fs::read(marker).expect("marker"), b"edited");
        assert_eq!(
            fs::read(cfg.join("config/project.toml")).expect("template"),
            b"new"
        );
        assert_eq!(fs::read_dir(cfg.join("config")).expect("layer").count(), 1);
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn interrupted_retirement_cleanup_leaves_only_recorded_files_for_retry() {
        let base = journal_scratch("interrupted-cleanup");
        let layer = base.join(CONFIG_DIR_NAME).join("config");
        let mut first = begin_copy(&base, "v1", false);
        let old = [template("a.toml", b"one"), template("b.toml", b"two")];
        copy_config(&mut first, &old, false).expect("copy");
        interrupt(first);

        let mut second = begin_copy(&base, "v2", true);
        remove_retired_owned_files(&mut second).expect("retire");
        publish_recovery_pin(&mut second);
        assert_eq!(second.removed.len(), 2);
        second
            .unlink_held(&second.removed[0])
            .expect("first unlink");
        let remaining = rel_path(&second.root, &second.removed[1].captured_rel);
        interrupt(second);

        assert_eq!(fs::read_dir(&layer).expect("layer").count(), 1);
        assert_eq!(fs::read(&remaining).expect("recorded capture"), b"two");
        let mut retry = begin_copy(&base, "v2", true);
        remove_retired_owned_files(&mut retry).expect("resume cleanup");
        finish_recovery(retry);
        assert_eq!(fs::read_dir(&layer).expect("layer").count(), 0);
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn retirement_cleanup_preserves_a_replaced_holding_file_and_the_marker() {
        let base = journal_scratch("replaced-capture");
        let mut first = begin_copy(&base, "v1", false);
        copy_config(&mut first, &[template("old.toml", b"same")], false).expect("copy");
        interrupt(first);
        let mut second = begin_copy(&base, "v2", true);
        remove_retired_owned_files(&mut second).expect("retire");
        let config = publish_recovery_pin(&mut second);
        let held = rel_path(&second.root, &second.removed[0].captured_rel);
        let replacement = held.with_file_name("replacement");
        fs::write(&replacement, b"same").expect("new inode");
        fs::rename(&replacement, &held).expect("replace");
        assert!(!second.commit().is_empty());
        assert!(config.path().join(INIT_IN_PROGRESS_FILE_NAME).is_file());
        assert_eq!(fs::read(&held).expect("replacement"), b"same");
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn a_second_forced_recovery_retains_unresolved_ownership() {
        for after_capture in [false, true] {
            let base = journal_scratch("repeated-recovery");
            let mut first = begin_copy(&base, "v1.0.0", false);
            let retired = "retired.toml";
            copy_config(&mut first, &[template(retired, b"retired")], false).expect("copy retired");
            interrupt(first);

            let mut second = begin_copy(&base, "v2.0.0", true);
            assert_eq!(read_marker(&base).owned.len(), 2);
            let incoming = [template("project.toml", b"v2")];
            copy_config(&mut second, &incoming, true).expect("copy v2");
            assert_eq!(read_marker(&base).owned.len(), 4);
            if after_capture {
                remove_retired_owned_files(&mut second).expect("capture");
            }
            interrupt(second);

            let mut retry = begin_copy(&base, "v2.0.0", true);
            copy_config(&mut retry, &incoming, true).expect("retry");
            remove_retired_owned_files(&mut retry).expect("retire");
            finish_recovery(retry);
            let layer = base.join(CONFIG_DIR_NAME).join("config");
            assert_eq!(fs::read(layer.join("project.toml")).expect("v2"), b"v2");
            assert_eq!(fs::read_dir(layer).expect("layer").count(), 1);
            fs::remove_dir_all(base).expect("cleanup");
        }
    }

    #[cfg(unix)]
    #[test]
    fn rollback_restores_the_retired_inode_and_private_mode_for_the_next_recovery() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let base = journal_scratch("retired-rollback");
        let mut first = begin_copy(&base, "v1.0.0", false);
        let name = "old\nowned file.toml";
        let path = base.join(CONFIG_DIR_NAME).join("config").join(name);
        copy_config(&mut first, &[template(name, b"retired")], false).expect("copy");
        interrupt(first);
        assert_eq!(read_marker(&base).owned[0].rel[2], name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod");
        let before = fs::metadata(&path).expect("original");

        let mut failed = begin_copy(&base, "v2.0.0", true);
        remove_retired_owned_files(&mut failed).expect("capture");
        assert!(!path.exists());
        let holding = rel_path(&failed.root, &failed.removed[0].captured_rel);
        assert_eq!(fs::metadata(&holding).expect("held").ino(), before.ino());
        assert!(failed.roll_back().is_empty());
        let restored = fs::metadata(&path).expect("restored");
        assert_eq!(restored.ino(), before.ino());
        assert_eq!(restored.mode() & 0o777, 0o600);
        assert!(!holding.exists());

        let mut retry = begin_copy(&base, "v2.0.0", true);
        remove_retired_owned_files(&mut retry).expect("retry");
        finish_recovery(retry);
        assert!(!path.exists());
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn forced_copy_and_recovery_respect_canonically_equivalent_names() {
        let base = journal_scratch("unicode-spelling");
        let mut first = begin_copy(&base, "v1", true);
        let layer = Dir::open(&base.join(CONFIG_DIR_NAME).join("config")).expect("layer");
        let stored = "cafe\u{301}.toml";
        let incoming = "café.toml";
        fs::write(layer.path().join(stored), b"original").expect("consumer file");
        let original = identity_of(&layer, stored);
        let same_entry = layer.path().join(incoming).exists();
        fs::hard_link(layer.path().join(stored), layer.path().join("other.toml")).expect("link");
        copy_config(&mut first, &[template(incoming, b"new")], true).expect("force copy");
        assert_eq!(
            fs::read(layer.path().join(incoming)).expect("template"),
            b"new"
        );
        assert_eq!(read_marker(&base).has_backups(), same_entry);
        interrupt(first);

        let mut retry = begin_copy(&base, "v2", true);
        remove_retired_owned_files(&mut retry).expect("retire replacement");
        finish_recovery(retry);
        assert_eq!(identity_of(&layer, stored), original);
        assert_eq!(identity_of(&layer, "other.toml"), original);
        assert_eq!(layer.path().join(incoming).exists(), same_entry);
        assert!(
            layer
                .entry_names()
                .expect("names")
                .iter()
                .any(|n| n == stored)
        );
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn recovery_handles_case_only_template_renames_and_rollback() {
        for outcome in ["commit", "rollback", "rollback-linked", "interrupt"] {
            let base = journal_scratch(outcome);
            let layer = base.join(CONFIG_DIR_NAME).join("config");
            let stored_names = || {
                fs::read_dir(&layer)
                    .expect("layer")
                    .map(|entry| entry.expect("template").file_name())
                    .collect::<Vec<_>>()
            };
            let mut first = begin_copy(&base, "v1", false);
            copy_config(&mut first, &[template("Project.toml", b"first")], false).expect("copy");
            interrupt(first);
            let link = base.join("consumer.toml");
            if outcome == "rollback-linked" {
                fs::hard_link(layer.join("Project.toml"), &link).expect("extra link");
            }

            let mut second = begin_copy(&base, "v2", true);
            copy_config(&mut second, &[template("project.toml", b"second")], true)
                .expect("new spelling");
            if outcome == "interrupt" {
                interrupt(second);
            } else {
                remove_retired_owned_files(&mut second).expect("retire");
                if outcome == "commit" {
                    finish_recovery(second);
                    assert_eq!(
                        fs::read(layer.join("project.toml")).expect("new"),
                        b"second"
                    );
                    assert_eq!(stored_names(), ["project.toml"]);
                    fs::remove_dir_all(base).expect("cleanup");
                    continue;
                }
                let saved = base.join("saved.toml");
                if outcome == "rollback-linked" {
                    fs::hard_link(layer.join("project.toml"), &saved).expect("link to replacement");
                }
                assert!(second.roll_back().is_empty());
                if outcome == "rollback-linked" {
                    assert_eq!(fs::read(saved).expect("saved replacement"), b"second");
                }
                assert_eq!(stored_names(), ["Project.toml"]);
                assert_eq!(fs::read(layer.join("Project.toml")).expect("old"), b"first");
                let owned = read_marker(&base).owned;
                assert_eq!(owned.len(), 2);
                assert_eq!(owned[0].rel[2], "Project.toml");
                let dir = Dir::open(&layer).expect("open layer");
                assert_eq!(owned[0].identity, identity_of(&dir, "Project.toml"));
            }

            // A later version drops the file entirely, under either spelling.
            let mut retry = begin_copy(&base, "v3", true);
            remove_retired_owned_files(&mut retry).expect("retire previous version");
            finish_recovery(retry);
            assert!(stored_names().is_empty());
            if outcome == "rollback-linked" {
                assert_eq!(fs::read(link).expect("consumer link"), b"first");
            }
            fs::remove_dir_all(base).expect("cleanup");
        }
    }

    #[test]
    fn failed_replacement_restores_the_consumers_directory_entry_spelling() {
        for (stored, previously_owned) in [("Project.toml", false), ("PROJECT.toml", true)] {
            let base = journal_scratch("original-spelling");
            let layer = base.join(CONFIG_DIR_NAME).join("config");
            if previously_owned {
                let mut first = begin_copy(&base, "v1", false);
                copy_config(&mut first, &[template("Project.toml", b"old")], false).expect("copy");
                interrupt(first);
                fs::rename(layer.join("Project.toml"), layer.join("renamed")).expect("move");
                fs::rename(layer.join("renamed"), layer.join(stored)).expect("rename");
            } else {
                fs::create_dir_all(&layer).expect("layer");
                fs::write(layer.join(stored), b"old").expect("consumer file");
            }

            let mut failed = begin_copy(&base, "v2", true);
            fs::create_dir(layer.join("obstruction")).expect("obstruct later write");
            copy_config(
                &mut failed,
                &[
                    template("project.toml", b"new"),
                    template("obstruction", b"later"),
                ],
                true,
            )
            .expect_err("later write must fail");
            assert_eq!(
                fs::read(layer.join("project.toml")).expect("published"),
                b"new"
            );
            assert!(failed.roll_back().is_empty());
            fs::remove_dir(layer.join("obstruction")).expect("remove obstruction");
            let names = Dir::open(&layer)
                .expect("layer")
                .entry_names()
                .expect("names");
            assert_eq!(names, [stored]);
            assert_eq!(fs::read(layer.join(stored)).expect("restored"), b"old");
            if previously_owned && layer.join("Project.toml").exists() {
                let mut retry = begin_copy(&base, "v3", true);
                remove_retired_owned_files(&mut retry).expect("retire restored entry");
                finish_recovery(retry);
                assert!(!layer.join(stored).exists());
            }
            fs::remove_dir_all(base).expect("cleanup");
        }
    }

    #[test]
    fn failed_forced_copy_restores_owned_and_unowned_hard_links() {
        for owned in [true, false] {
            let base = journal_scratch("linked-original");
            let layer = base.join(CONFIG_DIR_NAME).join("config");
            let name = "project.toml";
            let path = layer.join(name);
            if owned {
                let mut first = begin_copy(&base, "v1", false);
                copy_config(&mut first, &[template(name, b"old")], false).expect("copy");
                interrupt(first);
            } else {
                fs::create_dir_all(&layer).expect("layer");
                fs::write(&path, b"old").expect("consumer file");
            }
            let other = base.join("other.toml");
            fs::hard_link(&path, &other).expect("link");
            let dir = Dir::open(&layer).expect("layer");
            let before = identity_of(&dir, name);
            let mut failed = begin_copy(&base, "v2", true);
            fs::create_dir(layer.join("blocked")).expect("obstruct later write");
            copy_config(
                &mut failed,
                &[template(name, b"new"), template("blocked", b"later")],
                true,
            )
            .expect_err("later write must fail");
            assert_ne!(identity_of(&dir, name), before);
            assert_eq!(fs::read(&other).expect("other link"), b"old");
            assert!(failed.roll_back().is_empty());
            assert_eq!(identity_of(&dir, name), before);
            let file = File::open(&other).expect("other link");
            assert_eq!(crate::dir::file_identity(&file).expect("identity"), before);
            assert_eq!(crate::dir::link_count(&file).expect("links"), 2);
            assert_eq!(fs::read(&path).expect("restored"), b"old");
            assert_eq!(dir.entry_names().expect("entries").len(), 2);
            let mut retry = begin_copy(&base, "v3", true);
            remove_retired_owned_files(&mut retry).expect("retire");
            finish_recovery(retry);
            assert_eq!(path.exists(), !owned);
            assert_eq!(fs::read(&other).expect("untouched"), b"old");
            fs::remove_dir_all(base).expect("cleanup");
        }
    }

    #[test]
    fn rollback_does_not_transfer_ownership_to_a_consumer_hard_link() {
        let base = journal_scratch("consumer-hard-link");
        let layer = base.join(CONFIG_DIR_NAME).join("config");
        let mut first = begin_copy(&base, "v1", false);
        copy_config(&mut first, &[template("old.toml", b"first")], false).expect("copy");
        interrupt(first);
        fs::hard_link(layer.join("old.toml"), layer.join("local.toml")).expect("consumer link");
        let mut second = begin_copy(&base, "v2", true);
        copy_config(&mut second, &[template("local.toml", b"second")], true).expect("replace");
        remove_retired_owned_files(&mut second).expect("retire");
        assert!(second.roll_back().is_empty());
        let mut retry = begin_copy(&base, "v3", true);
        remove_retired_owned_files(&mut retry).expect("retire restored template");
        finish_recovery(retry);
        assert!(!layer.join("old.toml").exists());
        assert_eq!(
            fs::read(layer.join("local.toml")).expect("consumer"),
            b"first"
        );
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn recovery_can_retire_a_shared_template_after_a_failed_replacement() {
        let base = journal_scratch("shared-rollback");
        let mut first = begin_copy(&base, "v1.0.0", false);
        copy_config(&mut first, &[template("shared.toml", b"first")], false).expect("copy");
        interrupt(first);
        let mut second = begin_copy(&base, "v2.0.0", true);
        copy_config(&mut second, &[template("shared.toml", b"second")], true).expect("replace");
        assert!(second.roll_back().is_empty());
        let path = base.join(CONFIG_DIR_NAME).join("config/shared.toml");
        assert_eq!(fs::read(&path).expect("restored"), b"first");
        let mut retry = begin_copy(&base, "v2.0.0", true);
        remove_retired_owned_files(&mut retry).expect("retire restored template");
        finish_recovery(retry);
        assert!(!path.exists());
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn rollback_never_replaces_a_concurrent_save_at_a_retired_path() {
        let base = journal_scratch("retired-conflict");
        let mut first = begin_copy(&base, "v1.0.0", false);
        copy_config(&mut first, &[template("retired.toml", b"retired")], false).expect("copy");
        interrupt(first);
        let mut retry = begin_copy(&base, "v2.0.0", true);
        remove_retired_owned_files(&mut retry).expect("capture");
        let held = rel_path(&retry.root, &retry.removed[0].captured_rel);
        let path = base.join(CONFIG_DIR_NAME).join("config/retired.toml");
        fs::write(&path, b"editor").expect("save");
        let problems = retry.roll_back();
        assert!(
            problems
                .iter()
                .any(|problem| problem.contains(&held.display().to_string())),
            "{problems:?}"
        );
        assert_eq!(fs::read(&path).expect("concurrent save"), b"editor");
        assert_eq!(fs::read(&held).expect("held original"), b"retired");
        assert_eq!(read_marker(&base).owned.len(), 3);
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn recovery_refuses_an_edited_retired_file() {
        let base = journal_scratch("retired-edited");
        let mut first = begin_copy(&base, "v1.0.0", false);
        copy_config(&mut first, &[template("retired.toml", b"retired")], false).expect("copy");
        interrupt(first);
        let path = base.join(CONFIG_DIR_NAME).join("config/retired.toml");
        fs::write(&path, b"edited").expect("edit");
        let mut retry = begin_copy(&base, "v2.0.0", true);
        let err = remove_retired_owned_files(&mut retry).expect_err("edited file");
        assert!(err.to_string().contains("refusing recovery"), "{err}");
        assert!(retry.roll_back().is_empty());
        assert_eq!(fs::read(&path).expect("left as it is"), b"edited");
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn missing_or_replaced_rollback_destinations_keep_the_marker() {
        for change in ["move", "replace", "unlink"] {
            let base = journal_scratch(change);
            let mut journal = begin_copy(&base, "v1.0.0", true);
            let cfg = base.join(CONFIG_DIR_NAME);
            let layer = cfg.join("config");
            let moved = cfg.join("moved");
            let path = layer.join("project.toml");
            fs::write(&path, b"original").expect("original");
            copy_config(&mut journal, &[template("project.toml", b"v1")], true).expect("replace");
            if change == "unlink" {
                fs::remove_file(&path).expect("unlink");
            } else {
                fs::rename(&layer, &moved).expect("move layer");
                if change == "replace" {
                    fs::create_dir(&layer).expect("replacement");
                    fs::write(&path, b"theirs").expect("other file");
                }
            }
            assert!(!journal.roll_back().is_empty(), "{change}");
            assert!(cfg.join(INIT_IN_PROGRESS_FILE_NAME).is_file());
            if change == "replace" {
                assert_eq!(fs::read(&path).expect("replacement"), b"theirs");
                fs::rename(&layer, cfg.join("other")).expect("move replacement");
            }
            if moved.exists() {
                fs::rename(&moved, &layer).expect("return layer");
            }
            refuse_incomplete_init(&Dir::open(&base).expect("repo"), false)
                .expect_err("plain retry");
            fs::remove_dir_all(base).expect("cleanup");
        }
    }

    #[test]
    fn marker_updates_reuse_the_staged_digest() {
        let base = journal_scratch("staged-digest");
        let src = base.join("templates");
        fs::create_dir(&src).expect("mkdir");
        fs::write(src.join("a.toml"), b"first").expect("write");
        fs::write(src.join("b.toml"), b"second").expect("write");
        let mut staged = stage_template_tree(&Dir::open(&src).expect("src")).expect("stage");
        let StagedTemplate::File { sha256, .. } = &mut staged[0] else {
            panic!("first template")
        };
        assert_eq!(*sha256, sha256_hex(b"first"));
        // A distinct sentinel makes recomputing the first digest on either update observable.
        let sentinel = sha256_hex(b"sentinel");
        *sha256 = sentinel.clone();
        let mut journal = begin_copy(&base, "v1.0.0", false);
        copy_config(&mut journal, &staged, false).expect("copy");
        let owned = read_marker(&base).owned;
        assert_eq!(owned[0].sha256, sentinel);
        assert_eq!(owned[1].sha256, sha256_hex(b"second"));
        interrupt(journal);
        fs::remove_dir_all(base).expect("cleanup");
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
            publish_template(
                &dst,
                "project.toml",
                &mut &b"template"[..],
                false,
                &mut |_, _| Ok(())
            )
            .expect("kept as found")
            .is_none()
        );
        assert_eq!(
            fs::read_to_string(base.join("project.toml")).expect("read"),
            "the editor's"
        );
        fs::create_dir(base.join("taken-dir")).expect("mkdir");
        let err = publish_template(
            &dst,
            "taken-dir",
            &mut &b"template"[..],
            false,
            &mut |_, _| Ok(()),
        )
        .expect_err("not a regular file");
        assert!(matches!(err, HachiError::AlreadyExists(_)), "{err}");
        assert!(
            publish_template(
                &dst,
                "new.toml",
                &mut &b"template"[..],
                false,
                &mut |_, _| Ok(())
            )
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
        let err = publish_init_manifest(&dst, &pin, false, None).expect_err("a manifest appeared");
        assert!(
            matches!(&err, HachiError::AlreadyExists(message) if message.contains("--force")),
            "{err}"
        );
        assert_eq!(
            fs::read_to_string(base.join(MANIFEST_FILE_NAME)).expect("read"),
            "# the editor's pin\n"
        );
        // `--force` replaces both.
        publish_init_manifest(&dst, &pin, true, None).expect("forced");
        assert!(
            fs::read_to_string(base.join(MANIFEST_FILE_NAME))
                .expect("read")
                .contains("version = \"v0.10.0\"")
        );
        assert!(
            publish_template(
                &dst,
                "project.toml",
                &mut &b"template"[..],
                true,
                &mut |_, _| Ok(())
            )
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
