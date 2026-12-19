//! Optional local read-only Trakr code-intelligence bridge (S-74).
//!
//! Architectural separation of responsibility:
//! - Hachi owns rules, boundaries, ownership, contracts, compliance, and gates.
//! - Trakr (when locally installed AND already indexed) optionally supplies scoped
//!   symbols, call-graph blast radius, and affected tests with explicit provenance,
//!   revision, and confidence.
//! - Zero remote calls, zero model calls, zero mandatory dependency on Trakr.
//! - Zero disk writes on unindexed or read-only workspaces: `.trakr/index.db`
//!   existence and writability are verified BEFORE any `trakr` subprocess is spawned,
//!   and `--max-bytes 16777216` is always passed so Trakr never creates `.trakr/spills/`.

use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::HachiError;
use crate::proc;

/// Environment variable disabling Trakr integration when set to `0`, `false`, `off`, or `no`.
pub const ENV_HACHI_TRAKR: &str = "HACHI_TRAKR";

/// Optional environment variable overriding the `trakr` executable path (primarily for testing).
pub const ENV_HACHI_TRAKR_BIN: &str = "HACHI_TRAKR_BIN";

/// Optional environment variable overriding the per-invocation Trakr timeout in seconds.
pub const ENV_HACHI_TRAKR_TIMEOUT_SECS: &str = "HACHI_TRAKR_TIMEOUT_SECS";

/// Default bounded timeout for local Trakr invocations.
const DEFAULT_TRAKR_TIMEOUT_SECS: u64 = 3;

/// High byte ceiling passed via `--max-bytes` so Trakr never spills output to `.trakr/spills/`.
const SPILL_FREE_MAX_BYTES: &str = "16777216";

/// Maximum stdout bytes Hachi captures from a single Trakr invocation.
const MAX_TRAKR_CAPTURE_BYTES: usize = 512 * 1024;

/// Explicit 5-state (+ disabled) health model for optional local Trakr integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrakrHealth {
    /// Indexed (`files > 0`) and freshness positively verified against Git HEAD and mtimes.
    AvailableFresh,
    /// Indexed (`files > 0`) but freshness could not be positively proven (e.g., non-Git repo).
    /// Confidence is capped at `"medium"`.
    AvailableUnknownFreshness,
    /// Indexed (`files > 0`), but tracked modifications or commits are newer than `.trakr/index.db`.
    Stale,
    /// No `.trakr/index.db` on disk or `index.files == 0`.
    Unindexed,
    /// `.trakr/` or `.trakr/index.db` is read-only and current Trakr requires SQLite R/W access.
    ReadOnlyUnsupported,
    /// Trakr binary missing, timed out, or returned an error.
    Unavailable,
    /// Explicitly disabled via `HACHI_TRAKR=0`.
    Disabled,
}

impl TrakrHealth {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AvailableFresh => "available_fresh",
            Self::AvailableUnknownFreshness => "available_unknown_freshness",
            Self::Stale => "stale",
            Self::Unindexed => "unindexed",
            Self::ReadOnlyUnsupported => "read_only_unsupported",
            Self::Unavailable => "unavailable",
            Self::Disabled => "disabled",
        }
    }

    pub fn is_queryable(self) -> bool {
        matches!(
            self,
            Self::AvailableFresh | Self::AvailableUnknownFreshness | Self::Stale
        )
    }
}

/// Confidence ceiling derived from [`TrakrHealth`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrakrConfidence {
    High,
    Medium,
    Low,
}

impl TrakrConfidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

/// Result of probing local Trakr availability and index freshness without mutating disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrakrProbe {
    pub status: TrakrHealth,
    pub confidence: TrakrConfidence,
    pub revision: Option<String>,
    pub indexed_files: usize,
    pub indexed_symbols: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Structured symbol hit returned from Trakr.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrakrSymbol {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub line: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

/// Structured diff-impact intelligence returned from Trakr.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrakrDiffImpact {
    pub probe: TrakrProbe,
    pub changed_symbols: Vec<Value>,
    pub impacted_symbols: Vec<Value>,
    pub impacted_files: Vec<String>,
    pub affected_tests: Vec<String>,
}

/// Returns true if `HACHI_TRAKR` explicitly disables Trakr integration.
pub fn is_disabled() -> bool {
    match env::var(ENV_HACHI_TRAKR) {
        Ok(val) => matches!(
            val.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        ),
        Err(_) => false,
    }
}

/// Fast zero-subprocess check: returns true only when Trakr is enabled AND `.trakr/index.db`
/// already exists inside `repo_root`.
pub fn has_local_index(repo_root: &Path) -> bool {
    !is_disabled() && repo_root.join(".trakr").join("index.db").is_file()
}

fn trakr_binary() -> String {
    env::var(ENV_HACHI_TRAKR_BIN)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "trakr".to_owned())
}

fn trakr_timeout() -> Duration {
    proc::timeout_from_env(ENV_HACHI_TRAKR_TIMEOUT_SECS, DEFAULT_TRAKR_TIMEOUT_SECS)
}

/// Non-mutating writability check for `.trakr/` and `.trakr/index.db`.
/// Never opens any file for writing and never creates any file.
fn path_is_writable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.permissions().readonly() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let Ok(cstr) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: cstr is a valid NUL-terminated path; access(2) performs a read-only permission check.
        unsafe { libc::access(cstr.as_ptr(), libc::W_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

enum TrakrCallError {
    NotFound,
    TimedOut,
    ReadOnly,
    Failed(String),
}

fn run_trakr_json(repo_root: &Path, subcommand_args: &[&str]) -> Result<Value, TrakrCallError> {
    let bin = trakr_binary();
    let mut cmd = Command::new(&bin);
    proc::clear_git_repo_env(&mut cmd);
    cmd.current_dir(repo_root)
        .arg("--root")
        .arg(repo_root)
        .arg("--json")
        .arg("--max-bytes")
        .arg(SPILL_FREE_MAX_BYTES)
        .args(subcommand_args);

    let out = match proc::run_scoped_command_with_stdout(
        &mut cmd,
        trakr_timeout(),
        MAX_TRAKR_CAPTURE_BYTES,
        None,
        |e| HachiError::io(&bin, e),
    ) {
        Ok(out) => out,
        Err(HachiError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Err(TrakrCallError::NotFound);
        }
        Err(err) => return Err(TrakrCallError::Failed(err.to_string())),
    };

    if out.timed_out {
        return Err(TrakrCallError::TimedOut);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stderr_lc = stderr.to_ascii_lowercase();
    if stderr_lc.contains("readonly database")
        || stderr_lc.contains("read-only")
        || stderr_lc.contains("permission denied")
    {
        return Err(TrakrCallError::ReadOnly);
    }
    if !out.status.success() {
        return Err(TrakrCallError::Failed(stderr.trim().to_owned()));
    }
    if out.stdout_truncated {
        return Err(TrakrCallError::Failed(
            "trakr JSON output exceeded capture cap".into(),
        ));
    }
    serde_json::from_slice::<Value>(&out.stdout)
        .map_err(|e| TrakrCallError::Failed(format!("invalid trakr JSON: {e}")))
}

fn run_git_readonly(repo_root: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    proc::clear_git_repo_env(&mut cmd);
    cmd.current_dir(repo_root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "core.fsmonitor=false", "-c", "submodule.recurse=false"])
        .args(args);
    let out = proc::run_scoped_command_with_stdout(
        &mut cmd,
        Duration::from_secs(2),
        128 * 1024,
        None,
        |e| HachiError::io("git", e),
    )
    .ok()?;
    if out.timed_out || !out.status.success() || out.stdout_truncated {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn assess_freshness(
    repo_root: &Path,
    index_mtime: Option<std::time::SystemTime>,
) -> (TrakrHealth, TrakrConfidence, Option<String>, Option<String>) {
    let Some(head_raw) = run_git_readonly(repo_root, &["rev-parse", "--verify", "--quiet", "HEAD"])
    else {
        // Non-Git directory (or Git unavailable): freshness cannot be positively proven.
        // Cap confidence strictly at "medium".
        let rev = index_mtime
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| format!("mtime:{}", d.as_secs()));
        return (
            TrakrHealth::AvailableUnknownFreshness,
            TrakrConfidence::Medium,
            rev,
            Some("non-git workspace; index freshness unproven (confidence capped at medium)".into()),
        );
    };
    let head = head_raw.trim().to_owned();
    let short_head = head.chars().take(12).collect::<String>();

    // Compare latest commit timestamp against index.db mtime (if HEAD moved after indexing).
    if let (Some(idx_time), Some(commit_ts_raw)) = (
        index_mtime,
        run_git_readonly(repo_root, &["log", "-1", "--format=%ct"]),
    ) && let Ok(commit_secs) = commit_ts_raw.trim().parse::<u64>()
    {
        let commit_time = UNIX_EPOCH + Duration::from_secs(commit_secs);
        if commit_time > idx_time + Duration::from_secs(1) {
            return (
                TrakrHealth::Stale,
                TrakrConfidence::Low,
                Some(short_head),
                Some("HEAD commit timestamp is newer than .trakr/index.db".into()),
            );
        }
    }

    // Check working-tree modified/untracked files against index.db mtime.
    if let Some(status_raw) =
        run_git_readonly(repo_root, &["status", "--porcelain=v1", "-unormal"])
    {
        let mut stale_files = Vec::new();
        for line in status_raw.lines() {
            if line.len() < 4 {
                continue;
            }
            let rel = line[3..].trim();
            // Skip .trakr or .hachi metadata changes.
            if rel.starts_with(".trakr/")
                || rel.starts_with(".hachi/")
                || rel.starts_with(".code-generation-config/")
            {
                continue;
            }
            let abs = repo_root.join(rel);
            if let (Some(idx_time), Ok(file_mtime)) =
                (index_mtime, fs::metadata(&abs).and_then(|m| m.modified()))
            {
                if file_mtime > idx_time {
                    stale_files.push(rel.to_owned());
                }
            } else if abs.is_file() {
                stale_files.push(rel.to_owned());
            }
        }
        if !stale_files.is_empty() {
            return (
                TrakrHealth::Stale,
                TrakrConfidence::Low,
                Some(short_head),
                Some(format!(
                    "{} modified file(s) are newer than .trakr/index.db; run `trakr index` to refresh",
                    stale_files.len()
                )),
            );
        }
    }

    (
        TrakrHealth::AvailableFresh,
        TrakrConfidence::High,
        Some(short_head),
        None,
    )
}

/// Probe local Trakr health safely without creating `.trakr/index.db` or failing on read-only repos.
pub fn probe_health(repo_root: &Path) -> TrakrProbe {
    if is_disabled() {
        return TrakrProbe {
            status: TrakrHealth::Disabled,
            confidence: TrakrConfidence::Low,
            revision: None,
            indexed_files: 0,
            indexed_symbols: 0,
            note: Some("disabled via HACHI_TRAKR".into()),
        };
    }

    let trakr_dir = repo_root.join(".trakr");
    let index_db = trakr_dir.join("index.db");
    // ZERO-WRITE GUARD: `trakr doctor` creates `.trakr/index.db` if absent, so check FIRST!
    if !index_db.is_file() {
        return TrakrProbe {
            status: TrakrHealth::Unindexed,
            confidence: TrakrConfidence::Low,
            revision: None,
            indexed_files: 0,
            indexed_symbols: 0,
            note: Some("no .trakr/index.db present; falling back to Hachi baseline".into()),
        };
    }

    // READ-ONLY GUARD: current `trakr` opens SQLite read-write and errors on read-only paths.
    if !path_is_writable(&trakr_dir) || !path_is_writable(&index_db) {
        return TrakrProbe {
            status: TrakrHealth::ReadOnlyUnsupported,
            confidence: TrakrConfidence::Low,
            revision: None,
            indexed_files: 0,
            indexed_symbols: 0,
            note: Some(
                ".trakr/index.db is read-only and current trakr requires R/W SQLite access; falling back to Hachi baseline"
                    .into(),
            ),
        };
    }

    // Capture index.db mtime BEFORE spawning `trakr doctor` because `trakr doctor` opens SQLite
    // in read-write mode and can update the file's mtime without reindexing source files.
    let pre_probe_index_mtime = fs::metadata(&index_db).and_then(|m| m.modified()).ok();

    let doc = match run_trakr_json(repo_root, &["doctor"]) {
        Ok(v) => v,
        Err(TrakrCallError::NotFound) => {
            return TrakrProbe {
                status: TrakrHealth::Unavailable,
                confidence: TrakrConfidence::Low,
                revision: None,
                indexed_files: 0,
                indexed_symbols: 0,
                note: Some("trakr binary not found in PATH".into()),
            };
        }
        Err(TrakrCallError::TimedOut) => {
            return TrakrProbe {
                status: TrakrHealth::Unavailable,
                confidence: TrakrConfidence::Low,
                revision: None,
                indexed_files: 0,
                indexed_symbols: 0,
                note: Some("trakr doctor timed out".into()),
            };
        }
        Err(TrakrCallError::ReadOnly) => {
            return TrakrProbe {
                status: TrakrHealth::ReadOnlyUnsupported,
                confidence: TrakrConfidence::Low,
                revision: None,
                indexed_files: 0,
                indexed_symbols: 0,
                note: Some("trakr reported read-only database; falling back to Hachi baseline".into()),
            };
        }
        Err(TrakrCallError::Failed(msg)) => {
            return TrakrProbe {
                status: TrakrHealth::Unavailable,
                confidence: TrakrConfidence::Low,
                revision: None,
                indexed_files: 0,
                indexed_symbols: 0,
                note: Some(if msg.is_empty() {
                    "trakr doctor failed".into()
                } else {
                    msg
                }),
            };
        }
    };

    let files = doc["index"]["files"].as_u64().unwrap_or(0) as usize;
    let symbols = doc["index"]["symbols"].as_u64().unwrap_or(0) as usize;
    if files == 0 {
        return TrakrProbe {
            status: TrakrHealth::Unindexed,
            confidence: TrakrConfidence::Low,
            revision: None,
            indexed_files: 0,
            indexed_symbols: 0,
            note: Some(".trakr/index.db has 0 indexed files; run `trakr index`".into()),
        };
    }

    let (status, confidence, revision, note) = assess_freshness(repo_root, pre_probe_index_mtime);
    TrakrProbe {
        status,
        confidence,
        revision,
        indexed_files: files,
        indexed_symbols: symbols,
        note,
    }
}

/// Query Trakr for task-scoped symbols using `trakr map` (for focused files) and/or `trakr search`.
/// Returns `None` if `.trakr/index.db` does not exist or `HACHI_TRAKR=0`.
pub fn task_code_intelligence(
    repo_root: &Path,
    focus_files: &[&str],
    search_terms: &[String],
) -> Option<Value> {
    if !has_local_index(repo_root) {
        return None;
    }
    let probe = probe_health(repo_root);
    if !probe.status.is_queryable() {
        return Some(status_only_payload(&probe));
    }

    let mut symbols: Vec<TrakrSymbol> = Vec::new();
    let mut seen: std::collections::BTreeSet<(String, String, u64)> = Default::default();

    // 1. Focused file map (exact local declarations around edited files).
    if !focus_files.is_empty() {
        let mut args: Vec<&str> = vec!["map", "--budget", "2000"];
        for f in focus_files.iter().take(4) {
            args.push("--focus-file");
            args.push(f);
        }
        if let Ok(mapped) = run_trakr_json(repo_root, &args)
            && let Some(entries) = mapped["entries"].as_array()
        {
            for e in entries.iter().take(12) {
                let path = e["path"].as_str().unwrap_or("").to_owned();
                let name = e["name"].as_str().unwrap_or("").to_owned();
                let kind = e["kind"].as_str().unwrap_or("symbol").to_owned();
                let line = e["line"].as_u64().unwrap_or(0);
                if !path.is_empty()
                    && !name.is_empty()
                    && seen.insert((path.clone(), name.clone(), line))
                {
                    symbols.push(TrakrSymbol {
                        path,
                        name,
                        kind,
                        line,
                        signature: None,
                    });
                }
            }
        }
    }

    // 2. Scoped lexical symbol search for top task keywords.
    if symbols.len() < 8
        && let Some(query) = search_terms
            .iter()
            .find(|t| t.len() >= 4 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        && let Ok(found) = run_trakr_json(repo_root, &["search", query.as_str(), "--limit", "6"])
        && let Some(hits) = found["hits"].as_array()
    {
        for h in hits {
            if symbols.len() >= 12 {
                break;
            }
            let path = h["path"].as_str().unwrap_or("").to_owned();
            let name = h["name"].as_str().unwrap_or("").to_owned();
            let kind = h["kind"].as_str().unwrap_or("symbol").to_owned();
            let line = h["line"].as_u64().unwrap_or(0);
            let sig = h["signature"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if !path.is_empty()
                && !name.is_empty()
                && seen.insert((path.clone(), name.clone(), line))
            {
                symbols.push(TrakrSymbol {
                    path,
                    name,
                    kind,
                    line,
                    signature: sig,
                });
            }
        }
    }

    let provenance = if probe.status == TrakrHealth::AvailableFresh {
        "Derived"
    } else {
        "Inferred"
    };
    Some(json!({
        "source": "trakr",
        "status": probe.status.as_str(),
        "provenance": provenance,
        "revision": probe.revision,
        "confidence": probe.confidence.as_str(),
        "indexed_files": probe.indexed_files,
        "indexed_symbols": probe.indexed_symbols,
        "symbols": symbols,
        "note": probe.note,
    }))
}

/// Query Trakr for diff blast radius and affected tests (`trakr impact`).
/// Returns `None` if `.trakr/index.db` does not exist or `HACHI_TRAKR=0`.
pub fn diff_code_intelligence(repo_root: &Path, base_ref: Option<&str>) -> Option<TrakrDiffImpact> {
    if !has_local_index(repo_root) {
        return None;
    }
    let probe = probe_health(repo_root);
    if !probe.status.is_queryable() {
        return Some(TrakrDiffImpact {
            probe,
            changed_symbols: Vec::new(),
            impacted_symbols: Vec::new(),
            impacted_files: Vec::new(),
            affected_tests: Vec::new(),
        });
    }

    let range = base_ref.map(|b| format!("{b}..HEAD"));
    let args: Vec<&str> = match range.as_deref() {
        Some(r) => vec!["impact", "--diff", r, "--depth", "2"],
        None => vec!["impact", "--unstaged", "--depth", "2"],
    };

    match run_trakr_json(repo_root, &args) {
        Ok(v) => {
            let changed_symbols = v["changed_symbols"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .take(16)
                .collect();
            let impacted_symbols = v["impacted_symbols"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .take(24)
                .collect();
            let impacted_files = v["impacted_files"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .take(24)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let affected_tests = v["affected_tests"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .take(24)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            Some(TrakrDiffImpact {
                probe,
                changed_symbols,
                impacted_symbols,
                impacted_files,
                affected_tests,
            })
        }
        Err(TrakrCallError::ReadOnly) => Some(TrakrDiffImpact {
            probe: TrakrProbe {
                status: TrakrHealth::ReadOnlyUnsupported,
                confidence: TrakrConfidence::Low,
                revision: probe.revision,
                indexed_files: probe.indexed_files,
                indexed_symbols: probe.indexed_symbols,
                note: Some("trakr impact reported read-only database".into()),
            },
            changed_symbols: Vec::new(),
            impacted_symbols: Vec::new(),
            impacted_files: Vec::new(),
            affected_tests: Vec::new(),
        }),
        Err(_) => Some(TrakrDiffImpact {
            probe: TrakrProbe {
                status: TrakrHealth::Unavailable,
                confidence: TrakrConfidence::Low,
                revision: probe.revision,
                indexed_files: probe.indexed_files,
                indexed_symbols: probe.indexed_symbols,
                note: Some("trakr impact unavailable; using Hachi diff baseline".into()),
            },
            changed_symbols: Vec::new(),
            impacted_symbols: Vec::new(),
            impacted_files: Vec::new(),
            affected_tests: Vec::new(),
        }),
    }
}

/// Format a status-only payload for non-queryable states (when `.trakr/index.db` exists
/// so the caller knows why Trakr enrichment was skipped, e.g., `read_only_unsupported` or empty index).
pub fn status_only_payload(probe: &TrakrProbe) -> Value {
    json!({
        "source": "trakr",
        "status": probe.status.as_str(),
        "provenance": "Inferred",
        "revision": probe.revision,
        "confidence": probe.confidence.as_str(),
        "indexed_files": probe.indexed_files,
        "indexed_symbols": probe.indexed_symbols,
        "symbols": [],
        "note": probe.note,
    })
}

/// Check if an optional JSON key/value pair fits inside remaining budget, inserting it without
/// mutating truncation flags.
pub fn insert_optional_field(target: &mut Value, remaining: &mut usize, key: &str, val: Value) -> bool {
    let encoded_len = key.len() + 4 + val.to_string().len();
    if encoded_len <= *remaining
        && let Some(obj) = target.as_object_mut()
    {
        obj.insert(key.to_owned(), val);
        *remaining -= encoded_len;
        true
    } else {
        false
    }
}
