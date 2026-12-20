//! Stage all sources, preflight both layers, then publish through held descriptors.
use super::*;
use crate::pin::{create_manifest_in, write_manifest_in};
use shared_platform_infrastructure::publication::{Publication, publish_in};
use std::{
    fs::File,
    io::{self, Read},
};

/// Publish `hachi init`'s pin manifest in the destination's configuration directory `config`.
///
/// With `force` an existing manifest is replaced (see [`write_manifest_in`]). Without it the
/// manifest is only ever created, all the way to the final write: one that appeared after the
/// checks above (an editor saving it, say, which the init lock does not hold off) is refused and
/// kept as it is, never replaced (see [`create_manifest_in`]).
pub(super) fn publish_init_manifest(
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
pub(super) fn publish_template(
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
pub(super) struct DestinationDir {
    pub(super) dir: Dir,
    pub(super) created: bool,
}

/// The destination directory `name` below the held directory `parent`, opened without following
/// a symlink: `Ok(None)` when it does not exist yet (only while `pass` is the preflight, which
/// writes nothing; the copy creates it). A symlink, or anything else that is no directory, is
/// refused.
pub(super) fn destination_dir(
    parent: &Dir,
    name: &str,
    pass: TemplatePass,
) -> Result<Option<DestinationDir>> {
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

/// One pass over a template tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TemplatePass {
    /// Validate every destination entry without writing anything.
    Preflight,
    /// Validate again and write.
    Copy,
}

/// One entry of a template tree staged in memory before `hachi init` writes anything.
pub(super) enum StagedTemplate {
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
pub(super) fn stage_template_tree(src: &Dir) -> Result<Vec<StagedTemplate>> {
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

pub(super) fn template_changed(path: &Path) -> HachiError {
    HachiError::StackTree(format!(
        "template {} changed while it was being copied",
        path.display()
    ))
}

/// The bytes of the opened file `file`, exactly as many as it held when it was opened.
pub(super) fn read_exact_to_end(file: File, len: u64, path: &Path) -> Result<Vec<u8>> {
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
pub(super) fn preflight_template_dir(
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
pub(super) fn copy_staged_template_dir(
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

/// The bytes of an opened file, exactly as many as it held when it was opened.
///
/// A file that turns out shorter, or longer, changed after it was opened: reading it then fails
/// and sets `changed`, so a copy of it is refused rather than written as a mix of two versions.
pub(super) struct ExactLength {
    file: File,
    left: u64,
    pub(super) changed: bool,
}

impl ExactLength {
    pub(super) fn new(file: File, len: u64) -> Self {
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
