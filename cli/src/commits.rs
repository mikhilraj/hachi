//! Local commit policy shared by the CLI and MCP. No stack pin or network required.
use crate::error::{HachiError, Result};
use crate::{graph, pin, proc, query::QueryRoot};
use regex::Regex;
use serde::{Deserialize, Serialize};
use shared_serialization_infrastructure::serde_json::{Value, json};
use shared_serialization_infrastructure::toml;
use shared_text_infrastructure::regex;
use std::path::Path;

const TYPES: &str = "feat fix docs style refactor perf test build ci chore revert";
const FORBIDDEN: &[&str] = &[
    r"(?i)co-authored-by\s*:[^\r\n]*(?:claude|anthropic|openai|gpt|gemini|deepseek|cursor|codex|antigravity|copilot)",
    r"(?i)\b(?:generated\s+by|ai-generated)\b",
    r"\bR[0-9]+\b",
];

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Guidelines {
    allowed_types: Vec<String>,
    max_subject_length: usize,
    require_scope: bool,
    forbidden_patterns: Vec<String>,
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

fn config(root: &QueryRoot, path: &str, section: &str) -> Result<Option<toml::Value>> {
    let Some(text) = root.read_optional(path)? else {
        return Ok(None);
    };
    let mut doc = text
        .parse::<toml::Table>()
        .map_err(|_| HachiError::InvalidManifest(format!("invalid TOML in {path}")))?;
    Ok(Some(doc.remove(section).unwrap_or(toml::Value::Table(doc))))
}

struct Policy {
    guidelines: Guidelines,
    header: Regex,
    forbidden: regex::RegexSet,
}

impl Policy {
    fn load(root: &QueryRoot, dir: &str) -> Result<Self> {
        let invalid = || {
            HachiError::InvalidManifest("invalid commit guidelines in config/commits.toml".into())
        };
        let mut guidelines: Guidelines =
            config(root, &format!("{dir}/config/commits.toml"), "commits")?
                .map(toml::Value::try_into)
                .transpose()
                .map_err(|_| invalid())?
                .unwrap_or_default();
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
        let header = Regex::new(&format!(
            r"^({})(\([a-z0-9._/-]+\)){optional}(!)?: [a-z0-9].{{1,{}}}$",
            types.join("|"),
            guidelines.max_subject_length - 1
        ))
        .map_err(|_| invalid())?;
        // Project patterns extend the attribution checks, even for custom commit types.
        guidelines
            .forbidden_patterns
            .extend(FORBIDDEN.iter().copied().map(str::to_owned));
        let forbidden =
            regex::RegexSet::new(&guidelines.forbidden_patterns).map_err(|_| invalid())?;
        Ok(Self {
            guidelines,
            header,
            forbidden,
        })
    }

    fn validate(&self, message: &str, commit: Option<&str>, violations: &mut Vec<Value>) {
        let mut reject = |code: &str, message: &str| {
            violations.push(json!({"commit":commit,"code":code,"message":message}));
        };
        let header = message.lines().next().unwrap_or_default();
        if !self.header.is_match(header) {
            reject(
                "header",
                "Use an allowed type, a valid scope when required, and a lowercase imperative subject.",
            );
        }
        if header.chars().count() > self.guidelines.max_subject_length {
            reject(
                "length",
                &format!(
                    "Limit the complete header to {} characters.",
                    self.guidelines.max_subject_length
                ),
            );
        }
        if header.trim_end().ends_with('.') {
            reject("period", "Remove the trailing period from the header.");
        }
        if self.forbidden.is_match(message) {
            reject(
                "forbidden_pattern",
                "Remove attribution, round labels or other prohibited text from the message.",
            );
        }
    }
}

pub(crate) fn check(
    repo: &Path,
    guidelines: bool,
    message: Option<&str>,
    base: Option<&str>,
    count: u64,
) -> Result<Value> {
    if !(1..=i32::MAX as u64).contains(&count) {
        return Err(HachiError::InvalidArgument(
            "count must be a positive Git commit count".into(),
        ));
    }
    let root = QueryRoot::open(repo)?;
    let dir = pin::config_dir_name(repo);
    let policy = Policy::load(&root, dir)?;
    if guidelines {
        let mut rules = json!(policy.guidelines);
        rules["header_pattern"] = json!(policy.header.as_str());
        rules["subject"] = json!(
            "Use a lowercase imperative subject without a trailing period. The limit includes the type and scope."
        );
        rules["author"] = json!("Match the developer name and email when configured.");
        return Ok(json!({"action":"guidelines","guidelines":rules}));
    }
    let mut violations = vec![];
    let mut checked = 0;
    if let Some(message) = message {
        policy.validate(message, None, &mut violations);
        checked = 1;
    } else {
        let developer = config(&root, &format!("{dir}/config/developer.toml"), "developer")?;
        let history = graph::commit_log(repo, base, count)?;
        let mut fields = history.split_terminator('\0');
        while let Some(commit) = fields.next() {
            proc::check_cancelled()?;
            let mut next = || {
                fields
                    .next()
                    .ok_or_else(|| HachiError::Git("incomplete commit record".into()))
            };
            let (name, email, message) = (next()?, next()?, next()?);
            policy.validate(message, Some(commit), &mut violations);
            if let Some(dev) = &developer {
                for (field, actual) in [("name", name), ("email", email)] {
                    if let Some(expected) = dev.get(field)
                        && expected.as_str().map(str::trim) != Some(actual)
                    {
                        violations.push(json!({"commit":commit, "code":"author",
                            "message":format!("Author {field} differs from config/developer.toml.")}));
                    }
                }
            }
            checked += 1;
        }
    }
    Ok(
        json!({"action":"validate","valid":violations.is_empty(),"checked":checked,"violations":violations}),
    )
}
