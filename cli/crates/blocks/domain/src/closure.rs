//! Deterministic topological closure over `requires_blocks`.

use crate::model::BlockManifest;
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::{BTreeMap, BTreeSet};

pub fn resolve_closure<'a>(
    manifests: &'a BTreeMap<String, BlockManifest>,
    root_id: &str,
) -> Result<Vec<&'a BlockManifest>> {
    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut ordered = Vec::new();
    visit(
        manifests,
        root_id,
        &mut visiting,
        &mut visited,
        &mut ordered,
    )?;
    Ok(ordered)
}

fn visit<'a>(
    manifests: &'a BTreeMap<String, BlockManifest>,
    id: &str,
    visiting: &mut BTreeSet<String>,
    visited: &mut BTreeSet<String>,
    ordered: &mut Vec<&'a BlockManifest>,
) -> Result<()> {
    if visited.contains(id) {
        return Ok(());
    }
    if !visiting.insert(id.to_string()) {
        return Err(HachiError::InvalidArgument(format!(
            "cyclic block dependency involving '{id}'"
        )));
    }
    let manifest = manifests
        .get(id)
        .ok_or_else(|| HachiError::InvalidArgument(format!("unknown catalog block '{id}'")))?;
    for dep in &manifest.requires_blocks {
        visit(manifests, dep, visiting, visited, ordered)?;
    }
    visiting.remove(id);
    visited.insert(id.to_string());
    ordered.push(manifest);
    Ok(())
}
