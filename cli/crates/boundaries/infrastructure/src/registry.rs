//! Decode both documents once per checkout. Invalid registries must not
//! silently disable checks, especially when the Git index is empty.

use boundaries_domain::registry::{ModulePolicy, Registry};
use shared_serialization_infrastructure::toml::{Table, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const REPO: &str = "_cross_target/folder-structures/repo.toml";
pub const LAYOUT: &str = "_cross_target/design-rules/organization/monorepo-layout.toml";

fn strings(value: Option<&Value>, label: &str) -> Result<BTreeSet<String>, String> {
    value
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{label} must be an array"))?
        .iter()
        .map(|s| {
            s.as_str()
                .filter(|s| !s.is_empty() && !s.contains(['\n', '\r', '\0']))
                .map(str::to_string)
                .ok_or_else(|| format!("{label} contains an invalid entry"))
        })
        .collect()
}

pub fn parse(repo: &str, layout: &str) -> Result<Registry, String> {
    let table = repo.parse::<Table>().map_err(|e| format!("{REPO}: {e}"))?;
    let scopes = table
        .get("targets")
        .and_then(Value::as_table)
        .filter(|rows| !rows.is_empty())
        .ok_or("repo.toml has no [targets] rows")?;
    let mut roots = BTreeMap::new();
    for (target, row) in scopes {
        for path in strings(row.get("roots"), "target roots")? {
            if path
                .trim_end_matches('/')
                .split('/')
                .any(|s| matches!(s, "" | "." | ".."))
            {
                return Err(format!("invalid target root {path:?}"));
            }
            if let Some(previous) = roots.insert(path.clone(), target.clone()) {
                return Err(format!(
                    "target root '{path}' is claimed by both {previous} and {target}"
                ));
            }
        }
    }
    let tree = table.get("tree").ok_or("repo.toml has no [tree]")?;
    let top_level = strings(tree.get("root_entries"), "tree.root_entries")?
        .into_iter()
        .map(|p| p.trim_end_matches('/').to_string())
        .collect();
    let reserved = strings(tree.get("reserved"), "tree.reserved")?;
    let layout = layout
        .parse::<Table>()
        .map_err(|e| format!("{LAYOUT}: {e}"))?;
    let module_policy = match layout
        .get("dependency_flow")
        .and_then(|v| v.get("module_policy"))
    {
        None => ModulePolicy::Legacy,
        Some(v) if v.as_str() == Some(shared_architecture_domain::gates::MODULE_POLICY) => {
            ModulePolicy::DddV1
        }
        Some(_) => {
            return Err(format!(
                "{LAYOUT}: unsupported dependency_flow.module_policy (expected ddd-v1)"
            ));
        }
    };
    let flow = layout
        .get("dependency_flow")
        .and_then(|n| n.get("edges"))
        .and_then(Value::as_table)
        .ok_or("monorepo-layout.toml has no [dependency_flow.edges]")?;
    let edges = flow
        .iter()
        .map(|(name, values)| {
            Ok((
                name.clone(),
                strings(Some(values), "dependency_flow.edges")?,
            ))
        })
        .collect::<Result<_, String>>()?;
    let sdk_packaging = match table
        .get("workspaces")
        .and_then(|v| v.get("sdk"))
        .and_then(|v| v.get("native_cli"))
    {
        None => false,
        Some(v)
            if v.get("policy").and_then(Value::as_str)
                == Some(boundaries_domain::cargo::sdk::NATIVE_CLI_POLICY) =>
        {
            true
        }
        Some(_) => {
            return Err(format!(
                "{REPO}: unsupported workspaces.sdk.native_cli.policy"
            ));
        }
    };
    Ok(Registry {
        module_policy,
        sdk_packaging,
        roots,
        top_level,
        reserved,
        edges,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const REPOSITORY: &str =
        include_str!("../../../../../_cross_target/folder-structures/repo.toml");
    const LAYOUT_RULE: &str =
        include_str!("../../../../../_cross_target/design-rules/organization/monorepo-layout.toml");

    #[test]
    fn physical_paths_and_workspace_roots_use_the_same_rule() {
        let r = parse(REPOSITORY, LAYOUT_RULE).unwrap();
        for (path, target) in [
            ("web/apps/demo/src/index.ts", "react-web"),
            (
                "web/extensions/browser-extension/src/message.ts",
                "browser-extension",
            ),
            (
                "web/extensions/browser-extension-other/index.ts",
                "react-web",
            ),
            ("android/settings.gradle.kts", "_cross_target"),
            ("android/sdk", "kotlin-sdk"),
            ("android/wear/tile/build.gradle.kts", "wear-app"),
            ("sdk", "rust-sdk"),
        ] {
            assert_eq!(r.owner(path), Some(target), "{path}");
        }
        assert!(r.allows("wear-app", "kotlin-sdk"));
        assert!(!r.allows("kotlin-sdk", "wear-app"));
        assert_eq!(r.owner("README.md.bak"), None);
    }

    #[test]
    fn sdk_packaging_follows_the_pinned_registry() {
        assert!(parse(REPOSITORY, LAYOUT_RULE).unwrap().sdk_packaging);
        let old = REPOSITORY.replace("[workspaces.sdk.native_cli]", "[workspaces.sdk.unrelated]");
        assert!(!parse(&old, LAYOUT_RULE).unwrap().sdk_packaging);
        let unknown = REPOSITORY.replace("native-cli-v1", "native-cli-v2");
        assert!(parse(&unknown, LAYOUT_RULE).is_err());
    }

    #[test]
    fn missing_and_malformed_roots_never_disable_the_gate() {
        assert!(parse("[targets]", LAYOUT_RULE).is_err());
        assert!(parse(REPOSITORY, "").is_err());
        assert!(parse(&REPOSITORY.replace("workers/", "../workers/"), LAYOUT_RULE).is_err());
    }
}
