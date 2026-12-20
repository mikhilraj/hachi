use std::ffi::OsStr;
use std::path::{Component, Path};

/// Why `name` is not exactly one ordinary file name, if it is not.
///
/// The same names are refused on every platform, so a name that one of them would read as more
/// than one component, or as something other than a plain name, never reaches a native join or
/// open: an empty name, `.` and `..`, the separators `/` and `\`, `:` (which Windows reads as a
/// drive or volume prefix, as in `C:b`, or as an alternate data stream, as in
/// `file.toml:stream`), NUL, and anything else this platform's path parser does not keep as one
/// normal component spelled exactly as given.
pub fn component_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() || name == "." || name == ".." {
        return Some("empty, '.' or '..'");
    }
    if name.contains(['/', '\\']) {
        return Some("not one file name (it holds a path separator, '/' or '\\')");
    }
    if name.contains(':') {
        return Some(
            "not one file name (it holds ':', a drive, volume or alternate data stream marker on Windows)",
        );
    }
    if name.contains('\0') {
        return Some("not one file name (it holds a NUL byte)");
    }
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(only)), None) if only == OsStr::new(name) => None,
        _ => Some("not exactly one file name on this platform"),
    }
}
