use std::collections::{BTreeMap, VecDeque};

/// Resolve links before consuming the next component, including "..".
/// No host filesystem lookup. Unknown suffixes may represent build outputs.
pub(super) fn resolve(base: &str, path: &str, links: &BTreeMap<String, String>) -> Option<String> {
    if path.starts_with('/') || path.starts_with("~/") {
        return None;
    }
    let mut queue: VecDeque<_> = base.split('/').chain(path.split('/')).collect();
    let mut parts = Vec::new();
    let mut hops = 0;
    while let Some(part) = queue.pop_front() {
        match part {
            "" | "." => continue,
            ".." => {
                parts.pop()?;
            }
            _ => {
                parts.push(part);
                if !links.is_empty()
                    && let Some(dest) = links.get(&parts.join("/"))
                {
                    hops += 1;
                    if hops > 40 || dest.starts_with('/') || dest.is_empty() {
                        return None;
                    }
                    parts.pop();
                    for segment in dest.split('/').rev() {
                        queue.push_front(segment);
                    }
                }
            }
        }
    }
    Some(parts.join("/"))
}

/// Accept an absolute local path only below the physical repository root.
pub(super) fn project(
    root: &str,
    base: &str,
    path: &str,
    links: &BTreeMap<String, String>,
) -> Option<String> {
    if path.is_empty() || path.contains(['\0', '\n', '\r']) {
        return None;
    }
    let path = path.replace('\\', "/");
    if path.as_bytes().get(1) == Some(&b':') && !path.starts_with(root) {
        return None;
    }
    let (dir, relative) = if path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') {
        (
            "",
            path.strip_prefix(root.trim_end_matches('/'))?
                .strip_prefix('/')?,
        )
    } else {
        (base, path.as_str())
    };
    resolve(dir, relative, links).filter(|dest| !dest.is_empty())
}
