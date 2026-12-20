//! Typed requests shared by the CLI, MCP and diff review.
use catalog_domain::paths::path;
pub use catalog_domain::scaffold;
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Trace,
    Audit,
    ResolveContract,
    FinalizeProduct,
    Docs,
    Scaffold,
    Render,
}
impl Command {
    pub fn budget_reads(self) -> bool {
        !matches!(self, Self::Audit | Self::Trace)
    }
}
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub scope: Option<String>,
    pub target: Option<String>,
    pub module: Option<String>,
    pub feature: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub format: Option<String>,
    pub path: Option<String>,
    pub symbol: Option<String>,
    pub rule: Option<String>,
    pub contract: Option<String>,
    pub kind: Option<String>,
    pub name: Option<String>,
    pub license: Option<String>,
    pub output_dir: Option<String>,
    pub template_path: Option<String>,
    pub output_path: Option<String>,
    pub mode: Option<String>,
    pub action: Option<String>,
    pub symbol_kind: Option<String>,
    pub paths: Option<Vec<String>>,
    pub include_comments: Option<bool>,
    pub include_symbols: Option<bool>,
    pub substitutions: BTreeMap<String, String>,
}

impl Request {
    pub fn plan_scope(&self) -> &'static str {
        if self.feature.as_deref().is_some_and(|f| !f.is_empty()) {
            "feature"
        } else if self.target.as_deref().is_none_or(str::is_empty) {
            "repository"
        } else {
            "target"
        }
    }
    pub fn target_selector(&self) -> Result<Option<&str>> {
        if self
            .target
            .as_deref()
            .is_some_and(|t| t.trim() != t || t.is_empty())
        {
            return Err(HachiError::InvalidArgument(
                "invalid target selector".into(),
            ));
        }
        Ok(self.target.as_deref())
    }
    pub fn audit_scope(&self) -> Result<(&str, Vec<String>)> {
        let scope = match self.scope.as_deref().unwrap_or_default() {
            "" => "repo",
            s => s,
        };
        let target = self.target.as_deref().unwrap_or_default();
        let module = self.module.as_deref().unwrap_or_default();
        let feature = self.feature.as_deref().unwrap_or_default();
        let paths: Vec<_> = self
            .paths
            .as_ref()
            .into_iter()
            .flatten()
            .chain(self.path.iter())
            .map(|p| path(p))
            .collect::<Result<_>>()?;
        let valid = match scope {
            "repo" => target.is_empty(),
            "target" => !target.is_empty(),
            "module" => !module.is_empty(),
            "feature" => !feature.is_empty(),
            "path" => !paths.is_empty(),
            "stack-upgrade" => {
                !self.from.as_deref().unwrap_or_default().is_empty()
                    && !self.to.as_deref().unwrap_or_default().is_empty()
            }
            _ => false,
        };
        if !valid
            || [&self.module, &self.feature]
                .iter()
                .any(|value| value.as_ref().is_some_and(|s| s.trim().is_empty()))
            || (scope != "module" && !module.is_empty())
            || (scope != "feature" && !feature.is_empty())
            || (scope != "path" && !paths.is_empty())
            || (scope != "stack-upgrade" && (self.from.is_some() || self.to.is_some()))
        {
            return Err(HachiError::InvalidArgument(
                "missing or inconsistent audit scope selectors".into(),
            ));
        }
        Ok((scope, paths))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audit_scope_checks_selection_and_normalizes_all_paths() {
        let mut query = Request {
            scope: Some("path".into()),
            path: Some("src/./lib.rs".into()),
            paths: Some(vec!["tests//unit".into()]),
            ..Default::default()
        };
        assert_eq!(query.audit_scope().unwrap().1, ["tests/unit", "src/lib.rs"]);
        query.from = Some("base".into());
        assert!(query.audit_scope().is_err());
        query.from = None;
        query.feature = Some("login".into());
        assert!(query.audit_scope().is_err());
    }
}
