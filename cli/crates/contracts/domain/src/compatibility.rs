//! Bidirectional compatibility of open wire surfaces and closed ABI records.
use crate::*;
use shared_kernel_domain::error::{HachiError, Result};

use std::collections::BTreeSet;
pub fn compare(base: SurfaceSnapshot, curr: SurfaceSnapshot) -> Result<CompatReport> {
    let base_ver = SemVer::parse_exact(&base.version)?;
    let curr_ver = SemVer::parse_exact(&curr.version)?;

    if base.surface_kind != curr.surface_kind {
        return Err(HachiError::InvalidArgument(format!(
            "cannot compare mismatched surface_kind '{}' vs '{}'",
            base.surface_kind, curr.surface_kind
        )));
    }

    let mut findings = Vec::new();
    let mut breaking = 0usize;
    // Publication invariants cannot be waived by bumping the major and seam versions.
    let mut publishable = true;
    let mut additive = 0usize;
    let push_break = |findings: &mut Vec<Finding>,
                      breaking: &mut usize,
                      code: &'static str,
                      dir: &'static str,
                      msg: String| {
        *breaking += 1;
        findings.push(Finding {
            severity: "error",
            code,
            direction: dir,
            message: msg,
        });
    };
    let push_add = |findings: &mut Vec<Finding>,
                    additive: &mut usize,
                    code: &'static str,
                    dir: &'static str,
                    msg: String| {
        *additive += 1;
        findings.push(Finding {
            severity: "info",
            code,
            direction: dir,
            message: msg,
        });
    };

    if base.schema_version != 1
        || curr.schema_version != 1
        || !matches!(
            curr.surface_kind.as_str(),
            "contracts" | "uniffi" | "c-abi" | "wasm-runtime"
        )
    {
        return Err(HachiError::InvalidManifest(
            "unsupported contract snapshot kind or schema version".into(),
        ));
    }
    if curr_ver < base_ver
        || curr.seam_version < base.seam_version
        || curr
            .min_seam_version
            .is_some_and(|min| min > curr.seam_version)
    {
        publishable = false;
        push_break(
            &mut findings,
            &mut breaking,
            "invalid_version_window",
            "policy",
            "release or seam version decreased, or minimum seam exceeds current seam".into(),
        );
    }
    if !curr.host_only_surfaces_excluded {
        publishable = false;
        push_break(
            &mut findings,
            &mut breaking,
            "host_only_surface_leak",
            "bidirectional",
            "host_only_surfaces_excluded must be true for published contract surfaces".into(),
        );
    }

    // 1. Routes (open wire)
    for (k, br) in &base.routes {
        match curr.routes.get(k) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "route_removed",
                "backward",
                format!("route '{k}' removed"),
            ),
            Some(cr) => {
                if cr.method != br.method || cr.path != br.path {
                    push_break(
                        &mut findings,
                        &mut breaking,
                        "route_changed",
                        "bidirectional",
                        format!(
                            "route '{k}' changed from {} {} to {} {}",
                            br.method, br.path, cr.method, cr.path
                        ),
                    );
                }
                if cr.request_dto != br.request_dto || cr.response_dto != br.response_dto {
                    push_break(
                        &mut findings,
                        &mut breaking,
                        "route_dto_changed",
                        "bidirectional",
                        format!("route '{k}' changed request/response DTO binding"),
                    );
                }
            }
        }
    }
    for (k, cr) in &curr.routes {
        if cr.path == "/api/v1/staff" || cr.path.starts_with("/api/v1/staff/") {
            publishable = false;
            push_break(
                &mut findings,
                &mut breaking,
                "host_only_route_leak",
                "bidirectional",
                format!(
                    "host-only staff route '{}' leaked into public contract surface",
                    cr.path
                ),
            );
        }
        if !base.routes.contains_key(k) {
            push_add(
                &mut findings,
                &mut additive,
                "route_added",
                "backward",
                format!("route '{k}' added"),
            );
        }
    }

    // 2. Open Wire DTOs (asymmetric forward vs backward rules)
    for (name, dto) in &curr.open_dtos {
        if !matches!(dto.role.as_str(), "request" | "response" | "both") {
            return Err(HachiError::InvalidManifest(format!(
                "invalid role for DTO '{name}'"
            )));
        }
    }
    for (dto_name, bd) in &base.open_dtos {
        match curr.open_dtos.get(dto_name) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "dto_removed",
                "bidirectional",
                format!("open DTO '{dto_name}' removed"),
            ),
            Some(cd) => {
                if bd.role != cd.role {
                    push_break(
                        &mut findings,
                        &mut breaking,
                        "dto_role_changed",
                        "bidirectional",
                        format!(
                            "open DTO '{dto_name}' changed role '{}' -> '{}'",
                            bd.role, cd.role
                        ),
                    );
                }
                for (fname, bf) in &bd.fields {
                    match cd.fields.get(fname) {
                        None => push_break(
                            &mut findings,
                            &mut breaking,
                            "field_removed",
                            "backward",
                            format!("open DTO '{dto_name}.{fname}' removed"),
                        ),
                        Some(cf) => {
                            if cf.ty != bf.ty {
                                push_break(
                                    &mut findings,
                                    &mut breaking,
                                    "field_type_changed",
                                    "bidirectional",
                                    format!(
                                        "open DTO '{dto_name}.{fname}' type changed '{}' -> '{}'",
                                        bf.ty, cf.ty
                                    ),
                                );
                            }
                            if !bf.required
                                && cf.required
                                && matches!(cd.role.as_str(), "request" | "both")
                            {
                                push_break(
                                    &mut findings,
                                    &mut breaking,
                                    "request_field_became_required",
                                    "forward",
                                    format!(
                                        "request DTO '{dto_name}.{fname}' tightened from optional to required"
                                    ),
                                );
                            }
                            if bf.required
                                && !cf.required
                                && matches!(cd.role.as_str(), "response" | "both")
                            {
                                push_break(
                                    &mut findings,
                                    &mut breaking,
                                    "response_field_became_optional",
                                    "backward",
                                    format!(
                                        "response DTO '{dto_name}.{fname}' loosened from required to optional"
                                    ),
                                );
                            }
                        }
                    }
                }
                for (fname, cf) in &cd.fields {
                    if !bd.fields.contains_key(fname) {
                        if cf.required && matches!(cd.role.as_str(), "request" | "both") {
                            push_break(
                                &mut findings,
                                &mut breaking,
                                "required_request_field_added",
                                "forward",
                                format!(
                                    "request DTO '{dto_name}' added required field '{fname}' (breaks older clients)"
                                ),
                            );
                        } else {
                            push_add(
                                &mut findings,
                                &mut additive,
                                "optional_field_added",
                                "backward",
                                format!("open DTO '{dto_name}' added optional field '{fname}'"),
                            );
                        }
                    }
                }
            }
        }
    }
    for dto_name in curr.open_dtos.keys() {
        if !base.open_dtos.contains_key(dto_name) {
            push_add(
                &mut findings,
                &mut additive,
                "dto_added",
                "backward",
                format!("open DTO '{dto_name}' added"),
            );
        }
    }

    // 3. Closed Records (UniFFI / C-ABI / WASM — ANY change breaks BOTH directions!)
    for (rec_name, br) in &base.closed_records {
        match curr.closed_records.get(rec_name) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "closed_record_removed",
                "bidirectional",
                format!("closed record '{rec_name}' removed"),
            ),
            Some(cr) if cr.fields != br.fields => push_break(
                &mut findings,
                &mut breaking,
                "closed_record_layout_changed",
                "bidirectional",
                format!(
                    "closed record '{rec_name}' changed field layout (count/order/name/type is ABI-fixed in both directions)"
                ),
            ),
            _ => {}
        }
    }
    for rec_name in curr.closed_records.keys() {
        if !base.closed_records.contains_key(rec_name) {
            push_add(
                &mut findings,
                &mut additive,
                "closed_record_added",
                "backward",
                format!("closed record '{rec_name}' added"),
            );
        }
    }

    // 4. Open Enums (Unknown-absorbing) vs Closed Enums (UniFFI/C-ABI)
    for (ename, bvars) in &base.open_enums {
        match curr.open_enums.get(ename) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "enum_removed",
                "bidirectional",
                format!("open enum '{ename}' removed"),
            ),
            Some(cvars) => {
                let cset: BTreeSet<&str> = cvars.iter().map(String::as_str).collect();
                let bset: BTreeSet<&str> = bvars.iter().map(String::as_str).collect();
                for v in bvars {
                    if !cset.contains(v.as_str()) {
                        push_break(
                            &mut findings,
                            &mut breaking,
                            "enum_variant_removed",
                            "backward",
                            format!("open enum '{ename}::{v}' removed"),
                        );
                    }
                }
                for v in cvars {
                    if !bset.contains(v.as_str()) {
                        push_add(
                            &mut findings,
                            &mut additive,
                            "enum_variant_added",
                            "backward",
                            format!("open enum '{ename}::{v}' added"),
                        );
                    }
                }
            }
        }
    }
    for (ename, bvars) in &base.closed_enums {
        match curr.closed_enums.get(ename) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "closed_enum_removed",
                "bidirectional",
                format!("closed enum '{ename}' removed"),
            ),
            Some(cvars) if cvars != bvars => push_break(
                &mut findings,
                &mut breaking,
                "closed_enum_changed",
                "bidirectional",
                format!(
                    "closed enum '{ename}' changed variants/order (breaks closed ABI converter in both directions)"
                ),
            ),
            _ => {}
        }
    }

    for name in curr
        .open_enums
        .keys()
        .filter(|name| !base.open_enums.contains_key(*name))
    {
        push_add(
            &mut findings,
            &mut additive,
            "enum_added",
            "backward",
            format!("open enum '{name}' added"),
        );
    }
    for name in curr
        .closed_enums
        .keys()
        .filter(|name| !base.closed_enums.contains_key(*name))
    {
        push_add(
            &mut findings,
            &mut additive,
            "closed_enum_added",
            "backward",
            format!("closed enum '{name}' added"),
        );
    }

    // 5. Append-only u8 route rosters (<= 256)
    for (name, entries) in &curr.route_rosters {
        if entries.len() > 256 {
            publishable = false;
            push_break(
                &mut findings,
                &mut breaking,
                "roster_overflow",
                "bidirectional",
                format!(
                    "route roster '{name}' exceeds 256 u8 entries ({})",
                    entries.len()
                ),
            );
        }
        if entries.iter().collect::<BTreeSet<_>>().len() != entries.len() {
            publishable = false;
            push_break(
                &mut findings,
                &mut breaking,
                "roster_duplicate",
                "bidirectional",
                format!("route roster '{name}' contains duplicate entries"),
            );
        }
        if !base.route_rosters.contains_key(name) {
            push_add(
                &mut findings,
                &mut additive,
                "roster_added",
                "backward",
                format!("route roster '{name}' added"),
            );
        }
    }
    for (rname, blist) in &base.route_rosters {
        match curr.route_rosters.get(rname) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "roster_removed",
                "bidirectional",
                format!("route roster '{rname}' removed"),
            ),
            Some(clist) => {
                if clist.len() < blist.len() || &clist[..blist.len()] != blist.as_slice() {
                    push_break(
                        &mut findings,
                        &mut breaking,
                        "roster_prefix_mutated",
                        "bidirectional",
                        format!(
                            "route roster '{rname}' shifted, renamed or removed an existing index"
                        ),
                    );
                } else if clist.len() > blist.len() {
                    push_add(
                        &mut findings,
                        &mut additive,
                        "roster_appended",
                        "backward",
                        format!(
                            "route roster '{rname}' appended {} entry(ies)",
                            clist.len() - blist.len()
                        ),
                    );
                }
            }
        }
    }

    // 6. Error codes (never deleted — must retire)
    for (code, berr) in &base.error_codes {
        match curr.error_codes.get(code) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "error_code_deleted",
                "backward",
                format!("error code '{code}' deleted (keep entry with retired = true instead)"),
            ),
            Some(cerr)
                if cerr.http_status != berr.http_status || cerr.c_status != berr.c_status =>
            {
                push_break(
                    &mut findings,
                    &mut breaking,
                    "error_code_status_changed",
                    "bidirectional",
                    format!("error code '{code}' changed HTTP or C status mapping"),
                );
            }
            _ => {}
        }
    }
    for code in curr.error_codes.keys() {
        if !base.error_codes.contains_key(code) {
            push_add(
                &mut findings,
                &mut additive,
                "error_code_added",
                "backward",
                format!("error code '{code}' added"),
            );
        }
    }

    // 7. Exported functions & host-implemented foreign callbacks
    for (fname, bsig) in &base.functions {
        match curr.functions.get(fname) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "function_removed",
                "bidirectional",
                format!("exported function '{fname}' removed"),
            ),
            Some(csig) if csig != bsig => push_break(
                &mut findings,
                &mut breaking,
                "function_signature_changed",
                "bidirectional",
                format!("exported function '{fname}' signature changed '{bsig}' -> '{csig}'"),
            ),
            _ => {}
        }
    }
    for fname in curr.functions.keys() {
        if !base.functions.contains_key(fname) {
            push_add(
                &mut findings,
                &mut additive,
                "function_added",
                "backward",
                format!("exported function '{fname}' added"),
            );
        }
    }
    for (cb_name, bmethods) in &base.foreign_callbacks {
        match curr.foreign_callbacks.get(cb_name) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "callback_trait_removed",
                "bidirectional",
                format!("host callback trait '{cb_name}' removed"),
            ),
            Some(cmethods) if cmethods != bmethods => push_break(
                &mut findings,
                &mut breaking,
                "callback_vtable_changed",
                "bidirectional",
                format!(
                    "host-implemented callback trait '{cb_name}' altered methods (breaks existing hosts' vtable)"
                ),
            ),
            _ => {}
        }
    }

    for name in curr
        .foreign_callbacks
        .keys()
        .filter(|name| !base.foreign_callbacks.contains_key(*name))
    {
        push_add(
            &mut findings,
            &mut additive,
            "callback_trait_added",
            "backward",
            format!("host callback trait '{name}' added"),
        );
    }

    // 8. N-1 seam window check
    if let Some(cmin) = curr.min_seam_version
        && curr.seam_version > base.seam_version
        && cmin > base.seam_version
    {
        push_break(
            &mut findings,
            &mut breaking,
            "n_minus_1_dropped",
            "forward",
            format!(
                "seam bumped {} -> {} with min_seam_version {cmin} (drops N-1 support)",
                base.seam_version, curr.seam_version
            ),
        );
    }

    let classification = if breaking > 0 {
        "breaking"
    } else if additive > 0 {
        "additive"
    } else {
        "unchanged"
    };

    let mut version_ok = true;
    if breaking > 0 && (curr_ver.major <= base_ver.major || curr.seam_version <= base.seam_version)
    {
        version_ok = false;
        findings.push(Finding {
            severity: "error",
            code: "missing_breaking_version_bump",
            direction: "policy",
            message: format!(
                "breaking change requires BOTH Major SemVer bump ({} -> {}) AND seam_version bump ({} -> {})",
                base.version, curr.version, base.seam_version, curr.seam_version
            ),
        });
    } else if additive > 0 && (curr_ver.major, curr_ver.minor) <= (base_ver.major, base_ver.minor) {
        version_ok = false;
        findings.push(Finding {
            severity: "error",
            code: "missing_additive_version_bump",
            direction: "policy",
            message: format!(
                "additive change requires at least a minor SemVer bump ({} -> {})",
                base.version, curr.version
            ),
        });
    }

    Ok(CompatReport {
        ok: version_ok && publishable,
        surface_kind: curr.surface_kind,
        baseline_version: base.version,
        current_version: curr.version,
        classification,
        breaking_count: breaking,
        additive_count: additive,
        findings,
    })
}
