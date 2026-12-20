use super::{Dependency, Kind};

pub(super) fn violation(
    dir: &str,
    workspace: &str,
    dep: &Dependency,
    name: &str,
    dst: &str,
) -> Option<String> {
    let owner = match workspace {
        "sdk" | "runtime" => "shared-gateway-infrastructure",
        "wasm" => "shared-contracts-infrastructure",
        "backend" => "shared-llm-infrastructure or backend/xtask",
        _ => return None,
    };
    let key = &dep.key;
    if workspace != "backend"
        && (name == "shared-api-presentation" || dst == "contracts/crates/shared/api/presentation")
    {
        return Some(format!(
            "{workspace} manifest references shared-api-presentation (via '{key}') (forbidden everywhere in {workspace}/) ([forbidden_edges] wire_crate_importers)"
        ));
    }
    if dep.kind == Kind::Workspace {
        return None;
    }
    if workspace == "sdk"
        && dir != "sdk/crates/shared/cabi/presentation"
        && (name == "shared-serialization-presentation"
            || dst == "contracts/crates/shared/serialization/presentation")
    {
        return Some(format!(
            "only shared-cabi-presentation may depend on shared-serialization-presentation in sdk/ (via '{key}'; S-66)"
        ));
    }
    if workspace == "wasm"
        && name == "wasm-bindgen"
        && !matches!(dir, "wasm/crates/shared/wasm/presentation" | "wasm/cdylib")
    {
        return Some("wasm-bindgen is confined strictly to wasm/crates/shared/wasm/presentation and wasm/cdylib (S-72)".into());
    }
    if (name == "shared-api-infrastructure" || dst == "contracts/crates/shared/api/infrastructure")
        && !matches!(
            dir,
            "sdk/crates/shared/gateway/infrastructure"
                | "runtime/crates/shared/gateway/infrastructure"
                | "backend/crates/shared/llm/infrastructure"
                | "backend/xtask"
                | "wasm/crates/shared/contracts/infrastructure"
        )
    {
        return Some(format!(
            "a {workspace} crate other than {owner} depends on shared-api-infrastructure (via '{key}') ([forbidden_edges] wire_crate_importers)"
        ));
    }
    None
}
