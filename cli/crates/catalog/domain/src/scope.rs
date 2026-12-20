//! Product scope and remediation for inactive target selections.
use crate::facts::ARBITER;
use shared_kernel_domain::{
    component::component_problem,
    error::{HachiError, Result},
};
use std::collections::BTreeSet;
pub const MALFORMED_BINDS: &str = "malformed metadata.binds (metadata must be a table and binds, if present, must be a nonempty array of nonblank target names)";

/// What `product/product.toml` scopes a query to.
pub struct ProductScope<M> {
    pub config_name: &'static str,
    pub active_targets: Vec<String>,
    /// Every valid ID `product/product.toml [targets] active` named, registered or not: kept
    /// so an error about a listed-but-inactive target can say it is already listed.
    pub listed_targets: BTreeSet<String>,
    /// Listed targets kept inactive by a malformed registry row.
    pub malformed_registry_targets: BTreeSet<String>,
    /// The target registry could not be read or parsed.
    pub registry_unreadable: bool,
    /// Filled only when asked for.
    pub modules: Vec<M>,
    pub inactive_modules: Vec<(String, String)>,
    /// A `[[modules]]` row was not a table or had a non-string target.
    pub invalid_modules: bool,
    pub pending_targets: bool,
    pub warnings: Vec<String>,
}

/// Target IDs name a single directory and may never contain a double dot.
pub fn valid_target_identifier(id: &str) -> bool {
    component_problem(id).is_none() && !id.contains("..")
}

pub fn ensure_active_target<M>(
    target: &str,
    scope: &ProductScope<M>,
    aliases_arbiter: fn(&str) -> bool,
) -> Result<()> {
    let trimmed = target.trim();
    if !valid_target_identifier(trimmed) {
        return Err(HachiError::PathEscape(format!(
            "invalid target identifier '{target}'"
        )));
    }
    if scope.active_targets.iter().any(|t| t == trimmed) {
        Ok(())
    } else {
        Err(HachiError::InactiveTarget {
            target: trimmed.to_string(),
            active: scope.active_targets.join(", "),
            remediation: inactive_target_remediation(trimmed, scope, aliases_arbiter),
        })
    }
}

/// What to change so the listed-but-inactive `target` becomes active. A target the product
/// file never listed gets the product activation list; one it already lists is inactive
/// because of its registry entry, so the registry is where the fix belongs.
fn inactive_target_remediation<M>(
    target: &str,
    scope: &ProductScope<M>,
    aliases_arbiter: fn(&str) -> bool,
) -> String {
    let config_name = scope.config_name;
    if aliases_arbiter(target) {
        return format!("use the reserved target's exact spelling '{ARBITER}'");
    }
    if !scope.listed_targets.contains(target) {
        return format!("edit {config_name}/product/product.toml [targets] active to enable it");
    }
    let registry = format!("{ARBITER}/folder-structures/repo.toml");
    if scope.malformed_registry_targets.contains(target) {
        format!(
            "it is already listed in {config_name}/product/product.toml [targets] active, but its registry entry in the stack's {registry} [targets.{target}] is malformed (expected a table with status = \"active\" or \"later\"); fix that registry entry"
        )
    } else if scope.registry_unreadable {
        format!(
            "it is already listed in {config_name}/product/product.toml [targets] active, but the stack's target registry {registry} could not be read or parsed, so no target it names could be activated; fix that registry file"
        )
    } else {
        format!(
            "it is already listed in {config_name}/product/product.toml [targets] active, but it is not registered as active in the stack's {registry} [targets.{target}]; fix that registry entry (status = \"active\")"
        )
    }
}

/// An excluded rule with no parsed targets has malformed bindings. For cross-target
/// rules with valid bindings, check reserved spellings and registry entries before
/// suggesting a product change.
pub fn inactive_rule_remediation<M>(
    binds: &[String],
    scope: &ProductScope<M>,
    aliases_arbiter: fn(&str) -> bool,
) -> String {
    let config_name = scope.config_name;
    if let Some(bind) = binds.iter().find(|bind| aliases_arbiter(bind)).or_else(|| {
        binds
            .iter()
            .find(|bind| scope.listed_targets.contains(*bind))
    }) {
        return format!(
            "the rule binds '{bind}': {}",
            inactive_target_remediation(bind, scope, aliases_arbiter)
        );
    }
    if binds.is_empty() {
        MALFORMED_BINDS.to_string()
    } else {
        format!(
            "enable one of the targets the rule binds ({}) in {config_name}/product/product.toml [targets] active, or fix the rule's [metadata] binds",
            binds.join(", ")
        )
    }
}
