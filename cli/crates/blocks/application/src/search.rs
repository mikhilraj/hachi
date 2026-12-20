//! Local-owner-first search and on-demand manifest inspection use cases.

use crate::ports::{CatalogStore, WorkspaceStore};
use blocks_domain::model::BlockManifest;
use blocks_domain::search::{SearchQuery, SearchResponse, search_snapshot};
use shared_kernel_domain::error::Result;
use std::collections::BTreeSet;

/// Scan workspace-local owners first, then search the immutable pre-indexed catalog snapshot.
pub fn search_catalog(
    catalog: &impl CatalogStore,
    workspace: &impl WorkspaceStore,
    query: &SearchQuery,
) -> Result<SearchResponse> {
    let snapshot = catalog.load_index()?;
    let local_view = workspace.scan_local_owners(query.target.as_deref())?;
    let lock = workspace.read_lock()?;
    let installed_ids: BTreeSet<String> = match &query.target {
        Some(target) => lock.installed_ids_for_target(target).into_iter().collect(),
        None => lock.blocks.values().map(|b| b.id.clone()).collect(),
    };
    search_snapshot(&snapshot, &local_view, &installed_ids, query)
}

/// Read one complete block manifest on demand by exact block ID.
pub fn show_block(catalog: &impl CatalogStore, id: &str) -> Result<BlockManifest> {
    catalog.load_manifest(id)
}
