//! One guided session. The caller supplies live evidence and serializes
//! events for this token. Reading a fresh snapshot never mutates a session.
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::BTreeSet;
use workflow_domain::{
    request::{Answer, Event, Spec},
    state::{Evidence, State},
};

#[derive(Debug)]
pub enum Failure {
    Invalid(&'static str),
    Read(HachiError),
}

#[derive(Debug)]
pub struct Session {
    pub spec: Spec,
    pub live: Evidence,
    pub state: State,
    pub answer: Option<Answer>,
    pub tools: BTreeSet<String>,
    pub removed: bool,
}

impl Session {
    pub fn start(spec: Spec, live: Evidence) -> std::result::Result<Self, Failure> {
        if !live.active {
            return Err(Failure::Invalid("target is not active"));
        }
        Ok(Self {
            spec,
            live,
            state: State::Input,
            answer: None,
            tools: BTreeSet::new(),
            removed: false,
        })
    }

    pub fn update(
        &mut self,
        event: Event,
        base: Option<&str>,
        answer: Option<Answer>,
        read: impl FnOnce(&Spec) -> Result<Evidence>,
    ) -> std::result::Result<(), Failure> {
        if let Some(value) = &answer
            && (event != Event::Submit || !self.spec.workflow.blank().accepts(value))
        {
            return Err(Failure::Invalid("invalid blank value"));
        }
        let mut spec = self.spec.clone();
        if let Some(base) = base {
            spec.base = Some(base.into());
        }
        let refresh = event == Event::Refresh;
        if !refresh && (self.state == State::Stale || spec.base != self.spec.base) {
            self.state = State::Stale;
            return Ok(());
        }
        let live = match read(&spec) {
            Ok(live) => live,
            Err(HachiError::Cancelled) => {
                return Err(Failure::Read(HachiError::Cancelled));
            }
            Err(e) if refresh => return Err(Failure::Read(e)),
            Err(_) => {
                self.state = State::Stale;
                return Ok(());
            }
        };

        if !refresh && self.live.changed(&live) {
            self.state = State::Stale;
            return Ok(());
        }
        if answer.is_some() && (!live.active || self.answer.is_some()) {
            return Err(Failure::Invalid("blank is not open"));
        }
        if refresh {
            self.tools.clear();
            self.removed = !live.active && self.answer.take().is_some();
        }
        self.live = live;
        self.spec = spec;

        if let Some(answer) = answer {
            self.answer = Some(answer);
        }
        let verified = self.live.checks(&self.spec).iter().all(|(_, _, ok)| *ok);
        self.state = self
            .state
            .advance(event, self.live.active, self.answer.is_some(), verified);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use workflow_domain::request::{Scope, Workflow};

    fn evidence(active: bool) -> Evidence {
        Evidence {
            active,
            scope_ok: true,
            targets: 1,
            contracts_ok: true,
            bindings_ok: true,
            ..Default::default()
        }
    }
    fn session() -> Session {
        let spec = Spec {
            workflow: Workflow::Review,
            scope: Scope::Diff,
            target: None,
            module: None,
            artifact: None,
            base: None,
            goal: None,
        };
        Session::start(spec, evidence(true)).unwrap()
    }

    #[test]
    fn stale_state_needs_a_successful_refresh_and_removes_obsolete_answers() {
        let mut flow = session();
        flow.update(Event::Submit, None, Some(Answer::Boolean(false)), |_| {
            Ok(evidence(true))
        })
        .unwrap();
        flow.update(Event::Verify, None, None, |_| Ok(evidence(true)))
            .unwrap();
        assert_eq!(flow.state, State::Complete);
        flow.update(Event::Status, Some("HEAD"), None, |_| panic!())
            .unwrap();
        assert_eq!(flow.state, State::Stale);
        flow.update(Event::Verify, None, None, |_| panic!())
            .unwrap();
        assert!(
            flow.update(Event::Refresh, None, None, |_| Err(HachiError::NotFound(
                "repo".into()
            )))
            .is_err()
        );
        assert_eq!(flow.state, State::Stale);
        flow.update(Event::Refresh, Some("HEAD"), None, |_| Ok(evidence(false)))
            .unwrap();
        assert_eq!(flow.state, State::Failed);
        assert!(flow.removed && flow.answer.is_none());
    }

    #[test]
    fn cancellation_and_invalid_submissions_do_not_mutate_the_session() {
        let mut flow = session();
        assert!(matches!(
            flow.update(Event::Verify, None, None, |_| Err(HachiError::Cancelled)),
            Err(Failure::Read(HachiError::Cancelled))
        ));
        assert!(
            flow.update(
                Event::Submit,
                None,
                Some(Answer::Text("false".into())),
                |_| panic!()
            )
            .is_err()
        );
        assert_eq!(flow.state, State::Input);
        flow.update(Event::Verify, None, None, |_| Ok(evidence(true)))
            .unwrap();
        assert_eq!(flow.state, State::Unresolved);
        flow.update(Event::Status, None, None, |_| {
            Ok(Evidence {
                file_digest: Some([1; 32]),
                ..evidence(true)
            })
        })
        .unwrap();
        assert_eq!(flow.state, State::Stale);
    }
}
