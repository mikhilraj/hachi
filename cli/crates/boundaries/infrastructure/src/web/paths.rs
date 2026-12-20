pub(super) use crate::paths::resolve;

pub(super) fn relative(spec: &str) -> bool {
    matches!(spec, "." | "..")
        || spec.starts_with("./")
        || spec.starts_with("../")
        || spec.starts_with('/')
}

pub(super) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}

pub(super) fn substitute(pattern: &str, dest: &str, spec: &str) -> Option<String> {
    if let Some((before, after)) = pattern.split_once('*') {
        let matched = spec.strip_prefix(before)?.strip_suffix(after)?;
        return Some(dest.replacen('*', matched, 1));
    }
    (pattern == spec).then(|| dest.to_owned())
}
