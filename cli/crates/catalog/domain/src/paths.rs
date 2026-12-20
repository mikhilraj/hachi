use shared_kernel_domain::{
    component::component_problem,
    error::{HachiError, Result},
};
use std::path::Path;

/// The components of a validated relative path, without empty and `.` components.
pub fn path_components(normalized: &str) -> Vec<&str> {
    normalized
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect()
}

/// Validate a caller-supplied relative path string before prefixing any subdirectory.
///
/// `/` and `\` both separate components; empty and `.` components name nothing and are dropped
/// (see [`path_components`]). Every other component is validated on its own, before anything is
/// joined to it, to be exactly one ordinary file name (see [`component_problem`]): a `..`,
/// and an interior drive prefix (`a/C:b`, `a/C:\Windows\win.ini`) or alternate data stream
/// (`a/file.toml:stream`), which a native join on Windows would let leave the root, are refused.
/// The path keeps its exact spelling, surrounding whitespace included: trimming would silently
/// turn `normal ` into its sibling `normal`.
pub fn normalize_relative_input(rel: &str) -> Result<String> {
    if rel.contains('\0') {
        return Err(HachiError::PathEscape("path contains NUL byte".to_string()));
    }
    let normalized = rel.replace('\\', "/");
    if normalized.starts_with('/') || Path::new(&normalized).is_absolute() {
        return Err(HachiError::PathEscape(format!(
            "absolute path is not allowed: '{rel}'"
        )));
    }
    for component in normalized.split('/') {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." {
            return Err(HachiError::PathEscape(format!(
                "path traversal is not allowed: '{rel}'"
            )));
        }
        if let Some(problem) = component_problem(component) {
            return Err(HachiError::PathEscape(format!(
                "path component '{component}' of '{rel}' is {problem}"
            )));
        }
    }
    Ok(normalized)
}

pub fn relative(raw: &str) -> Result<String> {
    let path = path_components(&normalize_relative_input(raw)?).join("/");
    if path.trim().is_empty() {
        return Err(HachiError::InvalidArgument(
            "expected a non-empty relative path".into(),
        ));
    }
    Ok(path)
}

// Git's core.protectHFS treats these characters as ignorable in a name.
fn hfs_ignorable(c: char) -> bool {
    matches!(c,
        '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}'
    )
}

pub fn path(raw: &str) -> Result<String> {
    let path = relative(raw)?;
    if path.contains(char::is_control)
        || path.split('/').any(|part| {
            let folded;
            let name = if part.is_ascii() {
                part
            } else {
                folded = part.replace(hfs_ignorable, "");
                &folded
            };
            let name = name.trim_end_matches(['.', ' ']);
            name.eq_ignore_ascii_case(".git")
                || name.split_once('~').is_some_and(|(stem, digits)| {
                    stem.eq_ignore_ascii_case("git")
                        && !digits.is_empty()
                        && digits.bytes().all(|b| b.is_ascii_digit())
                })
        })
    {
        return Err(HachiError::InvalidArgument(
            "invalid repository path".into(),
        ));
    }
    Ok(path)
}
