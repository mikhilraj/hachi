//! JSON Schema patterns for scaffold names and their target selectors.
pub use catalog_application::compile::scaffold::valid_name;
use catalog_application::compile::scaffold::{KOTLIN, KOTLIN_KEYWORDS, RUST, RUST_KEYWORDS};

pub const NAME_PATTERN: &str = "^_*[A-Za-z][A-Za-z0-9_-]*$";

pub fn target_pattern(kotlin: bool) -> String {
    let targets = if kotlin { KOTLIN } else { RUST };
    format!("^({}|{}$)", targets.prefix, targets.alias)
}

// ECMAScript regexes have no portable case-folding flag in JSON Schema.
pub fn reserved_names(kotlin: bool) -> String {
    if kotlin {
        return format!("^(?:{})$", KOTLIN_KEYWORDS.replace(' ', "|"));
    }
    let mut pattern = String::from("^(?:_*[Ss]elf[-_]*");
    for word in RUST_KEYWORDS
        .split_ascii_whitespace()
        .filter(|word| *word != "Self")
    {
        pattern.push('|');
        for c in word.chars() {
            pattern.extend(['[', c, c.to_ascii_uppercase(), ']']);
        }
    }
    pattern.push_str(")$");
    pattern
}
