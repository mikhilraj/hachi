use std::collections::{BTreeMap, VecDeque};

/// Consult just the components named by a dependency, including any
/// untracked build output. Never walk the dependency tree or execute it.
pub trait Links {
    fn destination(&self, path: &str) -> Option<String>;
}

impl Links for BTreeMap<String, String> {
    fn destination(&self, path: &str) -> Option<String> {
        self.get(path).cloned()
    }
}

/// Resolve links before consuming the next component, including "..".
/// Unknown suffixes may represent build outputs.
pub(super) fn resolve(base: &str, path: &str, links: &dyn Links) -> Option<String> {
    if path.starts_with('/') || path.starts_with("~/") {
        return None;
    }
    let mut queue: VecDeque<_> = base
        .split('/')
        .chain(path.split('/'))
        .map(str::to_owned)
        .collect();
    let mut prefix = String::new();
    let mut hops = 0;
    while let Some(part) = queue.pop_front() {
        match part.as_str() {
            "" | "." => continue,
            ".." => {
                if prefix.is_empty() {
                    return None;
                }
                prefix.truncate(prefix.rfind('/').unwrap_or(0));
            }
            _ => {
                let parent_len = prefix.len();
                if parent_len > 0 {
                    prefix.push('/');
                }
                prefix.push_str(&part);
                if let Some(dest) = links.destination(&prefix) {
                    hops += 1;
                    if hops > 40 || dest.starts_with('/') || dest.is_empty() {
                        return None;
                    }
                    prefix.truncate(parent_len);
                    for segment in dest.split('/').rev() {
                        queue.push_front(segment.to_owned());
                    }
                }
            }
        }
    }
    Some(prefix)
}

/// Accept an absolute local path only below the physical repository root.
pub(super) fn project(root: &str, base: &str, path: &str, links: &dyn Links) -> Option<String> {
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
