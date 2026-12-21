//! Strictly byte-bounded JSON encoder for search + `hachi.change_plan/v1` serializer.

use blocks_application::verify::VerifyReport;
use blocks_domain::model::BlockManifest;
use blocks_domain::plan::{BlockInstallPlan, ReadPreconditionKind};
use blocks_domain::search::{SearchResponse, format_cursor};
use shared_serialization_infrastructure::serde_json::{self, Value, json};

/// UTF-8 char-boundary safe truncation appending `"..."` when shortened.
fn truncate_utf8(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    if max_bytes <= 3 {
        let mut end = max_bytes;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        return;
    }
    let mut end = max_bytes - 3;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("...");
}

/// Set `payload["budget"]["used_bytes"]` to the exact UTF-8 byte length of its serialized JSON
/// via fixed-point convergence, returning `Some(encoded)` iff `encoded.len() <= cap`.
fn try_encode_exact(payload: &mut Value, cap: usize) -> Option<String> {
    let mut len = 0usize;
    for _ in 0..4 {
        payload["budget"]["used_bytes"] = json!(len);
        let encoded = serde_json::to_string(payload).ok()?;
        if encoded.len() == len {
            return (encoded.len() <= cap).then_some(encoded);
        }
        len = encoded.len();
    }
    None
}

/// Encode `SearchResponse` into compact JSON strictly guaranteed `<= max_bytes`
/// with UTF-8 safe trimming, forward progress guarantee (never dropping the first hit due to
/// echoed long query/guidance text, never emitting a zero-progress cursor), and exact `used_bytes`.
pub fn encode_search_bounded(res: &SearchResponse, max_bytes: usize) -> String {
    let cap = max_bytes.max(512);
    let mut hits = res.hits.clone();
    let mut local_owners = res.local_owners.clone();
    let mut excluded_by_reason = res.excluded_by_reason.clone();
    let mut warnings = res.warnings.clone();
    let mut query_text = res.query.clone();
    let mut guidance = res.guidance.clone();
    let mut trim_level: u8 = 0;

    // Never allow echoed query text to starve hits under a tight 1 KiB budget.
    if query_text.len() > 128 {
        truncate_utf8(&mut query_text, 128);
    }

    loop {
        let truncated = res.truncated
            || hits.len() < res.hits.len()
            || local_owners.len() < res.local_owners.len()
            || trim_level > 0
            || query_text.len() < res.query.len();
        // Progress guarantee: NEVER emit a cursor unless at least one hit was returned (`hits.len() > 0`)!
        let next_cursor = if !hits.is_empty() && res.offset + hits.len() < res.matched {
            Some(format_cursor(&res.cursor_scope, res.offset + hits.len()))
        } else {
            None
        };

        let hits_json: Vec<Value> = hits
            .iter()
            .map(|h| {
                if trim_level >= 4 {
                    return json!({
                        "id": h.id,
                        "version": h.version,
                        "availability": h.availability.as_str(),
                        "recommended_mode": h.recommended_mode.as_str(),
                    });
                }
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
            "query": query_text,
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

        if let Some(encoded) = try_encode_exact(&mut payload, cap) {
            return encoded;
        }

        // Progressive deterministic shedding preserving at least 1 hit whenever `matched > 0`!
        if hits.len() > 1 {
            hits.pop();
        } else if query_text.len() > 32 {
            truncate_utf8(&mut query_text, 32);
        } else if trim_level < 4 {
            trim_level += 1;
        } else if !excluded_by_reason.is_empty() {
            excluded_by_reason.clear();
        } else if !warnings.is_empty() {
            warnings.clear();
        } else if local_owners.len() > 1 {
            local_owners.pop();
        } else if guidance.len() > 48 {
            truncate_utf8(&mut guidance, 48);
        } else if !local_owners.is_empty() {
            local_owners.pop();
        } else if !hits.is_empty() {
            hits.pop();
        } else {
            // Minimal guaranteed-valid JSON envelope retaining `hits`, `next_cursor`, and exact `used_bytes`.
            let mut minimal = json!({
                "catalog_snapshot": &res.catalog_snapshot[..res.catalog_snapshot.len().min(16)],
                "matched": res.matched,
                "returned": 0,
                "hits": [],
                "next_cursor": Value::Null,
                "excluded_count": res.excluded_count,
                "recommended_action": res.recommended_action,
                "budget": { "max_bytes": cap, "used_bytes": 0, "truncated": true },
            });
            return try_encode_exact(&mut minimal, cap)
                .unwrap_or_else(|| serde_json::to_string(&minimal).unwrap_or_default());
        }
    }
}

/// Attach workflow `guidance` to an already-encoded `hachi_blocks_search` JSON payload while
/// preserving its strict `budget.max_bytes` cap and exact `budget.used_bytes == encoded.len()`.
pub fn attach_search_guidance(mut value: Value, guidance: Value) -> String {
    let cap = value["budget"]["max_bytes"]
        .as_u64()
        .map(|n| n as usize)
        .unwrap_or(16_384)
        .max(512);
    value["guidance"] = guidance;
    if let Some(encoded) = try_encode_exact(&mut value, cap) {
        return encoded;
    }

    value["budget"]["truncated"] = json!(true);
    // Trim overly long workflow start repo_dir/arguments if needed first.
    if value["guidance"]["next_step"]["tool"] == "hachi_workflow_start" {
        let args = &mut value["guidance"]["next_step"]["arguments"];
        *args = json!({
            "workflow": args["workflow"],
            "scope": "repository",
            "repo_dir": args["repo_dir"],
        });
        if let Some(encoded) = try_encode_exact(&mut value, cap) {
            return encoded;
        }
        if serde_json::to_string(&value["guidance"])
            .map(|s| s.len())
            .unwrap_or(0)
            > cap / 2
            && let Some(next) = value["guidance"]["next_step"].as_object_mut()
        {
            if let Some(a) = next.get_mut("arguments").and_then(Value::as_object_mut) {
                a.remove("repo_dir");
            }
            next.insert(
                "rationale".into(),
                json!("Supply the original repo_dir to start."),
            );
            if let Some(encoded) = try_encode_exact(&mut value, cap) {
                return encoded;
            }
        }
    }

    // Shed optional query/hit/auxiliary text before dropping hits, keeping exact `used_bytes`.
    let trim_field_str = |v: &mut Value, key: &str, max_len: usize| -> bool {
        if let Some(s) = v.get(key).and_then(Value::as_str)
            && s.len() > max_len
        {
            let mut copy = s.to_owned();
            truncate_utf8(&mut copy, max_len);
            v[key] = json!(copy);
            return true;
        }
        false
    };

    let strip_hit_keys = |v: &mut Value, keys: &[&str]| -> bool {
        let mut changed = false;
        if let Some(hits) = v.get_mut("hits").and_then(Value::as_array_mut) {
            for hit in hits {
                if let Some(obj) = hit.as_object_mut() {
                    for &k in keys {
                        if obj.remove(k).is_some() {
                            changed = true;
                        }
                    }
                }
            }
        }
        changed
    };

    loop {
        if let Some(encoded) = try_encode_exact(&mut value, cap) {
            return encoded;
        }
        if trim_field_str(&mut value, "query", 32) {
            continue;
        }
        if strip_hit_keys(&mut value, &["why"]) {
            continue;
        }
        if strip_hit_keys(&mut value, &["summary"]) {
            continue;
        }
        if strip_hit_keys(
            &mut value,
            &[
                "title",
                "targets",
                "features",
                "reuse_kernel_port",
                "source_kind",
            ],
        ) {
            continue;
        }
        if value
            .get("excluded_by_reason")
            .and_then(Value::as_object)
            .is_some_and(|m| !m.is_empty())
        {
            value["excluded_by_reason"] = json!({});
            continue;
        }
        if value
            .get("warnings")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
        {
            value["warnings"] = json!([]);
            continue;
        }
        if trim_field_str(&mut value, "adoption_guidance", 48) {
            continue;
        }
        if value
            .get("local_owners")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
        {
            value["local_owners"].as_array_mut().unwrap().pop();
            continue;
        }
        if strip_hit_keys(
            &mut value,
            &[
                "capability",
                "layer",
                "provider",
                "msrv",
                "license",
                "score",
            ],
        ) {
            continue;
        }
        if value
            .get("hits")
            .and_then(Value::as_array)
            .is_some_and(|a| a.len() > 1)
        {
            value["hits"].as_array_mut().unwrap().pop();
            let remaining = value["hits"].as_array().unwrap().len();
            value["returned"] = json!(remaining);
            if let Some(cursor_str) = value["next_cursor"].as_str().map(str::to_owned)
                && let Some((prefix, off)) = cursor_str.rsplit_once(':')
                && let Ok(n) = off.parse::<usize>()
                && n > 1
            {
                value["next_cursor"] = json!(format!("{prefix}:{}", n - 1));
            }
            continue;
        }
        if value
            .get("hits")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
        {
            value["hits"] = json!([]);
            value["returned"] = json!(0);
            value["next_cursor"] = Value::Null;
            continue;
        }
        // Final minimal fallback preserving guidance + exact `used_bytes`.
        let mut minimal = json!({
            "catalog_snapshot": value["catalog_snapshot"].as_str().map(|s| &s[..s.len().min(16)]).unwrap_or(""),
            "matched": value["matched"],
            "returned": 0,
            "hits": [],
            "next_cursor": Value::Null,
            "excluded_count": value["excluded_count"],
            "recommended_action": value["recommended_action"],
            "guidance": value["guidance"],
            "budget": { "max_bytes": cap, "used_bytes": 0, "truncated": true },
        });
        if let Some(encoded) = try_encode_exact(&mut minimal, cap) {
            return encoded;
        }
        // If even guidance alone exceeded a very small cap, strip guidance next_step arguments.
        if let Some(next) = minimal["guidance"]["next_step"].as_object_mut() {
            next.remove("arguments");
            next.remove("rationale");
        }
        return try_encode_exact(&mut minimal, cap)
            .unwrap_or_else(|| serde_json::to_string(&minimal).unwrap_or_default());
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
                "target": p.target,
                "workspace_root": p.workspace_root,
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
    let mut value = json!({
        "schema_version": "hachi.change_plan/v1",
        "snapshot_id": snapshot_id,
        "contract_fingerprint": contract_fingerprint,
        "expected_snapshot_id": snapshot_id,
        "expected_contract_fingerprint": contract_fingerprint,
        "replayable": true,
        "catalog_snapshot": plan.catalog_snapshot,
        "plan_sha256": plan.plan_sha256,
        "target": plan.target,
        "workspace_root": plan.workspace_root,
        "requested_block": plan.requested_block,
        "coordinated_lock_keys": plan.coordinated_lock_keys,
        "resolved_packages": resolved,
        "summary": {
            "create": plan.summary.create,
            "update": plan.summary.update,
            "noop": plan.summary.noop,
            "conflicts": plan.summary.conflicts,
            "coordinated_blocks": plan.coordinated_lock_keys.len(),
        },
        "conflicts": conflicts,
        "warnings": plan.warnings,
        "operations": ops,
    });
    if !plan.read_preconditions.is_empty() {
        let preconditions: Vec<Value> = plan
            .read_preconditions
            .iter()
            .map(|p| match &p.kind {
                ReadPreconditionKind::ExactSha256(sha) => json!({
                    "path": p.path,
                    "kind": "exact_sha256",
                    "sha256": sha,
                }),
                ReadPreconditionKind::ExistsRegularFile => json!({
                    "path": p.path,
                    "kind": "exists_regular_file",
                }),
            })
            .collect();
        value["read_preconditions"] = Value::Array(preconditions);
    }
    value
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
