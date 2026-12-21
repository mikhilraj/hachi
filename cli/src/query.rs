//! Public query API and composition of catalog, contract and gate services.
use crate::error::Result;
use crate::gates::{GateOutput, run_named_gate};
pub(crate) use catalog_infrastructure::query::QueryRoot;
use catalog_infrastructure::query::resolve_repo_and_stack;
pub use catalog_infrastructure::query::{
    ComplianceChecklistResponse, ComplianceDoc, ComplianceFilter, CrossTargetPrecedenceNote,
    FolderStructureDoc, FolderStructureResponse, MAX_QUERY_RESPONSE_BYTES, ModuleSummary,
    OverrideDocument, ProjectIdentitySummary, RuleDetailResponse, RuleListFilter, RuleListResponse,
    RuleSummary, TaskPackFilter, TemplateResponse, expand_sections, get_compliance_checklist,
    get_folder_structure, get_rule, get_template, list_rules, safe_join_under, task_pack,
};
use std::path::Path;

/// The public graph API and the services used by the host's internal adapters.
pub mod graph {
    pub(crate) use catalog_infrastructure::graph::{
        DEFAULT_BYTES, GraphCache, ImpactFilter, Inspection, MAX_BYTES, MIN_BYTES, commit_log,
        compile, finish_budget, git_sources, guidance_root, relative, resolve_consumer_root,
        validate_base, with_guidance,
    };
    pub use catalog_infrastructure::graph::{
        TaskPackFilter, audit_cli, audit_summary, expand_sections, task_pack,
    };
}

pub type ProjectContext =
    catalog_infrastructure::query::ProjectContext<crate::contracts_artifact::ContractSummary>;

pub fn project_context(repo_path: &Path, offline: bool) -> Result<ProjectContext> {
    catalog_infrastructure::query::project_context_with(
        repo_path,
        offline,
        crate::contracts_artifact::summarize_repo_contracts,
    )
}

/// Tool 7: `hachi_run_gates(repo_path, gate)`, where `gate` is exactly one of the gate names
/// [`run_named_gate`] dispatches.
pub fn run_gates(repo_path: &Path, gate: &str, offline: bool) -> Result<GateOutput> {
    let resolved = resolve_repo_and_stack(repo_path, offline)?;
    run_named_gate(&resolved, gate, offline)
}
