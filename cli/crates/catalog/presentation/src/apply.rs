//! Stable statuses and diagnostics for the plan publication protocol.
use catalog_application::apply::{Outcome, Rejection, Report};

pub enum Reply {
    Error {
        code: &'static str,
        message: String,
        rollback: &'static str,
    },
    Success {
        status: &'static str,
        snapshot_id: String,
        contract_fingerprint: String,
        summary: Outcome,
    },
}

impl From<Report> for Reply {
    fn from(report: Report) -> Self {
        match report.result {
            Ok(summary) => Self::Success {
                status: if summary.applied {
                    "applied"
                } else {
                    "dry_run"
                },
                snapshot_id: report.snapshot_id,
                contract_fingerprint: report.contract_fingerprint,
                summary,
            },
            Err(reason) => {
                let (code, message, rollback) = match reason {
                    Rejection::Stale(key) => ("STALE_PLAN", format!("{key} changed"), "not_needed"),
                    Rejection::Precondition(message) => {
                        ("PRECONDITION_FAILED", message, "not_needed")
                    }
                    Rejection::Publication { message, restored } => (
                        "APPLY_FAILED",
                        message,
                        if restored { "succeeded" } else { "failed" },
                    ),
                };
                Self::Error {
                    code,
                    message,
                    rollback,
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_rollback_is_visible_to_the_caller() {
        let report = Report {
            snapshot_id: "snapshot".into(),
            contract_fingerprint: "contract".into(),
            result: Err(Rejection::Publication {
                message: "publish".into(),
                restored: false,
            }),
        };
        assert!(matches!(
            Reply::from(report),
            Reply::Error {
                code: "APPLY_FAILED",
                rollback: "failed",
                ..
            }
        ));
    }
}
