use super::{BTreeSet, Context, Report, count, inventories::check_inventories};
use crate::{
    data::{Data, active, doc, feature_scope_rows, quote, resolve},
    rules::provider_words,
};
use configuration_application::targets::inactive_note;
use configuration_domain::{
    product::{
        C_ABI, ERROR_CODE_FIELDS, ERROR_CODES, ErrorDelivery, PROVIDERS, WIRE, error_delivery,
        upper_snake,
    },
    targets::{ARBITER, FEATURES},
};
use shared_serialization_infrastructure::toml_edit::Item;

pub(super) fn display<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    format!(
        "[{}]",
        names.into_iter().map(quote).collect::<Vec<_>>().join(", ")
    )
}

fn codes(data: &Item) -> BTreeSet<&str> {
    data.field("registry")
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| row.field("code").as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

fn check_registry(ctx: &Context<'_>, rule: &Item, data: &Item, path: &str, result: &mut Report) {
    let errors = &mut result.failures;
    let overlap = codes(rule)
        .intersection(&codes(data))
        .copied()
        .collect::<Vec<_>>();
    if !overlap.is_empty() {
        errors.push(format!(
            "{path}: repeats code(s) {} that the stack rule already defines (one home; X-3)",
            overlap.join(", ")
        ));
    }
    let rows = data.field("registry");
    if rows.is_none() && data.is_table_like() {
        return;
    }
    let Some(rows) = rows.list() else {
        errors.push(format!("{path}: expected [[registry]] rows"));
        return;
    };
    let statuses = doc(ctx, C_ABI).dig("status_table.codes");
    let mapping = doc(ctx, WIRE).field("status_mapping");
    // Older pinned registries permitted extra metadata and require HTTP for
    // every server/both row. Only the pinned transport rule changes that.
    let transports = rule.dig("registry_rules.transport").as_str().is_some();
    // Route tables describe endpoints. Explicit HTTP code assignments live here.
    let http_codes = std::cell::LazyCell::new(|| {
        mapping
            .entries()
            .into_iter()
            .filter_map(|(_, status)| status.field("stack_codes").as_array())
            .flat_map(|codes| codes.iter().filter_map(|code| code.as_str()))
            .collect::<BTreeSet<_>>()
    });
    let fixture = doc(ctx, ERROR_CODES)
        .dig("unknown_code_fixture.code")
        .as_str()
        .unwrap_or("")
        .trim();
    let mut seen = BTreeSet::new();
    for (index, row) in rows.into_iter().enumerate() {
        let label = format!("{path}: [[registry]] row {}", index + 1);
        let Some(fields) = row.as_table_like() else {
            errors.push(format!("{label} is not a table"));
            continue;
        };
        let mut invalid = Vec::new();
        if transports {
            invalid.extend(
                fields
                    .iter()
                    .map(|(name, _)| name)
                    .filter(|name| !ERROR_CODE_FIELDS.contains(name)),
            );
        }
        if let Some(code) = row
            .field("code")
            .as_str()
            .filter(|&v| upper_snake(v) && !v.starts_with("MODEL_") && v != fixture)
        {
            if !seen.insert(code) {
                errors.push(format!("{label}: duplicate code {code}"));
            }
        } else {
            invalid.push("code");
        }
        if !row
            .field("c_status")
            .as_str()
            .is_some_and(|s| s == "None" || s != "OK" && !statuses.field(s).is_none())
        {
            invalid.push("c_status");
        }
        if row
            .field("meaning")
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
        {
            invalid.push("meaning");
        }
        let origin = row.field("origin").as_str().unwrap_or("");
        // A present non-string transport is invalid, even on a mapped HTTP row.
        let transport = row
            .get("transport")
            .filter(|_| transports)
            .map(|value| value.as_str().unwrap_or(""));
        let delivery = error_delivery(origin, transport).unwrap_or_else(|field| {
            invalid.push(field);
            ErrorDelivery::Http
        });
        let status = row.field("http_status");
        let valid = match delivery {
            ErrorDelivery::Http => status
                .as_integer()
                .is_some_and(|n| mapping.field(&n.to_string()).is_table_like()),
            ErrorDelivery::Ipc | ErrorDelivery::DeviceOrPlan => status.as_str() == Some("None"),
        };
        if !valid {
            invalid.push("http_status");
        }
        if matches!(delivery, ErrorDelivery::Ipc)
            && row
                .field("code")
                .as_str()
                .is_some_and(|code| http_codes.contains(code))
        {
            errors.push(format!(
                "{label}: IPC-only code is listed in {WIRE} [status_mapping]"
            ));
        }
        if !row.field("retired").is_bool() {
            invalid.push("retired");
        }
        if !matches!(row.field("since").as_integer(), Some(1..=0xffff_ffff)) {
            invalid.push("since");
        }
        if !invalid.is_empty() {
            errors.push(format!(
                "{label} has missing or invalid fields {}",
                invalid.join(", ")
            ));
        }
    }
}

fn reference(ctx: &Context<'_>, file: &str, raw: &str) -> Result<String, String> {
    let outside = || "leaves the app root".to_owned();
    let anchored = raw
        .strip_prefix(".hachi/")
        .or_else(|| raw.strip_prefix(".code-generation-config/"));
    if !anchored.is_some_and(|path| matches!(path.split('/').next(), Some("config" | "product"))) {
        return Err(outside());
    }
    let path = resolve(file, raw).ok_or_else(outside)?;
    if ctx.escaping_links.contains(path.as_str())
        || path
            .match_indices('/')
            .any(|(i, _)| ctx.escaping_links.contains(&path[..i]))
    {
        return Err(outside());
    }
    if !path.starts_with("product/") {
        return Err(format!(
            "does not resolve under product/ (resolved to {path})"
        ));
    }
    if !ctx.app_files.contains(path.as_str()) {
        return Err("does not exist".into());
    }
    Ok(path)
}

#[derive(Default)]
struct Counts {
    references: usize,
    files: usize,
    keys: usize,
}
impl Counts {
    fn scan(&mut self, ctx: &Context<'_>, file: &str, data: &Item, result: &mut Report) {
        let refs = data.field("data");
        if refs.is_none() {
            return;
        }
        if !refs.is_table_like() {
            result
                .failures
                .push(format!("{file}: [data] must be a table"));
            return;
        }
        self.files += 1;
        for (entry, value) in refs.entries() {
            let label = format!("{file}: [data] {entry}");
            if let Some(name) = entry.strip_prefix("required_") {
                if refs.field(name).is_none() {
                    result
                        .failures
                        .push(format!("{label} has no corresponding path"));
                }
                continue;
            }
            let Some(raw) = value.as_str().filter(|v| !v.trim().is_empty()) else {
                result
                    .failures
                    .push(format!("{label} is not a file path string"));
                continue;
            };
            if raw.contains('\0') {
                result.failures.push(format!("{label} path contains NUL"));
                continue;
            }
            self.references += 1;
            let path = match reference(ctx, file, raw) {
                Ok(path) => path,
                Err(reason) => {
                    result
                        .failures
                        .push(format!("{label} = \"{raw}\" {reason}"));
                    continue;
                }
            };
            let parsed = doc(ctx, &path);
            if entry == "registry" {
                check_registry(ctx, data, parsed, &path, result);
            }
            let required = refs.field(&format!("required_{entry}"));
            if required.is_none() {
                continue;
            }
            let Some(keys) = required.strings() else {
                result.failures.push(format!(
                    "{file}: [data] required_{entry} is not a list of keys"
                ));
                continue;
            };
            for key in keys {
                self.keys += 1;
                if parsed.dig(key).is_none() {
                    result.failures.push(format!(
                        "{label} = \"{raw}\" lacks the required key \"{key}\""
                    ));
                }
            }
        }
    }
}

fn locales(ctx: &Context<'_>, result: &mut Report) {
    let project = doc(ctx, "config/project.toml")
        .dig("project.locales")
        .strings()
        .filter(|v| !v.is_empty());
    let market = doc(ctx, "product/contracts/market.toml")
        .dig("market.locales")
        .strings()
        .filter(|v| !v.is_empty());
    let tail = "the {locales} token and the market data list stay equal (SF-7, X-14)";
    match (project,market){
        (Some(a),Some(b)) if a==b=>result.notes.push(format!("config [project] locales equal market locales ({})",a.join(", "))),
        (Some(a),Some(b))=>result.failures.push(format!("config/project.toml [project] locales {} and product/contracts/market.toml [market] locales {} differ; {tail}",display(a),display(b))),
        _=>result.failures.push(format!("config/project.toml [project] locales and product/contracts/market.toml [market] locales must both be non-empty lists of BCP-47 tags; {tail}"))
    }
}

pub fn data_refs(ctx: &Context<'_>) -> Report {
    let mut result = Report::new("data-refs");
    if ctx.toml.contains_key(PROVIDERS) {
        let (words, source, filled) = provider_words(ctx, &mut result);
        if words.is_empty() && !filled {
            result
                .failures
                .push(format!("{source}: provider_words must be a non-empty list"));
        }
    }
    let mut features = BTreeSet::new();
    if let Some(scope) = ctx.toml.get(FEATURES) {
        features.extend(
            feature_scope_rows(scope.as_item(), &mut result)
                .into_iter()
                .filter_map(|row| row.field("id").as_str()),
        );
    }
    let active = active(ctx).map(|mut ids| {
        ids.insert(ARBITER);
        ids
    });
    let mut total = Counts::default();
    let mut notes = Vec::new();
    for target in ctx
        .generated_targets()
        .filter(|t| active.as_ref().is_none_or(|ids| ids.contains(t)))
    {
        let mut counts = Counts::default();
        for (path, doc) in ctx.tomls_under(target) {
            counts.scan(ctx, path, doc.as_item(), &mut result);
        }
        notes.push(format!(
            "{target}: {} in {} ({} checked)",
            count(counts.references, "[data] reference"),
            count(counts.files, "rule file"),
            count(counts.keys, "required key")
        ));
        total.references += counts.references;
        total.files += counts.files;
        total.keys += counts.keys;
    }
    if let Some(ids) = &active {
        check_inventories(ctx, ids, &features, &mut result);
    }
    locales(ctx, &mut result);
    let files = count(total.files, "rule file");
    result.summary = if result.failures.is_empty() {
        if total.keys > 0 {
            result
                .notes
                .push(format!("{} checked", count(total.keys, "required key")));
        }
        format!(
            "{} in {files}: every path resolves under product/, every required key is present",
            count(total.references, "[data] reference")
        )
    } else {
        format!(
            "{} in {files}",
            count(result.failures.len(), "data-reference problem")
        )
    };
    result.notes.extend(notes);
    result
        .notes
        .extend(inactive_note(&active, &ctx.generated, &ctx.targets));
    result
}
