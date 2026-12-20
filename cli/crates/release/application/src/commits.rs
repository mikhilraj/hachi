//! Check draft text or a sequence of already decoded Git records.
use release_domain::commits::{Developer, Issue, Patterns, Policy};
use shared_kernel_domain::error::{HachiError, Result};

pub fn validate_count(count: u64) -> Result<()> {
    if !(1..=i32::MAX as u64).contains(&count) {
        return Err(HachiError::InvalidArgument(
            "count must be a positive Git commit count".into(),
        ));
    }
    Ok(())
}

pub struct Commit<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub email: &'a str,
    pub message: &'a str,
}

pub struct Violation {
    pub commit: Option<String>,
    pub issue: Issue,
}

#[derive(Default)]
pub struct Report {
    pub checked: usize,
    pub violations: Vec<Violation>,
}

impl Report {
    fn inspect(
        &mut self,
        policy: &Policy,
        matcher: &impl Patterns,
        message: &str,
        id: Option<&str>,
    ) {
        policy.validate(message, matcher, |issue| {
            self.violations.push(Violation {
                commit: id.map(str::to_owned),
                issue,
            })
        });
        self.checked += 1;
    }

    pub fn draft(policy: &Policy, matcher: &impl Patterns, message: &str) -> Self {
        let mut report = Self::default();
        report.inspect(policy, matcher, message, None);
        report
    }

    pub fn history<'a>(
        policy: &Policy,
        matcher: &impl Patterns,
        developer: &Developer,
        history: impl Iterator<Item = Result<Commit<'a>>>,
    ) -> Result<Self> {
        let mut report = Self::default();
        for item in history {
            let commit = item?;
            report.inspect(policy, matcher, commit.message, Some(commit.id));
            for issue in developer.mismatches(commit.name, commit.email) {
                report.violations.push(Violation {
                    commit: Some(commit.id.into()),
                    issue,
                });
            }
        }
        Ok(report)
    }
}
