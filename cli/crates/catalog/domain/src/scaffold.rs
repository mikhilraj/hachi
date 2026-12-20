//! Scaffold names must also be valid identifiers in the generated source.
pub const RUST_KEYWORDS: &str = "as break const continue crate else enum extern false fn for if impl in \
    let loop match mod move mut pub ref return self Self static struct super trait true type unsafe \
    use where while async await dyn abstract become box do final macro override priv typeof unsized \
    virtual yield try gen";
pub const KOTLIN_KEYWORDS: &str = "as break class continue do else false for fun if in interface is null \
    object package return super this throw true try typealias typeof val var when while";

pub struct Targets {
    pub prefix: &'static str,
    pub alias: &'static str,
}

pub const RUST: Targets = Targets {
    prefix: "rust-",
    alias: "wasm-runtime",
};
pub const KOTLIN: Targets = Targets {
    prefix: "kotlin-",
    alias: "wear-app",
};

impl Targets {
    fn matches(&self, target: &str) -> bool {
        target.starts_with(self.prefix) || target == self.alias
    }
}

pub fn identifier(name: &str, kotlin: bool) -> bool {
    let keywords = if kotlin {
        KOTLIN_KEYWORDS
    } else {
        RUST_KEYWORDS
    };
    !name.trim_matches('_').is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !keywords.split_ascii_whitespace().any(|word| word == name)
}

pub fn valid_name(name: &str, target: &str, module: bool) -> bool {
    if !name
        .trim_start_matches('_')
        .starts_with(|c: char| c.is_ascii_alphabetic())
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return false;
    }
    if KOTLIN.matches(target) {
        // Feature IDs may contain a dash, but a module is a package segment.
        return !KOTLIN_KEYWORDS
            .split_ascii_whitespace()
            .any(|word| word == name)
            && (!module || !name.contains('-'));
    }
    // Rust filenames become lowercase module names and types use PascalCase.
    !RUST.matches(target)
        || !RUST_KEYWORDS
            .split_ascii_whitespace()
            .any(|word| word.eq_ignore_ascii_case(name))
            && identifier(&pascal(name), false)
}

pub fn pascal(name: &str) -> String {
    name.split(['-', '_'])
        .filter_map(|part| {
            let mut chars = part.chars();
            Some(format!(
                "{}{}",
                chars.next()?.to_ascii_uppercase(),
                chars.as_str()
            ))
        })
        .collect()
}
