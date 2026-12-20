//! Shared, verified stack cache and repository resolution.

pub use shared_stack_infrastructure::cache::{
    CacheLease, CacheMeta, CachedEntry, ENV_CACHE_DIR, ENV_OFFLINE, EXPORT_FORMAT, cache_entry_key,
    cache_root, compute_tree_sha256, ensure_cached, is_offline, remove_read_only_tree,
    set_read_only_recursive,
};
pub use shared_stack_infrastructure::resolution::resolve_stack;

pub(crate) use shared_stack_domain::pin::pinned_commit_id;
#[cfg(not(unix))]
pub(crate) use shared_stack_infrastructure::cache::OsLockGuard;
pub(crate) use shared_stack_infrastructure::cache::{
    cached_tag, lock_file_exclusive, working_tree_sha256,
};
pub(crate) use shared_stack_infrastructure::resolution::{
    resolve_stack_read_only, resolved_from_cached,
};
