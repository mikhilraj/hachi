//! Configuration, regex engine, NUL-delimited Git records and JSON reports.
use release_application::commits::{Commit, Report};
use release_domain::commits::{Developer, Expected, Guidelines, Issue, Patterns, Policy, invalid};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::proc;
use shared_serialization_infrastructure::{
    serde::Deserialize,
    serde_json::{Value, json},
    toml,
};
use shared_text_infrastructure::regex::{Regex, RegexSet};

#[derive(Deserialize)]
#[serde(
    crate = "shared_serialization_infrastructure::serde",
    remote = "Guidelines",
    default = "Guidelines::default",
    deny_unknown_fields
)]
struct GuidelinesConfig {
    allowed_types: Vec<String>,
    max_subject_length: usize,
    require_scope: bool,
    forbidden_patterns: Vec<String>,
}

fn config(
    read: &impl Fn(&str) -> Result<Option<String>>,
    path: &str,
    section: &str,
) -> Result<Option<toml::Value>> {
    let Some(text) = read(path)? else {
        return Ok(None);
    };
    let mut doc = text
        .parse::<toml::Table>()
        .map_err(|_| HachiError::InvalidManifest(format!("invalid TOML in {path}")))?;
    Ok(Some(doc.remove(section).unwrap_or(toml::Value::Table(doc))))
}

struct Matcher {
    header: Regex,
    forbidden: RegexSet,
}
impl Patterns for Matcher {
    fn header(&self, line: &str) -> bool {
        self.header.is_match(line)
    }
    fn forbidden(&self, message: &str) -> bool {
        self.forbidden.is_match(message)
    }
}

fn records(history: &str) -> impl Iterator<Item = Result<Commit<'_>>> {
    let mut fields = history.split_terminator('\0');
    std::iter::from_fn(move || {
        let id = fields.next()?;
        Some(proc::check_cancelled().and_then(|_| {
            let mut next = || {
                fields
                    .next()
                    .ok_or_else(|| HachiError::Git("incomplete commit record".into()))
            };
            Ok(Commit {
                id,
                name: next()?,
                email: next()?,
                message: next()?,
            })
        }))
    })
}

fn diagnostic(issue: Issue) -> (&'static str, String) {
    match issue {
        Issue::Header => (
            "header",
            "Use an allowed type, a valid scope when required, and a lowercase imperative subject."
                .into(),
        ),
        Issue::Length(limit) => (
            "length",
            format!("Limit the complete header to {limit} characters."),
        ),
        Issue::Period => (
            "period",
            "Remove the trailing period from the header.".into(),
        ),
        Issue::ForbiddenPattern => (
            "forbidden_pattern",
            "Remove attribution, round labels or other prohibited text from the message.".into(),
        ),
        Issue::AuthorName => (
            "author",
            "Author name differs from config/developer.toml.".into(),
        ),
        Issue::AuthorEmail => (
            "author",
            "Author email differs from config/developer.toml.".into(),
        ),
    }
}

pub fn check(
    dir: &str,
    guidelines: bool,
    message: Option<&str>,
    read: impl Fn(&str) -> Result<Option<String>>,
    history: impl FnOnce() -> Result<String>,
) -> Result<Value> {
    let settings = config(&read, &format!("{dir}/config/commits.toml"), "commits")?
        .map(GuidelinesConfig::deserialize)
        .transpose()
        .map_err(|_| invalid())?
        .unwrap_or_default();
    let policy = Policy::new(settings)?;
    let rules = &policy.guidelines;
    let matcher = Matcher {
        header: Regex::new(&policy.header).map_err(|_| invalid())?,
        forbidden: RegexSet::new(&rules.forbidden_patterns).map_err(|_| invalid())?,
    };
    if guidelines {
        return Ok(json!({"action":"guidelines","guidelines":{
            "allowed_types":rules.allowed_types, "require_scope":rules.require_scope,
            "forbidden_patterns":rules.forbidden_patterns, "max_subject_length":rules.max_subject_length,
            "header_pattern":policy.header,
            "subject":"Use a lowercase imperative subject without a trailing period. The limit includes the type and scope.",
            "author":"Match the developer name and email when configured."
        }}));
    }
    let report = if let Some(message) = message {
        Report::draft(&policy, &matcher, message)
    } else {
        let dev = config(&read, &format!("{dir}/config/developer.toml"), "developer")?;
        let field = |key: &str| match dev.as_ref().and_then(|doc| doc.get(key)) {
            None => Expected::Any,
            Some(toml::Value::String(s)) => Expected::Exact(s.clone()),
            Some(_) => Expected::Invalid,
        };
        let developer = Developer {
            name: field("name"),
            email: field("email"),
        };
        Report::history(&policy, &matcher, &developer, records(&history()?))?
    };
    let violations = report
        .violations
        .into_iter()
        .map(|v| {
            let (code, message) = diagnostic(v.issue);
            json!({"commit":v.commit,"code":code,"message":message})
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"action":"validate","valid":violations.is_empty(),"checked":report.checked,"violations":violations}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_history_stays_a_git_error_and_invalid_settings_fail_closed() {
        assert!(matches!(
            records("hash\0author\0").next(),
            Some(Err(HachiError::Git(_)))
        ));
        for bad in [
            "allowed_types=[]",
            "forbidden_patterns=['(']",
            "unknown=true",
        ] {
            assert!(matches!(
                check(".hachi", true, None, |_| Ok(Some(bad.into())), || panic!()),
                Err(HachiError::InvalidManifest(_))
            ));
        }
    }
}
