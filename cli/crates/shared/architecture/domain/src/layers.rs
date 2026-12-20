//! The inward dependency rule is independent of the build system. Product
//! module declarations and the physical projects implementing them are
//! different: for instance a desktop command belongs to shell presentation.

use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Domain,
    Application,
    Infrastructure,
    Presentation,
}

impl Layer {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "domain" => Self::Domain,
            "application" => Self::Application,
            "infrastructure" => Self::Infrastructure,
            "presentation" | "api" => Self::Presentation,
            _ => return None,
        })
    }

    /// Distinct-layer dependencies only. An edge within one layer also
    /// requires an owner check. It never grants access to another feature.
    pub fn allows(self, dependency: Self) -> bool {
        use Layer::*;
        matches!(
            (self, dependency),
            (Application, Domain)
                | (Infrastructure, Application | Domain)
                | (Presentation, Application)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Layered,
    Sdk,
    Client,
    Desktop,
    Web,
    Contracts,
    Graphics,
    NativeLibrary,
    Worker,
    Extension,
}

/// Every shipped registry id must have a role. Tests compare this set to
/// the active registry, including those targets without product features.
pub const PROFILES: &[(&str, Profile)] = &[
    ("_cross_target", Profile::Contracts),
    ("rust-backend", Profile::Layered),
    ("rust-sdk", Profile::Layered),
    ("kotlin-sdk", Profile::Sdk),
    ("kotlin-app", Profile::Client),
    ("c-lib", Profile::NativeLibrary),
    ("python-worker", Profile::Worker),
    ("react-web", Profile::Web),
    ("graphics", Profile::Graphics),
    ("swift-sdk", Profile::Sdk),
    ("swift-app", Profile::Client),
    ("browser-extension", Profile::Extension),
    ("desktop", Profile::Desktop),
    ("macos-app", Profile::Client),
    ("watchos-app", Profile::Client),
    ("wear-app", Profile::Client),
    ("rust-runtime", Profile::Layered),
    ("typescript-sdk", Profile::Sdk),
    ("wasm-runtime", Profile::Layered),
    ("cpp-backend", Profile::Layered),
    ("cpp-sdk", Profile::Sdk),
    ("cpp-runtime", Profile::Layered),
    ("c-backend", Profile::Layered),
    ("c-sdk", Profile::Sdk),
    ("c-runtime", Profile::Layered),
    ("goose-backend", Profile::Layered),
    ("goose-sdk", Profile::Sdk),
    ("goose-runtime", Profile::Layered),
];

pub fn profile(target: &str) -> Option<Profile> {
    PROFILES
        .iter()
        .find_map(|&(name, role)| (target == name).then_some(role))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleProblem {
    Empty,
    FixedOwner,
    UnsupportedLayer(&'static [&'static str]),
    MissingDomain,
    MissingApplication(&'static str),
}

impl Profile {
    /// A public SDK facade is a presentation role. Rust SDK keeps the
    /// presentation spelling because its export surface is a Cargo crate.
    pub fn surface(self) -> Option<&'static str> {
        match self {
            Self::Layered => Some("presentation"),
            Self::Sdk => Some("api"),
            _ => None,
        }
    }

    /// Report every unmet requirement in declaration order. A valid module
    /// allocates no diagnostics. The compiler and configuration gate share
    /// this decision even when one of them needs only a yes or no.
    pub fn module_problems(self, owner: &str, layers: &BTreeSet<&str>) -> Vec<ModuleProblem> {
        use ModuleProblem::*;
        let allowed: &[&str] = match self {
            Self::Layered => &["application", "domain", "infrastructure", "presentation"],
            Self::Sdk => &["api", "application", "domain", "infrastructure"],
            Self::Client => &["presentation"],
            Self::Desktop => &["commands"],
            Self::Web => &["app", "entities", "features"],
            // Worker ports and policies live together in application.
            Self::Worker => &["api", "application", "infrastructure"],
            Self::Graphics => GRAPHICS_OWNERS
                .iter()
                .find(|(name, _)| *name == owner)
                .map_or(&[], |(_, roles)| *roles),
            Self::Contracts | Self::NativeLibrary | Self::Extension => return vec![FixedOwner],
        };
        let mut issues = Vec::new();
        if let Some(public) = self.surface() {
            if layers.is_empty() {
                return vec![Empty];
            }
            if !layers.contains("domain") {
                issues.push(MissingDomain);
            }
            if layers.contains(public) && !layers.contains("application") {
                issues.push(MissingApplication(public));
            }
        }
        let single = matches!(self, Self::Client | Self::Desktop | Self::Web);
        if layers.is_empty()
            || single && layers.len() != 1
            || layers.iter().any(|layer| !allowed.contains(layer))
        {
            issues.push(UnsupportedLayer(allowed));
        }
        issues
    }
}

/// Graphics can elect to trace individual crates instead of taking the
/// whole-workspace exemption. Shared math and test crates are not features.
pub const GRAPHICS_OWNERS: &[(&str, &[&str])] = &[
    ("graphics", &["domain", "application"]),
    ("android", &["presentation"]),
    ("vulkan", &["infrastructure"]),
    ("webgpu", &["infrastructure", "presentation"]),
    ("metal", &["infrastructure"]),
];

/// Locally extended and earlier pinned stacks can contain unknown target
/// names. Their own registry and layouts govern those roles.
pub fn valid_module(target: &str, owner: &str, layers: &BTreeSet<&str>) -> bool {
    !layers.is_empty()
        && profile(target).is_none_or(|role| role.module_problems(owner, layers).is_empty())
}

#[derive(Debug, PartialEq, Eq)]
pub enum ExportProblem {
    NotBoolean,
    PresentationMismatch,
}

/// In a Rust SDK module, the presentation crate is the export surface.
/// Other targets need a boolean only if the product supplies the field.
pub fn validate_exports(
    target: &str,
    presentation: bool,
    field: Option<Option<bool>>,
) -> Result<(), ExportProblem> {
    match (target, field) {
        ("rust-sdk", Some(Some(value))) if value != presentation => {
            Err(ExportProblem::PresentationMismatch)
        }
        ("rust-sdk", None) | (_, Some(None)) => Err(ExportProblem::NotBoolean),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_rust_sdk_requires_an_explicit_export_decision() {
        for &(target, _) in PROFILES {
            for presentation in [false, true] {
                let check = |value| validate_exports(target, presentation, value);
                assert_eq!(check(None).is_err(), target == "rust-sdk");
                assert_eq!(check(Some(None)), Err(ExportProblem::NotBoolean));
                assert_eq!(check(Some(Some(presentation))), Ok(()));
                assert_eq!(
                    check(Some(Some(!presentation))).is_err(),
                    target == "rust-sdk"
                );
            }
        }
    }

    #[test]
    fn inward_edges_do_not_skip_the_application() {
        use Layer::*;
        let layers = [Domain, Application, Infrastructure, Presentation];
        assert_eq!(
            layers.map(|from| layers.map(|to| from.allows(to))),
            [
                [false, false, false, false],
                [true, false, false, false],
                [true, true, false, false],
                [false, true, false, false],
            ]
        );
        assert_eq!(Layer::parse("api"), Some(Presentation));
        assert_eq!(Layer::parse("composition"), None);
    }

    #[test]
    fn every_combination_obeys_the_same_rule_for_both_surface_names() {
        for &(target, role) in PROFILES {
            let Some(public) = role.surface() else {
                continue;
            };
            let wrong = if public == "api" {
                "presentation"
            } else {
                "api"
            };
            for mask in 0..64u32 {
                let layers = [
                    "domain",
                    "application",
                    "infrastructure",
                    public,
                    wrong,
                    "testing",
                ]
                .into_iter()
                .enumerate()
                .filter_map(|(i, layer)| (mask & (1 << i) != 0).then_some(layer))
                .collect();
                let legal = mask & 1 != 0 && mask & 48 == 0 && (mask & 8 == 0 || mask & 2 != 0);
                assert_eq!(
                    valid_module(target, "orders", &layers),
                    legal,
                    "{target} {layers:?}"
                );
            }
        }
    }

    #[test]
    fn thin_modules_and_fixed_projects_are_distinct() {
        for &(target, role) in PROFILES {
            if role.surface().is_some() {
                continue;
            }
            let owner = if role == Profile::Graphics {
                "vulkan"
            } else {
                "orders"
            };
            let valid = match role {
                Profile::Client => Some("presentation"),
                Profile::Web => Some("features"),
                Profile::Desktop => Some("commands"),
                Profile::Graphics => Some("infrastructure"),
                Profile::Worker => Some("api"),
                _ => None,
            };
            if let Some(layer) = valid {
                assert!(valid_module(target, owner, &[layer].into()), "{target}");
                assert!(
                    !valid_module(target, owner, &[layer, "testing"].into()),
                    "{target}"
                );
            } else {
                assert_eq!(
                    role.module_problems(owner, &["domain"].into()),
                    [ModuleProblem::FixedOwner]
                );
            }
            assert!(
                !valid_module(target, owner, &["composition_root"].into()),
                "{target}"
            );
        }
        assert!(valid_module("react-web", "orders", &["entities"].into()));
        assert!(!valid_module(
            "react-web",
            "orders",
            &["features", "entities"].into()
        ));
    }
}
