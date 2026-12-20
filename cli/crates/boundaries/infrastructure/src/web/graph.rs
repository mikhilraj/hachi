use boundaries_domain::Finding;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Graph<'a>(BTreeMap<String, Vec<(String, &'a str, usize)>>);
impl<'a> Graph<'a> {
    pub fn insert(&mut self, source: String, dest: String, path: &'a str, line: usize) {
        if source != dest {
            self.0.entry(source).or_default().push((dest, path, line));
        }
    }
    // Walk iteratively. A development edge can close a cycle and a long
    // generated dependency chain must not exhaust the process stack.
    pub fn cycles(&self, out: &mut Vec<(&'a str, Finding)>) {
        let mut active = BTreeMap::new();
        for root in self.0.keys() {
            if active.contains_key(root) {
                continue;
            }
            let mut stack = vec![(root, 0)];
            active.insert(root, true);
            while let Some((node, i)) = stack.pop() {
                let Some((dest, path, line)) = self.0.get(node).and_then(|edges| edges.get(i))
                else {
                    active.insert(node, false);
                    continue;
                };
                stack.push((node, i + 1));
                match active.get(dest) {
                    Some(true) => out.push((
                        path,
                        Finding {
                            line: *line,
                            message: format!("package cycle through {node} -> {dest}"),
                        },
                    )),
                    Some(false) => {}
                    None => {
                        active.insert(dest, true);
                        stack.push((dest, 0));
                    }
                }
            }
        }
    }
}
