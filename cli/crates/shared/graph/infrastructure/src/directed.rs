use crate::{DiGraph, NodeIndex};
use petgraph::{algo::kosaraju_scc, visit::EdgeFiltered};

/// Strongly connected components with at least one cycle through accepted edges.
pub fn cycles<N, E>(graph: &DiGraph<N, E>, accepts: impl Fn(&E) -> bool) -> Vec<Vec<NodeIndex>> {
    let selected = EdgeFiltered::from_fn(graph, |edge| accepts(edge.weight()));
    kosaraju_scc(&selected)
        .into_iter()
        .filter(|component| {
            component.len() > 1
                || graph
                    .edges_connecting(component[0], component[0])
                    .any(|edge| accepts(edge.weight()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_singletons_and_return_edges() {
        let mut graph = DiGraph::new();
        let a = graph.add_node(());
        let b = graph.add_node(());
        graph.add_edge(a, b, true);
        graph.add_edge(b, a, false);
        graph.add_edge(a, a, true);
        graph.add_edge(b, b, false);
        assert_eq!(cycles(&graph, |&active| active), [vec![a]]);
        assert_eq!(cycles(&graph, |_| true)[0].len(), 2);
    }
}
