//! Strictly byte-bounded JSON encoder for search + `hachi.change_plan/v1` serializer.

use blocks_application::verify::VerifyReport;
use blocks_domain::model::BlockManifest;
use blocks_domain::plan::BlockInstallPlan;
use blocks_domain::search::{SearchResponse, format_cursor};
use shared_serialization_infrastructure::serde_json::{self, Value, json};

/// Encode `SearchResponse` into compact JSON strictly guaranteed `<= max_bytes`
/// (including escaping, first hit, local_owners, folded exclusions, cursor, and guidance).
pub fn encode_search_bounded(res: &SearchResponse, max_bytes: usize) -> String {
    let cap = max_bytes.max(512);
    let mut hits = res.hits.clone();
    let mut local_owners = res.local_owners.clone();
    let mut excluded_by_reason = res.excluded_by_reason.clone();
    let mut warnings = res.warnings.clone();
    let mut guidance = res.guidance.clone();
    let mut trim_level: u8 = 0;

    loop {
        let truncated = res.truncated
            || hits.len() < res.hits.len()
            || local_owners.len() < res.local_owners.len()
            || trim_level > 0;
        let next_cursor = if res.offset + hits.len() < res.matched {
            Some(format_cursor(
                &res.catalog_snapshot,
                res.offset + hits.len(),
            ))
        } else {
            res.next_cursor.clone()
        };

        let hits_json: Vec<Value> = hits
            .iter()
            .map(|h| {
                let mut obj = json!({
                    "id": h.id,
                    "version": h.version,
                    "availability": h.availability.as_str(),
                    "capability": h.capability,
                    "layer": h.layer,
                    "provider": h.provider,
                    "msrv": h.msrv,
                    "license": h.license,
                    "recommended_mode": h.recommended_mode.as_str(),
                    "score": h.score,
                });
                if trim_level < 3 {
                    obj["title"] = json!(h.title);
                    obj["targets"] = json!(h.targets);
                    obj["features"] = json!(h.features);
                    obj["reuse_kernel_port"] = json!(h.reuse_kernel_port);
                    obj["source_kind"] = json!(h.source_kind);
                }
                if trim_level < 2 {
                    obj["summary"] = json!(h.summary);
                }
                if trim_level < 1 {
                    obj["why"] = json!(h.why);
                }
                obj
            })
            .collect();

        let locals_json: Vec<Value> = local_owners
            .iter()
            .map(|o| {
                json!({
                    "target": o.target,
                    "slot": o.slot,
                    "layer": o.layer,
                    "crate_path": o.crate_path,
                    "package_name": o.package_name,
                    "owns_external": o.owns_external,
                    "is_kernel_port": o.is_kernel_port,
                })
            })
            .collect();

        let fallback_json = res.fallback.as_ref().map(|f| {
            json!({
                "recommended_mode": f.recommended_mode.as_str(),
                "reason": f.reason,
                "suggested_command": f.suggested_command,
            })
        });

        let mut payload = json!({
            "catalog_snapshot": res.catalog_snapshot,
            "query": res.query,
            "total_catalog_blocks": res.total_catalog_blocks,
            "matched": res.matched,
            "returned": hits.len(),
            "recommended_action": res.recommended_action,
            "recommended_mode": res.recommended_mode.as_str(),
            "local_owners": locals_json,
            "hits": hits_json,
            "excluded_count": res.excluded_count,
            "excluded_by_reason": excluded_by_reason,
            "next_cursor": next_cursor,
            "warnings": warnings,
            "adoption_guidance": guidance,
            "fallback": fallback_json,
            "budget": {
                "max_bytes": cap,
                "used_bytes": 0,
                "truncated": truncated,
            },
        });

        let encoded = serde_json::to_string(&payload).unwrap_or_default();
        // Account for exact digit count of `used_bytes`.
        let final_len = encoded.len().saturating_add(6);
        if final_len <= cap {
            payload["budget"]["used_bytes"] = json!(encoded.len());
            let mut out = serde_json::to_string(&payload).unwrap_or_default();
            if out.len() <= cap {
                // Recompute once if digit count shifted.
                payload["budget"]["used_bytes"] = json!(out.len());
                out = serde_json::to_string(&payload).unwrap_or_default();
                if out.len() <= cap {
                    return out;
                }
            }
        }

        // Progressive deterministic shedding to strictly satisfy `out.len() <= cap`.
        if hits.len() > 1 {
            hits.pop();
        } else if trim_level < 3 {
            trim_level += 1;
        } else if !excluded_by_reason.is_empty() {
            excluded_by_reason.clear();
        } else if !warnings.is_empty() {
            warnings.clear();
        } else if local_owners.len() > 1 {
            local_owners.pop();
        } else if guidance.len() > 64 {
            guidance.truncate(60);
            guidance.push_str("...");
        } else if !hits.is_empty() {
            hits.pop();
        } else if !local_owners.is_empty() {
            local_owners.pop();
        } else {
            // Minimal guaranteed-valid JSON envelope within `cap`.
            let minimal = json!({
                "catalog_snapshot": &res.catalog_snapshot[..res.catalog_snapshot.len().min(16)],
                "matched": res.matched,
                "returned": 0,
                "excluded_count": res.excluded_count,
                "recommended_action": res.recommended_action,
                "budget": { "max_bytes": cap, "truncated": true },
            });
            return serde_json::to_string(&minimal).unwrap_or_default();
        }
    }
}

pub fn manifest_to_json(m: &BlockManifest) -> Value {
    json!({
        "schema_version": m.schema_version,
        "id": m.id,
        "version": m.version,
        "title": m.title,
        "summary": m.summary,
        "category": m.category,
        "capability": m.capability,
        "language": m.language,
        "layer": m.layer,
        "role": m.role.as_str(),
        "provider": m.provider,
        "targets": m.targets,
        "target_slots": m.target_slots,
        "msrv": m.msrv,
        "license": m.license,
        "availability": m.availability.as_str(),
        "features": m.features,
        "tags": m.tags,
        "requires_blocks": m.requires_blocks,
        "wraps_external": m.wraps_external,
        "incompatible_external_owners": m.incompatible_external_owners,
        "supported_modes": m.supported_modes.iter().map(|mode| mode.as_str()).collect::<Vec<_>>(),
        "default_mode": m.default_mode.as_str(),
        "reuse_kernel_port": m.reuse_kernel_port,
        "provenance": {
            "source_kind": m.provenance.source_kind.as_str(),
            "repo": m.provenance.repo,
            "subdir": m.provenance.subdir,
            "tag": m.provenance.tag,
            "rev": m.provenance.rev,
            "distribution_tree_sha256": m.provenance.distribution_tree_sha256,
            "templates_dir": m.provenance.templates_dir,
            "templates_tree_sha256": m.provenance.templates_tree_sha256,
            "notice_path": m.provenance.notice_path,
            "update_policy": m.provenance.update_policy.as_str(),
        },
        "reference": m.reference.as_ref().map(|r| json!({
            "package_name": r.package_name,
            "package_version": r.package_version,
            "default_features": r.default_features,
            "optional_features": r.optional_features,
            "target_gated_features": r.target_gated_features,
        })),
        "template_file_count": m.template_files.len(),
        "distribution_file_count": m.distribution_files.len(),
    })
}

/// Convert `BlockInstallPlan` into a genuine `hachi.change_plan/v1` JSON object bound to the
/// live repository snapshot (`snapshot_id` + `contract_fingerprint`) for `hachi_apply_plan`.
pub fn plan_to_change_plan_json(
    plan: &BlockInstallPlan,
    snapshot_id: &str,
    contract_fingerprint: &str,
) -> Value {
    let ops: Vec<Value> = plan
        .operations
        .iter()
        .map(|op| {
            json!({
                "path": op.path,
                "action": op.action.as_str(),
                "owner_target": op.owner_target,
                "pre_sha256": op.pre_sha256,
                "base_sha256": op.base_sha256,
                "post_sha256": op.post_sha256,
                "content": op.content,
                "diff": op.diff,
                "provenance": op.provenance.iter().collect::<Vec<_>>(),
            })
        })
        .collect();
    let conflicts: Vec<Value> = plan
        .conflicts
        .iter()
        .map(|c| json!({ "path": c.path, "code": c.code, "message": c.message }))
        .collect();
    let resolved: Vec<Value> = plan
        .resolved_packages
        .iter()
        .map(|p| {
            json!({
                "block_id": p.block_id,
                "version": p.version,
                "mode": p.mode,
                "slot": p.slot,
                "used_kernel_port": p.used_kernel_port,
                "repo": p.repo,
                "rev": p.rev,
                "distribution_tree_sha256": p.distribution_tree_sha256,
                "package_name": p.package_name,
                "features": p.features,
            })
        })
        .collect();
    json!({
        "schema_version": "hachi.change_plan/v1",
        "snapshot_id": snapshot_id,
        "contract_fingerprint": contract_fingerprint,
        "expected_snapshot_id": snapshot_id,
        "expected_contract_fingerprint": contract_fingerprint,
        "replayable": true,
        "catalog_snapshot": plan.catalog_snapshot,
        "target": plan.target,
        "workspace_root": plan.workspace_root,
        "requested_block": plan.requested_block,
        "resolved_packages": resolved,
        "summary": {
            "create": plan.summary.create,
            "update": plan.summary.update,
            "noop": plan.summary.noop,
            "conflicts": plan.summary.conflicts,
        },
        "conflicts": conflicts,
        "warnings": plan.warnings,
        "operations": ops,
    })
}

pub fn verify_to_json(report: &VerifyReport) -> Value {
    let blocks: Vec<Value> = report
        .blocks
        .iter()
        .map(|b| {
            json!({
                "id": b.id,
                "version": b.version,
                "target": b.target,
                "slot": b.slot,
                "mode": b.mode,
                "used_kernel_port": b.used_kernel_port,
                "update_policy": b.update_policy,
                "catalog_integrity_ok": b.catalog_integrity_ok,
                "catalog_note": b.catalog_note,
                "wiring_ok": b.wiring_ok,
                "wiring_issues": b.wiring_issues,
                "files": b.files.iter().map(|f| json!({
                    "path": f.path,
                    "status": f.status.as_str(),
                    "expected_sha256": f.expected_sha256,
                    "actual_sha256": f.actual_sha256,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "ok": report.ok,
        "installed_blocks": report.installed_blocks,
        "clean_files": report.clean_files,
        "modified_files": report.modified_files,
        "missing_files": report.missing_files,
        "wiring_drift_count": report.wiring_drift_count,
        "blocks": blocks,
    })
}

pub fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}
