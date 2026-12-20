//! Shared gate exit and timeout semantics, independent of process APIs.

use super::request::ContractGate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Exited(Option<i32>),
    TimedOut { seconds: u64, open_pipe: bool },
}

#[derive(Debug)]
pub struct Outcome {
    pub gate: String,
    pub command: String,
    pub status: Status,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

impl Outcome {
    pub fn contracts(gate: ContractGate, passed: bool, stdout: String) -> Self {
        Self {
            gate: gate.name().to_owned(),
            command: gate.command().to_owned(),
            status: Status::Exited(Some(if passed { 0 } else { 1 })),
            stdout,
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        }
    }

    pub fn passed(&self) -> bool {
        self.status == Status::Exited(Some(0))
    }

    pub fn exit_code(&self) -> i32 {
        match self.status {
            Status::Exited(code) => code.unwrap_or(2),
            Status::TimedOut { .. } => 124,
        }
    }

    pub fn timed_out(&self) -> bool {
        matches!(self.status, Status::TimedOut { .. })
    }

    pub fn truncated(&self) -> bool {
        self.stdout_truncated || self.stderr_truncated
    }
}

impl Status {
    pub fn stderr(self, gate: &str, mut text: String) -> String {
        if let Status::TimedOut { seconds, open_pipe } = self {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&format!("hachi: gate '{gate}' timed out after {seconds}s"));
            if open_pipe {
                text.push_str(
                    " (a detached process still holds its output open; output may be incomplete)",
                );
            }
            text.push('\n');
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeouts_are_distinct_from_exit_124_and_keep_partial_output() {
        let mut outcome = Outcome::contracts(ContractGate::Verify, true, String::new());
        outcome.status = Status::Exited(None);
        assert_eq!(outcome.exit_code(), 2);
        outcome.status = Status::Exited(Some(124));
        assert!(!outcome.timed_out());
        outcome.status = Status::TimedOut {
            seconds: 1,
            open_pipe: true,
        };
        outcome.stderr_truncated = true;
        assert!(outcome.truncated());
        assert!(outcome.timed_out());
        assert!(!outcome.passed());
        assert_eq!(outcome.exit_code(), 124);
        assert_eq!(
            outcome.status.stderr("todo", "partial".into()),
            "partial\nhachi: gate 'todo' timed out after 1s (a detached process still holds its output open; output may be incomplete)\n"
        );
        let status = Status::TimedOut {
            seconds: 600,
            open_pipe: false,
        };
        assert_eq!(
            status.stderr("check", "done\n".into()),
            "done\nhachi: gate 'check' timed out after 600s\n"
        );
    }
}
