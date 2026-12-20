//! Cross-document validation of the product's generated types, route
//! ownership and feature modules. Keep array order for row diagnostics.
use super::{BTreeSet, Context, LazyLock, Regex, Report, references::display};
use crate::data::{Data, doc, quote};
use configuration_domain::{
    product::{WIRE, snake_filename, upper_snake},
    targets::MANIFEST,
};
use shared_serialization_infrastructure::toml_edit::Item;
use std::collections::BTreeMap;

const INVENTORY: &str = "contract-inventory";
const MODULES: &str = "product/contracts/kotlin-app-modules.toml";
const ROUTES: &str = "product/contracts/wire-routes.toml";

fn contract<'a>(ctx: &Context<'a>, file: &str, key: &str) -> &'a Item {
    doc(ctx, &format!("product/contracts/{file}.toml")).dig(key)
}

fn identifiers(ctx: &Context<'_>, kotlin: bool, errors: &mut Vec<String>) {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w+").unwrap());
    let Some(ids) = contract(ctx, INVENTORY, "holds.kernel_ids").strings() else {
        errors.push(
            "product/contracts/contract-inventory.toml: holds.kernel_ids must be a list of names"
                .into(),
        );
        return;
    };
    let mut roster = |file: &str, key: &str, expected: Vec<&str>| {
        let values = contract(ctx, file, key).strings();
        let mut sorted = expected.clone();
        sorted.sort_unstable();
        if values.as_ref().is_none_or(|actual| {
            let mut actual = actual.clone();
            actual.sort_unstable();
            actual != sorted
        }) {
            let found = values.map_or_else(|| "None".to_owned(), display);
            errors.push(format!("product/contracts/{file}.toml: {key} must match contract-inventory.toml holds.kernel_ids (expected {}, found {found})",display(expected)));
        }
    };
    let files = ids.iter().map(|id| snake_filename(id)).collect::<Vec<_>>();
    roster(
        "vocabularies",
        "vocabulary.value_objects.files",
        files.iter().map(String::as_str).collect(),
    );
    if kotlin {
        roster("kotlin-sdk-kernel", "kernel.identifiers", ids.clone());
        let values = contract(ctx, "kotlin-sdk-kernel", "kernel.value_names")
            .as_str()
            .unwrap_or("");
        let names = WORD
            .find_iter(values)
            .map(|m| m.as_str())
            .collect::<BTreeSet<_>>();
        let missing = ids
            .into_iter()
            .filter(|id| !names.contains(id))
            .collect::<BTreeSet<_>>();
        if !missing.is_empty() {
            errors.push(format!(
                "product/contracts/kotlin-sdk-kernel.toml: kernel.value_names lacks kernel ids {}",
                missing.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
    }
}

fn endpoints(route: &Item, prefix: &str) -> BTreeSet<(String, String)> {
    static PARAM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[^/{}]+\}").unwrap());
    let mut result = BTreeSet::new();
    let Some(method) = route.field("method").as_str() else {
        return result;
    };
    let Some(path) = route
        .field("path")
        .as_str()
        .filter(|s| s.starts_with(prefix))
    else {
        return result;
    };
    let shape = PARAM.replace_all(path, "{}");
    for value in method.split(',') {
        let verb = value.trim().to_ascii_uppercase();
        if verb.is_empty() || !verb.bytes().all(|b| b.is_ascii_uppercase()) {
            return BTreeSet::new();
        }
        result.insert((verb, shape.to_string()));
    }
    result
}

fn routes(ctx: &Context<'_>, errors: &mut Vec<String>) {
    let key = "api_presentation.constants.path_constant_names";
    let names = contract(ctx, INVENTORY, key).strings();
    let paths = doc(ctx, ROUTES).field("paths");
    let stack = doc(ctx, WIRE).field("paths");
    for (file, name) in names
        .iter()
        .flatten()
        .map(|&n| (INVENTORY, n))
        .chain(paths.entries().into_iter().map(|(k, _)| ("wire-routes", k)))
    {
        if !name.starts_with("PATH_") || !upper_snake(name) {
            errors.push(format!(
                "product/contracts/{file}.toml: expected a PATH_* route constant, got {}",
                quote(name)
            ));
        }
    }
    if names.is_none() {
        errors.push(format!(
            "product/contracts/contract-inventory.toml: {key} must be a list of names"
        ));
    }
    let empty_file = ctx
        .toml
        .get(ROUTES)
        .is_some_and(|d| d.as_table().is_empty());
    if !(paths.is_table_like() || empty_file && names.as_ref().is_some_and(Vec::is_empty)) {
        errors.push(format!("{ROUTES}: expected a [paths] table"));
    }
    let prefix = format!(
        "{}/",
        stack
            .field("prefix")
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("/api/v1")
    );
    let mut owners = BTreeMap::new();
    for (name, route) in stack.entries() {
        for pair in endpoints(route, &prefix) {
            owners.insert(pair, format!("{name} in {WIRE}"));
        }
    }
    let all = names
        .into_iter()
        .flatten()
        .chain(paths.entries().into_iter().map(|(k, _)| k))
        .collect::<BTreeSet<_>>();
    for name in all {
        let from_stack = !stack.field(name).is_none();
        if from_stack {
            errors.push(format!("{ROUTES}: {name} is already defined in {WIRE}"));
        }
        let route = paths.field(name);
        if !route.is_table_like() {
            errors.push(format!("{ROUTES}: expected [paths.{name}]"));
            continue;
        }
        let pairs = endpoints(route, &prefix);
        if pairs.is_empty() {
            errors.push(format!("{ROUTES}: {name} needs a method and path"));
        }
        if !from_stack {
            for pair in pairs {
                if let Some(owner) = owners.get(&pair) {
                    errors.push(format!(
                        "{ROUTES}: {name} duplicates {} {} from {owner}",
                        pair.0, pair.1
                    ));
                }
                owners.insert(pair, name.to_owned());
            }
        }
    }
}

fn modules(ctx: &Context<'_>, sdk: bool, features: &BTreeSet<&str>, errors: &mut Vec<String>) {
    let published = contract(ctx, "kotlin-sdk-surfaces", "surfaces.list").strings();
    if sdk && published.is_none() {
        errors.push(
            "product/contracts/kotlin-sdk-surfaces.toml: expected a surfaces.list array".into(),
        );
    }
    let Some(rows) = doc(ctx, MODULES).field("feature_modules").list() else {
        errors.push(format!("{MODULES}: expected [[feature_modules]]"));
        return;
    };
    let manifest = doc(ctx, MANIFEST)
        .field("modules")
        .list()
        .into_iter()
        .flatten()
        .filter(|m| m.field("target").as_str() == Some("kotlin-app"))
        .map(|m| {
            (
                format!(":feature:{}", m.field("name").as_str().unwrap_or("None")),
                m,
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut seen = BTreeSet::new();
    for (index, &module) in rows.iter().enumerate() {
        let label = format!("{MODULES}: feature_modules[{index}]");
        if !module.is_table_like() {
            errors.push(format!("{label} must be a table"));
            continue;
        }
        let path = module.field("gradle_path");
        let value = module.field("phase");
        let phase = if value.is_none() {
            Some(1)
        } else {
            value.as_integer()
        };
        if !matches!(phase, Some(1 | 2)) {
            errors.push(format!(
                "{label}: invalid phase {} for {}",
                value.repr(),
                path.as_str().map_or_else(|| path.repr(), String::from)
            ));
        }
        let Some(path) = path.as_str() else {
            errors.push(format!("{label} needs a gradle_path"));
            continue;
        };
        if !seen.insert(path) {
            errors.push(format!(
                "{MODULES}: duplicate [[feature_modules]] row for {path}"
            ));
        }
        let owner = manifest.get(path);
        // An untyped phase has no derived generation flags to compare.
        if let Some(phase) = phase {
            let active = phase == 1;
            let flags = ["generated", "included_in_settings"]
                .iter()
                .all(|k| module.field(k).is_none() || module.field(k).as_bool() == Some(active));
            if !flags || owner.is_some_and(|m| m.field("phase").as_integer() != Some(phase)) {
                errors.push(format!(
                    "{label}: {path} phase and generation flags must match {MANIFEST}"
                ));
            }
        }
        let Some(mut declared) = module.field("feature_ids").strings() else {
            errors.push(format!("{label}: {path} needs a feature_ids list"));
            continue;
        };
        let unknown = declared
            .iter()
            .copied()
            .filter(|n| !features.contains(n))
            .collect::<BTreeSet<_>>();
        if !unknown.is_empty() {
            errors.push(format!(
                "{label}: {path} has unknown feature_ids {}",
                display(unknown)
            ));
        } else if let Some(owner) = owner {
            let expected = owner.field("features").strings().unwrap_or_default();
            let mut sorted = expected.clone();
            sorted.sort_unstable();
            declared.sort_unstable();
            if declared != sorted {
                errors.push(format!(
                    "{label}: {path} feature_ids must match {MANIFEST} {}",
                    display(expected)
                ));
            }
        }
    }
    let missing = manifest
        .iter()
        .filter(|(path, m)| {
            m.field("phase").as_integer() == Some(1) && !seen.contains(path.as_str())
        })
        .map(|(path, _)| path.as_str())
        .collect::<Vec<_>>();
    let extra = seen
        .iter()
        .copied()
        .filter(|p| !manifest.contains_key(*p))
        .collect::<Vec<_>>();
    if !missing.is_empty() || !extra.is_empty() {
        errors.push(format!("{MODULES}: active [[feature_modules]] must match {MANIFEST} (missing {}, undeclared {})",display(missing),display(extra)));
    }
    if !sdk {
        return;
    }
    for (index, row) in rows.into_iter().enumerate() {
        let label = format!("{MODULES}: feature_modules[{index}].surfaces");
        let Some(requested) = row.field("surfaces").strings() else {
            errors.push(format!("{label} must be a list of names"));
            continue;
        };
        if let Some(names) = &published {
            let unknown = requested
                .into_iter()
                .filter(|n| !names.contains(n))
                .collect::<BTreeSet<_>>();
            if !unknown.is_empty() {
                errors.push(format!(
                    "{label} requests {}, absent from kotlin-sdk-surfaces.toml surfaces.list",
                    unknown.into_iter().collect::<Vec<_>>().join(", ")
                ));
            }
        }
    }
}

pub(super) fn check_inventories(
    ctx: &Context<'_>,
    active: &BTreeSet<&str>,
    features: &BTreeSet<&str>,
    result: &mut Report,
) {
    let sdk = active.contains("kotlin-sdk");
    identifiers(ctx, sdk, &mut result.failures);
    routes(ctx, &mut result.failures);
    if active.contains("kotlin-app") {
        modules(ctx, sdk, features, &mut result.failures);
    }
}
