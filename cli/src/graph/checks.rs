//! Workflow evidence comes from the full graph, never a truncated MCP response.
use super::*;
use std::io::Read;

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
            modules_ok: true,
            ..Default::default()
        };
        let mut modules = BTreeSet::new();
        for row in &self.scope.modules {
            if target.is_none_or(|t| t == row.target) && module.is_none_or(|m| m == row.name) {
                report.module_found = true;
                report.modules_ok &=
                    !row.name.trim().is_empty() && modules.insert((&row.target, &row.name));
            }
        }
        for i in self.graph.node_indices() {
            let node = &self.graph[i];
            match node.kind {
                Kind::Contract => {
                    report.contracts += 1;
                    report.contracts_ok &= !self.unresolved(i);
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

    pub(crate) fn inspect_diff(
        &self,
        repo: &Path,
        base: Option<&str>,
    ) -> Result<(usize, bool, [u8; 32])> {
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
        let Some((mut file, len)) = root
            .walk(parents)?
            .map(|d| d.open_file(file))
            .transpose()?
            .flatten()
        else {
            return Ok((None, false));
        };
        let mut digest = Sha256::new();
        let mut buffer = [0; 16384];
        let mut size = 0;
        loop {
            check_cancelled()?;
            let n = file
                .read(&mut buffer)
                .map_err(|e| HachiError::io(repo.join(&path), e))?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if size > len {
                break;
            }
            digest.update(&buffer[..n]);
        }
        if size != len {
            return Err(HachiError::InvalidArgument(
                "artifact changed during inspection".into(),
            ));
        }
        Ok((
            Some(digest.finalize().into()),
            len > 0 && !review.has_errors(self),
        ))
    }
}
