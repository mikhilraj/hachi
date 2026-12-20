//! Decisions independent of TOML representation and directory traversal.
use configuration_domain::targets::ARBITER;
use std::collections::BTreeSet;

pub fn count(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

pub fn inactive_note(
    active: &Option<BTreeSet<&str>>,
    generated: &BTreeSet<String>,
    targets: &[String],
) -> Option<String> {
    let active = active.as_ref()?;
    let skipped: Vec<_> = targets
        .iter()
        .map(String::as_str)
        .filter(|&t| t != ARBITER && generated.contains(t) && !active.contains(t))
        .collect();
    (!skipped.is_empty()).then(|| {
        format!(
            "skipped {} not in product/product.toml [targets] active: {}",
            count(skipped.len(), "inactive target"),
            skipped.join(", ")
        )
    })
}

pub fn first_difference(left: &[String], right: &[String]) -> usize {
    left.iter()
        .zip(right)
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| left.len().min(right.len()))
        + 1
}

/// The architecture profile owns the role set. Report every broken
/// prerequisite even when there is also an unsupported layer.
pub fn module_layers(
    fail: &mut Vec<String>,
    target: &str,
    owner: Option<&str>,
    values: &[&str],
    label: &str,
    layers: &str,
) {
    use shared_architecture_domain::layers::{GRAPHICS_OWNERS, Profile, profile};
    let names: BTreeSet<_> = values.iter().copied().collect();
    if names.len() != values.len() {
        fail.push(format!("{label}: duplicate layer in {layers}"));
    }
    let Some(role) = profile(target) else { return };
    let allowed: &[&str] = match role {
        Profile::Contracts | Profile::NativeLibrary | Profile::Extension => {
            fail.push(format!(
                "{label}: {target} has fixed owners; use [[targets.exemptions]] with a reason"
            ));
            return;
        }
        Profile::Layered | Profile::Sdk => {
            let public = role.surface().unwrap();
            let rule = if role == Profile::Sdk { "S-68" } else { "S-65" };
            if names.is_empty() {
                fail.push(format!(
                    "{label}: {target} module must declare a non-empty layers list ({rule})"
                ));
            } else if !names.contains("domain") {
                fail.push(format!(
                    "{label}: {target} layers {layers} must include 'domain' ({rule})"
                ));
            }
            if names.contains(public) && !names.contains("application") {
                fail.push(format!(
                    "{label}: layers {layers} includes '{public}' without 'application' ({rule})"
                ));
            }
            if role == Profile::Sdk {
                &["api", "application", "domain", "infrastructure"]
            } else {
                &["application", "domain", "infrastructure", "presentation"]
            }
        }
        Profile::Worker => &["api", "application", "infrastructure"],
        Profile::Graphics => GRAPHICS_OWNERS
            .iter()
            .find(|(name, _)| Some(*name) == owner)
            .map_or(&[][..], |(_, v)| *v),
        Profile::Client => &["presentation"],
        Profile::Desktop => &["commands"],
        Profile::Web => &["app", "entities", "features"],
    };
    let valid = match role {
        Profile::Layered | Profile::Sdk => names.iter().all(|s| allowed.contains(s)),
        Profile::Graphics => !names.is_empty() && names.iter().all(|s| allowed.contains(s)),
        _ => role.validate(&names).is_ok(),
    };
    if !valid {
        let mut allowed = allowed.to_vec();
        allowed.sort_unstable();
        fail.push(format!(
            "{label}: invalid product layers {layers} for {target}; allowed roles: {}",
            allowed.join(", ")
        ));
    }
}
