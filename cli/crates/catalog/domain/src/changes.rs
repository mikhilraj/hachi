//! Preconditions for one edit and for a whole change plan.
use crate::budget::MAX_QUERY_FILE_BYTES;
use shared_kernel_domain::error::{HachiError, Result};

fn invalid(reason: impl Into<String>) -> HachiError {
    HachiError::InvalidArgument(reason.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create,
    Update,
    Noop,
    Delete,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Noop => "noop",
            Self::Delete => "delete",
        }
    }
    pub fn proposal(old: Option<&str>, content: &str) -> Self {
        match old {
            None => Self::Create,
            Some(s) if s == content => Self::Noop,
            _ => Self::Update,
        }
    }
}

/// A nullable preimage on create means the file has no base. An invalid
/// digest must never silently become an omitted condition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Constraint<'a> {
    #[default]
    Missing,
    Null,
    Invalid,
    Text(&'a str),
}

impl Constraint<'_> {
    fn matches(self, actual: Option<&str>) -> bool {
        match self {
            Self::Missing => true,
            Self::Text(value) => actual == Some(value),
            _ => false,
        }
    }
}

#[derive(Debug, Default)]
pub struct Operation<'a> {
    pub raw_path: Option<&'a str>,
    pub action: Option<&'a str>,
    pub content: Constraint<'a>,
    pub expected: Constraint<'a>,
    pub base: Constraint<'a>,
    pub pre: Constraint<'a>,
    pub post: Constraint<'a>,
}

#[derive(Debug)]
pub struct Edit<'a> {
    pub path: String,
    pub action: Action,
    pub content: &'a [u8],
    pub original: Option<Vec<u8>>,
}

impl<'a> Operation<'a> {
    pub fn checked(
        self,
        path: String,
        original: Option<Vec<u8>>,
        replayable: bool,
        digest: impl Fn(&[u8]) -> String,
    ) -> Result<Edit<'a>> {
        use Action::*;
        let action = match self.action {
            None => return Err(invalid("missing action")),
            Some("create") => Create,
            Some("update") => Update,
            Some("noop") => Noop,
            Some("delete") => Delete,
            _ => return Err(invalid("invalid action or content")),
        };
        let content = match (action, self.content) {
            (Create | Update | Noop, Constraint::Text(s))
                if !s.contains('\0') && s.len() as u64 <= MAX_QUERY_FILE_BYTES =>
            {
                s.as_bytes()
            }
            (Noop | Delete, Constraint::Missing) => &[][..],
            _ => return Err(invalid("invalid action or content")),
        };
        let before = original.as_deref();
        if self.post != Constraint::Missing {
            let image = if action == Noop && self.content == Constraint::Missing {
                before.ok_or_else(|| invalid(format!("missing file {path}")))?
            } else {
                content
            };
            if !self.post.matches(Some(&digest(image))) {
                return Err(invalid(format!("post_sha256 mismatch for {path}")));
            }
        }
        if replayable
            && (action == Update && before == Some(content) || action == Delete && before.is_none())
        {
            return Ok(Edit {
                path,
                action: Noop,
                original: None,
                content,
            });
        }
        let actual = before.map(digest);
        for (key, expected) in [
            ("expected_sha256", self.expected),
            ("base_sha256", self.base),
            ("pre_sha256", self.pre),
        ] {
            if expected == Constraint::Null && action == Create && key != "expected_sha256" {
                continue;
            }
            if !expected.matches(actual.as_deref()) {
                return Err(invalid(format!("{key} mismatch for {path}")));
            }
        }
        let action = match (action, before) {
            (Create | Update, Some(bytes)) if bytes == content => Noop,
            (Create, Some(_)) => return Err(invalid(format!("create would overwrite {path}"))),
            (Update | Delete, None) => return Err(invalid(format!("missing file {path}"))),
            (Noop, _) if self.content != Constraint::Missing && before != Some(content) => {
                return Err(invalid(format!("noop content mismatch for {path}")));
            }
            _ => action,
        };
        Ok(Edit {
            path,
            action,
            original: original.filter(|_| action != Noop),
            content,
        })
    }
}

/// Read-only semantic precondition checked before publishing any edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadPreconditionKind<'a> {
    ExactSha256(Constraint<'a>),
    ExistsRegularFile,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadPrecondition<'a> {
    pub raw_path: Option<&'a str>,
    pub kind: ReadPreconditionKind<'a>,
}

#[derive(Default)]
pub struct Revision<'a> {
    pub embedded: Constraint<'a>,
    pub expected_in_plan: Constraint<'a>,
    pub expected_by_caller: Constraint<'a>,
}
impl Revision<'_> {
    /// Only an already applied repair can ignore its own obsolete snapshot.
    /// Explicit preconditions are binding even for a verified replay.
    pub fn accepts(&self, live: &str, replay: bool) -> bool {
        (replay || self.embedded.matches(Some(live)))
            && self.expected_in_plan.matches(Some(live))
            && self.expected_by_caller.matches(Some(live))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_still_checks_the_destination_and_explicit_snapshot() {
        let op = Operation {
            action: Some("update"),
            content: Constraint::Text("ok"),
            post: Constraint::Text("bad"),
            ..Default::default()
        };
        assert!(
            op.checked("file".into(), Some(b"ok".to_vec()), true, |_| "actual"
                .into())
                .is_err()
        );
        let mut rev = Revision {
            embedded: Constraint::Text("stale"),
            ..Default::default()
        };
        assert!(!rev.accepts("live", false));
        assert!(rev.accepts("live", true));
        rev.expected_by_caller = Constraint::Null;
        assert!(!rev.accepts("live", true));
    }
    #[test]
    fn absent_base_differs_from_null_expected_hash() {
        let op = || Operation {
            action: Some("create"),
            content: Constraint::Text("ok"),
            base: Constraint::Null,
            ..Default::default()
        };
        assert!(
            op().checked("file".into(), None, false, |_| unreachable!())
                .is_ok()
        );
        let strict = Operation {
            expected: Constraint::Null,
            ..op()
        };
        assert!(
            strict
                .checked("file".into(), None, false, |_| unreachable!())
                .is_err()
        );
    }
}
