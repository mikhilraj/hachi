//! One destination transaction. Publish the pin last and disarm before cleanup.
mod marker;
mod recovery;
mod templates;
#[cfg(test)]
mod tests;

use super::{INIT_IN_PROGRESS_FILE_NAME, Initialization};
use crate::pin::HachiPin;
use marker::{
    InitMarker, OwnedMarkerFile, existing_template_name, is_retired_name,
    remove_retired_owned_files, stored_file_name, write_init_marker,
};
use recovery::{
    capture_entry, file_digest, file_matches, open_rel_dir, rel_path, remove_created_dir,
    reopen_recorded_dir, restore_captured, restore_removed_file, revalidate_after_copy,
    revalidate_directories, roll_back_file,
};
use shared_digest_infrastructure::sha256_hex;
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::{
    dir::{Dir, EntryIdentity, EntryKind},
    publication::temp_name,
};
use shared_stack_domain::pin::MANIFEST_FILE_NAME;
use shared_text_infrastructure::casefold::name_key as template_name_key;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use templates::{
    TemplatePass, copy_staged_template_dir, destination_dir, preflight_template_dir,
    publish_init_manifest, stage_template_tree, template_changed,
};

pub(super) fn install(
    repo: Dir,
    config_name: &str,
    template_sources: Vec<(&str, Dir)>,
    pin: HachiPin,
    force: bool,
) -> Result<Initialization> {
    let repo_root = repo.path();
    let manifest = repo_root.join(config_name).join(MANIFEST_FILE_NAME);
    // Stage every source template in memory first: an unreadable or changing template fails here,
    // before any destination template or pin is replaced.
    let mut staged_layers = Vec::new();
    for (layer, src) in template_sources {
        staged_layers.push((layer, stage_template_tree(&src)?));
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
    let copied = (|| -> Result<Vec<String>> {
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
        // Disarm before cleanup. Nothing after publication may undo the templates.
        Ok(journal.commit())
    })();
    let warnings = match copied {
        Ok(warnings) => warnings,
        Err(err) => {
            let incomplete = journal.roll_back();
            if incomplete.is_empty() {
                return Err(err);
            }
            return Err(HachiError::StackTree(format!(
                "{err}; rolling the failed `hachi init` back was incomplete: {}",
                incomplete.join("; ")
            )));
        }
    };
    Ok(Initialization {
        manifest,
        pin,
        copied_files,
        skipped_files,
        warnings,
    })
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
    matches!(rel, [name] if shared_stack_domain::pin::is_config_dir_name(name))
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
