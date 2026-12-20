//! Encode and validate interrupted writes, then reconcile the recorded ownership.
use super::templates::read_exact_to_end;
use super::*;
use shared_digest_infrastructure::{Digest, Sha256};
use shared_platform_infrastructure::publication::{Publication, publish_in};
use shared_serialization_infrastructure::{
    serde::{Deserialize, Serialize},
    serde_json,
};
use shared_stack_domain::pin::validate_version_ref;
use shared_text_infrastructure::casefold::case_fold;
use std::collections::BTreeMap;

/// One possible publication. If a replacement is interrupted, either the old or the new
/// identity can still be at the same path. Keep both until the pin is published.
#[derive(Clone, Serialize, Deserialize)]
#[serde(
    crate = "shared_serialization_infrastructure::serde",
    deny_unknown_fields
)]
pub(super) struct OwnedMarkerFile {
    pub(super) rel: Vec<String>,
    pub(super) identity: EntryIdentity,
    pub(super) sha256: String,
    /// A backup and its destination share the same parent. Preserve the actual
    /// directory entry spelling, which can differ from the incoming template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) restore_as: Option<String>,
    /// A holding name that can be retired without restoring an original.
    /// Older markers used the same names for both kinds of file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) retired: bool,
    /// The backup immediately preceding this publication, until rollback
    /// withdraws the destination claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) replaces: Option<String>,
}

impl OwnedMarkerFile {
    pub(super) fn retire_backup(&mut self) {
        if self.restore_as.take().is_some() {
            self.retired = true;
        }
    }
}

pub(super) fn is_retired_name(name: &str) -> bool {
    crate::pin::is_init_artifact(name)
        && case_fold(&name.to_uppercase()).starts_with(".hachi-retired-")
}

#[derive(Serialize, Deserialize)]
#[serde(
    crate = "shared_serialization_infrastructure::serde",
    deny_unknown_fields
)]
pub(super) struct InitMarker {
    pub(super) version: String,
    pub(super) owned: Vec<OwnedMarkerFile>,
    /// Identifies publication if interrupted between the pin rename and cleanup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) pin: Option<EntryIdentity>,
    /// Durable before the first backup unlink. A later pin save is immaterial.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) committed: bool,
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl InitMarker {
    pub(super) fn has_backups(&self) -> bool {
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

    pub(super) fn persist(&self, dir: &Dir, replace: bool) -> Result<(Vec<u8>, EntryIdentity)> {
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

pub(super) fn parse_init_marker(bytes: &[u8], path: &Path) -> Result<InitMarker> {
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
            || !shared_stack_domain::pin::is_config_dir_name(&rel[0])
            || !matches!(rel[1].as_str(), "config" | "product")
            || rel
                .iter()
                .any(|part| shared_platform_infrastructure::dir::component_problem(part).is_some())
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
                || shared_platform_infrastructure::dir::component_problem(name).is_some()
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
pub(super) fn write_init_marker(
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
            let identity = shared_platform_infrastructure::dir::file_identity(&file)
                .map_err(|e| HachiError::io(&path, e))?;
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
pub(super) fn stored_file_name(dir: &Dir, name: &str, identity: EntryIdentity) -> Result<String> {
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

pub(super) fn existing_template_name(parent: &Dir, name: &str) -> Result<Option<String>> {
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
pub(super) fn remove_retired_owned_files(journal: &mut InitJournal) -> Result<()> {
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
