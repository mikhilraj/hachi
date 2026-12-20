use std::collections::{BTreeMap, VecDeque};

pub(super) fn relative(spec: &str) -> bool {
    matches!(spec, "." | "..")
        || spec.starts_with("./")
        || spec.starts_with("../")
        || spec.starts_with('/')
}

pub(super) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}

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

pub(super) fn substitute(pattern: &str, dest: &str, spec: &str) -> Option<String> {
    if let Some((before, after)) = pattern.split_once('*') {
        let matched = spec.strip_prefix(before)?.strip_suffix(after)?;
        return Some(dest.replacen('*', matched, 1));
    }
    (pattern == spec).then(|| dest.to_owned())
}
