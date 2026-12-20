//! Reopen recorded directories and undo only entries still owned by this transaction.
use super::templates::ExactLength;
use super::*;
use shared_digest_infrastructure::{Digest, DigestWriter, Sha256, finalize_hex};
use std::{io, path::PathBuf};

/// The current config directory to publish the pin into, after checking that every
/// destination directory and every written or preserved template file `journal` recorded is
/// still, by identity, the entry this run used. A directory or file replaced or removed while
/// another layer copied fails here, before anything is published.
pub(super) fn revalidate_after_copy(repo: &Dir, journal: &InitJournal) -> Result<Dir> {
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

pub(super) fn revalidate_directories(
    repo: &Dir,
    dirs: &HashMap<Vec<String>, EntryIdentity>,
) -> Result<()> {
    let mut dir_rels: Vec<&Vec<String>> = dirs.keys().collect();
    dir_rels.sort();
    for rel in dir_rels {
        reopen_recorded_dir(repo, dirs, rel)?;
    }
    Ok(())
}

/// The directory at the components `rel` below the held directory `root`, reopened one
/// component at a time from `root`.
pub(super) fn open_rel_dir(root: &Dir, rel: &[String]) -> Result<Option<Dir>> {
    if rel.is_empty() {
        return root.try_clone().map(Some);
    }
    let components: Vec<&str> = rel.iter().map(String::as_str).collect();
    root.walk(&components)
}

/// The path of the components `rel` below `root`, for diagnostics.
pub(super) fn rel_path(root: &Dir, rel: &[String]) -> PathBuf {
    rel.iter()
        .fold(root.path().to_path_buf(), |path, part| path.join(part))
}

/// Reopen a destination only if it is still the directory we wrote into.
pub(super) fn reopen_recorded_dir(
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

pub(super) fn restore_removed_file(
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
pub(super) fn roll_back_file(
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
pub(super) fn capture_entry(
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
pub(super) fn restore_captured(parent: &Dir, capture: &str, name: &str) -> Result<()> {
    parent.rename_new(capture, parent, name)
}

/// Remove one directory this run created, at `record.rel` below `root`, when it is still that
/// directory and empty again; a directory another writer replaced or filled is left as it is.
/// Like a file, it is captured by an atomic rename first, so the directory removed is the one
/// whose identity and emptiness were checked.
pub(super) fn remove_created_dir(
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
pub(super) fn file_matches(
    dir: &Dir,
    name: &str,
    identity: EntryIdentity,
    sha256: &str,
) -> Result<bool> {
    Ok(file_digest(dir, name, identity)?.as_deref() == Some(sha256))
}

pub(super) fn file_digest(
    dir: &Dir,
    name: &str,
    identity: EntryIdentity,
) -> Result<Option<String>> {
    let Some((file, len)) = dir.open_file(name)? else {
        return Ok(None);
    };
    let path = dir.path().join(name);
    if shared_platform_infrastructure::dir::file_identity(&file)
        .map_err(|e| HachiError::io(&path, e))?
        != identity
    {
        return Ok(None);
    }
    let mut digest = Sha256::new();
    io::copy(
        &mut ExactLength::new(file, len),
        &mut DigestWriter(&mut digest),
    )
    .map_err(|e| HachiError::io(&path, e))?;
    Ok(Some(finalize_hex(digest)))
}
