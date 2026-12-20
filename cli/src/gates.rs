//! Stack gates and the CLI's contract verification adapters.

use gates_infrastructure::gates::{ContractGate, run_named_gate_with};
pub use gates_infrastructure::gates::{
    ENV_STACK_ROOT, GateOutput, run_check_config, run_repo_script,
};
use shared_serialization_infrastructure::serde_json;

use crate::contracts_artifact;
use crate::error::{HachiError, Result};
use crate::pin::ResolvedStack;

/// Dispatch one of the named MCP gates, including strict contract checks.
pub fn run_named_gate(resolved: &ResolvedStack, gate: &str, offline: bool) -> Result<GateOutput> {
    run_named_gate_with(resolved, gate, offline, |kind| {
        let (passed, report) = match kind {
            ContractGate::Verify => {
                let report = contracts_artifact::verify_contracts(
                    &resolved.repo_root,
                    offline,
                    true,
                    None,
                    false,
                )?;
                (report.ok, serde_json::to_string_pretty(&report))
            }
            ContractGate::Drift => {
                let report = contracts_artifact::check_drift(&resolved.repo_root, offline, true)?;
                (report.ok, serde_json::to_string_pretty(&report))
            }
        };
        let stdout = report.map_err(|e| HachiError::InvalidManifest(e.to_string()))?;
        Ok((passed, stdout))
    })
}
