//! Directed graph storage and strongly connected components.
mod directed;
pub use directed::cycles;
pub use petgraph::{
    Incoming, Outgoing,
    graph::{DiGraph, NodeIndex},
    visit::EdgeRef,
};
