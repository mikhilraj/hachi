//! Shared file names and row identities for decisions in the two ledgers.
use std::collections::BTreeMap;

pub const DECISIONS_FILES: [&str; 2] = ["_blueprints/DECISIONS.md", "product/DECISIONS.md"];
pub type Rows<'a> = BTreeMap<String, Vec<(usize, &'a str)>>;

pub fn decision_id(text: &str) -> bool {
    matches!(text.split_once('-'),Some(("P"|"L"|"S",digits)) if !digits.is_empty()&&digits.bytes().all(|d|d.is_ascii_digit()))
}

/// Find a complete ledger ID at a UTF-8 boundary. Only a preceding ASCII
/// letter or digit suppresses an ID, matching the stack's citation syntax.
pub fn citation_at(line: &str, start: usize) -> Option<&str> {
    if start != 0 && line.as_bytes()[start - 1].is_ascii_alphanumeric() {
        return None;
    }
    let tail = &line[start..];
    let [b'P' | b'S' | b'L', b'-', digit, ..] = tail.as_bytes() else {
        return None;
    };
    if !digit.is_ascii_digit() {
        return None;
    }
    let len = tail[2..].bytes().take_while(u8::is_ascii_digit).count();
    Some(&tail[..len + 2])
}

pub fn citations(text: &str) -> impl Iterator<Item = &str> {
    // One ASCII delimiter lets the string search skip runs of ordinary prose.
    // Validate the preceding byte before treating it as a UTF-8 boundary.
    text.match_indices('-').filter_map(|(dash, _)| {
        let start = dash.checked_sub(1)?;
        if !text.is_char_boundary(start) {
            return None;
        }
        citation_at(text, start)
    })
}

pub fn example_app(path: &str) -> bool {
    path.strip_prefix("examples/")
        .and_then(|p| p.split('/').nth(1))
        .is_some_and(|part| matches!(part, "config" | "product"))
}

pub const SUBFOLDERS: [&str; 5] = [
    "folder-structures",
    "design-rules",
    "code-structures",
    "comment-structures",
    "compliance-test-prompts-for-llm-agent",
];
pub mod confirmation;

pub const ONBOARDING: &str = "templates/onboarding.toml";
pub struct Step<'a> {
    pub step: i64,
    pub title: &'a str,
    pub why: &'a str,
    pub files: Vec<&'a str>,
    pub needs_targets: Vec<&'a str>,
    pub after: Vec<i64>,
}

/// An onboarding path is a canonical app-relative spelling, even when
/// the host would silently normalize a dot, drive or empty component.
pub fn plan_path(value: &str, quoted: &str) -> Result<(), String> {
    if value.contains('\0') {
        return Err(format!("{quoted} contains a NUL character"));
    }
    if value != value.trim() {
        return Err(format!("{quoted} has leading or trailing whitespace"));
    }
    if value.starts_with('/')
        || matches!(value.as_bytes(),[drive,b':',b'/'|b'\\',..] if drive.is_ascii_alphabetic())
    {
        return Err(format!("{value} is an absolute path"));
    }
    if value.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return Err(format!("{value} has a `..`, `.` or empty segment"));
    }
    if !value.starts_with("config/") && !value.starts_with("product/") {
        return Err(format!("{value} is not a config/ or product/ path"));
    }
    Ok(())
}

pub fn template(path: &str) -> bool {
    let mut parts = path.split('/');
    let Some(file) = parts.next_back() else {
        return false;
    };
    path != "onboarding.toml"
        && !parts.any(|dir| matches!(dir, "__pycache__" | ".git" | ".trakr"))
        && !matches!(file, ".DS_Store" | "Thumbs.db" | "desktop.ini" | ".git")
        && !file.starts_with("._")
        && ![".swp", ".swo", ".tmp", "~"]
            .iter()
            .any(|suffix| file.ends_with(suffix))
}

pub const WIRE: &str = "_cross_target/design-rules/contracts/wire-contract.toml";
pub const C_ABI: &str = "_cross_target/design-rules/contracts/c-abi-contract.toml";
pub const ERROR_CODES: &str = "_cross_target/design-rules/contracts/error-code-registry.toml";
pub const PROVIDERS: &str = "product/contracts/providers.toml";

pub const ERROR_CODE_FIELDS: [&str; 8] = [
    "code",
    "c_status",
    "meaning",
    "origin",
    "transport",
    "http_status",
    "retired",
    "since",
];

/// Only an explicit IPC-only product code can opt a server error out of HTTP.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ErrorDelivery {
    Http,
    Ipc,
    DeviceOrPlan,
}

pub fn error_delivery(
    origin: &str,
    transport: Option<&str>,
) -> Result<ErrorDelivery, &'static str> {
    match (origin, transport) {
        ("server" | "both", None) => Ok(ErrorDelivery::Http),
        ("server" | "both", Some("ipc")) => Ok(ErrorDelivery::Ipc),
        ("device" | "plan", None) => Ok(ErrorDelivery::DeviceOrPlan),
        ("server" | "both" | "device" | "plan", _) => Err("transport"),
        _ => Err("origin"),
    }
}

pub fn upper_snake(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.split('_').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        })
}

pub fn snake_filename(name: &str) -> String {
    let mut file = String::new();
    let mut previous = ' ';
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_uppercase()
            && (previous.is_ascii_lowercase()
                || previous.is_ascii_digit()
                || previous.is_ascii_uppercase()
                    && chars.peek().is_some_and(char::is_ascii_lowercase))
        {
            file.push('_');
        }
        file.extend(c.to_lowercase());
        previous = c;
    }
    file.push_str(".rs");
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn citations_keep_utf8_boundaries_and_ignore_non_ids() {
        let text = "- é-1 αL-1 S-42_X aP-10 x-S-2 🐱-3 P-4";
        assert_eq!(
            citations(text).collect::<Vec<_>>(),
            ["L-1", "S-42", "S-2", "P-4"]
        );
    }
}
