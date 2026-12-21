//! Read the selected tracked product declaration and the SDK's Cargo target
//! metadata. Cargo is never executed as part of a repository boundary check.
use super::manifest::item;
use boundaries_domain::cargo::sdk::SdkRoot;
use shared_serialization_infrastructure::{
    cargo_toml::{Item, TableLike},
    toml::Table,
};
use std::collections::BTreeMap;

const PRIMARY: &str = ".hachi/product/contracts/rust-sdk-modules.toml";
const LEGACY: &str = ".code-generation-config/product/contracts/rust-sdk-modules.toml";

pub(super) fn descriptor(path: &str) -> bool {
    matches!(path, PRIMARY | LEGACY)
}

pub(super) fn native_cli(sources: &BTreeMap<String, String>) -> Result<bool, String> {
    let Some((path, raw)) = sources
        .get_key_value(PRIMARY)
        .or_else(|| sources.get_key_value(LEGACY))
    else {
        return Ok(false);
    };
    let doc = raw
        .parse::<Table>()
        .map_err(|err| format!("{path}: {err}"))?;
    let Some(table) = doc.get("packaging") else {
        return Ok(false);
    };
    let table = table
        .as_table()
        .filter(|t| t.len() == 1)
        .ok_or_else(|| format!("{path}: expected only packaging.native_cli"))?;
    table
        .get("native_cli")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| format!("{path}: packaging.native_cli must be a boolean"))
}

fn single_binary(bins: &Item) -> Option<(&str, &str)> {
    let bin: &dyn TableLike = if let Some(rows) = bins.as_array_of_tables() {
        if rows.len() != 1 {
            return None;
        }
        rows.get(0)?
    } else {
        let rows = bins.as_array()?;
        if rows.len() != 1 {
            return None;
        }
        rows.get(0)?.as_inline_table()?
    };
    Some((bin.get("name")?.as_str()?, bin.get("path")?.as_str()?))
}

// A dependency named "cli" or "cabi" can also create a package feature.
// Cargo suppresses the implicit feature when dep:<name> is used anywhere.
fn feature(doc: &dyn TableLike, name: &str) -> bool {
    let features = item(doc, "features");
    if features.is_some_and(|f| f.contains_key(name)) {
        return true;
    }
    let optional = |table: &dyn TableLike| {
        [
            "dependencies",
            "build-dependencies",
            "dev-dependencies",
            "build_dependencies",
            "dev_dependencies",
        ]
        .iter()
        .any(|kind| {
            item(table, kind)
                .and_then(|deps| item(deps, name))
                .and_then(|dep| dep.get("optional")?.as_bool())
                == Some(true)
        })
    };
    let targeted = || {
        item(doc, "target").is_some_and(|targets| {
            targets
                .iter()
                .filter_map(|(_, cfg)| cfg.as_table_like())
                .any(optional)
        })
    };
    (optional(doc) || targeted())
        && !features.is_some_and(|f| {
            f.iter()
                .filter_map(|(_, values)| values.as_array())
                .flat_map(|values| values.iter())
                .any(|value| value.as_str().and_then(|v| v.strip_prefix("dep:")) == Some(name))
        })
}

pub(super) fn root(doc: &dyn TableLike) -> SdkRoot<'_> {
    let package = item(doc, "package");
    let lib = item(doc, "lib");
    let bin = doc.get("bin");
    SdkRoot {
        name: package.and_then(|p| p.get("name")?.as_str()),
        lib_name: lib.and_then(|t| t.get("name")?.as_str()),
        native_lib: lib.is_some_and(|t| {
            t.get("path").and_then(Item::as_str) == Some("src/lib.rs")
                && !t.contains_key("crate_type")
                && !t.contains_key("proc_macro")
                && t.get("proc-macro")
                    .is_none_or(|v| v.as_bool() == Some(false))
                && t.get("crate-type").is_none_or(|v| {
                    v.as_array().is_some_and(|types| {
                        types.len() == 1
                            && matches!(types.get(0).and_then(|t| t.as_str()), Some("lib" | "rlib"))
                    })
                })
        }),
        autobins_disabled: package.and_then(|p| p.get("autobins")?.as_bool()) == Some(false),
        declares_binary: bin.is_some(),
        sole_binary: bin.and_then(single_binary),
        cli_feature: feature(doc, "cli"),
        cabi_feature: feature(doc, "cabi"),
    }
}
