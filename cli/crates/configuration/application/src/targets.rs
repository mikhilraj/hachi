//! Decisions independent of TOML representation and directory traversal.
use configuration_domain::targets::ARBITER;
use std::collections::BTreeSet;

pub fn count(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// A step or rule with no target restriction applies to every product.
pub fn outside_selection(targets: &[&str], active: &BTreeSet<&str>) -> bool {
    !targets.is_empty() && targets.iter().all(|id| !active.contains(id))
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
    use shared_architecture_domain::layers::{ModuleProblem, Profile, profile};
    let names: BTreeSet<_> = values.iter().copied().collect();
    if names.len() != values.len() {
        fail.push(format!("{label}: duplicate layer in {layers}"));
    }
    let Some(role) = profile(target) else { return };
    let rule = if role == Profile::Sdk { "S-68" } else { "S-65" };
    for problem in role.module_problems(owner.unwrap_or_default(), &names) {
        fail.push(match problem {
            ModuleProblem::FixedOwner => format!(
                "{label}: {target} has fixed owners; use [[targets.exemptions]] with a reason"
            ),
            ModuleProblem::Empty => {
                format!("{label}: {target} module must declare a non-empty layers list ({rule})")
            }
            ModuleProblem::MissingDomain => {
                format!("{label}: {target} layers {layers} must include 'domain' ({rule})")
            }
            ModuleProblem::MissingApplication(public) => format!(
                "{label}: layers {layers} includes '{public}' without 'application' ({rule})"
            ),
            ModuleProblem::UnsupportedLayer(allowed) => {
                let mut allowed = allowed.to_vec();
                allowed.sort_unstable();
                format!(
                    "{label}: invalid product layers {layers} for {target}; allowed roles: {}",
                    allowed.join(", ")
                )
            }
        });
    }
}
