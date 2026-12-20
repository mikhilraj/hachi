//! Validate declared SwiftPM edges and source imports against a static closure.
use super::manifest::Manifest;
use crate::swift;
use boundaries_domain::{Finding, apple};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Graph {
    closure: BTreeMap<String, BTreeSet<String>>,
}

impl Graph {
    pub fn check(
        doc: &Manifest,
        workspace: &str,
        current: bool,
        mut report: impl FnMut(usize, String),
    ) -> Self {
        let edge_problem = if current {
            apple::current_edge_problem
        } else {
            apple::edge_problem
        };
        let sdk = workspace == "ios/swift-sdk";
        if sdk {
            if doc.unresolved || doc.targets.is_empty() {
                report(
                    1,
                    "Swift SDK graph has missing or unresolved SwiftPM declarations".into(),
                );
            }
            if doc.external_dependencies {
                report(
                    1,
                    "external SwiftPM dependencies are forbidden in the Swift SDK".into(),
                );
            }
        }
        let mut targets = BTreeMap::new();
        for row in &doc.targets {
            if targets.insert(&row.name, row).is_some() {
                report(row.line, format!("duplicate SwiftPM target '{}'", row.name));
            }
            if sdk && row.kind != "testTarget" && apple::flat_shared(&row.name) {
                report(
                    row.line,
                    format!(
                        "flat shared Swift SDK target '{}' is missing a layer suffix (S-68)",
                        row.name
                    ),
                );
            }
        }
        let mut closure = BTreeMap::new();
        for row in &doc.targets {
            for dep in &row.dependencies {
                let reason = if sdk && !targets.contains_key(&dep.name) {
                    Some("unknown target in Swift SDK graph")
                } else {
                    edge_problem(workspace, &row.name, &dep.name, row.kind == "testTarget")
                };
                if let Some(reason) = reason {
                    report(
                        dep.line,
                        format!("SwiftPM target edge {} -> {}: {reason}", row.name, dep.name),
                    );
                }
            }
            if !sdk {
                continue;
            }
            let mut reached = BTreeSet::new();
            let mut queue = vec![row];
            while let Some(next) = queue.pop() {
                for dep in &next.dependencies {
                    if reached.insert(dep.name.clone())
                        && let Some(dest) = targets.get(&dep.name)
                    {
                        queue.push(*dest);
                    }
                }
            }
            if reached.contains(&row.name) {
                report(
                    row.line,
                    format!("SwiftPM target cycle through {}", row.name),
                );
            }
            closure.insert(row.name.clone(), reached);
        }
        if sdk && !doc.unresolved {
            if doc.products.is_empty() || doc.products.len() > 9 {
                report(
                    1,
                    "Swift SDK requires published products and permits at most nine".into(),
                );
            }
            let mut published = BTreeSet::new();
            for product in &doc.products {
                if product.kind != "library"
                    || !apple::sdk_product(&product.name)
                    || product.dependencies.len() != 1
                    || product.dependencies[0].name != product.name
                {
                    report(
                        product.line,
                        format!("forbidden Swift SDK product '{}'", product.name),
                    );
                }
                for dep in &product.dependencies {
                    if let Some(reachable) = closure.get(&dep.name) {
                        published.insert(&dep.name);
                        published.extend(reachable);
                    } else {
                        report(
                            dep.line,
                            format!("Swift SDK product names unknown target '{}'", dep.name),
                        );
                    }
                }
            }
            for row in &doc.targets {
                if row.kind != "testTarget" && !published.contains(&row.name) {
                    report(
                        row.line,
                        format!(
                            "Swift SDK target '{}' is unreachable from any product",
                            row.name
                        ),
                    );
                }
            }
        }
        Self { closure }
    }

    pub fn imports(&self, path: &str, text: &str) -> Vec<Finding> {
        if self.closure.is_empty() {
            return Vec::new();
        }
        let Some((target, _)) = path
            .strip_prefix("ios/swift-sdk/Sources/")
            .and_then(|s| s.split_once('/'))
        else {
            return Vec::new();
        };
        let Some(deps) = self.closure.get(target) else {
            return vec![Finding {
                line: 1,
                message: format!("unregistered Swift SDK source target '{target}'"),
            }];
        };
        swift::imports(text)
            .into_iter()
            .filter(|(_, name)| {
                *name != target && self.closure.contains_key(*name) && !deps.contains(*name)
            })
            .map(|(line, name)| Finding {
                line,
                message: format!(
                    "Swift import {name} is outside the dependency closure of {target}"
                ),
            })
            .collect()
    }
}
