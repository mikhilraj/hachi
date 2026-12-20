//! Shared, verified stack cache and repository resolution.

pub use shared_stack_infrastructure::cache::{
    CacheLease, CacheMeta, CachedEntry, ENV_CACHE_DIR, ENV_OFFLINE, EXPORT_FORMAT, cache_entry_key,
    cache_root, compute_tree_sha256, ensure_cached, is_offline, remove_read_only_tree,
    set_read_only_recursive,
};
pub use shared_stack_infrastructure::resolution::{resolve_stack, resolve_stack_read_only};

pub(crate) use shared_stack_infrastructure::cache::working_tree_sha256;
