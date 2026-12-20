//! Composition root bridging `blocks-*` use cases with `ResolvedStack` leases and `GraphCache::apply_plan`.

use crate::cache::resolve_stack;
use crate::error::{HachiError, Result};
use crate::graph::GraphCache;
use crate::pin::discover_repo_root;
use blocks_application::domain::model::{BlockRole, InstallMode};
use blocks_application::domain::search::SearchQuery;
use blocks_application::install::{InstallRequest, ReferenceSourceMode, plan_install};
use blocks_application::search::{search_catalog, show_block};
use blocks_application::verify::verify_workspace;
use blocks_infrastructure::catalog_fs::LeasedCatalogStore;
use blocks_infrastructure::digest::Sha256Digest;
use blocks_infrastructure::json::{
    encode_search_bounded, manifest_to_json, plan_to_change_plan_json, pretty, verify_to_json,
};
use blocks_infrastructure::workspace_fs::FsWorkspaceStore;
use blocks_presentation::text::{render_manifest, render_plan, render_search, render_verify};
use shared_cli_presentation::BlocksAction;
use shared_serialization_infrastructure::serde_json::{self, Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// CLI dispatch for `hachi blocks {search, show, install, verify}`.
pub fn run_blocks_action(
    repo_dir: &Path,
    offline: bool,
    action: BlocksAction,
) -> Result<(String, bool)> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let workspace = FsWorkspaceStore::new(&repo_root);

    match action {
        BlocksAction::Search {
            query,
            target,
            language,
            layer,
            role,
            provider,
            msrv,
            licenses,
            mode,
            installable_only,
            features,
            cursor,
            limit,
            max_bytes,
            extra_catalogs,
            cache_dirs,
            format,
        } => {
            let catalog = LeasedCatalogStore::new(
                resolved.stack_dir(),
                extra_catalogs,
                Some(&repo_root),
                cache_dirs,
            );
            let q = SearchQuery {
                query,
                target,
                language,
                layer,
                role: parse_opt_role(role.as_deref())?,
                provider,
                msrv,
                license_allowlist: licenses,
                mode: parse_opt_mode(mode.as_deref())?,
                installable_only,
                required_features: features,
                cursor,
                limit,
                max_bytes,
            };
            let res = search_catalog(&catalog, &workspace, &q)?;
            let rendered = if format == "text" {
                render_search(&res)
            } else {
                encode_search_bounded(&res, max_bytes)
            };
            Ok((rendered, true))
        }
        BlocksAction::Show {
            id,
            extra_catalogs,
            cache_dirs,
            format,
        } => {
            let catalog = LeasedCatalogStore::new(
                resolved.stack_dir(),
                extra_catalogs,
                Some(&repo_root),
                cache_dirs,
            );
            let manifest = show_block(&catalog, &id)?;
            let rendered = if format == "text" {
                render_manifest(&manifest)
            } else {
                pretty(&manifest_to_json(&manifest))
            };
            Ok((rendered, true))
        }
        BlocksAction::Install {
            id,
            target,
            workspace_root,
            mode,
            reference_source,
            reference_git_url,
            features,
            msrv,
            licenses,
            approve,
            extra_catalogs,
            cache_dirs,
            format,
        } => {
            let catalog = LeasedCatalogStore::new(
                resolved.stack_dir(),
                extra_catalogs,
                Some(&repo_root),
                cache_dirs,
            );
            let req = InstallRequest {
                block_id: id,
                target,
                workspace_root,
                mode: parse_opt_mode(mode.as_deref())?,
                reference_source: parse_ref_source(&reference_source)?,
                reference_git_override: reference_git_url,
                requested_features: features,
                msrv,
                license_allowlist: licenses,
            };
            let plan = plan_install(&catalog, &workspace, &Sha256Digest, &req)?;

            // Bind the ChangePlan to the live repository snapshot & contract fingerprint.
            let graphs = GraphCache::default();
            let snap = graphs.snapshot(&repo_root)?;
            let change_plan =
                plan_to_change_plan_json(&plan, &snap.snapshot_id, &snap.contract_fingerprint);

            if approve {
                if !plan.conflicts.is_empty() {
                    return Err(HachiError::InvalidArgument(format!(
                        "refusing to apply install plan with {} conflict(s): {}",
                        plan.conflicts.len(),
                        plan.conflicts
                            .iter()
                            .map(|c| c.message.as_str())
                            .collect::<Vec<_>>()
                            .join("; ")
                    )));
                }
                let mut apply_args = Map::new();
                apply_args.insert("plan".into(), change_plan);
                apply_args.insert("approve".into(), Value::Bool(true));
                apply_args.insert(
                    "expected_snapshot_id".into(),
                    Value::String(snap.snapshot_id.clone()),
                );
                apply_args.insert(
                    "expected_contract_fingerprint".into(),
                    Value::String(snap.contract_fingerprint.clone()),
                );
                let report = graphs.apply_plan(&repo_root, &apply_args, &AtomicBool::new(false))?;
                let reply = catalog_presentation::apply::Reply::from(report);
                let (ok, receipt) = format_apply_receipt(reply, &plan.catalog_snapshot);
                return Ok((pretty(&receipt), ok));
            }

            let ok = plan.conflicts.is_empty();
            let rendered = if format == "text" {
                render_plan(&plan)
            } else {
                pretty(&change_plan)
            };
            Ok((rendered, ok))
        }
        BlocksAction::Verify {
            extra_catalogs,
            cache_dirs,
            format,
        } => {
            let catalog = LeasedCatalogStore::new(
                resolved.stack_dir(),
                extra_catalogs,
                Some(&repo_root),
                cache_dirs,
            );
            let report = verify_workspace(&catalog, &workspace, &Sha256Digest)?;
            let ok = report.ok;
            let rendered = if format == "text" {
                render_verify(&report)
            } else {
                pretty(&verify_to_json(&report))
            };
            Ok((rendered, ok))
        }
    }
}

/// MCP handler for `hachi_blocks_search`: strictly bounded JSON (`<= max_bytes`).
pub(crate) fn mcp_search(
    repo_dir: &Path,
    offline: bool,
    query: SearchQuery,
    extra_catalogs: Vec<PathBuf>,
    cache_dirs: Vec<PathBuf>,
) -> Result<String> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let catalog = LeasedCatalogStore::new(
        resolved.stack_dir(),
        extra_catalogs,
        Some(&repo_root),
        cache_dirs,
    );
    let workspace = FsWorkspaceStore::new(&repo_root);
    let max_bytes = query.max_bytes;
    let res = search_catalog(&catalog, &workspace, &query)?;
    Ok(encode_search_bounded(&res, max_bytes))
}

/// MCP handler for `hachi_blocks_show`: full manifest on demand.
pub(crate) fn mcp_show(
    repo_dir: &Path,
    offline: bool,
    id: &str,
    extra_catalogs: Vec<PathBuf>,
    cache_dirs: Vec<PathBuf>,
) -> Result<Value> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let catalog = LeasedCatalogStore::new(
        resolved.stack_dir(),
        extra_catalogs,
        Some(&repo_root),
        cache_dirs,
    );
    let manifest = show_block(&catalog, id)?;
    Ok(manifest_to_json(&manifest))
}

/// MCP handler for `hachi_blocks_install`: ALWAYS preview-only, returning `hachi.change_plan/v1`
/// bound to `graphs.snapshot(repo)` for single-path transactional execution via `hachi_apply_plan`.
pub(crate) fn mcp_install_preview(
    graphs: &GraphCache,
    repo_dir: &Path,
    offline: bool,
    request: InstallRequest,
    extra_catalogs: Vec<PathBuf>,
    cache_dirs: Vec<PathBuf>,
) -> Result<(Value, bool)> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let catalog = LeasedCatalogStore::new(
        resolved.stack_dir(),
        extra_catalogs,
        Some(&repo_root),
        cache_dirs,
    );
    let workspace = FsWorkspaceStore::new(&repo_root);
    let plan = plan_install(&catalog, &workspace, &Sha256Digest, &request)?;
    let snap = graphs.snapshot(&repo_root)?;
    let ok = plan.conflicts.is_empty();
    let json = plan_to_change_plan_json(&plan, &snap.snapshot_id, &snap.contract_fingerprint);
    Ok((json, ok))
}

/// MCP handler for `hachi_blocks_verify`: verifies files, catalog digests, and live Cargo/owner wiring.
pub(crate) fn mcp_verify(
    repo_dir: &Path,
    offline: bool,
    extra_catalogs: Vec<PathBuf>,
    cache_dirs: Vec<PathBuf>,
) -> Result<(Value, bool)> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let catalog = LeasedCatalogStore::new(
        resolved.stack_dir(),
        extra_catalogs,
        Some(&repo_root),
        cache_dirs,
    );
    let workspace = FsWorkspaceStore::new(&repo_root);
    let report = verify_workspace(&catalog, &workspace, &Sha256Digest)?;
    let ok = report.ok;
    Ok((verify_to_json(&report), ok))
}

pub(crate) fn parse_opt_role(raw: Option<&str>) -> Result<Option<BlockRole>> {
    raw.map(|r| {
        BlockRole::parse(r)
            .ok_or_else(|| HachiError::InvalidArgument(format!("invalid role '{r}'")))
    })
    .transpose()
}

pub(crate) fn parse_opt_mode(raw: Option<&str>) -> Result<Option<InstallMode>> {
    raw.map(|m| {
        InstallMode::parse(m)
            .ok_or_else(|| HachiError::InvalidArgument(format!("invalid mode '{m}'")))
    })
    .transpose()
}

pub(crate) fn parse_ref_source(raw: &str) -> Result<ReferenceSourceMode> {
    match raw {
        "git-rev" => Ok(ReferenceSourceMode::GitRev),
        "version" => Ok(ReferenceSourceMode::VersionPin),
        other => Err(HachiError::InvalidArgument(format!(
            "invalid reference_source '{other}' (expected 'git-rev' or 'version')"
        ))),
    }
}

fn format_apply_receipt(
    reply: catalog_presentation::apply::Reply,
    catalog_snapshot: &str,
) -> (bool, Value) {
    use catalog_presentation::apply::Reply;
    match reply {
        Reply::Error {
            code,
            message,
            rollback,
        } => (
            false,
            json!({
                "status": "error",
                "code": code,
                "message": message,
                "rollback": rollback,
                "catalog_snapshot": catalog_snapshot,
            }),
        ),
        Reply::Success {
            status,
            snapshot_id,
            contract_fingerprint,
            summary,
        } => (
            true,
            json!({
                "status": status,
                "applied": summary.applied,
                "snapshot_id": snapshot_id,
                "contract_fingerprint": contract_fingerprint,
                "catalog_snapshot": catalog_snapshot,
                "summary": {
                    "create": summary.create,
                    "update": summary.update,
                    "delete": summary.delete,
                    "noop": summary.noop,
                },
                "warnings": summary.warnings,
            }),
        ),
    }
}

#[allow(dead_code)]
fn _ensure_json_compiles(_: &serde_json::Value) {}
