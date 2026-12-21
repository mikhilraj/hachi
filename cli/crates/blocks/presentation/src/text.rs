//! Concise human-readable text renderers for search, show, preview plans, and verify reports.

use blocks_application::domain::model::BlockManifest;
use blocks_application::domain::plan::{BlockInstallPlan, PlanAction};
use blocks_application::domain::search::SearchResponse;
use blocks_application::verify::VerifyReport;

pub fn render_search(res: &SearchResponse) -> String {
    let mut out = format!(
        "Catalog search {:?}: {} match(es) / {} block(s) [action={}, mode={}, excluded={}]\n",
        res.query,
        res.matched,
        res.total_catalog_blocks,
        res.recommended_action,
        res.recommended_mode.as_str(),
        res.excluded_count
    );
    if !res.local_owners.is_empty() {
        out.push_str("  local_owners:\n");
        for o in &res.local_owners {
            out.push_str(&format!(
                "    * {} ({}, target={}, external=[{}])\n",
                o.crate_path,
                o.package_name,
                o.target,
                o.owns_external.join(", ")
            ));
        }
    }
    for hit in &res.hits {
        out.push_str(&format!(
            "  - {}@{} [score={}, {}, {}/{}, provider={}, msrv={}, license={}, mode={}]\n    {}\n",
            hit.id,
            hit.version,
            hit.score,
            hit.availability.as_str(),
            hit.language,
            hit.layer,
            hit.provider,
            hit.msrv,
            hit.license,
            hit.recommended_mode.as_str(),
            hit.summary
        ));
    }
    if !res.excluded_by_reason.is_empty() {
        let reasons: Vec<String> = res
            .excluded_by_reason
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        out.push_str(&format!("  excluded_by_reason: {}\n", reasons.join(", ")));
    }
    if let Some(cursor) = &res.next_cursor {
        out.push_str(&format!("  next_cursor: {cursor}\n"));
    }
    out.push_str(&format!("  guidance: {}\n", res.guidance));
    out
}

pub fn render_manifest(m: &BlockManifest) -> String {
    format!(
        "{}@{} [{}] — {}\n  category={} capability={} language={} layer={} role={} provider={}\n  targets=[{}] msrv={} license={} default_mode={} reuse_kernel_port={}\n  provenance: {} @ {} (rev={}, policy={}, dist_sha256={})\n",
        m.id,
        m.version,
        m.availability.as_str(),
        m.title,
        m.category,
        m.capability,
        m.language,
        m.layer,
        m.role.as_str(),
        m.provider,
        m.targets.join(", "),
        m.msrv,
        m.license,
        m.default_mode.as_str(),
        m.reuse_kernel_port,
        m.provenance.repo,
        m.provenance.tag,
        m.provenance.rev,
        m.provenance.update_policy.as_str(),
        m.provenance.distribution_tree_sha256
    )
}

pub fn render_plan(plan: &BlockInstallPlan) -> String {
    let mut out = format!(
        "[PREVIEW hachi.change_plan/v1] target={} workspace={} block={} create={} update={} noop={} conflicts={} plan_sha256={}\n",
        plan.target,
        plan.workspace_root,
        plan.requested_block,
        plan.summary.create,
        plan.summary.update,
        plan.summary.noop,
        plan.summary.conflicts,
        plan.plan_sha256
    );
    if !plan.coordinated_lock_keys.is_empty() {
        out.push_str(&format!(
            "  coordinated_lock_keys: [{}]\n",
            plan.coordinated_lock_keys.join(", ")
        ));
    }
    for conflict in &plan.conflicts {
        out.push_str(&format!(
            "  CONFLICT [{}] {}: {}\n",
            conflict.code, conflict.path, conflict.message
        ));
    }
    for op in &plan.operations {
        out.push_str(&format!("  {:6} {}\n", op.action.as_str(), op.path));
        if op.action != PlanAction::Noop && !op.diff.is_empty() {
            out.push_str(&op.diff);
            if !op.diff.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    out
}

pub fn render_verify(report: &VerifyReport) -> String {
    let mut out = format!(
        "Blocks verify: ok={} blocks={} clean={} modified={} missing={} wiring_drift={}\n",
        report.ok,
        report.installed_blocks,
        report.clean_files,
        report.modified_files,
        report.missing_files,
        report.wiring_drift_count
    );
    for b in &report.blocks {
        out.push_str(&format!(
            "  - {}@{} (target={}, slot={}, mode={}, kernel_port={}, catalog_ok={}, wiring_ok={})\n",
            b.id,
            b.version,
            b.target,
            b.slot,
            b.mode,
            b.used_kernel_port,
            b.catalog_integrity_ok,
            b.wiring_ok
        ));
        if let Some(note) = &b.catalog_note {
            out.push_str(&format!("    catalog_note: {note}\n"));
        }
        for issue in &b.wiring_issues {
            out.push_str(&format!("    wiring_issue: {issue}\n"));
        }
        for f in &b.files {
            out.push_str(&format!("    [{}] {}\n", f.status.as_str(), f.path));
        }
    }
    out
}
