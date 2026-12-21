//! One conductor per MCP connection. Worker snapshots share the LRU, but only
//! events for the same token serialize while inspecting the repository.
use super::*;
use crate::dir::{Dir, EntryIdentity};
use crate::graph::{self, Inspection};
use shared_digest_infrastructure::sha256_hex;
use shared_serialization_infrastructure::{serde_json, serialized_len};
use std::collections::VecDeque;
use std::path::PathBuf;

use workflow_application::session::{Failure, Session as Flow};
use workflow_domain::{
    request::{
        Answer, Blank, Event, Kind, LAYOUTS, MAX_ITEMS, MAX_TEXT_BYTES, Scope, Spec, Workflow,
    },
    state::{Evidence, State},
};

const VERSION: &str = "hachi.agent/v1";
const LIMIT: usize = 64;
const EVENTS: &[&str] = Event::VALUES;
const WORKFLOWS: &[&str] = Workflow::VALUES;
const SCOPES: &[&str] = Scope::VALUES;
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

fn failure(error: Failure) -> ToolCallError {
    match error {
        Failure::Invalid(message) => invalid(message),
        Failure::Read(e) => ToolCallError::ToolError(e),
    }
}

fn choice<T>(args: &Args, key: &str, parse: impl Fn(&str) -> Option<T>) -> Call<T> {
    string(args, key)?
        .and_then(parse)
        .ok_or_else(|| invalid(&format!("missing or unknown {key}")))
}
fn base_ref(args: &Args, scope: Scope) -> Call<Option<&str>> {
    let base = string(args, "base_ref")?;
    scope.validate_base(base).map_err(invalid)?;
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
        let workflow = choice(args, "workflow", Workflow::parse)?;
        let scope = choice(args, "scope", Scope::parse)?;
        let target = string(args, "target")?.map(str::trim);
        let module = string(args, "module")?;
        let artifact = string(args, "artifact_path")?;
        let base = base_ref(args, scope)?;
        let goal = string(args, "goal")?;

        let mut spec = Spec {
            workflow,
            scope,
            target: target.map(str::to_owned),
            module: module.map(str::to_owned),
            artifact: artifact.map(str::to_owned),
            base: base.map(str::to_owned),
            goal: goal.map(str::to_owned),
        };
        spec.validate(|m| crate::dir::component_problem(m).is_none())
            .map_err(invalid)?;
        spec.goal = goal.map(|s| s.chars().filter(|c| !c.is_control()).collect());
        spec.artifact = artifact
            .map(graph::relative)
            .transpose()
            .map_err(|_| invalid("invalid artifact_path"))?;
        let root = Dir::open(repo).map_err(ToolCallError::ToolError)?;
        let binding = Binding {
            repo: repo.into(),
            identity: root.identity().map_err(ToolCallError::ToolError)?,
        };
        let live = binding.read(graphs, &spec).map_err(|err| match err {
            HachiError::PathEscape(_) => invalid("unsafe workflow path"),
            other => ToolCallError::ToolError(other),
        })?;

        let flow = Flow::start(spec, live).map_err(failure)?;
        let id = sha256_hex(crate::pin::temp_name("workflow"));
        let token = format!("wf_{}", &id[..32]);

        let session = Session { binding, flow };
        let body = session.envelope(&token, max)?;
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() >= LIMIT {
            entries.pop_front();
        }
        entries.push_back((token, Arc::new(Mutex::new(session))));
        Ok(body)
    }

    pub(super) fn step(&self, graphs: &GraphCache, args: &Args, max: usize) -> Call<ToolBody> {
        let event = choice(args, "event", Event::parse)?;
        let token = string(args, "token")?.ok_or_else(|| invalid("missing workflow token"))?;
        let handle = self.lookup(token)?;
        let mut session = handle.lock().unwrap_or_else(|e| e.into_inner());
        let base = base_ref(args, session.flow.spec.scope)?;
        let answer = match args.get("inputs") {
            Some(Value::Object(inputs)) if event == Event::Submit => {
                decode(&session.flow.spec.workflow.blank(), inputs)?
            }
            None => None,
            _ => return Err(invalid("inputs must be an object on submit")),
        };

        session.update(graphs, event, base, answer)?;
        session.envelope(token, max)
    }
}

#[derive(Debug)]
struct Binding {
    repo: PathBuf,
    identity: EntryIdentity,
}

impl Binding {
    fn read(&self, graphs: &GraphCache, spec: &Spec) -> Result<Evidence> {
        let root = Dir::open(&self.repo)?;
        if root.identity()? != self.identity {
            return Err(HachiError::PathEscape("repository replaced".into()));
        }
        let arch = graphs.snapshot(&self.repo)?;

        let active = spec
            .target
            .as_ref()
            .is_none_or(|t| arch.active_targets().contains(t));
        let Inspection {
            targets,
            contracts,
            rules,
            templates,
            checks,
            bindings_ok,
            contracts_ok,
            modules_ok,
            module_found,
            comments,
            layouts,
        } = arch.inspect_scope(spec.target.as_deref(), spec.module.as_deref())?;
        let mut live = Evidence {
            snapshot: arch.snapshot_id.clone(),
            fingerprint: arch.contract_fingerprint.clone(),
            active,
            scope_ok: true,
            file_digest: None,
            blocks_digest: None,
            diff_summary: None,
            inventory: format!(
                "{targets} targets, {contracts} contracts, {rules} ranked rules, {templates} templates, {checks} checks"
            ),
            targets,
            contracts,
            checks,
            bindings_ok,
            contracts_ok,
            modules_ok,
            module_found,
            comments,
            layouts,
            blocks_lock_present: false,
            blocks_verify_failed: false,
            blocks_installed: 0,
            blocks_local_owners: 0,
        };
        if spec.workflow == Workflow::Blocks {
            let b = crate::blocks::inspect_workflow_blocks(&self.repo, spec.target.as_deref())?;
            live.blocks_digest = Some(b.digest);
            live.blocks_lock_present = b.lock_present;
            live.blocks_verify_failed = b.verify_failed;
            live.blocks_installed = b.installed_blocks;
            live.blocks_local_owners = b.local_owners;
        }
        if let Some(path) = &spec.artifact {
            let (digest, ok) = arch.inspect_artifact(&self.repo, path)?;
            live.file_digest = digest;
            live.scope_ok &= ok;
        }
        if spec.scope == Scope::Diff {
            match arch.inspect_diff(&root, spec.base.as_deref()) {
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

fn next(state: State, token: &str) -> Value {
    let Some(event) = state.next() else {
        return Value::Null;
    };
    let rationale = match event {
        Event::Submit => "Supply the required answer in inputs.",
        Event::Verify => "Check live obligations.",
        Event::Refresh => "Rebind to live inputs.",
        Event::Inspect => "Fix the failed checks and inspect again.",
        Event::Status => "Read workflow status.",
    };
    let mut args = json!({"token":token,"event":event.name()});
    if event == Event::Submit {
        args["inputs"] = json!({});
    }
    json!({"tool":"hachi_workflow_step","arguments":args,"rationale":rationale})
}

fn decode(blank: &Blank, inputs: &Args) -> Call<Option<Answer>> {
    if inputs.keys().any(|key| key != blank.id) {
        return Err(invalid("unknown blank"));
    }
    let Some(value) = inputs.get(blank.id) else {
        return Ok(None);
    };
    let bad = || invalid("invalid blank value");
    let answer = match value {
        Value::String(s) if s.len() <= MAX_TEXT_BYTES => Answer::Text(s.clone()),
        Value::Bool(b) => Answer::Boolean(*b),
        Value::Array(a) if a.len() <= MAX_ITEMS => Answer::List(
            a.iter()
                .map(|v| {
                    v.as_str()
                        .filter(|s| s.len() <= MAX_TEXT_BYTES)
                        .map(str::to_owned)
                        .ok_or_else(bad)
                })
                .collect::<Call<_>>()?,
        ),
        _ => return Err(bad()),
    };
    if !blank.accepts(&answer) {
        return Err(bad());
    }
    Ok(Some(answer))
}

fn blank_value(blank: &Blank, answer: Option<&Answer>) -> Value {
    let mut result = json!({"id":blank.id,"label":blank.label,"value_type":blank.kind.name(),"required":true,"prompt":blank.prompt});
    if blank.kind == Kind::Layout {
        result["allowed_values"] = json!(LAYOUTS);
    }
    if let Some(value) = answer {
        result["value"] = match value {
            Answer::Text(s) => json!(s),
            Answer::Boolean(b) => json!(b),
            Answer::List(items) => json!(items),
        };
    }
    result
}

#[derive(Debug)]
struct Session {
    binding: Binding,
    flow: Flow,
}

impl Session {
    fn update(
        &mut self,
        graphs: &GraphCache,
        event: Event,
        base: Option<&str>,
        answer: Option<Answer>,
    ) -> Call<()> {
        self.flow
            .update(event, base, answer, |spec| self.binding.read(graphs, spec))
            .map_err(failure)
    }
    fn envelope(&self, token: &str, max: usize) -> Call<ToolBody> {
        let (phase, error) = match self.flow.state {
            State::Input => ("collect_inputs", None),
            State::Unresolved => ("collect_inputs", Some("UNRESOLVED_BLANKS")),
            State::Ready => ("verify", None),
            State::Stale => ("discover", Some("STALE_CONTRACT")),
            State::Failed => ("execute", Some("VERIFICATION_FAILED")),
            State::Complete => ("complete", None),
        };
        let mut obligations = Vec::new();
        let blocks_searched = self.flow.tools.contains("hachi_blocks_search");
        for (id, summary, ok) in self.flow.live.checks(&self.flow.spec, blocks_searched) {
            let status = match self.flow.state {
                State::Complete | State::Failed if ok => "satisfied",
                State::Failed => "failed",
                _ => "pending",
            };
            obligations
                .push(json!({"id":id,"kind":"mechanical","status":status,"summary":summary}));
        }
        let blank = self.flow.spec.workflow.blank();
        let mut blanks = Vec::new();
        if self.flow.live.active {
            blanks.push(blank_value(&blank, self.flow.answer.as_ref()));
            obligations.push(
                json!({"id":blank.id,"kind":"decision","summary":blank.prompt,
                "status":if self.flow.answer.is_some() {"satisfied"} else {"pending"}}),
            );
        }
        let mut facts = Vec::new();
        let mut fact = |id: &str, kind: &str, summary: String, source: &str, provenance: &str| {
            facts.push(json!({"id":id,"kind":kind,"summary":summary,"provenance":{"source":source,"provenance_kind":provenance}}));
        };
        fact(
            "inventory",
            "graph",
            self.flow.live.inventory.clone(),
            "snapshot",
            "Derived",
        );
        if self.flow.spec.workflow == Workflow::Blocks {
            fact(
                "blocks",
                "blocks",
                format!(
                    "{} installed block(s), {} local owner(s), lock_present={}, verify_ok={}",
                    self.flow.live.blocks_installed,
                    self.flow.live.blocks_local_owners,
                    self.flow.live.blocks_lock_present,
                    !self.flow.live.blocks_verify_failed,
                ),
                "blocks",
                "Derived",
            );
        }
        if let Some(name) = &self.flow.spec.target {
            fact("target", "target", name.clone(), "product", "Declared");
        }
        if let Some(name) = &self.flow.spec.module {
            fact("module", "module", name.clone(), "request", "Declared");
        }
        if let Some(path) = &self.flow.spec.artifact {
            fact("artifact", "path", path.clone(), "request", "Declared");
        }
        if self.flow.spec.scope == Scope::Diff {
            if let Some(base) = &self.flow.spec.base {
                fact("base_ref", "ref", base.clone(), "request", "Declared");
            }
            fact(
                "diff",
                "changes",
                self.flow
                    .live
                    .diff_summary
                    .clone()
                    .unwrap_or_else(|| "Diff unavailable".into()),
                "git",
                "Derived",
            );
        }
        if self.flow.removed {
            fact(
                "removed",
                "removed_blank",
                blank.id.into(),
                "snapshot",
                "Derived",
            );
        }
        if !self.flow.tools.is_empty() {
            fact(
                "tools",
                "inspection",
                self.flow
                    .tools
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", "),
                "session",
                "Derived",
            );
        }
        if let Some(goal) = &self.flow.spec.goal {
            fact("goal", "data", goal.clone(), "request", "Declared");
        }
        if self.flow.state == State::Failed {
            obligations.sort_by_key(|o| o["status"] != "failed");
        }
        let mut value = json!({
            "schema_version":VERSION,"token":token,"workflow":self.flow.spec.workflow.name(),"scope":self.flow.spec.scope.name(),
            "snapshot_id":self.flow.live.snapshot,"contract_fingerprint":self.flow.live.fingerprint,
            "status":self.flow.state.status(),"phase":phase,"facts":facts,"obligations":obligations,
            "blanks":blanks,"next_step":next(self.flow.state,token),"error_code":error,
            "budget":{"max_bytes":max,"used_bytes":max,"truncated":false}
        });
        // Keep the handle, outcome, next action and open question at the smallest budget.
        while serialized_len(&value) > max {
            value["budget"]["truncated"] = json!(true);
            if value["facts"].as_array_mut().unwrap().pop().is_some() {
                continue;
            }
            if self.flow.answer.is_some() && value["blanks"].as_array_mut().unwrap().pop().is_some()
            {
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
                    .binding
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
        let blocks = name.starts_with("hachi_blocks_");
        let blocks_preview = name == "hachi_blocks_install";
        let key = if graph || preview || blocks {
            "repo_dir"
        } else {
            "repo_path"
        };
        let repo = string(args, key)?
            .filter(|s| Path::new(s).is_absolute())
            .ok_or_else(|| invalid("absolute repository path required"))?;
        let repo = if (!graph && !preview && !blocks)
            || name == "hachi_task_pack"
            || blocks
            || name == "hachi_apply_plan"
        {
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
                .binding
                .identity
                != identity
            {
                return Err(invalid("workflow token belongs to another repository"));
            }
        }
        if (preview || blocks_preview)
            && let Some(handle) = &handle
        {
            let mut session = handle.lock().unwrap_or_else(|e| e.into_inner());
            session.update(&self.graphs, Event::Status, None, None)?;
            if session.flow.state == State::Stale {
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
            session.update(&self.graphs, Event::Status, None, None)?;
            let snapshot = value
                .get("snapshot_id")
                .unwrap_or(&value["runs"][0]["properties"]["snapshot_id"]);
            if (preview || blocks_preview)
                && !matches!(
                    name,
                    "hachi_apply_plan" | "hachi_export_clean" | "hachi_check_commits"
                )
                && (session.flow.state == State::Stale || *snapshot != session.flow.live.snapshot)
            {
                return Err(ToolCallError::ToolError(HachiError::InvalidArgument(
                    "STALE_CONTRACT: refresh the workflow token".into(),
                )));
            }
            session.flow.tools.insert(name.into());
            let state = session.flow.state;
            json!({"schema_version":VERSION,"token":token,"status":state.status(),"stale":state==State::Stale,"next_step":next(state,token)})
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
                "hachi_blocks_search"
                | "hachi_blocks_show"
                | "hachi_blocks_install"
                | "hachi_blocks_verify" => "blocks",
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
        } else if name == "hachi_blocks_search" {
            crate::blocks::attach_mcp_search_guidance(value, guidance)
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
                kind: Kind::parse(kind).unwrap(),
                prompt: "Supply the answer.",
            };
            assert!(decode(&blank, json!({"input":good}).as_object().unwrap()).is_ok());
            assert!(
                decode(
                    &blank,
                    json!({"input":good,"extra":true}).as_object().unwrap()
                )
                .is_err()
            );
            for invalid in bad.into_iter().chain([Value::Null]) {
                assert!(decode(&blank, json!({"input":invalid}).as_object().unwrap()).is_err());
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
            let next = next(state, "wf_123");
            assert_eq!(next["tool"], "hachi_workflow_step");
            assert_eq!(next["arguments"]["event"], event);
            assert_eq!(next["arguments"]["token"], "wf_123");
            assert!(EVENTS.contains(&event));
        }
        assert!(next(State::Complete, "wf_123").is_null());
        assert!(!EVENTS.contains(&"complete"));
    }
}
