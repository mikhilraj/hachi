//! Workflow evidence comes from the full graph, never a truncated MCP response.
use super::*;
use std::io::{Read, Seek, SeekFrom};

#[derive(Debug)]
pub(crate) struct DiffInspection {
    pub(crate) count: usize,
    pub(crate) ok: bool,
    pub(crate) digest: [u8; 32],
    pub(crate) opaque_paths: bool,
    pub(crate) nested_depth_exceeded: bool,
    pub(crate) nested_git_failed: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Inspection {
    pub(crate) targets: usize,
    pub(crate) contracts: usize,
    pub(crate) rules: usize,
    pub(crate) templates: usize,
    pub(crate) checks: usize,
    pub(crate) bindings_ok: bool,
    pub(crate) contracts_ok: bool,
    pub(crate) modules_ok: bool,
    pub(crate) module_found: bool,
    pub(crate) comments: usize,
    pub(crate) layouts: usize,
}

impl ArchGraph {
    pub(super) fn unresolved(&self, node: NodeIndex) -> bool {
        self.graph
            .edges(node)
            .any(|e| e.weight().provenance == Unresolved)
    }

    fn valid_membership(&self, row: &ModuleSummary) -> bool {
        self.feature_ids.as_ref().is_none_or(|ids| {
            row.features.iter().all(|id| {
                ids.get(id)
                    .is_some_and(|active| *active || row.phase == "2")
            })
        })
    }

    pub(crate) fn inspect_scope(
        &self,
        target: Option<&str>,
        module: Option<&str>,
    ) -> Result<Inspection> {
        let mut selection = review::Selection::default();
        selection.targets.extend(
            self.active_targets()
                .iter()
                .map(String::as_str)
                .filter(|t| *t == ARBITER || target.is_none_or(|name| name == *t)),
        );
        let mut report = Inspection {
            targets: selection.targets.len().saturating_sub(1),
            bindings_ok: true,
            contracts_ok: !self.invalid_contracts,
            modules_ok: !self.scope.invalid_modules
                && !self.scope.pending_targets
                && !self.pending_feature_scope,
            ..Default::default()
        };
        let mut modules = BTreeSet::new();
        for row in &self.scope.modules {
            if target.is_none_or(|t| t == row.target) {
                report.modules_ok &= modules.insert((row.target.as_str(), row.name.as_str()))
                    && !row.pending_identity
                    && !row.invalid_phase
                    && !row.invalid_features
                    && !row.invalid_layers
                    && self.valid_membership(row);
            }
        }
        report.module_found = match (target, module) {
            (Some(target), Some(name)) => modules.contains(&(target, name)),
            _ => !modules.is_empty(),
        };
        for i in self.graph.node_indices() {
            let node = &self.graph[i];
            match node.kind {
                Kind::Contract => {
                    report.contracts += 1;
                    report.contracts_ok &= !self.unresolved(i)
                        && !self
                            .declarations
                            .resolved
                            .get(&i)
                            .is_some_and(bindings::Bindings::conflicting_owners);
                }
                Kind::Target if selection.targets.contains(node.target.as_str()) => {
                    report.bindings_ok &= !self.unresolved(i);
                }
                Kind::ChecklistRow if self.applicable(i, &selection, |_| true) => {
                    report.checks += 1
                }
                Kind::FolderStructure if node.applies_to(&selection.targets) => report.layouts += 1,
                Kind::Template
                    if node.applies_to(&selection.targets)
                        && node.path.contains("/comment-structures/") =>
                {
                    report.comments += 1
                }
                _ => {}
            }
        }
        let terms = module.map(|m| vec![m.to_lowercase()]).unwrap_or_default();
        let [rules, templates, _, _] = self.rank(&selection, |_| &terms, None)?;
        report.rules = rules.len();
        report.templates = templates.len();
        Ok(report)
    }

    pub(crate) fn inspect_diff(&self, repo: &Dir, base: Option<&str>) -> Result<DiffInspection> {
        diff::inspect(self, repo, base)
    }

    pub(crate) fn inspect_artifact(
        &self,
        repo: &Path,
        path: &str,
    ) -> Result<(Option<[u8; 32]>, bool)> {
        let root = Dir::open(repo)?;
        let (path, exists) = review::checked_path(&root, path)?;
        let mut review = review::Review::default();
        review.add(self, &path, !exists);
        if !exists {
            return Ok((None, false));
        }
        let parts = path_components(&path);
        let (file, parents) = parts.split_last().unwrap();
        let Some((file, len)) = root
            .walk(parents)?
            .map(|d| d.open_file(file))
            .transpose()?
            .flatten()
        else {
            return Ok((None, false));
        };
        Ok((
            Some(HashBudget::default().file_digest(file, len, &repo.join(&path))?),
            len > 0 && !review.has_errors(self),
        ))
    }
}

const SAMPLE_BYTES: u64 = 64 * 1024;
const MAX_SAMPLED_BYTES: u64 = 8 * 1024 * 1024;

pub(super) struct HashBudget {
    remaining: u64,
    sample_remaining: u64,
}

impl Default for HashBudget {
    fn default() -> Self {
        Self {
            remaining: MAX_QUERY_RESPONSE_BYTES,
            sample_remaining: MAX_SAMPLED_BYTES,
        }
    }
}

impl HashBudget {
    pub(super) fn file_digest(
        &mut self,
        mut file: File,
        len: u64,
        path: &Path,
    ) -> Result<[u8; 32]> {
        let io = |e| HachiError::io(path, e);
        let meta = file.metadata().map_err(io)?;
        let mut digest = Sha256::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // Git distinguishes regular files by the owner's execute bit.
            digest.update([u8::from(meta.mode() & 0o100 != 0)]);
        }
        let full = len <= MAX_QUERY_FILE_BYTES && len <= self.remaining;
        if full {
            self.remaining -= len;
            digest.update(b"full");
            hash_bytes(&mut file, len, path, &mut digest)?;
        } else {
            let time = meta.modified().map_err(io)?;
            let elapsed = time.duration_since(std::time::UNIX_EPOCH);
            digest.update(len.to_le_bytes());
            digest.update([u8::from(elapsed.is_err())]);
            let duration = elapsed.unwrap_or_else(|e| e.duration());
            digest.update(duration.as_secs().to_le_bytes());
            digest.update(duration.subsec_nanos().to_le_bytes());
            let bytes = len.min(2 * SAMPLE_BYTES);
            if bytes <= self.sample_remaining {
                self.sample_remaining -= bytes;
                digest.update(b"sample");
                if bytes == len {
                    hash_bytes(&mut file, len, path, &mut digest)?;
                } else {
                    hash_bytes(&mut file, SAMPLE_BYTES, path, &mut digest)?;
                    file.seek(SeekFrom::Start(len - SAMPLE_BYTES)).map_err(io)?;
                    hash_bytes(&mut file, SAMPLE_BYTES, path, &mut digest)?;
                }
            } else {
                digest.update(b"metadata");
            }
        }
        let after = file.metadata().map_err(io)?;
        if meta.len() != len
            || after.len() != len
            || (!full && after.modified().map_err(io)? != meta.modified().map_err(io)?)
        {
            return Err(HachiError::InvalidArgument(
                "file changed during inspection".into(),
            ));
        }
        Ok(digest.finalize().into())
    }
}

fn hash_bytes(file: &mut File, mut bytes: u64, path: &Path, digest: &mut Sha256) -> Result<()> {
    let mut buffer = [0; 16384];
    while bytes > 0 {
        check_cancelled()?;
        let n = bytes.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..n])
            .map_err(|e| HachiError::io(path, e))?;
        digest.update(&buffer[..n]);
        bytes -= n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn file_digest_uses_only_metadata_after_sample_budget_runs_out() {
        let path = std::env::temp_dir().join(crate::pin::temp_name("metadata"));
        let mut file = File::create_new(&path).unwrap();
        let len = 3 * SAMPLE_BYTES;
        file.set_len(len).unwrap();
        let mut budget = HashBudget {
            remaining: 0,
            sample_remaining: 2 * SAMPLE_BYTES,
        };
        let sampled = budget
            .file_digest(File::open(&path).unwrap(), len, &path)
            .unwrap();
        assert_eq!(budget.sample_remaining, 0);

        // Any attempt to read content through this handle would fail.
        let mut metadata_only = || {
            let handle = File::options().write(true).open(&path).unwrap();
            budget.file_digest(handle, len, &path).unwrap()
        };
        let time = file.metadata().unwrap().modified().unwrap();
        let initial = metadata_only();
        assert_ne!(initial, sampled);
        file.write_all(b"x").unwrap();
        file.set_modified(time).unwrap();
        assert_eq!(initial, metadata_only());
        file.set_modified(time + std::time::Duration::from_secs(2))
            .unwrap();
        assert_ne!(initial, metadata_only());
        drop(file);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn file_digest_samples_both_ends_past_either_limit() {
        let path = std::env::temp_dir().join(crate::pin::temp_name("sample"));
        let mut file = File::create_new(&path).unwrap();
        for (len, remaining) in [
            (MAX_QUERY_FILE_BYTES + 1, MAX_QUERY_RESPONSE_BYTES),
            (3 * SAMPLE_BYTES, 0),
        ] {
            file.set_len(0).unwrap();
            file.set_len(len).unwrap();
            let time = file.metadata().unwrap().modified().unwrap();
            let digest = || {
                let mut budget = HashBudget {
                    remaining,
                    ..Default::default()
                };
                let hash = budget
                    .file_digest(File::open(&path).unwrap(), len, &path)
                    .unwrap();
                assert_eq!(budget.remaining, remaining);
                hash
            };
            let initial = digest();
            // Hold metadata fixed to isolate which bytes enter the fingerprint.
            let mut edit = |offset| {
                file.seek(SeekFrom::Start(offset)).unwrap();
                file.write_all(b"x").unwrap();
                file.set_modified(time).unwrap();
                digest()
            };
            assert_eq!(initial, edit(len / 2));
            let first = edit(SAMPLE_BYTES - 1);
            assert_ne!(initial, first);
            let last = edit(len - SAMPLE_BYTES);
            assert_ne!(first, last);
            file.set_modified(time + std::time::Duration::from_secs(2))
                .unwrap();
            assert_ne!(last, digest());
        }
        drop(file);
        fs::remove_file(path).unwrap();
    }
}
