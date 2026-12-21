//! Composition root bridging `blocks-*` use cases with `ResolvedStack` leases and `GraphCache::apply_plan`.

use crate::cache::{resolve_stack, resolve_stack_read_only};
use crate::error::{HachiError, Result};
use crate::graph::{GraphCache, resolve_consumer_root};
use blocks_application::domain::model::{BlockRole, InstallMode};
use blocks_application::domain::search::SearchQuery;
use blocks_application::install::{
    InstallRequest, LOCK_REL_PATH, ReferenceSourceMode, plan_install,
};
use blocks_application::ports::WorkspaceStore;
use blocks_application::search::{search_catalog, show_block};
use blocks_application::verify::{verify_workspace, verify_workspace_with_options};
use blocks_infrastructure::catalog_fs::LeasedCatalogStore;
use blocks_infrastructure::digest::Sha256Digest;
use blocks_infrastructure::json::{
    attach_search_guidance, encode_search_bounded, manifest_to_json, plan_to_change_plan_json,
    pretty, verify_to_json,
};
use blocks_infrastructure::workspace_fs::FsWorkspaceStore;
use blocks_presentation::text::{render_manifest, render_plan, render_search, render_verify};
use shared_cli_presentation::BlocksAction;
use shared_digest_infrastructure::{Digest, Sha256};
use shared_serialization_infrastructure::serde_json::{self, Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// CLI dispatch for `hachi blocks {search, show, install, verify}`.
pub fn run_blocks_action(
    repo_dir: &Path,
    offline: bool,
    action: BlocksAction,
) -> Result<(String, bool)> {
    let repo_root = resolve_consumer_root(repo_dir)?;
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
            q.validate()?;
            let res = search_catalog(&catalog, &workspace, &Sha256Digest, &q)?;
            let rendered = if format == "text" {
                truncate_text_utf8(render_search(&res), max_bytes)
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
            coordinate_upgrades,
            plan_sha256,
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
                reference_source: reference_source
                    .as_deref()
                    .map(parse_ref_source)
                    .transpose()?,
                reference_git_override: reference_git_url,
                requested_features: features,
                msrv,
                license_allowlist: licenses,
                coordinate_upgrades,
                expected_plan_sha256: plan_sha256,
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
                            .map(|c| format!("[{}] {}", c.code, c.message))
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
                let (ok, receipt) = format_apply_receipt(
                    reply,
                    &plan.catalog_snapshot,
                    &plan.plan_sha256,
                    &plan.coordinated_lock_keys,
                );
                let rendered = if format == "text" {
                    render_apply_receipt_text(&receipt)
                } else {
                    pretty(&receipt)
                };
                return Ok((rendered, ok));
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

/// MCP handler for `hachi_blocks_search`: strictly bounded JSON (`<= max_bytes`), closed-world read-only.
pub(crate) fn mcp_search(
    repo_dir: &Path,
    query: SearchQuery,
    extra_catalogs: Vec<PathBuf>,
    cache_dirs: Vec<PathBuf>,
) -> Result<String> {
    query.validate()?;
    let repo_root = resolve_consumer_root(repo_dir)?;
    let resolved = resolve_stack_read_only(&repo_root)?;
    let catalog = LeasedCatalogStore::new(
        resolved.stack_dir(),
        extra_catalogs,
        Some(&repo_root),
        cache_dirs,
    );
    let workspace = FsWorkspaceStore::new(&repo_root);
    let max_bytes = query.max_bytes;
    let res = search_catalog(&catalog, &workspace, &Sha256Digest, &query)?;
    Ok(encode_search_bounded(&res, max_bytes))
}

/// MCP handler for `hachi_blocks_show`: full manifest on demand, closed-world read-only.
pub(crate) fn mcp_show(
    repo_dir: &Path,
    id: &str,
    extra_catalogs: Vec<PathBuf>,
    cache_dirs: Vec<PathBuf>,
) -> Result<Value> {
    let repo_root = resolve_consumer_root(repo_dir)?;
    let resolved = resolve_stack_read_only(&repo_root)?;
    let catalog = LeasedCatalogStore::new(
        resolved.stack_dir(),
        extra_catalogs,
        Some(&repo_root),
        cache_dirs,
    );
    let manifest = show_block(&catalog, id)?;
    Ok(manifest_to_json(&manifest))
}

/// MCP handler for `hachi_blocks_install`: ALWAYS preview-only, closed-world read-only,
/// returning `hachi.change_plan/v1` bound to `graphs.snapshot(repo)` for single-path
/// transactional execution via `hachi_apply_plan`.
pub(crate) fn mcp_install_preview(
    graphs: &GraphCache,
    repo_dir: &Path,
    request: InstallRequest,
    extra_catalogs: Vec<PathBuf>,
    cache_dirs: Vec<PathBuf>,
) -> Result<(Value, bool)> {
    let repo_root = resolve_consumer_root(repo_dir)?;
    let resolved = resolve_stack_read_only(&repo_root)?;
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

/// MCP handler for `hachi_blocks_verify`: closed-world read-only verification of files,
/// catalog digests, and live Cargo/owner wiring.
pub(crate) fn mcp_verify(
    repo_dir: &Path,
    extra_catalogs: Vec<PathBuf>,
    cache_dirs: Vec<PathBuf>,
) -> Result<(Value, bool)> {
    let repo_root = resolve_consumer_root(repo_dir)?;
    let resolved = resolve_stack_read_only(&repo_root)?;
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

/// Re-encode a `hachi_blocks_search` JSON payload with workflow `guidance` while keeping the
/// serialized bytes strictly `<= budget.max_bytes` and `budget.used_bytes == encoded.len()`.
pub(crate) fn attach_mcp_search_guidance(value: Value, guidance: Value) -> String {
    attach_search_guidance(value, guidance)
}

/// Snapshot of live building-block ownership and lockfile verification state for `Workflow::Blocks`.
pub(crate) struct WorkflowBlocksEvidence {
    pub digest: [u8; 32],
    pub lock_present: bool,
    pub verify_failed: bool,
    pub installed_blocks: usize,
    pub local_owners: usize,
}

/// Inspect workspace local owners, `dependency-owners.toml` parse validity, and live
/// `.hachi/blocks.lock.toml` verification (closed-world read-only) for `Workflow::Blocks`.
pub(crate) fn inspect_workflow_blocks(
    repo_root: &Path,
    target: Option<&str>,
) -> Result<WorkflowBlocksEvidence> {
    let resolved = resolve_stack_read_only(repo_root)?;
    let catalog = LeasedCatalogStore::new(
        resolved.stack_dir(),
        Vec::new(),
        Some(repo_root),
        Vec::new(),
    );
    let workspace = FsWorkspaceStore::new(repo_root);

    let local_view = workspace.scan_local_owners(target)?;
    let mut owner_keys: Vec<String> = local_view
        .owners
        .iter()
        .map(|o| {
            format!(
                "{}:{}:{}:{}:{}",
                o.target,
                o.slot,
                o.crate_path,
                o.package_name,
                o.owns_external.join(",")
            )
        })
        .collect();
    owner_keys.sort();

    // Fail closed if any active workspace has a malformed `dependency-owners.toml`.
    let mut owners_toml_failed = false;
    let mut owners_toml_fingerprints = Vec::new();
    for ws in ["backend", "sdk", "runtime", "wasm", "desktop", "graphics"] {
        let rel = format!("{ws}/dependency-owners.toml");
        if let Some(raw) = workspace.read_file(&rel)? {
            if raw
                .parse::<shared_serialization_infrastructure::toml::Table>()
                .is_err()
            {
                owners_toml_failed = true;
            }
            owners_toml_fingerprints.push(format!("{rel}:{raw}"));
        }
    }

    let lock_raw = workspace.read_file(LOCK_REL_PATH)?;
    let (lock_present, verify_failed, installed_blocks, verify_fingerprint) = match lock_raw {
        Some(raw) => {
            match verify_workspace_with_options(&catalog, &workspace, &Sha256Digest, false) {
                Ok(report) => (
                    true,
                    !report.ok || owners_toml_failed,
                    report.installed_blocks,
                    format!("lock:{raw}|report:{}", verify_to_json(&report)),
                ),
                Err(err) => (true, true, 0, format!("lock:{raw}|err:{err}")),
            }
        }
        None => (false, owners_toml_failed, 0, "no-lock".to_owned()),
    };

    let mut material = format!(
        "owners={}|owners_toml={}|{}",
        owner_keys.join(";"),
        owners_toml_fingerprints.join("|"),
        verify_fingerprint
    );
    if let Some(t) = target {
        material.push_str("|target=");
        material.push_str(t);
    }

    Ok(WorkflowBlocksEvidence {
        digest: Sha256::digest(material.as_bytes()).into(),
        lock_present,
        verify_failed,
        installed_blocks,
        local_owners: local_view.owners.len(),
    })
}

fn truncate_text_utf8(mut text: String, max_bytes: usize) -> String {
    // Reserve 1 byte for the trailing newline written by CLI `display(...)` so raw stdout stays <= max_bytes.
    let cap = max_bytes.saturating_sub(1);
    if text.len() <= cap {
        return text;
    }
    const SUFFIX: &str = "\n... (truncated to max_bytes)";
    if cap <= SUFFIX.len() {
        let mut end = cap;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        return text;
    }
    let mut end = cap - SUFFIX.len();
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str(SUFFIX);
    text
}

fn render_apply_receipt_text(receipt: &Value) -> String {
    let status = receipt["status"].as_str().unwrap_or("unknown");
    let catalog_snapshot = receipt["catalog_snapshot"].as_str().unwrap_or("");
    if status == "error" {
        let code = receipt["code"].as_str().unwrap_or("error");
        let message = receipt["message"].as_str().unwrap_or("");
        let rollback = receipt["rollback"].as_str().unwrap_or("none");
        return format!(
            "[APPLY ERROR] code={code} rollback={rollback} catalog_snapshot={catalog_snapshot}\n  {message}\n"
        );
    }
    let applied = receipt["applied"].as_bool().unwrap_or(false);
    let snapshot_id = receipt["snapshot_id"].as_str().unwrap_or("");
    let plan_sha256 = receipt["plan_sha256"].as_str().unwrap_or("");
    let create = receipt["summary"]["create"].as_u64().unwrap_or(0);
    let update = receipt["summary"]["update"].as_u64().unwrap_or(0);
    let delete = receipt["summary"]["delete"].as_u64().unwrap_or(0);
    let noop = receipt["summary"]["noop"].as_u64().unwrap_or(0);
    let mut out = format!(
        "[APPLIED] status={status} applied={applied} create={create} update={update} delete={delete} noop={noop}\n  snapshot_id={snapshot_id}\n  catalog_snapshot={catalog_snapshot}\n  plan_sha256={plan_sha256}\n"
    );
    if let Some(coords) = receipt["coordinated_lock_keys"].as_array()
        && !coords.is_empty()
    {
        let joined = coords
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("  coordinated_lock_keys=[{joined}]\n"));
    }
    if let Some(warnings) = receipt["warnings"].as_array() {
        for w in warnings {
            if let Some(msg) = w.as_str() {
                out.push_str(&format!("  warning: {msg}\n"));
            }
        }
    }
    out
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
    plan_sha256: &str,
    coordinated_lock_keys: &[String],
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
                "plan_sha256": plan_sha256,
                "coordinated_lock_keys": coordinated_lock_keys,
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
                "plan_sha256": plan_sha256,
                "coordinated_lock_keys": coordinated_lock_keys,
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
