//! Disposable architecture index. Only the query layer opens files. A citation
//! resolves against the index, never by opening a path supplied by a rule.
use super::*;
use crate::proc::check_cancelled;
use petgraph::algo::kosaraju_scc;
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::{EdgeFiltered, EdgeRef};
use shared_digest_infrastructure::{Digest, Sha256};
use shared_serialization_infrastructure::{serde_json, toml};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};

#[path = "graph/bindings.rs"]
mod bindings;
#[path = "graph/checks.rs"]
mod checks;
#[path = "compile/mod.rs"]
pub(crate) mod compile;
pub(crate) use checks::Inspection;
pub use compile::audit::{audit_cli, audit_summary};
pub(crate) use compile::trace::git_sources;
#[path = "graph/comments.rs"]
mod comments;
#[path = "graph/diff.rs"]
mod diff;
#[path = "graph/impact.rs"]
mod impact;
#[path = "graph/output.rs"]
mod output;
#[path = "graph/resources.rs"]
mod resources;
#[path = "graph/review.rs"]
mod review;
pub(crate) use diff::{commit_log, validate_base};
pub(crate) use impact::ImpactFilter;
use output::Output;
pub(crate) use output::{finish_budget, with_guidance};
pub(crate) use review::relative;

#[path = "graph/pack.rs"]
mod pack;
#[path = "graph/sections.rs"]
mod sections;
#[path = "graph/watch.rs"]
mod watch;
use watch::Watch;

const REGISTRY: &str = "_cross_target/folder-structures/repo.toml";
const CHECKLIST: &str = "compliance-test-prompts-for-llm-agent";

// Keep exported CI, local instructions and diff recommendations in agreement.
fn target_checks(target: &str) -> &'static [&'static str] {
    match target {
        "rust-runtime" => &[
            "cargo fmt --all --check",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "cargo xtask check",
            "cargo test --workspace",
        ],
        "wasm-runtime" => &[
            "cargo fmt --all --check",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "cargo xtask check",
            "pnpm --dir worker run lint",
            "pnpm --dir worker run typecheck",
            "cargo test --workspace",
            "pnpm --dir worker test",
            "cargo xtask build-wasm",
        ],
        "typescript-sdk" => &[
            "pnpm run lint",
            "pnpm run typecheck",
            "node tooling/check_boundaries.mjs",
            "pnpm test",
            "pnpm run build",
            "pnpm run api:check",
        ],
        _ => &[],
    }
}

#[derive(Default)]
pub struct TaskPackFilter<'a> {
    pub task: &'a str,
    pub target: Option<&'a str>,
    pub files: &'a [&'a str],
    pub category: Option<&'a str>,
    pub max_bytes: Option<usize>,
}

pub(crate) const DEFAULT_BYTES: usize = 16_384;
pub(crate) const MIN_BYTES: usize = 1024;
pub(crate) const MAX_BYTES: usize = 65_536;

/// Compact JSON, including its own exact encoded byte count.
/// Graph queries always use local data, regardless of the caller's offline flag.
pub fn task_pack(repo_dir: &Path, filter: &TaskPackFilter<'_>, _offline: bool) -> Result<String> {
    GraphCache::default().pack(repo_dir, filter)
}

/// Expand specific RFC-6901 section IDs on demand under a byte budget (S-73).
pub fn expand_sections(
    repo_dir: &Path,
    ids: &[String],
    snapshot_id: Option<&str>,
    max_bytes: Option<usize>,
) -> Result<String> {
    GraphCache::default().expand_sections(repo_dir, ids, snapshot_id, max_bytes)
}

#[derive(Debug, Default)]
pub(crate) struct GraphCache {
    cached: Mutex<Option<Cached>>,
    // Resource reads never wait for filesystem validation or a new compilation.
    snapshots: Mutex<VecDeque<Arc<ArchGraph>>>,
}

const MAX_SNAPSHOTS: usize = 8;

// Task packs and ordinary queries discover a root, while workflow starts
// interpret repo_dir literally. Preserve the caller's spelling at the root.
pub(crate) fn guidance_root(repo: &Path, allow_example: bool) -> Result<PathBuf> {
    if allow_example && library_example(repo)?.is_some() {
        return Ok(repo.to_owned());
    }
    let root = discover_repo_root(repo)?;
    if let Ok(dir) = Dir::open(repo)
        && dir.is_same_dir(&Dir::open(&root)?)?
    {
        return Ok(repo.to_owned());
    }
    Ok(root)
}

#[derive(Debug)]
struct Cached {
    repo: PathBuf,
    stack: PathBuf,
    graph: Arc<ArchGraph>,
    watch: Watch,
}

impl GraphCache {
    pub(crate) fn pack(&self, repo_dir: &Path, filter: &TaskPackFilter<'_>) -> Result<String> {
        check_cancelled()?;
        filter.validate()?;
        let resolved = match library_example(repo_dir)? {
            Some(example) => example,
            None => crate::cache::resolve_stack_read_only(&discover_repo_root(repo_dir)?)?,
        };
        let repo = &resolved.repo_root;
        let root = Dir::open(repo)?;
        let mut files = Vec::new();
        for file in filter.files {
            check_cancelled()?;
            files.push(review::checked_path(&root, file)?);
        }
        let (graph, hit) = self.load(&resolved)?;
        graph.pack(filter, &files, hit)
    }

    pub(crate) fn expand_sections(
        &self,
        repo_dir: &Path,
        ids: &[String],
        snapshot_id: Option<&str>,
        max_bytes: Option<usize>,
    ) -> Result<String> {
        check_cancelled()?;
        if ids.is_empty() {
            return Err(HachiError::InvalidArgument(
                "ids must contain at least one section_id".into(),
            ));
        }
        let max = max_bytes.unwrap_or(DEFAULT_BYTES);
        let resolved = match library_example(repo_dir)? {
            Some(example) => example,
            None => crate::cache::resolve_stack_read_only(&discover_repo_root(repo_dir)?)?,
        };
        if let Some(snap) = snapshot_id
            && let Some(graph) = self.resource_snapshot(snap)
            && Path::new(&graph.repo_dir) == resolved.repo_root
        {
            return graph.expand_sections(ids, max);
        }
        let (graph, _) = self.load(&resolved)?;
        if snapshot_id.is_some_and(|id| id != graph.snapshot_id) {
            return Err(HachiError::InvalidArgument(
                "snapshot_id unavailable for this repository. Request a new task pack.".into(),
            ));
        }
        graph.expand_sections(ids, max)
    }

    // These queries are rooted at the supplied directory, even within a larger checkout.
    fn resolve(repo: &Path) -> Result<ResolvedStack> {
        check_cancelled()?;
        match library_example(repo)? {
            Some(example) => Ok(example),
            None => crate::cache::resolve_stack_read_only(repo),
        }
    }

    pub(crate) fn snapshot(&self, repo: &Path) -> Result<Arc<ArchGraph>> {
        Ok(self.load(&Self::resolve(repo)?)?.0)
    }

    fn load(&self, resolved: &ResolvedStack) -> Result<(Arc<ArchGraph>, bool)> {
        let repo = &resolved.repo_root;
        // One bounded slot shared by all the session's worker snapshots. Never
        // retain the pin's shared lease while the session is idle.
        let mut cached = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        check_cancelled()?;
        let (graph, hit) = if let Some(entry) = cached.as_ref()
            && entry.repo == *repo
            && entry.stack == resolved.stack_root
            && entry.watch.current(resolved)?
        {
            (entry.graph.clone(), true)
        } else {
            *cached = None;
            let ctx = query_context(resolved.clone())?;
            let mut watch = Watch::new(resolved)?;
            let graph = Arc::new(ArchGraph::compile(&ctx, &mut watch)?);
            *cached = Some(Cached {
                repo: repo.clone(),
                stack: resolved.stack_root.clone(),
                graph: graph.clone(),
                watch,
            });
            (graph, false)
        };
        // Register at the common load point, before another worker can replace
        // the cache slot. Only immutable graph data survives invalidation.
        let mut snapshots = self.snapshots.lock().unwrap_or_else(|e| e.into_inner());
        snapshots.retain(|g| g.snapshot_id != graph.snapshot_id);
        if snapshots.len() == MAX_SNAPSHOTS {
            snapshots.pop_front();
        }
        snapshots.push_back(graph.clone());
        Ok((graph, hit))
    }

    pub(crate) fn resource_snapshot(&self, id: &str) -> Option<Arc<ArchGraph>> {
        let mut snapshots = self.snapshots.lock().unwrap_or_else(|e| e.into_inner());
        let pos = snapshots.iter().position(|g| g.snapshot_id == id)?;
        let graph = snapshots.remove(pos)?;
        snapshots.push_back(graph.clone());
        Some(graph)
    }

    pub(crate) fn snapshots(&self) -> Vec<Arc<ArchGraph>> {
        self.snapshots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }
}

impl TaskPackFilter<'_> {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.task.trim().is_empty() {
            return Err(HachiError::InvalidArgument("task must be non-empty".into()));
        }
        if !(MIN_BYTES..=MAX_BYTES).contains(&self.max_bytes.unwrap_or(DEFAULT_BYTES)) {
            return Err(HachiError::InvalidArgument(format!(
                "max_bytes must be in {MIN_BYTES}..={MAX_BYTES}"
            )));
        }
        for file in self.files {
            if file.trim().is_empty()
                || path_components(&normalize_relative_input(file)?).is_empty()
            {
                return Err(HachiError::InvalidArgument(
                    "files must contain non-empty relative paths".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Target,
    Rule,
    FolderStructure,
    Template,
    ChecklistRow,
    Contract,
}

#[derive(Clone, Debug)]
struct GraphNode {
    kind: Kind,
    folder_check: bool,
    target: String,
    path: String,
    id: String,
    category: String,
    layer: String,
    summary: String,
    binds: Vec<String>,
    search: String,
}

impl GraphNode {
    fn is_layout_rule(&self) -> bool {
        self.kind == Kind::Rule
            && rel_below(rel_below(&self.path, "product/overrides"), &self.target)
                .starts_with("folder-structures/")
    }

    // Nodes retain only active bindings. An empty list is unrestricted.
    fn shares_scope_with(&self, other: &Self) -> bool {
        self.binds.is_empty()
            || other.binds.is_empty()
            || self.binds.iter().any(|t| other.binds.contains(t))
    }

    fn applies_to(&self, targets: &BTreeSet<&str>) -> bool {
        targets.contains(self.target.as_str())
            && (self.binds.is_empty()
                || self
                    .binds
                    .iter()
                    .any(|t| (t != ARBITER || targets.len() == 1) && targets.contains(t.as_str())))
    }

    fn new(kind: Kind, target: &str, path: &str) -> Self {
        Self {
            kind,
            folder_check: false,
            target: target.into(),
            path: path.into(),
            id: String::new(),
            category: String::new(),
            layer: String::new(),
            summary: String::new(),
            binds: Vec::new(),
            search: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
enum EdgeProvenance {
    Declared,
    Derived,
    Inferred,
    Unresolved,
}

use EdgeProvenance::*;

impl EdgeProvenance {
    // The task pack retains its original lowercase wire format.
    fn label(self) -> &'static str {
        match self {
            Declared => "Declared",
            Derived => "Derived",
            Inferred => "Inferred",
            Unresolved => unreachable!("diagnostics are never traversed"),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
enum Relation {
    AppliesTo,
    MustRead,
    InheritsFrom,
    Governs,
    Produces,
    Consumes,
    // A trailing slash denotes a directory. Other roots name exact files.
    OwnsPath { root: String, layer: String },
}

#[derive(Debug, Serialize)]
struct GraphEdge {
    relation: Relation,
    provenance: EdgeProvenance,
}

struct Checklist {
    owner: NodeIndex,
    rows: Vec<NodeIndex>,
}

pub(crate) struct ArchGraph {
    graph: DiGraph<GraphNode, GraphEdge>,
    index: BTreeMap<String, NodeIndex>,
    scope: ProductScope,
    project_name: Option<String>,
    /// Declared feature IDs mapped to whether they are active.
    feature_ids: Option<BTreeMap<String, bool>>,
    pending_feature_scope: bool,
    pub(crate) snapshot_id: String,
    pub(crate) contract_fingerprint: String,
    invalid_contracts: bool,
    repo_dir: String,
    app_prefix: Option<String>,
    stack_prefix: Option<String>,
    registered_targets: BTreeSet<String>,
    inactive_roots: Vec<String>,
    rule_aliases: BTreeMap<String, NodeIndex>,
    duplicate_rule_ids: BTreeMap<String, BTreeSet<String>>,
    // These paths resolve citations but have no traversable node.
    filtered_documents: BTreeSet<String>,
    checklists: BTreeMap<String, Checklist>,
    // A row whose rules are all out of scope is not standalone guidance.
    filtered_rows: BTreeSet<NodeIndex>,
    contract_ids: BTreeMap<String, NodeIndex>,
    declarations: bindings::Declarations,
    // None marks a shared stem, which requires an explicit contract path.
    contract_stems: BTreeMap<String, Option<NodeIndex>>,
    contract_resources: OnceLock<BTreeMap<String, NodeIndex>>,
    sections: sections::SectionIndex,
    inherit_cycles: usize,
    warnings: Vec<String>,
}

impl std::fmt::Debug for ArchGraph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArchGraph")
            .field("snapshot_id", &self.snapshot_id)
            .finish_non_exhaustive()
    }
}

fn key(kind: Kind, target: &str, path: &str) -> String {
    format!("{kind:?}:{target}:{path}")
}

fn repo_prefix(repo: &Path, root: &Path) -> Option<String> {
    root.strip_prefix(repo)
        .ok()
        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
}

struct Builder {
    arch: ArchGraph,
    budget: ResponseBudget,
    warnings: Warnings,
    references: Vec<Citation>,
    comment_refs: Vec<comments::CommentRef>,
    fingerprints: BTreeMap<String, [u8; 32]>,
    // Rules for the current target are scanned before its checklists.
    checklist_rules: BTreeMap<String, BTreeMap<String, ChecklistRules>>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ChecklistKey {
    ExplicitId,
    Folder,
    FileStem,
}

struct ChecklistRules {
    key: ChecklistKey,
    members: BTreeSet<NodeIndex>,
}

struct Citation {
    from: NodeIndex,
    source: Arc<str>,
    kind: CitationKind,
    reference: String,
}

#[derive(Clone, Copy)]
enum CitationKind {
    MustRead,
    Include,
    InheritFrom,
    Data,
}

impl CitationKind {
    fn relation(self) -> Relation {
        match self {
            Self::InheritFrom => Relation::InheritsFrom,
            Self::MustRead | Self::Include | Self::Data => Relation::MustRead,
        }
    }
}

fn field<'a>(value: &'a toml::Value, name: &str) -> &'a str {
    value
        .get(name)
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .trim()
}

fn compact(text: &str) -> String {
    let mut value = text
        .split_whitespace()
        .take(48)
        .collect::<Vec<_>>()
        .join(" ");
    if value.len() > 240 {
        let end = (234..=237)
            .rev()
            .find(|&i| value.is_char_boundary(i))
            .unwrap();
        value.truncate(end);
        value.push('…');
    }
    value
}

fn markdown_cells(row: &str) -> impl Iterator<Item = &str> {
    let mut escaped = false;
    row.split(move |c| {
        let separator = c == '|' && !escaped;
        escaped = c == '\\';
        separator
    })
    .map(str::trim)
}

fn compliance_id(cell: &str, declared: impl Fn(&str) -> bool) -> String {
    let text = cell.replace(['`', '*'], "");
    // Prefer the checker's literal spelling before decoding Markdown escapes.
    let id = strip_annotation(&text, &declared);
    if !id.contains("\\|") || declared(id) {
        return id.to_owned();
    }
    strip_annotation(&text.replace("\\|", "|"), &declared).to_owned()
}

fn strip_annotation<'a>(text: &'a str, declared: &impl Fn(&str) -> bool) -> &'a str {
    let mut id = text.trim();
    loop {
        if id.ends_with(')')
            && let Some((name, _)) = id.split_once('(')
        {
            id = name.trim_end();
        }
        // Emphasis can wrap the annotation or the ID alone.
        let Some(inner) = id.strip_prefix('_').and_then(|s| s.strip_suffix('_')) else {
            return id;
        };
        if declared(id) {
            return id;
        }
        id = inner.trim();
    }
}

fn entries(value: &toml::Value) -> &[toml::Value] {
    value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(std::slice::from_ref(value))
}

// Keep the location of each malformed entry without discarding valid siblings.
fn string_entries<'a>(
    key: &'a str,
    value: &'a toml::Value,
) -> impl Iterator<Item = std::result::Result<&'a str, String>> {
    entries(value)
        .iter()
        .enumerate()
        .map(move |(index, entry)| match entry.as_str() {
            Some(s) if !s.trim().is_empty() => Ok(s),
            _ if value.is_array() => Err(format!("{key}[{index}]")),
            _ => Err(key.to_owned()),
        })
}

impl ArchGraph {
    fn governing_rules(&self, row: NodeIndex) -> impl Iterator<Item = NodeIndex> + '_ {
        self.graph
            .edges_directed(row, petgraph::Incoming)
            .filter(|edge| edge.weight().relation == Relation::Governs)
            .map(|edge| edge.source())
    }

    fn applicable(
        &self,
        i: NodeIndex,
        selection: &review::Selection<'_>,
        relevant: impl Fn(&GraphNode) -> bool,
    ) -> bool {
        // A selected rule stays in scope even if other files add product
        // targets to an arbiter-only review. Its checks follow the same rule.
        let applies = |j: NodeIndex| {
            self.graph[j].applies_to(&selection.targets) || selection.nodes.contains(&j)
        };
        let node = &self.graph[i];
        if !applies(i) {
            return false;
        }
        if node.kind != Kind::ChecklistRow {
            return true;
        }
        let mut parents = self.governing_rules(i).peekable();
        if parents.peek().is_none() {
            return !self.filtered_rows.contains(&i);
        }
        parents.any(|rule| {
            applies(rule) && (selection.nodes.contains(&rule) || relevant(&self.graph[rule]))
        })
    }

    fn contract_index(&self, reference: &str) -> Option<NodeIndex> {
        // Determine intent before normalization removes an explicit "./".
        if !reference.contains(['/', '\\']) {
            return match reference.strip_suffix(".toml") {
                Some(stem) => self.unique_contract_stem(stem),
                None => self.contract_by_name(reference),
            };
        }
        let normalized = review::relative(reference).ok()?;
        let path = self.reference_path(&normalized)?;
        let name = match path.strip_prefix("product/contracts/") {
            Some(name) => name,
            None if path == normalized => path,
            None => return None,
        };
        self.contract_at(name.strip_suffix(".toml").unwrap_or(name))
    }

    fn contract_by_name(&self, name: &str) -> Option<NodeIndex> {
        self.contract_ids
            .get(name)
            .copied()
            .or_else(|| self.unique_contract_stem(name))
    }

    fn ambiguous_contract_stem(&self, name: &str) -> bool {
        !name.contains(['/', '\\'])
            && self
                .contract_stems
                .get(name.strip_suffix(".toml").unwrap_or(name))
                == Some(&None)
    }

    fn unique_contract_stem(&self, stem: &str) -> Option<NodeIndex> {
        self.contract_stems.get(stem).copied().flatten()
    }

    fn contract_at(&self, relative_stem: &str) -> Option<NodeIndex> {
        self.document_at(&format!("product/contracts/{relative_stem}.toml"))
    }

    fn compile(ctx: &QueryContext, watch: &mut Watch) -> Result<Self> {
        let mut budget = ResponseBudget::for_graph();
        let mut fingerprints = BTreeMap::new();
        let mut roots = None;
        let mut manifest = None;
        let mut product = None;
        let mut stacks = Vec::new();
        let mut declarations = bindings::Declarations::default();
        // Watch scope inputs before resolving bindings, including parents of
        // missing files so a newly created manifest also invalidates the graph.
        for (root, path, key) in [
            (Some(&ctx.stack), REGISTRY, REGISTRY),
            (ctx.app.as_ref(), "hachi.toml", "hachi.toml"),
            (
                ctx.app.as_ref(),
                "product/product.toml",
                "product/product.toml",
            ),
            (Some(&ctx.stack), "stack.toml", "stack/stack.toml"),
            (ctx.app.as_ref(), "stack.toml", "stack.toml"),
        ] {
            let Some(root) = root else { continue };
            if let Some(text) = watch.read(root, path)? {
                fingerprints.insert(key.to_owned(), Sha256::digest(&text).into());
                let Ok(doc) = toml::from_str::<toml::Value>(&text) else {
                    declarations.invalid_source = Some(key);
                    continue;
                };
                let doc = (doc, text);
                match path {
                    REGISTRY => roots = Some(doc),
                    "hachi.toml" => manifest = Some(doc),
                    "product/product.toml" => product = Some(doc),
                    _ => stacks.push(doc),
                }
            }
        }
        let repo = QueryRoot::open(&ctx.resolved.repo_root)?;
        if let Some(text) = watch.read(&repo, "contracts.lock.json")? {
            fingerprints.insert("contracts.lock.json".into(), Sha256::digest(text).into());
        }
        // Domain and layout inputs participate in the same stale-token check
        // as the contracts they qualify, including creation of a missing file.
        let mut feature_ids = None;
        let mut project_name = None;
        let mut pending_feature_scope = false;
        for path in [
            "product/features/feature-scope.toml",
            "config/project.toml",
            "config/developer.toml",
            "contracts.toml",
        ] {
            if let Some(root) = ctx.app.as_ref()
                && let Some(text) = watch.read(root, path)?
            {
                if path == "product/features/feature-scope.toml" {
                    let (ids, pending) = compile::feature_index(&text, &mut budget)?;
                    pending_feature_scope = pending;
                    feature_ids = Some(ids);
                } else if path == "config/project.toml" {
                    project_name = project_identity(&text, &mut budget)?.and_then(|p| p.name);
                }
                fingerprints.insert(path.into(), Sha256::digest(text).into());
            }
        }
        // An existing product scope always wins, including when malformed.
        let scope = if !fingerprints.contains_key("product/product.toml")
            && manifest
                .as_ref()
                .is_some_and(|(doc, _)| doc.get("targets").is_some())
        {
            load_scope_from(ctx, true, &mut budget, "hachi.toml")?
        } else {
            load_product_scope(ctx, true, &mut budget)?
        };
        let mut targets = scope.active_targets.clone();
        // Shared rules must be indexed before resolving local checklists.
        targets.sort_by(|a, b| (a != ARBITER, a).cmp(&(b != ARBITER, b)));
        let canonical = |path: &Path| fs::canonicalize(path).map_err(|e| HachiError::io(path, e));
        let repo = canonical(&ctx.resolved.repo_root)?;
        let stack = canonical(ctx.stack.path())?;
        let app = ctx
            .app
            .as_ref()
            .map(|root| canonical(root.path()))
            .transpose()?;
        let citation_roots = CitationRoots {
            app: app.as_deref().unwrap_or(&stack),
            stack: &stack,
        };
        let mut builder = Builder {
            arch: Self {
                graph: DiGraph::new(),
                index: BTreeMap::new(),
                scope,
                project_name,
                feature_ids,
                pending_feature_scope,
                snapshot_id: String::new(),
                contract_fingerprint: String::new(),
                invalid_contracts: declarations.invalid_source.is_some(),
                repo_dir: ctx.resolved.repo_root.to_string_lossy().into_owned(),
                app_prefix: repo_prefix(&ctx.resolved.repo_root, &ctx.resolved.app_root),
                stack_prefix: repo_prefix(&repo, &stack),
                registered_targets: BTreeSet::new(),
                inactive_roots: Vec::new(),
                rule_aliases: BTreeMap::new(),
                duplicate_rule_ids: BTreeMap::new(),
                filtered_documents: BTreeSet::new(),
                checklists: BTreeMap::new(),
                filtered_rows: BTreeSet::new(),
                contract_ids: BTreeMap::new(),
                declarations,
                contract_stems: BTreeMap::new(),
                contract_resources: OnceLock::new(),
                sections: sections::SectionIndex::default(),
                inherit_cycles: 0,
                warnings: Vec::new(),
            },
            budget,
            warnings: Warnings::new(),
            references: Vec::new(),
            comment_refs: Vec::new(),
            fingerprints,
            checklist_rules: BTreeMap::new(),
        };
        for t in &targets {
            builder.node(GraphNode::new(Kind::Target, t, ""))?;
        }
        if let Some(registry) = roots
            .as_ref()
            .and_then(|(doc, _)| doc.get("targets"))
            .and_then(toml::Value::as_table)
        {
            for (target, row) in registry {
                check_cancelled()?;
                if valid_target_identifier(target)
                    && !aliases_arbiter(target)
                    && row.is_table()
                    && row
                        .get("status")
                        .is_none_or(|s| matches!(s.as_str(), Some("active" | "later")))
                {
                    builder
                        .budget
                        .insert(&mut builder.arch.registered_targets, target.clone())?;
                    builder.ownership(builder.target(target), target, row)?;
                }
            }
        }
        let arbiter = builder.target(ARBITER).unwrap();
        for t in &targets {
            check_cancelled()?;
            let owner = builder.target(t).unwrap();
            if t != ARBITER {
                builder.edge(arbiter, owner, Relation::AppliesTo, Declared)?;
            }
            builder.owns(owner, format!("{t}/"), String::new(), Inferred)?;
            for (root, base) in [
                (Some(&ctx.stack), t.clone()),
                (ctx.app.as_ref(), format!("product/overrides/{t}")),
            ] {
                let Some(root) = root else { continue };
                for (folder, kind) in [
                    ("design-rules", Kind::Rule),
                    ("folder-structures", Kind::FolderStructure),
                    ("code-structures", Kind::Template),
                    ("comment-structures", Kind::Template),
                ] {
                    builder.scan(watch, root, &format!("{base}/{folder}"), t, kind)?;
                }
            }
            if let Some(app) = &ctx.app {
                builder.scan(
                    watch,
                    app,
                    &format!("product/overrides/{t}/{CHECKLIST}"),
                    t,
                    Kind::Rule,
                )?;
            }
            builder.scan(
                watch,
                &ctx.stack,
                &format!("{t}/{CHECKLIST}"),
                t,
                Kind::ChecklistRow,
            )?;
            let path = format!("product/compliance/{t}.md");
            if let Some(app) = &ctx.app
                && let Some(text) = watch.read(app, &path)?
            {
                builder.fingerprint(&path, &text)?;
                builder.rows(t, &path, &text)?;
            }
        }
        if let Some(app) = &ctx.app {
            builder.scan(watch, app, "product/contracts", ARBITER, Kind::Contract)?;
            for (id, &i) in &builder.arch.contract_ids {
                if let Some(other) = builder.arch.unique_contract_stem(id)
                    && i != other
                {
                    builder.warnings.push(&mut builder.budget, format!(
                        "ambiguous contract '{id}': declared ID in {} takes precedence over filename {}",
                        builder.arch.graph[i].path, builder.arch.graph[other].path
                    ))?;
                }
            }
        }
        for (source, doc) in [("hachi.toml", manifest), ("product/product.toml", product)] {
            if let Some((doc, text)) = doc {
                builder.target_roots(&doc)?;
                builder.declarations(&doc, &text, source)?;
            }
        }
        if let Some((doc, text)) = roots {
            builder.declarations(&doc, &text, REGISTRY)?;
        }
        for (doc, text) in stacks {
            builder.declarations(&doc, &text, "stack.toml")?;
        }
        // Infer ownership before connecting document reads to contracts.
        builder.infer_contract_owners()?;
        let mut digest = Sha256::new();
        builder.connect(ctx, watch, &citation_roots, &mut digest)?;
        let mut arch = builder.arch;
        arch.sections.finalize();
        arch.warnings = std::mem::take(&mut arch.scope.warnings);
        arch.warnings.extend(builder.warnings.list);
        digest.update([0]);
        for t in targets {
            digest.update(t.as_bytes());
            digest.update([0]);
        }
        digest.update([0]);
        // Bind the conductor to the same sorted inputs as this snapshot, independently
        // of ranking, edge serialization, and which results fit a caller's byte budget.
        let mut inputs = Sha256::new();
        for (path, hash) in builder.fingerprints {
            inputs.update(path.as_bytes());
            inputs.update([0]);
            inputs.update(hash);
            digest.update(path.as_bytes());
            digest.update([0]);
            digest.update(hash);
        }
        digest.update([0]);
        arch.contract_fingerprint = format!("{:x}", inputs.finalize());
        // Sorted targets and document scans give stable node indices and edge order.
        // Include parallel edges, diagnostic self-edges and ownership payloads.
        for edge in arch.graph.edge_references() {
            let record = (edge.source().index(), edge.target().index(), edge.weight());
            serde_json::to_writer(&mut digest, &record).expect("serializable graph edge");
        }
        serde_json::to_writer(&mut digest, &arch.warnings).expect("serializable graph warnings");
        arch.snapshot_id = format!("{:x}", digest.finalize());
        Ok(arch)
    }
}

impl Builder {
    fn target(&self, name: &str) -> Option<NodeIndex> {
        self.arch.index.get(&key(Kind::Target, name, "")).copied()
    }

    fn node(&mut self, mut node: GraphNode) -> Result<NodeIndex> {
        let id = key(node.kind, &node.target, &node.path);
        if let Some(&existing) = self.arch.index.get(&id) {
            return Ok(existing);
        }
        node.search = format!(
            "{} {} {} {} {}",
            rel_below(&node.path, &node.target),
            node.id,
            node.category,
            node.layer,
            node.summary
        )
        .to_lowercase();
        self.budget
            .charge(std::mem::size_of::<GraphNode>() + id.len())?;
        self.budget.charge_all([
            &*node.target,
            &node.path,
            &node.category,
            &node.layer,
            &node.id,
            &node.summary,
            &node.search,
        ])?;
        self.budget
            .charge_all(node.binds.iter().map(String::as_str))?;
        let idx = self.arch.graph.add_node(node);
        self.arch.index.insert(id, idx);
        Ok(idx)
    }

    fn edge(
        &mut self,
        from: NodeIndex,
        to: NodeIndex,
        relation: Relation,
        provenance: EdgeProvenance,
    ) -> Result<()> {
        self.budget.charge(std::mem::size_of::<GraphEdge>() + 16)?;
        self.arch.graph.add_edge(
            from,
            to,
            GraphEdge {
                relation,
                provenance,
            },
        );
        Ok(())
    }

    fn owns(
        &mut self,
        owner: NodeIndex,
        root: String,
        layer: String,
        provenance: EdgeProvenance,
    ) -> Result<()> {
        self.budget.charge(root.len() + layer.len())?;
        self.edge(owner, owner, Relation::OwnsPath { root, layer }, provenance)
    }

    fn ownership(
        &mut self,
        owner: Option<NodeIndex>,
        target: &str,
        row: &toml::Value,
    ) -> Result<()> {
        let Some(roots) = row.get("roots") else {
            return Ok(());
        };
        for root in entries(roots).iter().filter_map(toml::Value::as_str) {
            let Ok(normal) = normalize_relative_input(root) else {
                self.warnings.push(
                    &mut self.budget,
                    format!("unresolved root for {target}: {root}"),
                )?;
                continue;
            };
            let mut prefix = path_components(&normal).join("/");
            if prefix.is_empty() {
                continue;
            }
            if normal.ends_with('/') {
                prefix.push('/');
            }
            let Some(owner) = owner else {
                self.budget
                    .charge(prefix.len() + std::mem::size_of::<String>())?;
                self.arch.inactive_roots.push(prefix);
                continue;
            };
            self.owns(owner, prefix.clone(), String::new(), Declared)?;
            let Some(prefix) = prefix.strip_suffix('/') else {
                continue;
            };
            // Registry roots and the product's module layers together identify
            // more specific prefixes than the target-wide default.
            for i in 0..self.arch.scope.modules.len() {
                let module = &self.arch.scope.modules[i];
                if module.target != target || dir::component_problem(&module.name).is_some() {
                    continue;
                }
                let base = match target {
                    "rust-backend" | "rust-sdk" | "rust-runtime" | "wasm-runtime" => {
                        format!("{prefix}/crates/{}", module.name)
                    }
                    "cpp-backend" | "cpp-sdk" | "cpp-runtime" | "c-backend" | "c-sdk"
                    | "c-runtime" | "goose-backend" | "goose-sdk" | "goose-runtime" => {
                        format!("{prefix}/modules/{}", module.name)
                    }
                    "typescript-sdk" => format!("{prefix}/src/modules/{}", module.name),
                    "kotlin-app" if prefix != "android/feature" => continue,
                    _ => format!("{prefix}/{}", module.name),
                };
                for layer in module.layers.clone() {
                    if dir::component_problem(&layer).is_some() {
                        continue;
                    }
                    let path = if target == "kotlin-app" {
                        base.clone()
                    } else {
                        format!("{base}/{layer}")
                    };
                    self.owns(owner, format!("{path}/"), layer, Derived)?;
                }
            }
        }
        Ok(())
    }

    fn target_roots(&mut self, doc: &toml::Value) -> Result<()> {
        let Some(rows) = doc.get("targets").and_then(toml::Value::as_table) else {
            return Ok(());
        };
        for (name, row) in rows {
            check_cancelled()?;
            let owner = self.target(name);
            if owner.is_none() && !self.arch.registered_targets.contains(name) {
                continue;
            }
            // Inactive roots still compete for ownership, but only active
            // targets can declare contract bindings.
            self.ownership(owner, name, row)?;
        }
        Ok(())
    }

    fn fingerprint(&mut self, path: &str, text: &str) -> Result<()> {
        self.budget.charge(path.len() + 32)?;
        self.fingerprints
            .insert(path.into(), Sha256::digest(text).into());
        Ok(())
    }

    fn scan(
        &mut self,
        watch: &mut Watch,
        root: &QueryRoot,
        folder: &str,
        target: &str,
        kind: Kind,
    ) -> Result<()> {
        let Some(dir) = watch.directory(root, folder)? else {
            return Ok(());
        };
        let mut paths = Vec::new();
        collect_files(
            &dir,
            folder,
            &mut self.budget,
            &mut paths,
            0,
            &|_| true,
            &mut |dir| watch.track_dir(dir),
        )?;
        for path in paths {
            check_cancelled()?;
            let row = kind == Kind::ChecklistRow;
            if (row && !path.ends_with(".md")) || (!row && !is_toml(&path)) {
                continue;
            }
            let text = match watch.read(root, &path) {
                Ok(Some(text)) => text,
                Ok(None) => continue,
                // The product audit reports unreadable overrides at their own paths.
                Err(HachiError::InvalidManifest(_) | HachiError::Io { .. })
                    if path.starts_with("product/overrides/") =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            };
            self.fingerprint(&path, &text)?;
            if row {
                self.rows(target, &path, &text)?;
                continue;
            }
            let parsed = match toml::from_str::<toml::Value>(&text) {
                Ok(parsed) => parsed,
                Err(err) => {
                    self.arch.invalid_contracts |= kind == Kind::Contract;
                    self.warnings.push(
                        &mut self.budget,
                        format!("ignoring {path}: {}", rule_parse_error(&text, &err)),
                    )?;
                    continue;
                }
            };
            self.document(kind, target, &path, &parsed, &text)?;
        }
        Ok(())
    }

    fn document(
        &mut self,
        kind: Kind,
        target: &str,
        path: &str,
        doc: &toml::Value,
        text: &str,
    ) -> Result<()> {
        let meta = doc.get("metadata").unwrap_or(doc);
        // Overrides with an explicit rule ID also govern checklist rows.
        let is_override = path.starts_with("product/overrides/");
        let override_rule = is_override
            && matches!(kind, Kind::Template | Kind::FolderStructure)
            && doc
                .get("metadata")
                .is_some_and(|m| !field(m, "rule_id").is_empty());
        let template_rule = override_rule && kind == Kind::Template;
        let kind = if override_rule { Kind::Rule } else { kind };
        let mut node = GraphNode::new(kind, target, path);
        node.category = field(meta, "category").into();
        node.layer = field(meta, "layer").into();
        let stem = file_stem_string(path);
        node.id = stem.clone();
        let mut rule_key = ChecklistKey::FileStem;
        if kind == Kind::Rule {
            let (explicit, id) = effective_rule_id_from_toml(doc, &stem);
            if !explicit.is_empty() {
                rule_key = ChecklistKey::ExplicitId;
            }
            node.id = id;
        }
        if kind == Kind::Rule || kind == Kind::FolderStructure && is_override {
            let binds =
                RuleBindings::for_listing(target, doc, path, &mut self.budget, &mut self.warnings)?;
            let active = self
                .arch
                .scope
                .active_targets
                .iter()
                .map(String::as_str)
                .collect();
            if !binds.applies(&active) {
                if kind == Kind::Rule {
                    self.index_checklist_rule(target, path, &node.id, rule_key, None)?;
                }
                return self
                    .budget
                    .insert(&mut self.arch.filtered_documents, path.into());
            }
            node.binds = binds
                .active_targets(&active)
                .into_iter()
                .map(str::to_owned)
                .collect();
        }
        if kind == Kind::Rule {
            // Template lookup and rule governance share the override's scope.
            if template_rule {
                self.node(GraphNode {
                    kind: Kind::Template,
                    ..node.clone()
                })?;
            }
            let rule = doc.get("rule").unwrap_or(doc);
            node.summary = compact(
                [
                    field(rule, "summary"),
                    field(meta, "summary"),
                    field(rule, "description"),
                    field(meta, "description"),
                    field(rule, "name"),
                    &node.id,
                ]
                .into_iter()
                .find(|s| !s.is_empty())
                .unwrap_or(&stem),
            );
            if node.category.is_empty() {
                node.category = path.rsplit('/').nth(1).unwrap_or_default().into();
            }
        }
        let mut declared_id = None;
        if kind == Kind::Contract {
            declared_id = [doc.get("contract"), Some(doc), Some(meta)]
                .into_iter()
                .flatten()
                .map(|row| field(row, "id"))
                .find(|s| !s.is_empty());
            if let Some(id) = declared_id {
                node.id = id.into();
            }
            node.summary = compact(field(doc, "description"));
            node.category = doc
                .as_table()
                .into_iter()
                .flat_map(|t| t.values())
                .filter_map(toml::Value::as_table)
                .flat_map(|t| t.keys())
                .take(32)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
        }
        let cites = matches!(kind, Kind::Rule | Kind::Template | Kind::FolderStructure);
        if cites {
            // The document's citations share one copy of its original path.
            self.budget.charge(path.len())?;
        }
        // Stack rules are scanned first. Keep a shadowed override addressable
        // by its own path without ranking or binding the rule twice.
        if kind == Kind::Rule
            && let Some(stack_path) = path.strip_prefix("product/overrides/")
            && let Some(&i) = self.arch.index.get(&key(kind, target, stack_path))
            && self.arch.graph[i].id == node.id
            && self.arch.graph[i].binds == node.binds
        {
            let extra =
                format!(" {} {} {}", node.category, node.layer, node.summary).to_lowercase();
            self.budget.charge(path.len() + extra.len())?;
            self.arch.graph[i].search.push_str(&extra);
            self.arch.rule_aliases.insert(path.into(), i);
            self.index_checklist_rule(target, path, &node.id, rule_key, Some(i))?;
            return self.citations(i, &Arc::from(path), doc, true);
        }
        let idx = self.node(node)?;
        if kind == Kind::Rule {
            let rid = self.arch.graph[idx].id.clone();
            self.arch.sections.index_rule(idx, target, path, &rid, doc);
        }
        if cites {
            self.citations(idx, &Arc::from(path), doc, true)?;
        }
        if kind == Kind::Rule {
            let id = self.arch.graph[idx].id.clone();
            self.index_checklist_rule(target, path, &id, rule_key, Some(idx))?;
            let rule = &self.arch.graph[idx];
            let applies = if target != ARBITER {
                vec![self.target(target).unwrap()]
            } else {
                self.arch
                    .scope
                    .active_targets
                    .iter()
                    .filter(|t| rule.binds.is_empty() || rule.binds.contains(t))
                    .filter_map(|t| self.target(t))
                    .collect()
            };
            for owner in applies {
                self.edge(idx, owner, Relation::AppliesTo, Declared)?;
            }
        } else if kind == Kind::Contract {
            self.budget.charge(stem.len())?;
            self.arch
                .contract_stems
                .entry(stem)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(idx));
            if let Some(id) = declared_id {
                if let Some(&first) = self.arch.contract_ids.get(id) {
                    self.arch.invalid_contracts = true;
                    self.budget
                        .insert(&mut self.arch.declarations.duplicates, id.to_owned())?;
                    self.warnings.push(
                        &mut self.budget,
                        format!(
                            "ambiguous contract ID '{id}' in {path}: using {}",
                            self.arch.graph[first].path
                        ),
                    )?;
                } else {
                    self.budget.charge(id.len())?;
                    self.arch.contract_ids.insert(id.into(), idx);
                }
            }
            self.contract(idx, path, doc, text)?;
        }
        Ok(())
    }

    fn cite(
        &mut self,
        from: NodeIndex,
        source: &Arc<str>,
        kind: CitationKind,
        reference: &str,
    ) -> Result<()> {
        self.budget
            .charge(reference.len() + std::mem::size_of::<Citation>())?;
        self.references.push(Citation {
            from,
            source: source.clone(),
            kind,
            reference: reference.into(),
        });
        Ok(())
    }

    fn citations(
        &mut self,
        idx: NodeIndex,
        source: &Arc<str>,
        value: &toml::Value,
        top_level: bool,
    ) -> Result<()> {
        match value {
            toml::Value::Table(table) => {
                for (name, child) in table {
                    if top_level
                        && name == "data"
                        && let Some(entries) = child.as_table()
                    {
                        for (key, value) in entries {
                            if key.starts_with("required_") {
                                continue;
                            }
                            if let Some(path) = value.as_str().filter(|s| !s.trim().is_empty()) {
                                self.cite(idx, source, CitationKind::Data, path)?;
                            } else {
                                self.unresolved(
                                    idx,
                                    source,
                                    Relation::MustRead,
                                    &format!("[data] {key}"),
                                )?;
                            }
                        }
                        continue;
                    }
                    let kind = match name.as_str() {
                        "inherit_from" => CitationKind::InheritFrom,
                        "must_read" => CitationKind::MustRead,
                        "comment_structure_ref"
                            if rel_below(source, "product/overrides")
                                .split_once('/')
                                .is_some_and(|(_, path)| path.starts_with("code-structures/")) =>
                        {
                            self.comment_ref(idx, source, child, table.get("elements"))?;
                            continue;
                        }
                        _ => {
                            if name == "sections"
                                && let Some(items) = child.as_array()
                            {
                                self.includes(idx, source, items)?;
                            }
                            self.citations(idx, source, child, false)?;
                            continue;
                        }
                    };
                    for entry in string_entries(name, child) {
                        match entry {
                            Ok(path) => self.cite(idx, source, kind, path)?,
                            Err(location) => {
                                self.unresolved(idx, source, kind.relation(), &location)?
                            }
                        }
                    }
                }
            }
            toml::Value::Array(items) => {
                for item in items {
                    self.citations(idx, source, item, false)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn infer_contract_owners(&mut self) -> Result<()> {
        for idx in self.arch.graph.node_indices() {
            if self.arch.graph[idx].kind != Kind::Contract
                || self
                    .arch
                    .graph
                    .edges_directed(idx, petgraph::Incoming)
                    .next()
                    .is_some()
            {
                continue;
            }
            let owner = self
                .arch
                .scope
                .active_targets
                .iter()
                .find(|t| self.arch.graph[idx].id.starts_with(&format!("{t}-")));
            let owner = self.target(owner.map_or(ARBITER, String::as_str)).unwrap();
            self.edge(owner, idx, Relation::Produces, Inferred)?;
        }
        Ok(())
    }

    fn index_checklist_rule(
        &mut self,
        target: &str,
        path: &str,
        id: &str,
        key: ChecklistKey,
        rule: Option<NodeIndex>,
    ) -> Result<()> {
        let rules = self.checklist_rules.entry(target.to_owned()).or_default();
        // Explicit IDs are unique per target, including shadowed and inactive
        // overrides. A filename-derived ID does not count as a declaration.
        if key == ChecklistKey::ExplicitId && rules.get(id).is_some_and(|r| r.key == key) {
            self.budget.charge(target.len() + id.len())?;
            self.arch
                .duplicate_rule_ids
                .entry(target.to_owned())
                .or_default()
                .insert(id.to_owned());
        }
        let local = rel_below(rel_below(path, "product/overrides"), target);
        let folders = local
            .strip_prefix("design-rules/")
            .and_then(|path| path.rsplit_once('/'))
            .into_iter()
            .flat_map(|(dirs, _)| dirs.split('/'))
            .map(|dir| (dir, ChecklistKey::Folder));
        for (name, key) in std::iter::once((id, key)).chain(folders) {
            self.budget
                .charge(name.len() + std::mem::size_of::<ChecklistRules>())?;
            let entry = rules
                .entry(name.to_owned())
                .or_insert_with(|| ChecklistRules {
                    key,
                    members: BTreeSet::new(),
                });
            if key < entry.key {
                entry.key = key;
                entry.members.clear();
            }
            if key == entry.key
                && let Some(i) = rule
            {
                entry.members.insert(i);
            }
        }
        Ok(())
    }

    // Prefer explicit IDs to folder names and use the local target to break ties.
    fn checklist_match(&self, target: &str, id: &str) -> Option<&ChecklistRules> {
        [target, ARBITER]
            .into_iter()
            .filter_map(|t| self.checklist_rules.get(t)?.get(id))
            .min_by_key(|entry| entry.key)
    }

    fn govern_row(&mut self, row: NodeIndex) -> Result<()> {
        let dest = &self.arch.graph[row];
        let Some(entry) = self.checklist_match(&dest.target, &dest.id) else {
            return Ok(());
        };
        let folder = entry.key == ChecklistKey::Folder;
        let members: Vec<_> = entry.members.iter().copied().collect();
        self.arch.graph[row].folder_check = folder;
        for j in members {
            let rule = &self.arch.graph[j];
            let dest = &self.arch.graph[row];
            let shared = rule.target != dest.target;
            if shared && !rule.binds.is_empty() && !rule.binds.contains(&dest.target) {
                continue;
            }
            // A group check has its own heading and does not describe any one member.
            if !folder {
                let category = rule.category.clone();
                if !shared && rule.summary == rule.id && !dest.summary.is_empty() {
                    let summary = dest.summary.clone();
                    self.budget.charge(summary.len())?;
                    self.arch.graph[j].summary = summary;
                }
                self.budget.charge(category.len())?;
                self.arch.graph[row].category = category;
            }
            self.edge(j, row, Relation::Governs, Derived)?;
        }
        if self.arch.governing_rules(row).next().is_none() {
            self.budget.charge(std::mem::size_of::<NodeIndex>())?;
            self.arch.filtered_rows.insert(row);
        }
        Ok(())
    }

    fn rows(&mut self, target: &str, path: &str, body: &str) -> Result<()> {
        let mut rows = Vec::new();
        let mut fence = None;
        let mut checklist_table = None;
        let mut heading = "";
        for (i, line) in body.lines().enumerate() {
            if in_markdown_code(&mut fence, line) {
                checklist_table = None;
                continue;
            }
            let line = line.trim();
            if line.starts_with('#') {
                heading = line.trim_start_matches('#').trim();
            }
            let (id, summary) = if let Some(row) = line.strip_prefix('|') {
                let mut cells = markdown_cells(row);
                let first = cells.next().unwrap_or_default();
                // Only the first row of a table can identify a checklist.
                let Some(checklist) = checklist_table else {
                    let header = first.trim_matches(['`', '*', ' ']);
                    checklist_table = Some(
                        ["rule id", "id", "rule"]
                            .iter()
                            .any(|h| header.eq_ignore_ascii_case(h)),
                    );
                    continue;
                };
                if !checklist || is_markdown_separator_row(line) {
                    continue;
                }
                (
                    compliance_id(first, |id| self.checklist_match(target, id).is_some()),
                    cells.next().unwrap_or_default().replace("\\|", "|"),
                )
            } else {
                checklist_table = None;
                let Some(item) = line
                    .strip_prefix("- [ ] ")
                    .or_else(|| line.strip_prefix("- [x] "))
                else {
                    continue;
                };
                (String::new(), item.to_owned())
            };
            if id.is_empty() && summary.is_empty() {
                continue;
            }
            let mut node =
                GraphNode::new(Kind::ChecklistRow, target, &format!("{path}#L{}", i + 1));
            node.id = id;
            node.summary = compact(&summary);
            node.category = compact(heading);
            let row = self.node(node)?;
            self.govern_row(row)?;
            rows.push(row);
        }
        self.budget.charge(
            path.len()
                + std::mem::size_of::<Checklist>()
                + rows.len() * std::mem::size_of::<NodeIndex>(),
        )?;
        let owner = self.target(target).unwrap();
        self.arch
            .checklists
            .insert(path.into(), Checklist { owner, rows });
        Ok(())
    }

    fn unresolved(
        &mut self,
        from: NodeIndex,
        path: &str,
        relation: Relation,
        reference: &str,
    ) -> Result<()> {
        self.warnings.push(
            &mut self.budget,
            format!("unresolved {relation:?} in {path}: {reference}"),
        )?;
        // Keep the diagnostic on the source. It is never a traversable edge.
        self.edge(from, from, relation, Unresolved)
    }

    // Includes may name any file within the resolved roots, even without a node.
    fn existence_root<'a>(
        &self,
        ctx: &'a QueryContext,
        path: &str,
        kind: CitationKind,
    ) -> Option<&'a QueryRoot> {
        let (target, rest) = path.split_once('/').unwrap_or((path, ""));
        if is_app_path(path) {
            return ctx.app.as_ref().filter(|_| match kind {
                CitationKind::Data => !review::is_contract(path),
                CitationKind::Include => true,
                CitationKind::MustRead => is_toml(rest) && !path.starts_with("product/contracts/"),
                CitationKind::InheritFrom => false,
            });
        }
        (matches!(kind, CitationKind::Include)
            || self.target(target).is_none()
                && self.arch.registered_targets.contains(target)
                && is_toml(rest))
        .then_some(&ctx.stack)
    }

    fn connect(
        &mut self,
        ctx: &QueryContext,
        watch: &mut Watch,
        roots: &CitationRoots,
        digest: &mut Sha256,
    ) -> Result<()> {
        // Some citations resolve without an edge. Record each outcome in document
        // order using only graph-relative paths, even for repeated references.
        let mut record = |outcome: &str, path: &str| {
            serde_json::to_writer(&mut *digest, &(outcome, path)).expect("serializable citation");
        };
        for Citation {
            from,
            source,
            kind,
            reference,
        } in std::mem::take(&mut self.references)
        {
            check_cancelled()?;
            let relation = kind.relation();
            let Some(path) = resolve_path(roots, &source, &reference, kind) else {
                record("unresolved", "");
                self.unresolved(from, &source, relation, &reference)?;
                continue;
            };
            if self.arch.filtered_documents.contains(&path) {
                record("filtered", &path);
                continue;
            }
            // Root-anchored product overrides are optional until the app supplies them.
            if matches!(kind, CitationKind::MustRead | CitationKind::InheritFrom)
                && crate::pin::strip_config_prefix(&reference)
                    .is_some_and(|p| p.starts_with("product/overrides/"))
                && path.starts_with("product/overrides/")
                && is_toml(&path)
                && !self.fingerprints.contains_key(&path)
            {
                record("optional", &path);
                continue;
            }
            let dest = self.arch.document_at(&path).filter(|&i| {
                let document = self.arch.graph[i].kind;
                match kind {
                    CitationKind::InheritFrom => {
                        matches!(document, Kind::Rule | Kind::FolderStructure)
                    }
                    CitationKind::MustRead | CitationKind::Include => true,
                    CitationKind::Data => document == Kind::Contract,
                }
            });
            if let Some(to) = dest {
                record("declared", &path);
                self.edge(from, to, relation, Declared)?;
            } else if let Some(root) = self.existence_root(ctx, &path, kind)
                && watch.is_file(root, &path)?
            {
                record("present", &path);
            } else {
                record("unresolved", &path);
                self.unresolved(from, &source, relation, &reference)?;
            }
        }
        self.connect_comments(ctx, watch, roots)?;
        let mut rules = BTreeMap::<_, Vec<_>>::new();
        for i in self.arch.graph.node_indices() {
            let n = &self.arch.graph[i];
            if n.kind == Kind::Rule {
                for name in [&n.id, &n.category] {
                    if !name.is_empty() {
                        self.budget.charge(n.target.len() + name.len() + 16)?;
                        rules
                            .entry((n.target.clone(), name.clone()))
                            .or_default()
                            .push(i);
                    }
                }
            }
        }
        for i in self.arch.graph.node_indices() {
            check_cancelled()?;
            let n = &self.arch.graph[i];
            if n.kind != Kind::Template {
                continue;
            }
            let name = if n.category.is_empty() {
                &n.id
            } else {
                &n.category
            };
            let Some(matched) = rules.get(&(n.target.clone(), name.clone())) else {
                continue;
            };
            let mut prev = None;
            for &j in matched {
                if prev == Some(j) {
                    continue;
                }
                prev = Some(j);
                let rule = &self.arch.graph[j];
                let dest = &self.arch.graph[i];
                if !rule.shares_scope_with(dest)
                    || (!rule.layer.is_empty()
                        && !dest.layer.is_empty()
                        && rule.layer != dest.layer)
                {
                    continue;
                }
                self.edge(j, i, Relation::Governs, Derived)?;
            }
        }
        let inheritance = EdgeFiltered::from_fn(&self.arch.graph, |edge| {
            edge.weight().relation == Relation::InheritsFrom
                && edge.weight().provenance != Unresolved
        });
        for component in kosaraju_scc(&inheritance) {
            if component.len() == 1
                && !self
                    .arch
                    .graph
                    .edges_connecting(component[0], component[0])
                    .any(|edge| {
                        edge.weight().relation == Relation::InheritsFrom
                            && edge.weight().provenance != Unresolved
                    })
            {
                continue;
            }
            let mut paths = component
                .iter()
                .map(|i| self.arch.graph[*i].path.as_str())
                .collect::<Vec<_>>();
            paths.sort();
            self.arch.inherit_cycles += 1;
            self.warnings.push(
                &mut self.budget,
                format!("inherit_from cycle: {}", paths.join(", ")),
            )?;
        }
        Ok(())
    }
}

fn is_app_path(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    path.starts_with("product") || path.starts_with("config")
}

// Keep the physical roots so a citation may leave and re-enter
// configuration. Only the normalized destination is mapped into the graph.
struct CitationRoots<'a> {
    app: &'a Path,
    stack: &'a Path,
}

impl CitationRoots<'_> {
    fn anchored(&self, tail: &str) -> Option<String> {
        // A second separator after the anchor makes the remainder rooted.
        if tail.starts_with(std::path::is_separator) {
            return None;
        }
        // Select the physical layer before resolving parent components.
        if is_app_path(tail) {
            self.resolve(self.app.to_path_buf(), tail)
        } else {
            let local = tail
                .strip_prefix("stack")
                .and_then(|rest| rest.strip_prefix(std::path::is_separator))
                .unwrap_or(tail);
            self.resolve(self.stack.to_path_buf(), local)
        }
    }

    fn relative(&self, source: &str, reference: &str) -> Option<String> {
        let root = if source.starts_with("product/overrides/") {
            self.app
        } else {
            self.stack
        };
        self.resolve(root.join(source.rsplit_once('/')?.0), reference)
    }

    fn resolve(&self, base: PathBuf, reference: &str) -> Option<String> {
        let path = normalize_citation(base, reference)?;
        // Application documents can only come from the app, and target documents
        // only from the stack. Neither prefix is a graph path component.
        if let Ok(local) = path.strip_prefix(self.app)
            && is_app_path(local)
        {
            return graph_path(local);
        }
        let local = path.strip_prefix(self.stack).ok()?;
        if is_app_path(local) {
            return None;
        }
        graph_path(local)
    }
}

fn graph_path(path: &Path) -> Option<String> {
    Some(path.to_str()?.replace(std::path::MAIN_SEPARATOR, "/"))
}

fn resolve_path(
    roots: &CitationRoots,
    source: &str,
    reference: &str,
    kind: CitationKind,
) -> Option<String> {
    if reference.starts_with(['/', '\\'])
        || matches!(kind, CitationKind::MustRead | CitationKind::InheritFrom)
            && !reference.ends_with(".toml")
    {
        return None;
    }
    // Match the checker's literal anchor before interpreting native path separators.
    let resolved = match crate::pin::strip_config_prefix(reference) {
        Some(tail) => roots.anchored(tail),
        None => roots.relative(source, reference),
    };
    if matches!(kind, CitationKind::Data) {
        return resolved.filter(|path| path.starts_with("product/"));
    }
    resolved
}

fn normalize_citation(mut path: PathBuf, tail: &str) -> Option<PathBuf> {
    for part in tail.split(std::path::is_separator) {
        if part.is_empty() || part == "." {
            continue;
        } else if part == ".." {
            if !path.pop() {
                return None;
            }
        } else if dir::component_problem(part).is_some() {
            return None;
        } else {
            path.push(part);
        }
    }
    Some(path)
}

fn is_content_dir(part: &str) -> bool {
    matches!(
        part,
        "design-rules" | "folder-structures" | "code-structures" | "comment-structures"
    )
}

#[cfg(test)]
#[path = "graph/tests.rs"]
mod tests;
