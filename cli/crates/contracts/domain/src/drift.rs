//! Compare observed generated files to the verified projection map.
use crate::{Finding, NEUTRAL_CACHE_DIR, check_safe_rel_path};
use std::{collections::BTreeMap, path::PathBuf};

pub enum Observation {
    Missing,
    OutsideRepository,
    Digest(String),
    Unreadable(String),
}

fn problem(code: &'static str, message: String) -> Finding {
    Finding {
        severity: "error",
        code,
        direction: "drift",
        message,
    }
}

pub struct Projection<'a> {
    pub path: PathBuf,
    local: &'a str,
    key: &'a str,
    expected: &'a str,
}

impl<'a> Projection<'a> {
    pub fn resolve(
        local: &'a str,
        key: &'a str,
        table: &'a BTreeMap<String, String>,
        origin: &str,
    ) -> Result<Self, Finding> {
        let path = check_safe_rel_path(local).map_err(|_| {
            problem(
                "unsafe_generated_path",
                format!("generated path '{local}' escapes repository root"),
            )
        })?;
        let expected = table.get(key).ok_or_else(|| {
            problem(
                "unknown_bundle_file",
                format!("bundle '{origin}' manifest has no entry '{key}' for '{local}'"),
            )
        })?;
        Ok(Self {
            path,
            local,
            key,
            expected,
        })
    }

    pub fn check(&self, observation: Observation) -> Result<(), Finding> {
        let Self {
            local,
            key,
            expected,
            ..
        } = self;
        Err(match observation {
            Observation::Missing => problem(
                "missing_generated_file",
                format!(
                    "committed generated file '{local}' is missing (restore '{key}' from the synced bundle)"
                ),
            ),
            Observation::OutsideRepository => problem(
                "unsafe_generated_path",
                format!(
                    "generated path '{local}' must resolve inside the repository and outside {NEUTRAL_CACHE_DIR}"
                ),
            ),
            Observation::Digest(actual) if actual != *expected => problem(
                "binding_drift",
                format!(
                    "stale or hand-edited generated file '{local}': expected {expected}, got {actual}"
                ),
            ),
            Observation::Digest(_) => return Ok(()),
            Observation::Unreadable(message) => problem("io_error", message),
        })
    }
}
