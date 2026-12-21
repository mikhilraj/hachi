//! Deterministic topological closure over `requires_blocks` using iterative DFS.

use crate::model::BlockManifest;
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::{BTreeMap, BTreeSet};

pub fn resolve_closure<'a>(
    manifests: &'a BTreeMap<String, BlockManifest>,
    root_id: &str,
) -> Result<Vec<&'a BlockManifest>> {
    let (root_key, root_manifest) = manifests
        .get_key_value(root_id)
        .ok_or_else(|| HachiError::InvalidArgument(format!("unknown catalog block '{root_id}'")))?;

    let mut visiting: BTreeSet<&'a str> = BTreeSet::new();
    let mut visited: BTreeSet<&'a str> = BTreeSet::new();
    let mut ordered: Vec<&'a BlockManifest> = Vec::new();
    let mut stack: Vec<(&'a str, &'a BlockManifest, usize)> = Vec::new();

    visiting.insert(root_key.as_str());
    stack.push((root_key.as_str(), root_manifest, 0));

    while let Some((id, manifest, next_idx)) = stack.last_mut() {
        if *next_idx < manifest.requires_blocks.len() {
            let dep = manifest.requires_blocks[*next_idx].as_str();
            *next_idx += 1;
            if visited.contains(dep) {
                continue;
            }
            if visiting.contains(dep) {
                return Err(HachiError::InvalidArgument(format!(
                    "cyclic block dependency involving '{dep}'"
                )));
            }
            let (dep_key, dep_manifest) = manifests.get_key_value(dep).ok_or_else(|| {
                HachiError::InvalidArgument(format!("unknown catalog block '{dep}'"))
            })?;
            visiting.insert(dep_key.as_str());
            stack.push((dep_key.as_str(), dep_manifest, 0));
        } else {
            let finished_id = *id;
            let finished_manifest = *manifest;
            stack.pop();
            visiting.remove(finished_id);
            visited.insert(finished_id);
            ordered.push(finished_manifest);
        }
    }

    Ok(ordered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        BlockAvailability, BlockProvenance, BlockRole, CatalogSourceKind, InstallMode, UpdatePolicy,
    };

    fn make_manifest(id: &str, requires: &[&str]) -> BlockManifest {
        BlockManifest {
            schema_version: 1,
            id: id.to_string(),
            version: "0.1.0".to_string(),
            manifest_sha256: String::new(),
            title: id.to_string(),
            summary: String::new(),
            category: "test".to_string(),
            capability: id.to_string(),
            language: "rust".to_string(),
            layer: "infrastructure".to_string(),
            role: BlockRole::Adapter,
            provider: "test".to_string(),
            targets: vec!["rust-runtime".to_string()],
            msrv: "1.89".to_string(),
            license: "Apache-2.0".to_string(),
            availability: BlockAvailability::Installable,
            features: vec![],
            tags: vec![],
            requires_blocks: requires.iter().map(|s| (*s).to_string()).collect(),
            wraps_external: vec![],
            incompatible_external_owners: vec![],
            supported_modes: vec![InstallMode::Reference],
            default_mode: InstallMode::Reference,
            reuse_kernel_port: false,
            target_slots: BTreeMap::new(),
            provenance: BlockProvenance {
                source_kind: CatalogSourceKind::Stack,
                source_root: None,
                repo: String::new(),
                subdir: ".".to_string(),
                tag: String::new(),
                rev: String::new(),
                distribution_tree_sha256: String::new(),
                templates_dir: String::new(),
                templates_tree_sha256: String::new(),
                notice_path: String::new(),
                update_policy: UpdatePolicy::Pinned,
            },
            reference: None,
            port_copy_files: vec![],
            copy_files: vec![],
            kernel_copy_files: vec![],
            template_files: vec![],
            distribution_files: vec![],
        }
    }

    #[test]
    fn resolves_diamond_dag_in_deterministic_post_order() {
        let mut manifests = BTreeMap::new();
        manifests.insert("root".into(), make_manifest("root", &["left", "right"]));
        manifests.insert("left".into(), make_manifest("left", &["leaf"]));
        manifests.insert("right".into(), make_manifest("right", &["leaf"]));
        manifests.insert("leaf".into(), make_manifest("leaf", &[]));

        let ordered = resolve_closure(&manifests, "root").unwrap();
        let ids: Vec<&str> = ordered.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["leaf", "left", "right", "root"]);
    }

    #[test]
    fn rejects_two_node_three_node_and_self_cycles() {
        // Self-loop
        let mut self_map = BTreeMap::new();
        self_map.insert("a".into(), make_manifest("a", &["a"]));
        let err = resolve_closure(&self_map, "a").unwrap_err().to_string();
        assert!(
            err.contains("cyclic block dependency involving 'a'"),
            "{err}"
        );

        // 2-node cycle
        let mut two = BTreeMap::new();
        two.insert("a".into(), make_manifest("a", &["b"]));
        two.insert("b".into(), make_manifest("b", &["a"]));
        let err = resolve_closure(&two, "a").unwrap_err().to_string();
        assert!(
            err.contains("cyclic block dependency involving 'a'"),
            "{err}"
        );

        // 3-node cycle
        let mut three = BTreeMap::new();
        three.insert("a".into(), make_manifest("a", &["b"]));
        three.insert("b".into(), make_manifest("b", &["c"]));
        three.insert("c".into(), make_manifest("c", &["a"]));
        let err = resolve_closure(&three, "a").unwrap_err().to_string();
        assert!(
            err.contains("cyclic block dependency involving 'a'"),
            "{err}"
        );
    }

    #[test]
    fn handles_16384_node_chain_and_cycle_on_128kib_stack() {
        let handle = std::thread::Builder::new()
            .name("closure-small-stack".into())
            .stack_size(128 * 1024)
            .spawn(|| {
                const N: usize = 16_384;
                let mut chain = BTreeMap::new();
                for i in 0..N {
                    let id = format!("b{i:05}");
                    let dep = (i + 1 < N).then(|| format!("b{:05}", i + 1));
                    let reqs: Vec<&str> = dep.as_deref().into_iter().collect();
                    chain.insert(id.clone(), make_manifest(&id, &reqs));
                }

                let ordered = resolve_closure(&chain, "b00000").unwrap();
                assert_eq!(ordered.len(), N);
                assert_eq!(ordered.first().unwrap().id, format!("b{:05}", N - 1));
                assert_eq!(ordered.last().unwrap().id, "b00000");

                // Close the chain into a 16,384-node cycle.
                chain
                    .get_mut(&format!("b{:05}", N - 1))
                    .unwrap()
                    .requires_blocks
                    .push("b00000".to_string());
                let err = resolve_closure(&chain, "b00000").unwrap_err().to_string();
                assert!(
                    err.contains("cyclic block dependency involving 'b00000'"),
                    "{err}"
                );
            })
            .unwrap();
        handle.join().unwrap();
    }
}
