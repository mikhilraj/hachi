use shared_kernel_domain::error::{HachiError, Result};
use std::collections::BTreeSet;

/// Per-file safety cap (2 MiB) when reading TOML/markdown files in query tools.
pub const MAX_QUERY_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Combined cap (8 MiB) on the text one tool call gathers: every file content, name, summary,
/// identifier and diagnostic read or built for its result, and every directory entry name and
/// deduplication key held while gathering it, charged as it is gathered (a directory entry as it
/// is listed, a key before it is stored and before any filter drops what it belongs to). Each
/// file is already capped at `MAX_QUERY_FILE_BYTES`; this bounds what several files, listings,
/// keys and warnings add up to.
pub const MAX_QUERY_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;

/// Cap on internal graph indexing across all active targets of a repository.
/// Tool responses remain bounded by `MAX_QUERY_RESPONSE_BYTES` and `graph::MAX_BYTES`.
pub const MAX_GRAPH_INDEX_BYTES: u64 = 64 * 1024 * 1024;

/// The running size of what one tool call gathers, refused once it passes its limit.
pub struct ResponseBudget {
    used: u64,
    limit: u64,
}

impl ResponseBudget {
    pub fn used(&self) -> u64 {
        self.used
    }
    pub fn new() -> Self {
        Self {
            used: 0,
            limit: MAX_QUERY_RESPONSE_BYTES,
        }
    }

    pub fn for_graph() -> Self {
        Self {
            used: 0,
            limit: MAX_GRAPH_INDEX_BYTES,
        }
    }

    /// Count `bytes` more toward the result.
    pub fn charge(&mut self, bytes: usize) -> Result<()> {
        self.used = self
            .used
            .saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        if self.used > self.limit {
            if self.limit == MAX_GRAPH_INDEX_BYTES {
                return Err(HachiError::InvalidArgument(format!(
                    "the active target graph would exceed the {MAX_GRAPH_INDEX_BYTES}-byte index limit"
                )));
            }
            return Err(HachiError::InvalidArgument(format!(
                "the result would exceed the {}-byte limit for one tool call; narrow the request",
                self.limit
            )));
        }
        Ok(())
    }

    pub fn charge_all<'a>(&mut self, texts: impl IntoIterator<Item = &'a str>) -> Result<()> {
        texts
            .into_iter()
            .try_for_each(|text| self.charge(text.len()))
    }

    /// Charge `key` and store it in `set`, unless it is there already.
    pub fn insert(&mut self, set: &mut BTreeSet<String>, key: String) -> Result<()> {
        if !set.contains(&key) {
            self.charge(key.len())?;
            set.insert(key);
        }
        Ok(())
    }
}

impl Default for ResponseBudget {
    fn default() -> Self {
        Self::new()
    }
}
