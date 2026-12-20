//! Conventional commit rules independent of Git history and configuration format.
use shared_kernel_domain::error::{HachiError, Result};
const TYPES: &str = "feat fix docs style refactor perf test build ci chore revert";
const FORBIDDEN: &[&str] = &[
    r"(?i)co-authored-by\s*:[^\r\n]*(?:claude|anthropic|openai|gpt|gemini|deepseek|cursor|codex|antigravity|copilot)",
    r"(?i)\b(?:generated\s+by|ai-generated)\b",
    r"\bR[0-9]+\b",
];

pub struct Guidelines {
    pub allowed_types: Vec<String>,
    pub max_subject_length: usize,
    pub require_scope: bool,
    pub forbidden_patterns: Vec<String>,
}

impl Default for Guidelines {
    fn default() -> Self {
        Self {
            allowed_types: TYPES.split_whitespace().map(str::to_owned).collect(),
            max_subject_length: 72,
            require_scope: false,
            forbidden_patterns: vec![],
        }
    }
}

pub fn invalid() -> HachiError {
    HachiError::InvalidManifest("invalid commit guidelines in config/commits.toml".into())
}

pub struct Policy {
    pub guidelines: Guidelines,
    pub header: String,
}

impl Policy {
    pub fn new(mut guidelines: Guidelines) -> Result<Self> {
        let types = &guidelines.allowed_types;
        if types.is_empty()
            || types.iter().any(|t| {
                t.is_empty()
                    || !t
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
            || guidelines.max_subject_length < 2
        {
            return Err(invalid());
        }
        let optional = if guidelines.require_scope { "" } else { "?" };
        let header = format!(
            r"^({})(\([a-z0-9._/-]+\)){optional}(!)?: [a-z0-9].{{1,{}}}$",
            types.join("|"),
            guidelines.max_subject_length - 1
        );
        // Project patterns extend the attribution checks, even for custom commit types.
        guidelines
            .forbidden_patterns
            .extend(FORBIDDEN.iter().copied().map(str::to_owned));

        Ok(Self { guidelines, header })
    }

    pub fn validate(&self, message: &str, patterns: &impl Patterns, mut reject: impl FnMut(Issue)) {
        let header = message.lines().next().unwrap_or_default();
        if !patterns.header(header) {
            reject(Issue::Header);
        }
        if header.chars().count() > self.guidelines.max_subject_length {
            reject(Issue::Length(self.guidelines.max_subject_length));
        }
        if header.trim_end().ends_with('.') {
            reject(Issue::Period);
        }
        if patterns.forbidden(message) {
            reject(Issue::ForbiddenPattern);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Issue {
    Header,
    Length(usize),
    Period,
    ForbiddenPattern,
    AuthorName,
    AuthorEmail,
}

pub trait Patterns {
    fn header(&self, line: &str) -> bool;
    fn forbidden(&self, message: &str) -> bool;
}

/// Absent author fields impose no constraint. A configured non-string
/// cannot match any author, including a missing Git name or address.
pub enum Expected {
    Any,
    Exact(String),
    Invalid,
}

pub struct Developer {
    pub name: Expected,
    pub email: Expected,
}

impl Developer {
    pub fn mismatches(&self, name: &str, email: &str) -> impl Iterator<Item = Issue> {
        [
            (Issue::AuthorName, &self.name, name),
            (Issue::AuthorEmail, &self.email, email),
        ]
        .map(|(field, expected, actual)| match expected {
            Expected::Any => None,
            Expected::Exact(value) if value.trim() == actual => None,
            _ => Some(field),
        })
        .into_iter()
        .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_and_types_are_checked_before_pattern_compilation() {
        for kind in ["", "Bad", "ok|bad", "ok_1"] {
            assert!(
                Policy::new(Guidelines {
                    allowed_types: vec![kind.into()],
                    ..Default::default()
                })
                .is_err()
            );
        }
        assert!(
            Policy::new(Guidelines {
                max_subject_length: 1,
                ..Default::default()
            })
            .is_err()
        );
        let custom = Policy::new(Guidelines {
            forbidden_patterns: vec!["custom".into()],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            custom.guidelines.forbidden_patterns.len(),
            FORBIDDEN.len() + 1
        );
    }
}
