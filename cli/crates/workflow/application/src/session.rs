//! One guided session. The caller supplies live evidence and serializes
//! events for this token. Reading a fresh snapshot never mutates a session.
use shared_kernel_domain::{
    component::component_problem,
    error::{HachiError, Result},
};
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

fn validate(spec: &Spec) -> std::result::Result<(), Failure> {
    spec.validate(|m| component_problem(m).is_none())
        .map_err(Failure::Invalid)
}

impl Session {
    pub fn start(spec: Spec, live: Evidence) -> std::result::Result<Self, Failure> {
        validate(&spec)?;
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
        let mut spec = self.spec.clone();
        if let Some(base) = base {
            spec.base = Some(base.into());
        }
        validate(&spec)?;
        if let Some(value) = &answer
            && (event != Event::Submit || !self.spec.workflow.blank().accepts(value))
        {
            return Err(Failure::Invalid("invalid blank value"));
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
        let blocks_searched = self.tools.contains("hachi_blocks_search");
        let verified = self
            .live
            .checks(&self.spec, blocks_searched)
            .iter()
            .all(|(_, _, ok)| *ok);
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

    fn spec(scope: Scope) -> Spec {
        Spec {
            workflow: Workflow::Review,
            scope,
            target: matches!(scope, Scope::Target | Scope::Module).then(|| "api".into()),
            module: (scope == Scope::Module).then(|| "loans".into()),
            artifact: (scope == Scope::Artifact).then(|| "src/lib.rs".into()),
            base: None,
            goal: None,
        }
    }

    fn session() -> Session {
        Session::start(spec(Scope::Diff), evidence(true)).unwrap()
    }

    #[test]
    fn only_diff_accepts_a_base_at_start_or_on_any_event() {
        const ERROR: &str = "base_ref is only allowed for diff scope";
        for scope in [
            Scope::Repository,
            Scope::Target,
            Scope::Module,
            Scope::Artifact,
        ] {
            let mut request = spec(scope);
            request.base = Some("HEAD".into());
            assert_eq!(request.validate(|_| true), Err(ERROR));
            assert!(matches!(
                Session::start(request, evidence(true)),
                Err(Failure::Invalid(ERROR))
            ));

            let mut flow = Session::start(spec(scope), evidence(true)).unwrap();
            let bad_answer = Some(Answer::Text("false".into()));
            assert!(matches!(
                flow.update(Event::Submit, Some("HEAD"), bad_answer, |_| panic!()),
                Err(Failure::Invalid(ERROR))
            ));
            assert_eq!(flow.state, State::Input);
            flow.state = State::Complete;
            flow.answer = Some(Answer::Boolean(false));
            flow.tools.insert("review".into());
            for &name in Event::VALUES {
                let event = Event::parse(name).unwrap();
                assert!(matches!(
                    flow.update(event, Some("HEAD"), None, |_| panic!("unexpected read")),
                    Err(Failure::Invalid(ERROR))
                ));
                assert_eq!(flow.state, State::Complete);
                assert!(flow.spec.base.is_none());
                assert!(matches!(flow.answer, Some(Answer::Boolean(false))));
                assert!(flow.live.active && !flow.removed && flow.tools.contains("review"));
            }
        }
    }

    #[test]
    fn direct_callers_cannot_bypass_spec_validation() {
        fn reject(scope: Scope, invalidate: impl FnOnce(&mut Spec)) {
            let mut request = spec(scope);
            invalidate(&mut request);
            let error = request
                .validate(|m| component_problem(m).is_none())
                .unwrap_err();
            assert!(matches!(
                Session::start(request.clone(), evidence(true)),
                Err(Failure::Invalid(message)) if message == error
            ));
            let mut flow = session();
            flow.spec = request;
            assert!(matches!(
                flow.update(Event::Refresh, None, None, |_| panic!("unexpected read")),
                Err(Failure::Invalid(message)) if message == error
            ));
            assert_eq!(flow.state, State::Input);
        }

        reject(Scope::Diff, |s| s.goal = Some("x".repeat(1025)));
        reject(Scope::Target, |s| s.target = None);
        reject(Scope::Repository, |s| s.target = Some("api".into()));
        reject(Scope::Module, |s| s.module = None);
        reject(Scope::Module, |s| s.module = Some("a/b".into()));
        reject(Scope::Module, |s| s.module = Some("a\nb".into()));
        reject(Scope::Artifact, |s| s.artifact = None);
        reject(Scope::Repository, |s| s.base = Some("HEAD".into()));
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
        assert_eq!(flow.spec.base.as_deref(), Some("HEAD"));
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
