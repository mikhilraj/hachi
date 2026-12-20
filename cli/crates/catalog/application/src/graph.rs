//! Read-only projection of a compiled catalog. Keys are local to one snapshot.
use catalog_domain::facts::{GraphEdge, GraphNode, Kind};
use shared_kernel_domain::error::Result;
use std::hash::Hash;

pub trait Graph {
    type Id: Copy + Ord + Hash;
    fn node(&self, id: Self::Id) -> &GraphNode;
    /// Nodes in dense slot order. Slot positions are stable for the whole query.
    fn nodes(&self) -> impl ExactSizeIterator<Item = Self::Id>;
    fn slot(&self, id: Self::Id) -> usize;
    fn edges(&self, id: Self::Id, forward: bool) -> impl Iterator<Item = (Self::Id, &GraphEdge)>;
    fn find(&self, kind: Kind, target: &str, path: &str) -> Option<Self::Id>;
    fn document(&self, path: &str) -> Option<Self::Id>;
    fn check_cancelled(&self) -> Result<()>;
}
