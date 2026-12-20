//! One conductor per MCP connection. Worker snapshots share the LRU, but only
//! events for the same token serialize while inspecting the repository.
use super::*;
use crate::dir::{Dir, EntryIdentity};
use crate::graph::{self, Inspection};
use shared_digest_infrastructure::{Digest, Sha256};
use shared_serialization_infrastructure::serde_json;
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;

const VERSION: &str = "hachi.agent/v1";
const LIMIT: usize = 64;
const WORKFLOWS: &[&str] = &["contracts", "scaffold", "documentation", "review"];
const SCOPES: &[&str] = &["repository", "target", "module", "artifact", "diff"];
const EVENTS: &[&str] = &["inspect", "submit", "verify", "refresh", "status"];
const STATUSES: &[&str] = &[
    "action_required",
    "input_required",
    "blocked",
    "verification_required",
    "failed",
    "complete",
];

type Args = Map<String, Value>;
type Call<T> = std::result::Result<T, ToolCallError>;
type Handle = Arc<Mutex<Session>>;

fn invalid(message: &str) -> ToolCallError {
    ToolCallError::Protocol(message.into())
}

fn string<'a>(args: &'a Args, key: &str) -> Call<Option<&'a str>> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() && s.len() <= 4096 && !s.contains('\0') => {
            Ok(Some(s))
        }
        _ => Err(invalid(&format!("invalid string argument '{key}'"))),
    }
}

fn choice(args: &Args, key: &str, options: &'static [&str]) -> Call<&'static str> {
    let value = string(args, key)?;
    options
        .iter()
        .copied()
        .find(|v| Some(*v) == value)
        .ok_or_else(|| invalid(&format!("missing or unknown {key}")))
}

fn base_ref<'a>(args: &'a Args, scope: &str) -> Call<Option<&'a str>> {
    let base = string(args, "base_ref")?;
    if scope != "diff" && base.is_some() {
        return Err(invalid("base_ref is only allowed for diff scope"));
    }
    graph::validate_base(base).map_err(|_| invalid("invalid base_ref"))?;
    Ok(base)
}

#[derive(Debug, Default)]
pub(super) struct Store {
    entries: Mutex<VecDeque<(String, Handle)>>,
}

impl Store {
    fn lookup(&self, token: &str) -> Call<Handle> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let index = entries
            .iter()
            .position(|(id, _)| id == token)
            .ok_or_else(|| invalid("unknown or evicted workflow token"))?;
        let entry = entries.remove(index).unwrap();
        let handle = entry.1.clone();
        entries.push_back(entry);
        Ok(handle)
    }

    pub(super) fn start(
        &self,
        graphs: &GraphCache,
        args: &Args,
        repo: &Path,
        max: usize,
    ) -> Call<ToolBody> {
        let workflow = choice(args, "workflow", WORKFLOWS)?;
        let scope = choice(args, "scope", SCOPES)?;
        let target = string(args, "target")?.map(str::trim);
        let module = string(args, "module")?;
        let artifact = string(args, "artifact_path")?;
        let base = base_ref(args, scope)?;
        let goal = string(args, "goal")?;
        if goal.is_some_and(|g| g.len() > 1024) {
            return Err(invalid("goal exceeds 1024 bytes"));
        }
        if matches!(scope, "target" | "module") && target.is_none() {
            return Err(invalid("target is required for this scope"));
        }
        if matches!(scope, "repository" | "artifact") && target.is_some() {
            return Err(invalid("target is not allowed for this scope"));
        }
        if (scope == "module") != module.is_some() {
            return Err(invalid("module is required only for module scope"));
        }
        if module.is_some_and(|m| {
            crate::dir::component_problem(m).is_some() || m.contains(char::is_control)
        }) {
            return Err(invalid("module must be a plain module name"));
        }
        if (scope == "artifact") != artifact.is_some() {
            return Err(invalid("artifact_path is required only for artifact scope"));
        }
        let artifact = artifact
            .map(graph::relative)
            .transpose()
            .map_err(|_| invalid("invalid artifact_path"))?;
        let root = Dir::open(repo).map_err(ToolCallError::ToolError)?;
        let spec = Spec {
            workflow,
            scope,
            target: target.map(str::to_owned),
            module: module.map(str::to_owned),
            artifact,
            base: base.map(str::to_owned),
            repo: repo.into(),
            identity: root.identity().map_err(ToolCallError::ToolError)?,
            goal: goal.map(|s| s.chars().filter(|c| !c.is_control()).collect()),
        };
        let live = spec.read(graphs).map_err(|err| match err {
            HachiError::PathEscape(_) => invalid("unsafe workflow path"),
            other => ToolCallError::ToolError(other),
        })?;
        if !live.active {
            return Err(invalid("target is not active"));
        }
        let id = format!("{:x}", Sha256::digest(crate::pin::temp_name("workflow")));
        let token = format!("wf_{}", &id[..32]);
        let session = Session {
            spec,
            live,
            state: State::Input,
            answer: None,
            tools: BTreeSet::new(),
            removed: false,
        };
        let body = session.envelope(&token, max)?;
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() >= LIMIT {
            entries.pop_front();
        }
        entries.push_back((token, Arc::new(Mutex::new(session))));
        Ok(body)
    }

    pub(super) fn step(&self, graphs: &GraphCache, args: &Args, max: usize) -> Call<ToolBody> {
        let event = choice(args, "event", EVENTS)?;
        let token = string(args, "token")?.ok_or_else(|| invalid("missing workflow token"))?;
        let handle = self.lookup(token)?;
        let mut session = handle.lock().unwrap_or_else(|e| e.into_inner());
        let base = base_ref(args, session.spec.scope)?;
        let answer = match args.get("inputs") {
            Some(Value::Object(inputs)) if event == "submit" => session.blank().validate(inputs)?,
            None => None,
            _ => return Err(invalid("inputs must be an object on submit")),
        };
        let mut spec = session.spec.clone();
        if let Some(base) = base {
            spec.base = Some(base.into());
        }
        session.update(graphs, spec, event, answer)?;
        session.envelope(token, max)
    }
}

#[derive(Debug, Clone)]
struct Spec {
    workflow: &'static str,
    scope: &'static str,
    repo: PathBuf,
    identity: EntryIdentity,
    target: Option<String>,
    module: Option<String>,
    artifact: Option<String>,
    base: Option<String>,
    goal: Option<String>,
}

#[derive(Debug)]
struct Evidence {
    snapshot: String,
    fingerprint: String,
    file_digest: Option<[u8; 32]>,
    active: bool,
    report: Inspection,
    scope_ok: bool,
    diff_summary: Option<String>,
}

impl Spec {
    fn read(&self, graphs: &GraphCache) -> Result<Evidence> {
        let root = Dir::open(&self.repo)?;
        if root.identity()? != self.identity {
            return Err(HachiError::PathEscape("repository replaced".into()));
        }
        let arch = graphs.snapshot(&self.repo)?;
        let active = self
            .target
            .as_ref()
            .is_none_or(|t| arch.active_targets().contains(t));
        let target = match self.scope {
            "target" | "module" | "diff" => self.target.as_deref(),
            _ => None,
        };
        let report = arch.inspect_scope(target, self.module.as_deref())?;
        let mut live = Evidence {
            snapshot: arch.snapshot_id.clone(),
            fingerprint: arch.contract_fingerprint.clone(),
            active,
            scope_ok: active && (self.module.is_none() || report.module_found),
            report,
            file_digest: None,
            diff_summary: None,
        };
        if let Some(path) = &self.artifact {
            let (digest, ok) = arch.inspect_artifact(&self.repo, path)?;
            live.file_digest = digest;
            live.scope_ok &= ok;
        }
        if self.scope == "diff" {
            match arch.inspect_diff(&root, self.base.as_deref()) {
                Ok(diff) => {
                    let mut summary = format!("{} changed paths", diff.count);
                    if diff.opaque_paths {
                        summary.push_str(". Git names and index entries only for nonportable paths. Local edits there may go undetected.");
                    }
                    if diff.nested_depth_exceeded {
                        summary.push_str(". Nested Git inspection exceeded the depth limit. Verification is blocked.");
                    }
                    if diff.nested_git_failed {
                        summary.push_str(". Nested Git inspection failed. Check the repository and its Git configuration, then refresh.");
                    }
                    live.diff_summary = Some(summary);
                    live.file_digest = Some(diff.digest);
                    live.scope_ok &= diff.ok;
                }
                Err(HachiError::Git(_)) => live.scope_ok = false,
                Err(e) => return Err(e),
            }
        }
        Ok(live)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Input,
    Unresolved,
    Ready,
    Stale,
    Failed,
    Complete,
}

impl State {
    fn status(self) -> &'static str {
        match self {
            Self::Input | Self::Unresolved => "input_required",
            Self::Ready => "verification_required",
            Self::Stale => "blocked",
            Self::Failed => "failed",
            Self::Complete => "complete",
        }
    }

    fn next(self, token: &str) -> Value {
        let (event, rationale) = match self {
            Self::Input | Self::Unresolved => ("submit", "Supply the required answer in inputs."),
            Self::Ready => ("verify", "Check live obligations."),
            Self::Stale => ("refresh", "Rebind to live inputs."),
            Self::Failed => ("inspect", "Fix the failed checks and inspect again."),
            Self::Complete => return Value::Null,
        };
        let mut args = json!({"token":token,"event":event});
        if event == "submit" {
            args["inputs"] = json!({});
        }
        json!({"tool":"hachi_workflow_step","arguments":args,"rationale":rationale})
    }
}

struct Blank {
    id: &'static str,
    label: &'static str,
    kind: &'static str,
    prompt: &'static str,
}

const LAYOUTS: &[&str] = &["skeleton", "stub", "complete"];

impl Blank {
    fn validate<'a>(&self, inputs: &'a Args) -> Call<Option<&'a Value>> {
        if inputs.keys().any(|key| key != self.id) {
            return Err(invalid("unknown blank"));
        }
        let Some(v) = inputs.get(self.id) else {
            return Ok(None);
        };
        let text = |v: &Value| {
            v.as_str()
                .is_some_and(|s| !s.trim().is_empty() && s.len() <= 512 && !s.contains('\0'))
        };
        let ok = match self.kind {
            "string" => text(v),
            "enum" => v.as_str().is_some_and(|s| LAYOUTS.contains(&s)),
            "boolean" => v.is_boolean(),
            "string_array" => v
                .as_array()
                .is_some_and(|a| (1..=16).contains(&a.len()) && a.iter().all(text)),
            _ => false,
        };
        if !ok {
            return Err(invalid("invalid blank value"));
        }
        Ok(Some(v))
    }

    fn value(&self, answer: Option<&Value>) -> Value {
        let mut blank = json!({"id":self.id,"label":self.label,"value_type":self.kind,"required":true,"prompt":self.prompt});
        if self.kind == "enum" {
            blank["allowed_values"] = json!(LAYOUTS);
        }
        if let Some(value) = answer {
            blank["value"] = value.clone();
        }
        blank
    }
}

#[derive(Debug)]
struct Session {
    spec: Spec,
    live: Evidence,
    state: State,
    answer: Option<Value>,
    tools: BTreeSet<String>,
    removed: bool,
}

impl Session {
    fn blank(&self) -> Blank {
        let (id, label, kind, prompt) = match self.spec.workflow {
            "contracts" => (
                "domain",
                "Domain",
                "string",
                "Which domain does the contract cover?",
            ),
            "scaffold" => (
                "layout",
                "Layout",
                "enum",
                "Choose the implementation depth.",
            ),
            "documentation" => (
                "audience",
                "Audience",
                "string_array",
                "List the intended readers.",
            ),
            "review" => (
                "public_api",
                "Public API",
                "boolean",
                "Does this affect a public API?",
            ),
            _ => unreachable!(),
        };
        Blank {
            id,
            label,
            kind,
            prompt,
        }
    }

    fn checks(&self) -> [(&'static str, &'static str, bool); 2] {
        let r = &self.live.report;
        let scope = match self.spec.scope {
            "module" => "Module declared on active target",
            "artifact" => "Nonempty file passes path review",
            "diff" => "Readable diff without conflicts or review errors",
            "target" => "Target is active",
            _ => "Product has active targets",
        };
        let (summary, ok) = match self.spec.workflow {
            "contracts" => (
                "Contracts parse with unique IDs and resolved bindings",
                r.contracts > 0 && r.contracts_ok && r.modules_ok,
            ),
            "scaffold" => (
                "Layout or module present with unique module names",
                r.modules_ok && (r.layouts > 0 || r.module_found),
            ),
            "documentation" => (
                "Comment templates or checklist rows available",
                r.comments > 0 || r.checks > 0,
            ),
            "review" => ("Product contract index passes review", r.contracts_ok),
            _ => unreachable!(),
        };
        [
            (
                "scope",
                scope,
                self.live.scope_ok
                    && (r.targets > 0 || self.spec.target.as_deref() == Some("_cross_target")),
            ),
            ("architecture", summary, ok && r.bindings_ok),
        ]
    }

    fn update(
        &mut self,
        graphs: &GraphCache,
        spec: Spec,
        event: &str,
        answer: Option<&Value>,
    ) -> Call<()> {
        let refresh = event == "refresh";
        if !refresh && (self.state == State::Stale || spec.base != self.spec.base) {
            self.state = State::Stale;
            return Ok(());
        }
        let live = match spec.read(graphs) {
            Ok(live) => live,
            Err(HachiError::Cancelled) => {
                return Err(ToolCallError::ToolError(HachiError::Cancelled));
            }
            Err(e) if refresh => return Err(ToolCallError::ToolError(e)),
            Err(_) => {
                self.state = State::Stale;
                return Ok(());
            }
        };
        if !refresh
            && (live.snapshot != self.live.snapshot
                || live.fingerprint != self.live.fingerprint
                || live.file_digest != self.live.file_digest)
        {
            self.state = State::Stale;
            return Ok(());
        }
        if answer.is_some() && (!live.active || self.answer.is_some()) {
            return Err(invalid("blank is not open"));
        }
        if refresh {
            self.tools.clear();
            self.removed = !live.active && self.answer.take().is_some();
        }
        self.live = live;
        self.spec = spec;
        if event == "status" {
            return Ok(());
        }
        if let Some(value) = answer {
            self.answer = Some(value.clone());
        }
        self.state = if !self.live.active {
            State::Failed
        } else if self.answer.is_none() {
            if event == "verify" {
                State::Unresolved
            } else {
                State::Input
            }
        } else if event != "verify" {
            State::Ready
        } else if self.checks().iter().all(|(_, _, ok)| *ok) {
            State::Complete
        } else {
            State::Failed
        };
        Ok(())
    }

    fn envelope(&self, token: &str, max: usize) -> Call<ToolBody> {
        let (phase, error) = match self.state {
            State::Input => ("collect_inputs", None),
            State::Unresolved => ("collect_inputs", Some("UNRESOLVED_BLANKS")),
            State::Ready => ("verify", None),
            State::Stale => ("discover", Some("STALE_CONTRACT")),
            State::Failed => ("execute", Some("VERIFICATION_FAILED")),
            State::Complete => ("complete", None),
        };
        let mut obligations = Vec::new();
        for (id, summary, ok) in self.checks() {
            let status = match self.state {
                State::Complete | State::Failed if ok => "satisfied",
                State::Failed => "failed",
                _ => "pending",
            };
            obligations
                .push(json!({"id":id,"kind":"mechanical","status":status,"summary":summary}));
        }
        let blank = self.blank();
        let mut blanks = Vec::new();
        if self.live.active {
            blanks.push(blank.value(self.answer.as_ref()));
            obligations.push(
                json!({"id":blank.id,"kind":"decision","summary":blank.prompt,
                "status":if self.answer.is_some() {"satisfied"} else {"pending"}}),
            );
        }
        let r = &self.live.report;
        let mut facts = Vec::new();
        let mut fact = |id: &str, kind: &str, summary: String, source: &str, provenance: &str| {
            facts.push(json!({"id":id,"kind":kind,"summary":summary,"provenance":{"source":source,"provenance_kind":provenance}}));
        };
        fact(
            "inventory",
            "graph",
            format!(
                "{} targets, {} contracts, {} ranked rules, {} templates, {} checks",
                r.targets, r.contracts, r.rules, r.templates, r.checks
            ),
            "snapshot",
            "Derived",
        );
        if let Some(name) = &self.spec.target {
            fact("target", "target", name.clone(), "product", "Declared");
        }
        if let Some(name) = &self.spec.module {
            fact("module", "module", name.clone(), "request", "Declared");
        }
        if let Some(path) = &self.spec.artifact {
            fact("artifact", "path", path.clone(), "request", "Declared");
        }
        if self.spec.scope == "diff" {
            if let Some(base) = &self.spec.base {
                fact("base_ref", "ref", base.clone(), "request", "Declared");
            }
            fact(
                "diff",
                "changes",
                self.live
                    .diff_summary
                    .clone()
                    .unwrap_or_else(|| "Diff unavailable".into()),
                "git",
                "Derived",
            );
        }
        if self.removed {
            fact(
                "removed",
                "removed_blank",
                blank.id.into(),
                "snapshot",
                "Derived",
            );
        }
        if !self.tools.is_empty() {
            fact(
                "tools",
                "inspection",
                self.tools.iter().cloned().collect::<Vec<_>>().join(", "),
                "session",
                "Derived",
            );
        }
        if let Some(goal) = &self.spec.goal {
            fact("goal", "data", goal.clone(), "request", "Declared");
        }
        if self.state == State::Failed {
            obligations.sort_by_key(|o| o["status"] != "failed");
        }
        let mut value = json!({
            "schema_version":VERSION,"token":token,"workflow":self.spec.workflow,"scope":self.spec.scope,
            "snapshot_id":self.live.snapshot,"contract_fingerprint":self.live.fingerprint,
            "status":self.state.status(),"phase":phase,"facts":facts,"obligations":obligations,
            "blanks":blanks,"next_step":self.state.next(token),"error_code":error,
            "budget":{"max_bytes":max,"used_bytes":max,"truncated":false}
        });
        // Keep the handle, outcome, next action and open question at the smallest budget.
        while value.to_string().len() > max {
            value["budget"]["truncated"] = json!(true);
            if value["facts"].as_array_mut().unwrap().pop().is_some() {
                continue;
            }
            if self.answer.is_some() && value["blanks"].as_array_mut().unwrap().pop().is_some() {
                continue;
            }
            if value["obligations"].as_array_mut().unwrap().pop().is_none() {
                return Err(ToolCallError::Internal("workflow exceeds budget".into()));
            }
        }
        Ok(ToolBody::ok(graph::finish_budget(value)))
    }
}

impl McpServer {
    pub(super) fn dispatch_guided(&mut self, name: &str, args: &Args) -> Call<ToolBody> {
        let preview = compiler::keys(name).is_some();
        if preview && !args.contains_key("repo_dir") {
            let mut args = args.clone();
            let dir = if let Some(token) = string(&args, "token")? {
                let handle = self.workflows.lookup(token)?;
                handle
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .spec
                    .repo
                    .clone()
            } else {
                std::env::current_dir().map_err(|_| invalid("working directory unavailable"))?
            };
            args.insert("repo_dir".into(), json!(dir));
            return self.dispatch_guided(name, &args);
        }
        if name.starts_with("hachi_workflow_")
            || (!args.contains_key("token") && !args.contains_key("guide"))
        {
            return self.dispatch_tool(name, args);
        }
        if args.get("guide").is_some_and(|v| !v.is_boolean()) {
            return Err(invalid("guide must be a boolean"));
        }
        let token = string(args, "token")?;
        if token.is_none() && args.get("guide") != Some(&Value::Bool(true)) {
            return self.dispatch_tool(name, args);
        }
        let graph = graph_fields(name).is_some();
        let key = if graph || preview {
            "repo_dir"
        } else {
            "repo_path"
        };
        let repo = string(args, key)?
            .filter(|s| Path::new(s).is_absolute())
            .ok_or_else(|| invalid("absolute repository path required"))?;
        let repo = if (!graph && !preview) || name == "hachi_task_pack" {
            graph::guidance_root(Path::new(repo), name != "hachi_run_gates")
                .map_err(ToolCallError::ToolError)?
        } else {
            PathBuf::from(repo)
        };
        let handle = token.map(|t| self.workflows.lookup(t)).transpose()?;
        if let Some(handle) = &handle {
            let identity = Dir::open(&repo)
                .and_then(|d| d.identity())
                .map_err(|_| invalid("invalid repository"))?;
            if handle
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .spec
                .identity
                != identity
            {
                return Err(invalid("workflow token belongs to another repository"));
            }
        }
        if preview && let Some(handle) = &handle {
            let mut session = handle.lock().unwrap_or_else(|e| e.into_inner());
            let spec = session.spec.clone();
            session.update(&self.graphs, spec, "status", None)?;
            if session.state == State::Stale {
                return Err(ToolCallError::ToolError(HachiError::InvalidArgument(
                    "STALE_CONTRACT: refresh the workflow token".into(),
                )));
            }
        }
        // Never hold the session lock while a requested gate runs.
        let mut body = self.dispatch_tool(name, args)?;
        if body.is_error && name == "hachi_apply_plan" {
            return Ok(body);
        }
        let mut value: Value = serde_json::from_str(&body.text)
            .map_err(|_| ToolCallError::Internal("invalid tool result".into()))?;
        let guidance = if let (Some(handle), Some(token)) = (handle, token) {
            let mut session = handle.lock().unwrap_or_else(|e| e.into_inner());
            let spec = session.spec.clone();
            session.update(&self.graphs, spec, "status", None)?;
            let snapshot = value
                .get("snapshot_id")
                .unwrap_or(&value["runs"][0]["properties"]["snapshot_id"]);
            if preview
                && !matches!(
                    name,
                    "hachi_apply_plan" | "hachi_export_clean" | "hachi_check_commits"
                )
                && (session.state == State::Stale || *snapshot != session.live.snapshot)
            {
                return Err(ToolCallError::ToolError(HachiError::InvalidArgument(
                    "STALE_CONTRACT: refresh the workflow token".into(),
                )));
            }
            session.tools.insert(name.into());
            let state = session.state;
            json!({"schema_version":VERSION,"token":token,"status":state.status(),"stale":state==State::Stale,"next_step":state.next(token)})
        } else {
            let workflow = match name {
                "hachi_check_file"
                | "hachi_export_clean"
                | "hachi_check_commits"
                | "hachi_audit"
                | "hachi_review_diff"
                | "hachi_get_compliance_checklist"
                | "hachi_run_gates" => "review",
                "hachi_docs" | "hachi_inspect_artifacts" => "documentation",
                "hachi_scaffold"
                | "hachi_render_artifact"
                | "hachi_get_folder_structure"
                | "hachi_task_pack" => "scaffold",
                "hachi_get_template"
                    if args
                        .get("path")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.contains("comment-structures")) =>
                {
                    "documentation"
                }
                "hachi_get_template" => "scaffold",
                _ => "contracts",
            };
            let mut start = json!({"workflow":workflow,"repo_dir":repo,"scope":"repository"});
            if name == "hachi_check_file" {
                start["scope"] = json!("artifact");
                start["artifact_path"] = args["path"].clone();
            } else if name == "hachi_review_diff" {
                start["scope"] = json!("diff");
                if let Some(base) = args.get("base_ref") {
                    start["base_ref"] = base.clone();
                }
            } else if let Some(target) = args.get("target") {
                start["scope"] = json!("target");
                start["target"] = target.clone();
            }
            json!({"schema_version":VERSION,"token":null,"status":"action_required","stale":false,
                "next_step":{"tool":"hachi_workflow_start","arguments":start,"rationale":"Start a guided workflow."}})
        };
        body.text = if graph {
            graph::with_guidance(value, guidance)
        } else {
            if name == "hachi_audit" && value["version"] == "2.1.0" {
                value["runs"][0]["properties"]["guidance"] = guidance;
            } else {
                value["guidance"] = guidance;
            }
            if preview {
                return compiler::body(&mut value);
            }
            to_pretty_json(&value)?
        };
        Ok(body)
    }
}

pub(super) fn definitions(repo: &Value, bytes: &Value, path: &Value) -> [Value; 2] {
    let annotations = json!({"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false});
    let string = json!({"type":"string","minLength":1});
    [
        json!({"name":"hachi_workflow_start","description":"Start a local, in-memory guided workflow. repo_dir defaults to the server working directory. Repository scope checks all active targets. Target and module scopes require target. Only module scope takes module. Artifact scope requires artifact_path and rejects target. Diff scope accepts an optional target.",
        "annotations":annotations,"inputSchema":{"type":"object","additionalProperties":false,"required":["workflow","scope"],
            "properties":{"workflow":{"type":"string","enum":WORKFLOWS},"scope":{"type":"string","enum":SCOPES},
            "target":string,"module":string,"artifact_path":path,"base_ref":string,"goal":{"type":"string","minLength":1,"maxLength":1024,"description":"Data only, up to 1024 UTF-8 bytes."},"repo_dir":repo,"max_bytes":bytes},
            "allOf":[
                {"if":{"properties":{"scope":{"enum":["target","module"]}}},"then":{"required":["target"]}},
                {"if":{"properties":{"scope":{"enum":["repository","artifact"]}}},"then":{"not":{"required":["target"]}}},
                {"if":{"properties":{"scope":{"const":"diff"}}},"else":{"not":{"required":["base_ref"]}}},
                {"if":{"properties":{"scope":{"const":"module"}}},"then":{"required":["module"]},"else":{"not":{"required":["module"]}}},
                {"if":{"properties":{"scope":{"const":"artifact"}}},"then":{"required":["artifact_path"]},"else":{"not":{"required":["artifact_path"]}}}
            ]
        }}),
        json!({"name":"hachi_workflow_step","description":"Inspect, submit typed answers, verify live checks, refresh stale evidence or read status. Only verify can complete a workflow.",
            "annotations":annotations,"inputSchema":{"type":"object","additionalProperties":false,"required":["token","event"],
            "properties":{"token":string,"event":{"type":"string","enum":EVENTS},"inputs":{"type":"object","description":"Answers keyed by open blank ID on submit."},"base_ref":string,"max_bytes":bytes}}}),
    ]
}

fn record(properties: Value) -> Value {
    let required: Vec<_> = properties.as_object().unwrap().keys().collect();
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn next_schema() -> Value {
    let mut next = record(
        json!({"tool":{"type":"string"},"arguments":{"type":"object"},"rationale":{"type":"string"}}),
    );
    next["type"] = json!(["object", "null"]);
    next
}

pub(super) fn guidance_schema() -> Value {
    let mut schema = record(
        json!({"schema_version":{"type":"string","const":VERSION},"token":{"type":["string","null"]},
        "status":{"type":"string","enum":STATUSES},"stale":{"type":"boolean"},"next_step":next_schema()}),
    );
    schema["description"] = json!("Optional workflow guidance.");
    schema
}

pub(super) fn schema() -> Value {
    let s = json!({"type":"string"});
    let b = json!({"type":"boolean"});
    let n = json!({"type":"integer"});
    let provenance = record(json!({"source":s,"provenance_kind":s}));
    let fact = record(json!({"id":s,"kind":s,"summary":s,"provenance":provenance}));
    let obligation = record(
        json!({"id":s,"kind":{"type":"string","enum":["mechanical","decision","semantic"]},
        "status":{"type":"string","enum":["pending","satisfied","failed"]},"summary":s}),
    );
    let mut blank = record(json!({"id":s,"label":s,"required":b,"prompt":s,
        "value_type":{"type":"string","enum":["string","boolean","string_array","enum"]}}));
    blank["properties"]["allowed_values"] = json!({"type":"array","items":s});
    blank["properties"]["value"] = json!({"type":["string","boolean","array"],"items":s});
    record(
        json!({"schema_version":{"type":"string","const":VERSION},"token":s,
        "workflow":{"type":"string","enum":WORKFLOWS},"scope":{"type":"string","enum":SCOPES},
        "snapshot_id":s,"contract_fingerprint":s,"status":{"type":"string","enum":STATUSES},
        "phase":{"type":"string","enum":["discover","collect_inputs","execute","verify","complete"]},
        "facts":{"type":"array","items":fact},"obligations":{"type":"array","items":obligation},"blanks":{"type":"array","items":blank},
        "next_step":next_schema(),"error_code":{"type":["string","null"]},"budget":record(json!({"max_bytes":n,"used_bytes":n,"truncated":b}))}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_types_are_strict_even_with_mixed_or_oversized_answers() {
        for (kind, good, bad) in [
            ("boolean", json!(false), vec![json!(0), json!("true")]),
            (
                "enum",
                json!("complete"),
                vec![json!("Complete"), json!("stub ")],
            ),
            (
                "string",
                json!("領域"),
                vec![json!("  "), json!("a\0b"), json!("é".repeat(257))],
            ),
            (
                "string_array",
                json!(["one"]),
                vec![json!([]), json!(["a", 1]), json!(vec!["x"; 17])],
            ),
        ] {
            let blank = Blank {
                id: "input",
                label: "Answer",
                kind,
                prompt: "Supply the answer.",
            };
            assert!(
                blank
                    .validate(json!({"input":good}).as_object().unwrap())
                    .is_ok()
            );
            assert!(
                blank
                    .validate(json!({"input":good,"extra":true}).as_object().unwrap())
                    .is_err()
            );
            for invalid in bad.into_iter().chain([Value::Null]) {
                assert!(
                    blank
                        .validate(json!({"input":invalid}).as_object().unwrap())
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn next_actions_are_closed_and_never_authorize_completion() {
        for (state, event) in [
            (State::Input, "submit"),
            (State::Unresolved, "submit"),
            (State::Ready, "verify"),
            (State::Stale, "refresh"),
            (State::Failed, "inspect"),
        ] {
            let next = state.next("wf_123");
            assert_eq!(next["tool"], "hachi_workflow_step");
            assert_eq!(next["arguments"]["event"], event);
            assert_eq!(next["arguments"]["token"], "wf_123");
            assert!(EVENTS.contains(&event));
        }
        assert!(State::Complete.next("wf_123").is_null());
        assert!(!EVENTS.contains(&"complete"));
    }
}
