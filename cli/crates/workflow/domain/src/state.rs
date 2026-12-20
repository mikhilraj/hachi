//! Verification obligations and state transitions independent of MCP.
use crate::request::{Event, Scope, Spec, Workflow};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Input,
    Unresolved,
    Ready,
    Stale,
    Failed,
    Complete,
}

impl State {
    pub fn status(self) -> &'static str {
        match self {
            Self::Input | Self::Unresolved => "input_required",
            Self::Ready => "verification_required",
            Self::Stale => "blocked",
            Self::Failed => "failed",
            Self::Complete => "complete",
        }
    }

    pub fn next(self) -> Option<Event> {
        Some(match self {
            Self::Input | Self::Unresolved => Event::Submit,
            Self::Ready => Event::Verify,
            Self::Stale => Event::Refresh,
            Self::Failed => Event::Inspect,
            Self::Complete => return None,
        })
    }

    pub fn advance(self, event: Event, active: bool, answered: bool, verified: bool) -> Self {
        if event == Event::Status || (self == Self::Stale && event != Event::Refresh) {
            return self;
        }
        if !active {
            return Self::Failed;
        }
        match (event, answered, verified) {
            (Event::Verify, false, _) => Self::Unresolved,
            (_, false, _) => Self::Input,
            (Event::Verify, true, true) => Self::Complete,
            (Event::Verify, true, false) => Self::Failed,
            _ => Self::Ready,
        }
    }
}

#[derive(Default, Debug)]
pub struct Evidence {
    pub snapshot: String,
    pub fingerprint: String,
    pub file_digest: Option<[u8; 32]>,
    pub blocks_digest: Option<[u8; 32]>,
    pub active: bool,
    pub scope_ok: bool,
    pub diff_summary: Option<String>,
    pub inventory: String,
    pub targets: usize,
    pub contracts: usize,
    pub contracts_ok: bool,
    pub modules_ok: bool,
    pub module_found: bool,
    pub layouts: usize,
    pub comments: usize,
    pub checks: usize,
    pub bindings_ok: bool,
    pub blocks_lock_present: bool,
    pub blocks_verify_failed: bool,
    pub blocks_installed: usize,
    pub blocks_local_owners: usize,
}

impl Evidence {
    pub fn changed(&self, other: &Self) -> bool {
        self.snapshot != other.snapshot
            || self.fingerprint != other.fingerprint
            || self.file_digest != other.file_digest
            || self.blocks_digest != other.blocks_digest
    }
    pub fn checks(
        &self,
        spec: &Spec,
        blocks_searched: bool,
    ) -> [(&'static str, &'static str, bool); 2] {
        let scope = match spec.scope {
            Scope::Module => "Module declared on active target",
            Scope::Artifact => "Nonempty file passes path review",
            Scope::Diff => "Readable diff without conflicts or review errors",
            Scope::Target => "Target is active",
            Scope::Repository => "Product has active targets",
        };
        let (summary, ok) = match spec.workflow {
            Workflow::Contracts => (
                "Contracts parse with unique IDs and resolved bindings",
                self.contracts > 0 && self.contracts_ok && self.modules_ok,
            ),
            Workflow::Scaffold => (
                "Layout or module present with unique module names",
                self.modules_ok && (self.layouts > 0 || self.module_found),
            ),
            Workflow::Documentation => (
                "Comment templates or checklist rows available",
                self.comments > 0 || self.checks > 0,
            ),
            Workflow::Review => ("Product contract index passes review", self.contracts_ok),
            Workflow::Blocks => (
                "Building-block discovery or local ownership recorded and lockfile, digests, Cargo wiring, and dependency-owners.toml verify cleanly",
                self.modules_ok
                    && (self.targets > 0 || self.layouts > 0)
                    && !self.blocks_verify_failed
                    && (self.blocks_installed > 0
                        || self.blocks_local_owners > 0
                        || blocks_searched),
            ),
        };
        [
            (
                "scope",
                scope,
                self.scope_ok
                    && self.active
                    && (spec.module.is_none() || self.module_found)
                    && (self.targets > 0 || spec.target.as_deref() == Some("_cross_target")),
            ),
            ("architecture", summary, ok && self.bindings_ok),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_live_answered_verification_can_complete() {
        for state in [
            State::Input,
            State::Ready,
            State::Failed,
            State::Complete,
            State::Unresolved,
            State::Stale,
        ] {
            for &name in Event::VALUES {
                let event = Event::parse(name).unwrap();
                if event == Event::Status || (state == State::Stale && event != Event::Refresh) {
                    assert_eq!(state.advance(event, true, true, true), state);
                    continue;
                }
                for mask in 0..8 {
                    let next = state.advance(event, mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
                    assert_eq!(next == State::Complete, event == Event::Verify && mask == 7);
                }
            }
        }
    }
}
