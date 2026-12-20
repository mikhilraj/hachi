use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::cache::resolve_stack;
use crate::casefold::case_fold;
use crate::dir::{self, Dir, EntryKind};
use crate::error::{HachiError, Result};
use crate::gates::{GateOutput, run_named_gate};
use crate::pin::{
    ResolutionMode, ResolvedStack, discover_repo_root, is_init_artifact, read_text_capped,
    redact_repo_url, stack_version_in_md, toml_error_position,
};

#[path = "graph.rs"]
pub mod graph;
pub use graph::{TaskPackFilter, expand_sections, task_pack};

const ARBITER: &str = "_cross_target";

/// Per-file safety cap (2 MiB) when reading TOML/markdown files in query tools.
const MAX_QUERY_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Combined cap (8 MiB) on the text one tool call gathers: every file content, name, summary,
/// identifier and diagnostic read or built for its result, and every directory entry name and
/// deduplication key held while gathering it, charged as it is gathered (a directory entry as it
/// is listed, a key before it is stored and before any filter drops what it belongs to). Each
/// file is already capped at `MAX_QUERY_FILE_BYTES`; this bounds what several files, listings,
/// keys and warnings add up to.
pub const MAX_QUERY_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;

/// Deepest directory nesting `list_files` traverses before it refuses the listing.
const MAX_QUERY_DIRECTORY_DEPTH: usize = 128;

/// Budget charged per directory level for the relative path and traversal handle it retains.
const QUERY_DIRECTORY_TRAVERSAL_CHARGE: usize = 64;

fn has_fill(value: &str) -> bool {
    value.split('[').skip(1).any(|part| {
        part.split_once(']').is_some_and(|(marker, _)| {
            marker.trim().eq_ignore_ascii_case("fill")
                || marker.trim().eq_ignore_ascii_case("confirm")
        })
    })
}

// After an inline row's comma TOML attaches the comment to the *next*
// element (or the array). Read only the remainder of the answer's own line.
fn trailing_marker(item: &toml_edit::Item, text: &str) -> bool {
    // An array of tables ends at its last field. That field owns any
    // trailing comment, while each table owns its header suffix.
    if item.is_array_of_tables() {
        return false;
    }
    if let Some(table) = item.as_table() {
        return table
            .decor()
            .suffix()
            .and_then(|s| s.span())
            .is_some_and(|span| has_fill(&text[span]));
    }
    item.span().is_some_and(|span| {
        let tail = text[span.end..].trim_start_matches([' ', '\t', ',']);
        tail.starts_with('#') && has_fill(tail.lines().next().unwrap_or_default())
    })
}

fn unanswered_value(value: &str) -> bool {
    matches!(value.trim(), "" | "?" | "TBD" | "TODO") || has_fill(value)
}

fn standalone_marker(item: &toml_edit::Item, text: &str) -> bool {
    let Some(span) = item.span() else {
        return false;
    };
    if span.end > text.len() {
        return false;
    }
    let mut strings = Vec::new();
    string_spans(item, &mut strings);
    let mut offset = span.start;
    for line in text[span.clone()].split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') && has_fill(trimmed.lines().next().unwrap_or_default()) {
            let hash = offset + (line.len() - trimmed.len());
            if !strings.iter().any(|r| r.start <= hash && hash < r.end) {
                return true;
            }
        }
        offset += line.len();
    }
    false
}

fn string_spans(item: &toml_edit::Item, out: &mut Vec<std::ops::Range<usize>>) {
    if item.as_str().is_some() {
        if let Some(span) = item.span() {
            out.push(span);
        }
        return;
    }
    if item.is_array() || item.is_array_of_tables() {
        let mut i = 0;
        while let Some(child) = item.get(i) {
            string_spans(child, out);
            i += 1;
        }
    } else if let Some(table) = item.as_table_like() {
        for (_, child) in table.iter() {
            string_spans(child, out);
        }
    }
}

fn list_marker(list: &toml_edit::Item, text: &str) -> bool {
    trailing_marker(list, text)
        || list.is_array()
            && (list.span().is_some_and(|span| {
                let tail = text[span.start + 1..].trim_start_matches([' ', '\t']);
                tail.starts_with('#') && has_fill(tail.lines().next().unwrap_or_default())
            }) || standalone_marker(list, text))
}

fn marked(item: &toml_edit::Item, text: &str) -> bool {
    trailing_marker(item, text)
        || item.as_str().is_some_and(has_fill)
        || item.span().is_some_and(|span| has_fill(&text[span]))
        || item
            .as_table_like()
            .is_some_and(|t| t.iter().any(|(_, v)| marked(v, text)))
        || (item.is_array() || item.is_array_of_tables())
            && (0..).map_while(|i| item.get(i)).any(|v| marked(v, text))
}

// Product modules must include the inner layers their public surface needs.
// Shared capability crates and presentation-only host features have separate layouts.
fn valid_module_layers(target: &str, layers: &BTreeSet<&str>) -> bool {
    let public = match target {
        "rust-backend" | "rust-sdk" | "rust-runtime" | "wasm-runtime" | "cpp-backend"
        | "cpp-runtime" | "c-backend" | "c-runtime" | "goose-backend" | "goose-runtime" => {
            "presentation"
        }
        "kotlin-sdk" | "swift-sdk" | "typescript-sdk" | "cpp-sdk" | "c-sdk" | "goose-sdk" => "api",
        "kotlin-app" => return layers.len() == 1 && layers.contains("presentation"),
        _ => return true,
    };
    layers.contains("domain")
        && (!layers.contains(public) || layers.contains("application"))
        && layers.iter().all(|&layer| {
            matches!(layer, "domain" | "application" | "infrastructure") || layer == public
        })
}

/// Summary of one `[[modules]]` row from `product/product.toml`.
#[derive(Debug, Clone, Serialize)]
pub struct ModuleSummary {
    pub name: String,
    pub target: String,
    pub phase: String,
    // Keep the display spelling for project context without treating a
    // malformed explicit phase as a missing (legacy) phase during generation.
    #[serde(skip)]
    pub(crate) invalid_phase: bool,
    #[serde(skip)]
    pub(crate) invalid_features: bool,
    #[serde(skip)]
    pub(crate) invalid_layers: bool,
    #[serde(skip)]
    pub(crate) pending_identity: bool,
    pub layers: Vec<String>,
    pub exports: Option<bool>,
    pub features: Vec<String>,
    /// Stack role names the row fills (`permission-module`, `device-module`, `surface-module`).
    pub roles: Vec<String>,
}

/// Optional identity summary from `config/project.toml`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectIdentitySummary {
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub env_prefix: Option<String>,
    pub c_prefix: Option<String>,
}

/// Response payload for `hachi_project_context`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectContext {
    pub repo_root: String,
    pub resolution_mode: ResolutionMode,
    pub pinned_version: String,
    pub stack_version: Option<String>,
    pub repo_url: Option<String>,
    pub sha256: Option<String>,
    pub stack_root: String,
    pub active_targets: Vec<String>,
    pub reading_order: Vec<String>,
    pub modules: Vec<ModuleSummary>,
    pub identity: Option<ProjectIdentitySummary>,
    pub contracts: crate::contracts_artifact::ContractSummary,
    pub warnings: Vec<String>,
}

/// One rule entry returned by `hachi_list_rules`.
#[derive(Debug, Clone, Serialize)]
pub struct RuleSummary {
    pub target: String,
    pub source: String,
    pub rule_id: String,
    pub category: String,
    pub severity: String,
    pub version: String,
    pub name: String,
    pub path: String,
    pub binds_active_targets: Option<Vec<String>>,
    pub has_product_override: bool,
}

/// Response payload for `hachi_list_rules`.
#[derive(Debug, Clone, Serialize)]
pub struct RuleListResponse {
    pub pinned_version: String,
    pub active_targets: Vec<String>,
    pub filter_target: Option<String>,
    pub filter_category: Option<String>,
    /// The case-insensitive search string the listing was narrowed to, when one was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter_query: Option<String>,
    /// Number of rules matching every filter, before `offset` and `limit` are applied.
    pub total: usize,
    /// Number of rules in this page (`rules.len()`).
    pub returned: usize,
    /// Whether rules after this page match the same filters (the caller can page on with
    /// `offset + returned`).
    pub has_more: bool,
    pub rules: Vec<RuleSummary>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// What narrows and pages a `hachi_list_rules` listing.
///
/// `category` is the folder/category substring filter `list_rules` has always applied; `query` is
/// a case-insensitive substring searched across every listed field and the rule file's raw TOML
/// text; `offset` and `limit` page the matching rules.
#[derive(Debug, Clone, Default)]
pub struct RuleListFilter<'a> {
    pub category: Option<&'a str>,
    pub query: Option<&'a str>,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

/// The longest `query` a listing searches for, measured before case folding.
const MAX_RULE_QUERY_BYTES: usize = 1024;

fn nonblank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

/// The validated search and paging part of a [`RuleListFilter`].
struct RulePageQuery {
    needle: Option<String>,
    offset: usize,
    limit: Option<usize>,
}

impl RulePageQuery {
    fn from_filter(filter: &RuleListFilter<'_>) -> Result<Self> {
        let needle = nonblank(filter.query)
            .map(|query| {
                if query.len() > MAX_RULE_QUERY_BYTES {
                    return Err(HachiError::InvalidArgument(format!(
                        "query is longer than the {MAX_RULE_QUERY_BYTES}-byte search limit"
                    )));
                }
                Ok(case_fold(query))
            })
            .transpose()?;
        let offset = filter.offset.unwrap_or(0);
        if let Some(limit) = filter.limit
            && limit == 0
        {
            return Err(HachiError::InvalidArgument(
                "limit must be at least 1; omit it to return every matching rule".to_string(),
            ));
        }
        Ok(Self {
            needle,
            offset,
            limit: filter.limit,
        })
    }

    /// Whether `text`, matched case-insensitively, holds the query.
    fn matches(&self, text: &str) -> bool {
        match &self.needle {
            Some(needle) => case_fold(text).contains(needle),
            None => true,
        }
    }
}

/// Cross-target precedence note attached to `hachi_get_rule`.
#[derive(Debug, Clone, Serialize)]
pub struct CrossTargetPrecedenceNote {
    pub rule_id: String,
    pub path: String,
    pub name: String,
    pub category: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inner_scope_exclusions: Vec<String>,
}

/// Product override file content when present under `product/overrides/<target>/`.
#[derive(Debug, Clone, Serialize)]
pub struct OverrideDocument {
    pub path: String,
    pub content: String,
}

/// Response payload for `hachi_get_rule`.
#[derive(Debug, Clone, Serialize)]
pub struct RuleDetailResponse {
    pub pinned_version: String,
    pub target: String,
    pub source: String,
    pub rule_id: String,
    pub category: String,
    pub severity: String,
    pub path: String,
    pub content: String,
    pub precedence_note: String,
    pub binding_cross_target_rules: Vec<CrossTargetPrecedenceNote>,
    pub product_override: Option<OverrideDocument>,
}

/// One folder-structure document returned by `hachi_get_folder_structure`.
#[derive(Debug, Clone, Serialize)]
pub struct FolderStructureDoc {
    pub source: String,
    pub path: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub content: String,
    pub product_override: Option<OverrideDocument>,
}

/// Response payload for `hachi_get_folder_structure`.
#[derive(Debug, Clone, Serialize)]
pub struct FolderStructureResponse {
    pub pinned_version: String,
    pub target: String,
    pub category: Option<String>,
    pub available_files: Vec<String>,
    pub module_file_rules_l148: String,
    pub documents: Vec<FolderStructureDoc>,
}

/// Response payload for `hachi_get_template`.
#[derive(Debug, Clone, Serialize)]
pub struct TemplateResponse {
    pub pinned_version: String,
    pub target: String,
    pub source: Option<String>,
    pub requested_path: String,
    pub resolved_path: Option<String>,
    pub content: Option<String>,
    pub product_override: Option<OverrideDocument>,
    pub available_templates: Option<Vec<String>>,
}

/// One compliance prompt or product compliance document.
#[derive(Debug, Clone, Serialize)]
pub struct ComplianceDoc {
    pub source: String,
    pub path: String,
    pub content: String,
}

/// Response payload for `hachi_get_compliance_checklist`.
#[derive(Debug, Clone, Serialize)]
pub struct ComplianceChecklistResponse {
    pub pinned_version: String,
    pub target: String,
    /// The category filter the documents were narrowed to, when one was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter_category: Option<String>,
    /// The search string the documents were narrowed to, when one was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter_query: Option<String>,
    pub documents: Vec<ComplianceDoc>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// What narrows a `hachi_get_compliance_checklist` result.
///
/// `category` keeps only the markdown sections whose heading or text holds it; `query` keeps only
/// the markdown table rows that hold it (with their header and separator row). Both are
/// case-insensitive substrings; when neither is given the whole documents are returned.
#[derive(Debug, Clone, Default)]
pub struct ComplianceFilter<'a> {
    pub category: Option<&'a str>,
    pub query: Option<&'a str>,
}

/// Cap on internal graph indexing across all active targets of a repository.
/// Tool responses remain bounded by `MAX_QUERY_RESPONSE_BYTES` and `graph::MAX_BYTES`.
pub(crate) const MAX_GRAPH_INDEX_BYTES: u64 = 64 * 1024 * 1024;

/// The running size of what one tool call gathers, refused once it passes its limit.
struct ResponseBudget {
    used: u64,
    limit: u64,
}

impl ResponseBudget {
    fn new() -> Self {
        Self {
            used: 0,
            limit: MAX_QUERY_RESPONSE_BYTES,
        }
    }

    fn for_graph() -> Self {
        Self {
            used: 0,
            limit: MAX_GRAPH_INDEX_BYTES,
        }
    }

    /// Count `bytes` more toward the result.
    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.used = self
            .used
            .saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        if self.used > self.limit {
            if self.limit == MAX_GRAPH_INDEX_BYTES {
                return Err(HachiError::InvalidArgument(format!(
                    "the active target graph would exceed the {MAX_GRAPH_INDEX_BYTES}-byte index limit"
                )));
            }
            return Err(HachiError::InvalidArgument(format!(
                "the result would exceed the {}-byte limit for one tool call; narrow the request",
                self.limit
            )));
        }
        Ok(())
    }

    fn charge_all<'a>(&mut self, texts: impl IntoIterator<Item = &'a str>) -> Result<()> {
        texts
            .into_iter()
            .try_for_each(|text| self.charge(text.len()))
    }

    /// Charge `key` and store it in `set`, unless it is there already.
    fn insert(&mut self, set: &mut BTreeSet<String>, key: String) -> Result<()> {
        if !set.contains(&key) {
            self.charge(key.len())?;
            set.insert(key);
        }
        Ok(())
    }
}

/// A stack or consumer configuration root (`stack_root` / `app_root`) that query reads stay in.
///
/// The root directory is the one the stack resolution opened (from its parent and without
/// following a symlink) and held: for a cached pin the very `stack/` directory whose digest was
/// verified (see [`crate::cache::CacheLease`]), and for the application root the
/// config directory the pin itself was read through. Every read walks its
/// relative path one validated component at a time from that handle, and every listing enumerates
/// each directory through its own handle (see [`Dir`]), so a directory on the path that is
/// replaced by a symlink, or renamed, after the root was opened can never redirect a read or a
/// listing outside the root.
pub(crate) struct QueryRoot {
    dir: Dir,
}

impl QueryRoot {
    /// Open `root`, refusing a symlink at the root itself.
    pub(crate) fn open(root: &Path) -> Result<Self> {
        Ok(Self {
            dir: Dir::open(root)?,
        })
    }

    /// The root's path, for diagnostics.
    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The directory holding the entry `rel`, opened, and the entry's name in it; `Ok(None)` when
    /// `rel` names no entry below the root, or a directory on the way is missing or not a
    /// directory. A symlink on the way is refused.
    fn parent_of(&self, rel: &str) -> Result<Option<(Dir, String)>> {
        let normalized = normalize_relative_input(rel)?;
        let parts = path_components(&normalized);
        let Some((name, dirs)) = parts.split_last() else {
            return Ok(None);
        };
        Ok(self
            .dir
            .walk(dirs)?
            .map(|parent| (parent, (*name).to_string())))
    }

    /// The regular file at `rel` with its length; `Ok(None)` when nothing, or something other
    /// than a regular file, is there. A symlink anywhere on the path is refused.
    fn open_file(&self, rel: &str) -> Result<Option<(File, u64)>> {
        match self.parent_of(rel)? {
            Some((parent, name)) => parent.open_file(&name),
            None => Ok(None),
        }
    }

    /// The text of the regular file at `rel` (at most `MAX_QUERY_FILE_BYTES`), or `Ok(None)` when
    /// no regular file is there.
    pub(crate) fn read_optional(&self, rel: &str) -> Result<Option<String>> {
        let Some((file, len)) = self.open_file(rel)? else {
            return Ok(None);
        };
        read_text_capped(file, len, &self.path().join(rel), MAX_QUERY_FILE_BYTES).map(Some)
    }

    /// The text of the regular file at `rel`, which must exist.
    fn read(&self, rel: &str) -> Result<String> {
        self.read_optional(rel)?.ok_or_else(|| {
            HachiError::NotFound(format!(
                "no regular file at '{rel}' under {}",
                self.path().display()
            ))
        })
    }

    /// Whether `rel` is a directory, with no symlink on its path.
    fn is_dir(&self, rel: &str) -> Result<bool> {
        let normalized = normalize_relative_input(rel)?;
        Ok(self.dir.walk(&path_components(&normalized))?.is_some())
    }

    /// Root-relative paths of the regular files below the directory `rel_dir`, in name order at
    /// every level; none when the directory is missing. Every name is charged to `budget` as it
    /// is gathered.
    fn list_files(&self, rel_dir: &str, budget: &mut ResponseBudget) -> Result<Vec<String>> {
        self.list_filtered(rel_dir, budget, &|_| true)
    }

    fn list_filtered(
        &self,
        rel_dir: &str,
        budget: &mut ResponseBudget,
        include: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<String>> {
        let normalized = normalize_relative_input(rel_dir)?;
        let parts = path_components(&normalized);
        let Some(dir) = self.dir.walk(&parts)? else {
            return Ok(Vec::new());
        };
        let mut files = Vec::new();
        collect_files(
            &dir,
            &parts.join("/"),
            budget,
            &mut files,
            0,
            include,
            &mut |_| Ok(()),
        )?;
        Ok(files)
    }
}

/// The components of a validated relative path, without empty and `.` components.
fn path_components(normalized: &str) -> Vec<&str> {
    normalized
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect()
}

/// [`QueryRoot::list_files`] for an optional root.
fn list_files_in(
    root: Option<&QueryRoot>,
    rel_dir: &str,
    budget: &mut ResponseBudget,
) -> Result<Vec<String>> {
    match root {
        Some(root) => root.list_files(rel_dir, budget),
        None => Ok(Vec::new()),
    }
}

/// Collect the root-relative paths of the regular files below the opened directory `dir` (whose
/// own root-relative path is `rel_dir`), charging each to `budget` as it is gathered.
///
/// Every directory is listed through its own handle, in name order, and every entry name is
/// charged to `budget` as the listing reads it, before any is skipped, so a huge directory is
/// refused while it is read. Symlinks, special files, `.DS_Store`, `__pycache__`, and names a
/// query cannot name are skipped: names that are not UTF-8, and names that are not exactly one
/// path component (see [`dir::component_problem`]), such as a Unix file named `a\b`, which a
/// query path would read as the nested `a/b`.
fn collect_files(
    dir: &Dir,
    rel_dir: &str,
    budget: &mut ResponseBudget,
    out: &mut Vec<String>,
    depth: usize,
    include: &dyn Fn(&str) -> bool,
    visit_dir: &mut dyn FnMut(&Dir) -> Result<()>,
) -> Result<()> {
    crate::proc::check_cancelled()?;
    visit_dir(dir)?;
    if depth > MAX_QUERY_DIRECTORY_DEPTH {
        return Err(HachiError::InvalidArgument(format!(
            "directory nesting exceeds the {MAX_QUERY_DIRECTORY_DEPTH}-level limit under this query root"
        )));
    }
    if !rel_dir.is_empty() {
        budget.charge(
            rel_dir
                .len()
                .saturating_add(QUERY_DIRECTORY_TRAVERSAL_CHARGE),
        )?;
    }
    let in_overrides = rel_dir.starts_with("product/overrides/");
    let mut names: Vec<String> = Vec::new();
    dir.for_each_entry(&mut |name| {
        budget.charge(name.len())?;
        if let Ok(name) = name.into_string()
            && name != ".DS_Store"
            && name != "__pycache__"
            && !(in_overrides && is_init_artifact(&name))
            && dir::component_problem(&name).is_none()
        {
            names.push(name);
        }
        Ok(())
    })?;
    names.sort();
    for name in names {
        let rel = if rel_dir.is_empty() {
            name.clone()
        } else {
            format!("{rel_dir}/{name}")
        };
        if !include(&rel) {
            continue;
        }
        match dir.kind(&name)? {
            Some(EntryKind::Dir) => {
                if let Some(sub) = dir.open_dir(&name)? {
                    collect_files(&sub, &rel, budget, out, depth + 1, include, visit_dir)?;
                }
            }
            Some(EntryKind::File) => {
                budget.charge(rel.len())?;
                out.push(rel);
            }
            Some(EntryKind::Symlink | EntryKind::Other) | None => {}
        }
    }
    Ok(())
}

/// `rel` below the directory `dir` (with `dir/` removed).
fn rel_below<'a>(rel: &'a str, dir: &str) -> &'a str {
    rel.strip_prefix(dir)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(rel)
}

fn is_toml(rel: &str) -> bool {
    Path::new(rel).extension().and_then(|e| e.to_str()) == Some("toml")
}

/// Validate a caller-supplied relative path string before prefixing any subdirectory.
///
/// `/` and `\` both separate components; empty and `.` components name nothing and are dropped
/// (see [`path_components`]). Every other component is validated on its own, before anything is
/// joined to it, to be exactly one ordinary file name (see [`dir::component_problem`]): a `..`,
/// and an interior drive prefix (`a/C:b`, `a/C:\Windows\win.ini`) or alternate data stream
/// (`a/file.toml:stream`), which a native join on Windows would let leave the root, are refused.
/// The path keeps its exact spelling, surrounding whitespace included: trimming would silently
/// turn `normal ` into its sibling `normal`.
fn normalize_relative_input(rel: &str) -> Result<String> {
    if rel.contains('\0') {
        return Err(HachiError::PathEscape("path contains NUL byte".to_string()));
    }
    let normalized = rel.replace('\\', "/");
    if normalized.starts_with('/') || Path::new(&normalized).is_absolute() {
        return Err(HachiError::PathEscape(format!(
            "absolute path is not allowed: '{rel}'"
        )));
    }
    for component in normalized.split('/') {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." {
            return Err(HachiError::PathEscape(format!(
                "path traversal is not allowed: '{rel}'"
            )));
        }
        if let Some(problem) = dir::component_problem(component) {
            return Err(HachiError::PathEscape(format!(
                "path component '{component}' of '{rel}' is {problem}"
            )));
        }
    }
    Ok(normalized)
}

/// Validate that a relative path stays strictly inside `root` with zero traversal or symlink escapes.
///
/// Always pass `stack_root` or `app_root` as `root` (never a potentially-symlinked child folder).
pub fn safe_join_under(root: &Path, rel: &str) -> Result<PathBuf> {
    let normalized_rel = normalize_relative_input(rel)?;
    let rel_path = Path::new(&normalized_rel);

    let root_meta = fs::symlink_metadata(root).map_err(|e| HachiError::io(root, e))?;
    if root_meta.file_type().is_symlink() {
        return Err(HachiError::PathEscape(format!(
            "symlink refused at root '{}'",
            root.display()
        )));
    }
    let canonical_root = fs::canonicalize(root).map_err(|e| HachiError::io(root, e))?;
    let mut current = canonical_root.clone();
    let mut missing_hit = false;

    let normal_segments: Vec<&std::ffi::OsStr> = rel_path
        .components()
        .filter_map(|c| match c {
            Component::Normal(seg) => Some(seg),
            _ => None,
        })
        .collect();

    for (idx, segment) in normal_segments.iter().enumerate() {
        current.push(segment);
        if missing_hit {
            continue;
        }
        let has_more = idx + 1 < normal_segments.len();
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(HachiError::PathEscape(format!(
                        "symlink refused in path '{rel}'"
                    )));
                }
                if has_more && !meta.is_dir() {
                    // Any further segment below a non-directory cannot exist.
                    missing_hit = true;
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                missing_hit = true;
            }
            Err(err) => return Err(HachiError::io(&current, err)),
        }
    }

    if !missing_hit && fs::symlink_metadata(&current).is_ok() {
        let canonical = fs::canonicalize(&current).map_err(|e| HachiError::io(&current, e))?;
        if !canonical.starts_with(&canonical_root) {
            return Err(HachiError::PathEscape(format!(
                "resolved path '{}' leaves root '{}'",
                canonical.display(),
                canonical_root.display()
            )));
        }
        Ok(canonical)
    } else {
        Ok(current)
    }
}

fn resolve_repo_and_stack(repo_path: &Path, offline: bool) -> Result<ResolvedStack> {
    crate::proc::check_cancelled()?;
    if !repo_path.exists() {
        return Err(HachiError::NotFound(format!(
            "repo_path '{}' does not exist",
            repo_path.display()
        )));
    }
    let repo_root = discover_repo_root(repo_path)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    crate::proc::check_cancelled()?;
    Ok(resolved)
}

/// The resolved stack of a query with its two roots opened.
struct QueryContext {
    resolved: ResolvedStack,
    stack: QueryRoot,
    app: Option<QueryRoot>,
}

fn open_query(repo_path: &Path, offline: bool) -> Result<QueryContext> {
    if let Some(example) = library_example(repo_path)? {
        return query_context(example);
    }
    query_context(resolve_repo_and_stack(repo_path, offline)?)
}

/// The worked example is a consumer directory within a stack checkout. Open both
/// from the same handle, without following links below the checkout.
fn library_example(path: &Path) -> Result<Option<ResolvedStack>> {
    use std::sync::Arc;
    let Some(example_name) = path.file_name().and_then(|s| s.to_str()) else {
        return Ok(None);
    };
    let Some(examples_dir) = path.parent() else {
        return Ok(None);
    };
    if examples_dir.file_name().and_then(|s| s.to_str()) != Some("examples")
        || dir::component_problem(example_name).is_some()
    {
        return Ok(None);
    }
    let Some(root) = examples_dir.parent() else {
        return Ok(None);
    };
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let stack_root = fs::canonicalize(root).map_err(|e| HachiError::io(root, e))?;
    let stack = Dir::open(&stack_root)?;
    if stack.open_dir(ARBITER)?.is_none() {
        return Ok(None);
    }
    let Some(app) = stack.walk(&["examples", example_name])? else {
        return Ok(None);
    };
    let Some(product) = app.open_dir("product")? else {
        return Ok(None);
    };
    if app.kind(crate::pin::CONFIG_DIR_NAME)?.is_some()
        || app.kind(crate::pin::LEGACY_CONFIG_DIR_NAME)?.is_some()
        || !product.is_file("product.toml")?
    {
        return Ok(None);
    }
    Ok(Some(ResolvedStack {
        repo_root: app.path().to_owned(),
        app_root: app.path().to_owned(),
        stack_root,
        mode: ResolutionMode::LocalOverride,
        version: crate::pin::stack_version_in_dir(&stack).unwrap_or_else(|| "local".to_owned()),
        repo_url: None,
        sha256: None,
        cache_version_dir: None,
        cache_lease: None,
        app_dir: Some(Arc::new(app)),
        stack_dir: Arc::new(stack),
    }))
}

fn query_context(resolved: ResolvedStack) -> Result<QueryContext> {
    // Both roots are the directories the resolution opened and checked: a cached pin's very
    // `stack/` directory its digest was verified on (while the resolution keeps the entry's shared
    // lock), and the config directory the pin was read through.
    let stack = QueryRoot {
        dir: resolved.stack_dir.try_clone()?,
    };
    let app = match &resolved.app_dir {
        Some(app) => Some(QueryRoot {
            dir: app.try_clone()?,
        }),
        None => None,
    };
    Ok(QueryContext {
        resolved,
        stack,
        app,
    })
}

/// A second spelling can open the arbiter directory on a case-insensitive file system
/// while being treated as a local target, whose rules do not require active bindings.
fn aliases_arbiter(id: &str) -> bool {
    id != ARBITER && case_fold(id) == ARBITER
}

/// What the target registry declared (see [`load_registry_targets`]).
struct RegistryTargets {
    /// Target IDs registered as active (always including `_cross_target`).
    registered: BTreeSet<String>,
    /// Target IDs whose registry row was present but malformed, so they registered as
    /// nothing: kept so an error about such a target can point at its registry entry.
    malformed: BTreeSet<String>,
    /// The registry file was there but could not be read or parsed (or held no `[targets]`
    /// table), so no target it names could register.
    unreadable: bool,
}

/// Load active registry target IDs from `_cross_target/folder-structures/repo.toml [targets]`,
/// charging each to `budget` before it is kept.
///
/// A registry that cannot be read or parsed falls back to `_cross_target` alone, but says so in
/// `warnings`: without that, a malformed registry would make every product target look
/// unregistered.
fn load_registry_targets(
    stack: &QueryRoot,
    budget: &mut ResponseBudget,
    warnings: &mut Warnings,
) -> Result<RegistryTargets> {
    let mut registered = BTreeSet::new();
    budget.insert(&mut registered, ARBITER.to_string())?;
    let mut malformed = BTreeSet::new();
    let rel = format!("{ARBITER}/folder-structures/repo.toml");
    let text = match stack.read_optional(&rel) {
        Ok(Some(text)) => text,
        Ok(None) => {
            return Ok(RegistryTargets {
                registered,
                malformed,
                unreadable: false,
            });
        }
        Err(err) => {
            warnings.push(
                budget,
                format!("failed to read {rel}: {err}; treating only '{ARBITER}' as registered"),
            )?;
            return Ok(RegistryTargets {
                registered,
                malformed,
                unreadable: true,
            });
        }
    };
    let parsed: toml::Value = match toml::from_str(&text) {
        Ok(parsed) => parsed,
        Err(err) => {
            warnings.push(
                budget,
                format!(
                    "failed to parse {rel}{}: TOML syntax error; treating only '{ARBITER}' as registered",
                    toml_error_position(&text, &err)
                ),
            )?;
            return Ok(RegistryTargets {
                registered,
                malformed,
                unreadable: true,
            });
        }
    };
    let Some(tbl) = parsed.get("targets").and_then(|v| v.as_table()) else {
        warnings.push(
            budget,
            format!("{rel} has no [targets] table; treating only '{ARBITER}' as registered"),
        )?;
        return Ok(RegistryTargets {
            registered,
            malformed,
            unreadable: true,
        });
    };
    for (id, row) in tbl {
        if !valid_target_identifier(id) {
            warnings.push(
                budget,
                format!("ignoring invalid target identifier '{id}' in {rel} [targets]"),
            )?;
            continue;
        }
        if aliases_arbiter(id) {
            warnings.push(
                budget,
                format!(
                    "ignoring target '{id}' in {rel} [targets]: conflicts with the reserved target '{ARBITER}'"
                ),
            )?;
            continue;
        }
        // A row is a table (`[targets.<id>]`) whose `status` is the string `"active"` or
        // `"later"`. Anything else in its place -- a bare `graphics = false` under
        // `[targets]`, a `status = false`, another type, or an unknown string -- names no
        // registered target: defaulting it to active would silently serve a target the
        // registry never declared active, so it is ignored and said so. A table with no
        // `status` at all keeps the long-standing default and counts as active.
        let Some(row) = row.as_table() else {
            warnings.push(
                budget,
                format!(
                    "ignoring malformed target '{id}' in {rel} [targets]: expected a table such as [targets.{id}], found a TOML {}; treating it as not registered",
                    row.type_str()
                ),
            )?;
            budget.insert(&mut malformed, id.clone())?;
            continue;
        };
        let (active, malformed_row) = match row.get("status") {
            None => (true, false),
            Some(toml::Value::String(status)) if status == "active" => (true, false),
            Some(toml::Value::String(status)) if status == "later" => (false, false),
            Some(toml::Value::String(_)) => {
                warnings.push(
                    budget,
                    format!(
                        "ignoring target '{id}' in {rel} [targets.{id}]: unknown `status` string, expected \"active\" or \"later\"; treating it as not registered"
                    ),
                )?;
                (false, true)
            }
            Some(status) => {
                warnings.push(
                    budget,
                    format!(
                        "ignoring target '{id}' in {rel} [targets.{id}]: `status` is a TOML {}, not the string \"active\" or \"later\"; treating it as not registered",
                        status.type_str()
                    ),
                )?;
                (false, true)
            }
        };
        if malformed_row {
            budget.insert(&mut malformed, id.clone())?;
        }
        if active {
            budget.insert(&mut registered, id.clone())?;
        }
    }
    Ok(RegistryTargets {
        registered,
        malformed,
        unreadable: false,
    })
}

/// What `product/product.toml` scopes a query to.
struct ProductScope {
    config_name: &'static str,
    active_targets: Vec<String>,
    /// Every valid ID `product/product.toml [targets] active` named, registered or not: kept
    /// so an error about a listed-but-inactive target can say it is already listed.
    listed_targets: BTreeSet<String>,
    /// Listed targets kept inactive by a malformed registry row (see
    /// [`RegistryTargets::malformed`]).
    malformed_registry_targets: BTreeSet<String>,
    /// The target registry could not be read or parsed (see
    /// [`RegistryTargets::unreadable`]).
    registry_unreadable: bool,
    /// Filled only when asked for (see [`load_product_scope`]).
    modules: Vec<ModuleSummary>,
    inactive_modules: Vec<(String, String)>,
    /// A `[[modules]]` row was not a table or had a non-string target.
    invalid_modules: bool,
    pending_targets: bool,
    warnings: Vec<String>,
}

/// Diagnostics gathered for one result: each distinct one once, charged as it is added.
struct Warnings {
    seen: HashSet<String>,
    list: Vec<String>,
}

impl Warnings {
    fn new() -> Self {
        Self {
            seen: HashSet::new(),
            list: Vec::new(),
        }
    }

    fn push(&mut self, budget: &mut ResponseBudget, warning: String) -> Result<()> {
        if self.seen.contains(&warning) {
            return Ok(());
        }
        // Held twice: as a deduplication key and in the list.
        budget.charge(warning.len().saturating_mul(2))?;
        self.seen.insert(warning.clone());
        self.list.push(warning);
        Ok(())
    }
}

/// The active targets of `product/product.toml [targets] active` (always led by `_cross_target`),
/// its `[[modules]]` rows when `with_modules`, and the warnings met on the way, all charged to
/// `budget` as they are gathered. A repeated warning is reported once.
fn load_product_scope(
    ctx: &QueryContext,
    with_modules: bool,
    budget: &mut ResponseBudget,
) -> Result<ProductScope> {
    load_scope_from(ctx, with_modules, budget, "product/product.toml")
}

fn load_scope_from(
    ctx: &QueryContext,
    with_modules: bool,
    budget: &mut ResponseBudget,
    product_rel: &str,
) -> Result<ProductScope> {
    let mut warnings = Warnings::new();
    let RegistryTargets {
        registered,
        malformed: malformed_registry_targets,
        unreadable: registry_unreadable,
    } = load_registry_targets(&ctx.stack, budget, &mut warnings)?;
    let mut listed_targets: BTreeSet<String> = BTreeSet::new();
    let mut active_set: Vec<String> = vec![ARBITER.to_string()];
    let mut seen: BTreeSet<String> = BTreeSet::new();
    budget.insert(&mut seen, ARBITER.to_string())?;
    budget.charge(ARBITER.len())?;
    let mut modules = Vec::new();
    let mut invalid_modules = false;
    let mut inactive_modules = Vec::new();

    let shown = ctx.app.as_ref().map_or_else(
        || ctx.resolved.app_root.join(product_rel),
        |app| app.path().join(product_rel),
    );
    // No product file could be read, so no target is known to be listed: the registry
    // details below only matter for a target the product file did list.
    let config_name = if ctx
        .resolved
        .app_root
        .ends_with(crate::pin::LEGACY_CONFIG_DIR_NAME)
    {
        crate::pin::LEGACY_CONFIG_DIR_NAME
    } else {
        crate::pin::CONFIG_DIR_NAME
    };
    let unscoped = |warnings: Warnings, active_targets: Vec<String>| ProductScope {
        config_name,
        active_targets,
        listed_targets: BTreeSet::new(),
        malformed_registry_targets: BTreeSet::new(),
        registry_unreadable: false,
        modules: Vec::new(),
        inactive_modules: Vec::new(),
        invalid_modules: false,
        pending_targets: false,
        warnings: warnings.list,
    };
    let text = match ctx.app.as_ref().map(|app| app.read_optional(product_rel)) {
        Some(Ok(Some(text))) => text,
        None | Some(Ok(None)) => {
            warnings.push(
                budget,
                format!(
                    "{} not found; scoping to ['{ARBITER}'] only",
                    shown.display()
                ),
            )?;
            return Ok(unscoped(warnings, active_set));
        }
        Some(Err(err @ HachiError::PathEscape(_))) => {
            warnings.push(
                budget,
                format!("refused {product_rel} ({err}); scoping to ['{ARBITER}'] only"),
            )?;
            return Ok(unscoped(warnings, active_set));
        }
        Some(Err(err)) => {
            warnings.push(
                budget,
                format!(
                    "failed to read {}: {err}; scoping to ['{ARBITER}'] only",
                    shown.display()
                ),
            )?;
            return Ok(unscoped(warnings, active_set));
        }
    };

    let parsed: toml::Value = match toml::from_str(&text) {
        Ok(v) => v,
        // Only the position is reported: the parser's message can quote a source line, which
        // may hold a private value (see `toml_error_position`).
        Err(err) => {
            warnings.push(
                budget,
                format!(
                    "failed to parse {}{}: TOML syntax error; scoping to ['{ARBITER}'] only",
                    shown.display(),
                    toml_error_position(&text, &err)
                ),
            )?;
            return Ok(unscoped(warnings, active_set));
        }
    };
    let mut pending_targets = false;
    if let Some(arr) = parsed
        .get("targets")
        .and_then(|t| t.get("active"))
        .and_then(|v| v.as_array())
    {
        for item in arr {
            if let Some(raw) = item.as_str() {
                let s = raw.trim();
                if s.is_empty() || s.to_ascii_lowercase().contains("[fill]") {
                    warnings.push(
                        budget,
                        format!(
                            "{product_rel} [targets] active still contains a template placeholder"
                        ),
                    )?;
                    continue;
                }
                if !valid_target_identifier(s) {
                    warnings.push(
                        budget,
                        format!("ignoring invalid target identifier '{s}' in {product_rel} [targets] active"),
                    )?;
                    continue;
                }
                budget.insert(&mut listed_targets, s.to_string())?;
                if !registered.contains(s) {
                    warnings.push(
                        budget,
                        format!(
                            "ignoring unregistered target '{s}' in {product_rel} [targets] active"
                        ),
                    )?;
                    continue;
                }
                if !seen.contains(s) {
                    // Held twice: as a deduplication key and in the list.
                    budget.charge(s.len().saturating_mul(2))?;
                    seen.insert(s.to_string());
                    active_set.push(s.to_string());
                }
            } else {
                pending_targets = true;
                warnings.push(
                    budget,
                    format!("ignoring non-string entry in {product_rel} [targets] active"),
                )?;
            }
        }
    } else {
        warnings.push(
            budget,
            format!("{product_rel} is missing [targets] active array"),
        )?;
    }

    let syntax = with_modules
        .then(|| toml_edit::ImDocument::parse(text.as_str()))
        .transpose()
        .map_err(|_| HachiError::InvalidManifest(format!("invalid TOML in {product_rel}")))?;
    pending_targets |= syntax
        .as_ref()
        .and_then(|doc| doc.get("targets"))
        .is_some_and(|targets| {
            trailing_marker(targets, &text)
                || targets
                    .get("active")
                    .is_none_or(|v| !v.is_array() || marked(v, &text))
        });

    if let Some(syntax) = &syntax
        && let Some(modules_value) = parsed.get("modules")
        && let Some(mod_arr) = modules_value.as_array()
    {
        let modules_marker = syntax
            .get("modules")
            .is_some_and(|list| list_marker(list, &text));
        invalid_modules |= modules_marker && mod_arr.is_empty();
        for (index, item) in mod_arr.iter().enumerate() {
            let Some(tbl) = item.as_table() else {
                warnings.push(
                    budget,
                    format!("ignoring non-table module row in {product_rel} [[modules]]"),
                )?;
                invalid_modules = true;
                continue;
            };
            // Every row costs its record, and every list element its own string, besides the
            // bytes of its text: charged before they are stored, so rows and elements that are
            // empty (`[[modules]]` alone, `layers = ["", ...]`) are counted too.
            budget.charge(std::mem::size_of::<ModuleSummary>())?;
            let name = tbl
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            // Trimmed like every `[targets] active` entry, so `" graphics "` names the
            // active `graphics` instead of a target that matches nothing.
            let target = match tbl.get("target") {
                None => String::new(),
                Some(toml::Value::String(target)) => target.trim().to_string(),
                Some(_) => {
                    warnings.push(
                        budget,
                        format!("ignoring module '{name}' with non-string target in {product_rel} [[modules]]"),
                    )?;
                    invalid_modules = true;
                    continue;
                }
            };
            let phase = match tbl.get("phase") {
                Some(toml::Value::Integer(n)) => n.to_string(),
                Some(toml::Value::String(s)) => s.clone(),
                _ => String::new(),
            };
            budget.charge_all([name.as_str(), &target, &phase])?;
            let row = &syntax["modules"][index];
            let invalid_layers = row
                .get("layers")
                .is_some_and(|v| marked(v, &text) || list_marker(v, &text))
                || tbl.get("layers").is_none_or(|v| {
                    v.as_array().is_none_or(|layers| {
                        let mut seen = BTreeSet::new();
                        layers.is_empty()
                            || layers.iter().any(|layer| {
                                layer.as_str().is_none_or(|s| {
                                    unanswered_value(s) || s.trim() != s || !seen.insert(s)
                                })
                            })
                            || !valid_module_layers(&target, &seen)
                    })
                });
            let module = ModuleSummary {
                pending_identity: unanswered_value(&name)
                    || dir::component_problem(&name).is_some()
                    || !graph::compile::scaffold::valid_name(&name, &target, true)
                    || modules_marker
                    || trailing_marker(row, &text)
                    || ["name", "target"]
                        .iter()
                        .any(|k| row.get(*k).is_some_and(|v| marked(v, &text))),
                name,
                target,
                phase,
                invalid_phase: !matches!(
                    tbl.get("phase"),
                    None | Some(toml::Value::Integer(1 | 2))
                ) || row.get("phase").is_some_and(|v| marked(v, &text)),
                invalid_features: row.get("features").is_some_and(|v| marked(v, &text))
                    || tbl.get("features").is_some_and(|v| {
                        v.as_array().is_none_or(|ids| {
                            ids.is_empty()
                                || ids.iter().any(|id| {
                                    id.as_str()
                                        .is_none_or(|s| s.trim() != s || unanswered_value(s))
                                })
                        })
                    }),
                invalid_layers,
                layers: charged_strings(tbl, "layers", budget)?,
                exports: tbl.get("exports").and_then(|v| v.as_bool()),
                features: charged_strings(tbl, "features", budget)?,
                roles: charged_strings(tbl, "roles", budget)?,
            };
            // The result is scoped to the active targets; a module still naming an inactive one
            // is left out and said so, rather than reported as part of this project. A row with
            // no target names none (older product files), so it is kept.
            if !module.target.is_empty() && !seen.contains(&module.target) {
                warnings.push(
                    budget,
                    format!(
                        "ignoring module '{}' for inactive target '{}' in {product_rel} [[modules]]",
                        module.name, module.target
                    ),
                )?;
                inactive_modules.push((module.name, module.target));
                continue;
            }
            modules.push(module);
        }
    } else if with_modules && parsed.get("modules").is_some() {
        warnings.push(
            budget,
            format!("ignoring non-array modules table in {product_rel}"),
        )?;
        invalid_modules = true;
    }

    Ok(ProductScope {
        config_name,
        active_targets: active_set,
        listed_targets,
        malformed_registry_targets,
        registry_unreadable,
        modules,
        inactive_modules,
        invalid_modules,
        pending_targets,
        warnings: warnings.list,
    })
}

/// The strings of the array `key` of the TOML table `tbl` (other elements skipped), each charged
/// to `budget` before it is stored: its bytes and the `String` that holds them, so an empty one
/// is counted as well.
fn charged_strings(
    tbl: &toml::Table,
    key: &str,
    budget: &mut ResponseBudget,
) -> Result<Vec<String>> {
    let mut strings = Vec::new();
    for item in tbl
        .get(key)
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        if let Some(text) = item.as_str() {
            budget.charge(text.len().saturating_add(std::mem::size_of::<String>()))?;
            strings.push(text.to_string());
        }
    }
    Ok(strings)
}

fn load_project_identity(
    app: Option<&QueryRoot>,
    budget: &mut ResponseBudget,
) -> Result<Option<ProjectIdentitySummary>> {
    let Some(text) = app.and_then(|app| app.read_optional("config/project.toml").ok().flatten())
    else {
        return Ok(None);
    };
    project_identity(&text, budget)
}

fn project_identity(
    text: &str,
    budget: &mut ResponseBudget,
) -> Result<Option<ProjectIdentitySummary>> {
    let Ok(val) = toml::from_str::<toml::Value>(text) else {
        return Ok(None);
    };
    let Some(proj) = val.get("project").and_then(|p| p.as_table()) else {
        return Ok(None);
    };
    let get = |k: &str| {
        proj.get(k)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let identity = ProjectIdentitySummary {
        name: get("name"),
        display_name: get("display_name"),
        env_prefix: get("env_prefix"),
        c_prefix: get("c_prefix"),
    };
    budget.charge_all(
        [
            &identity.name,
            &identity.display_name,
            &identity.env_prefix,
            &identity.c_prefix,
        ]
        .into_iter()
        .flatten()
        .map(String::as_str),
    )?;
    Ok(Some(identity))
}

/// Target IDs name a single directory and may never contain a double dot.
fn valid_target_identifier(id: &str) -> bool {
    dir::component_problem(id).is_none() && !id.contains("..")
}

fn ensure_active_target(target: &str, scope: &ProductScope) -> Result<()> {
    let trimmed = target.trim();
    if !valid_target_identifier(trimmed) {
        return Err(HachiError::PathEscape(format!(
            "invalid target identifier '{target}'"
        )));
    }
    if scope.active_targets.iter().any(|t| t == trimmed) {
        Ok(())
    } else {
        Err(HachiError::InactiveTarget {
            target: trimmed.to_string(),
            active: scope.active_targets.join(", "),
            remediation: inactive_target_remediation(trimmed, scope),
        })
    }
}

/// What to change so the listed-but-inactive `target` becomes active. A target the product
/// file never listed gets the product activation list; one it already lists is inactive
/// because of its registry entry, so the registry is where the fix belongs.
fn inactive_target_remediation(target: &str, scope: &ProductScope) -> String {
    let config_name = scope.config_name;
    if aliases_arbiter(target) {
        return format!("use the reserved target's exact spelling '{ARBITER}'");
    }
    if !scope.listed_targets.contains(target) {
        return format!("edit {config_name}/product/product.toml [targets] active to enable it");
    }
    let registry = format!("{ARBITER}/folder-structures/repo.toml");
    if scope.malformed_registry_targets.contains(target) {
        format!(
            "it is already listed in {config_name}/product/product.toml [targets] active, but its registry entry in the stack's {registry} [targets.{target}] is malformed (expected a table with status = \"active\" or \"later\"); fix that registry entry"
        )
    } else if scope.registry_unreadable {
        format!(
            "it is already listed in {config_name}/product/product.toml [targets] active, but the stack's target registry {registry} could not be read or parsed, so no target it names could be activated; fix that registry file"
        )
    } else {
        format!(
            "it is already listed in {config_name}/product/product.toml [targets] active, but it is not registered as active in the stack's {registry} [targets.{target}]; fix that registry entry (status = \"active\")"
        )
    }
}

/// An excluded rule with no parsed targets has malformed bindings. For cross-target
/// rules with valid bindings, check reserved spellings and registry entries before
/// suggesting a product change.
fn inactive_rule_remediation(binds: &[String], scope: &ProductScope) -> String {
    let config_name = scope.config_name;
    if let Some(bind) = binds.iter().find(|bind| aliases_arbiter(bind)).or_else(|| {
        binds
            .iter()
            .find(|bind| scope.listed_targets.contains(*bind))
    }) {
        return format!(
            "the rule binds '{bind}': {}",
            inactive_target_remediation(bind, scope)
        );
    }
    if binds.is_empty() {
        MALFORMED_BINDS.to_string()
    } else {
        format!(
            "enable one of the targets the rule binds ({}) in {config_name}/product/product.toml [targets] active, or fix the rule's [metadata] binds",
            binds.join(", ")
        )
    }
}

/// The product override document at `app_root/product/overrides/<target>/<rel_under_target>`.
fn read_override(
    app: Option<&QueryRoot>,
    target: &str,
    rel_under_target: &str,
) -> Result<Option<OverrideDocument>> {
    let Some(app) = app else {
        return Ok(None);
    };
    let rel = format!("product/overrides/{target}/{rel_under_target}");
    Ok(app
        .read_optional(&rel)?
        .map(|content| OverrideDocument { path: rel, content }))
}

const MALFORMED_BINDS: &str = "malformed metadata.binds (metadata must be a table and binds, if present, must be a nonempty array of nonblank target names)";

/// Validate `metadata.binds` on every rule and override. Only cross-target rules use
/// a valid array to restrict which targets the rule applies to.
#[derive(Clone, Copy)]
enum RuleBindings<'a> {
    Unbound,
    Targets(&'a [toml::Value]),
    Malformed,
}

impl<'a> RuleBindings<'a> {
    fn read(target: &str, parsed: &'a toml::Value) -> Self {
        let Some(metadata) = parsed.get("metadata") else {
            return Self::Unbound;
        };
        let Some(metadata) = metadata.as_table() else {
            return Self::Malformed;
        };
        let Some(value) = metadata.get("binds") else {
            return Self::Unbound;
        };
        let Some(items) = value.as_array() else {
            return Self::Malformed;
        };
        if items.is_empty()
            || items
                .iter()
                .any(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
        {
            return Self::Malformed;
        }
        if target == ARBITER {
            Self::Targets(items)
        } else {
            Self::Unbound
        }
    }

    fn targets(self) -> impl Iterator<Item = &'a str> {
        let items = match self {
            Self::Targets(items) => items,
            Self::Unbound | Self::Malformed => &[],
        };
        items.iter().filter_map(toml::Value::as_str).map(str::trim)
    }

    fn applies(self, active_set: &BTreeSet<&str>) -> bool {
        matches!(self, Self::Unbound) || self.targets().any(|bind| active_set.contains(bind))
    }

    fn active_targets(self, active_set: &BTreeSet<&str>) -> BTreeSet<&'a str> {
        self.targets()
            .filter(|bind| active_set.contains(bind))
            .collect()
    }

    fn for_listing(
        target: &str,
        parsed: &'a toml::Value,
        path: &str,
        budget: &mut ResponseBudget,
        warnings: &mut Warnings,
    ) -> Result<Self> {
        let bindings = Self::read(target, parsed);
        if matches!(bindings, Self::Malformed) {
            warnings.push(budget, format!("ignoring {path} with {MALFORMED_BINDS}"))?;
        }
        Ok(bindings)
    }
}

/// Read a product override only when it applies to the currently active targets.
fn read_applicable_override(
    app: Option<&QueryRoot>,
    target: &str,
    rel_under_target: &str,
    active_set: &BTreeSet<&str>,
) -> Result<Option<OverrideDocument>> {
    let Some(doc) = read_override(app, target, rel_under_target)? else {
        return Ok(None);
    };
    let Ok(parsed) = toml::from_str::<toml::Value>(&doc.content) else {
        return Ok(None);
    };
    Ok(RuleBindings::read(target, &parsed)
        .applies(active_set)
        .then_some(doc))
}

enum ListingOverride {
    Absent,
    Unreadable,
    Applicable { parsed: toml::Value, text: String },
}

/// Inspect the applicable product override for `rel_under_target`.
///
/// Every regular file there counts, except an override with malformed `[metadata] binds` or
/// a `_cross_target` override binding no active target. If read permission is withheld, the
/// file exceeds the size cap, or its contents cannot be read or parsed, its bindings are
/// unknown and the file still counts. Any other failure to open it, such as an entry that kept being
/// replaced while it was opened, fails the listing instead of being reported as an override.
/// Reaching the file is checked as for every read: a symlink on its path, or the file itself
/// being one, is still refused, and a directory on its path that cannot be opened or searched
/// still fails the listing.
fn listing_override(
    app: Option<&QueryRoot>,
    target: &str,
    rel_under_target: &str,
    active_set: &BTreeSet<&str>,
) -> Result<ListingOverride> {
    let Some(app) = app else {
        return Ok(ListingOverride::Absent);
    };
    let rel = format!("product/overrides/{target}/{rel_under_target}");
    let Some((parent, name)) = app.parent_of(&rel)? else {
        return Ok(ListingOverride::Absent);
    };
    if !parent.is_file(&name)? {
        return Ok(ListingOverride::Absent);
    }
    let (file, len) = match parent.open_file(&name) {
        Ok(Some(found)) => found,
        // Replaced by something other than a regular file since it was found.
        Ok(None) => return Ok(ListingOverride::Absent),
        Err(err) => {
            unopened_override_applies(err)?;
            return Ok(ListingOverride::Unreadable);
        }
    };
    let Ok(text) = read_text_capped(file, len, &app.path().join(&rel), MAX_QUERY_FILE_BYTES) else {
        return Ok(ListingOverride::Unreadable);
    };
    let Ok(parsed) = toml::from_str::<toml::Value>(&text) else {
        return Ok(ListingOverride::Unreadable);
    };
    if RuleBindings::read(target, &parsed).applies(active_set) {
        Ok(ListingOverride::Applicable { parsed, text })
    } else {
        Ok(ListingOverride::Absent)
    }
}

/// Whether an override found as a regular file that then failed to open with
/// `err` counts as applying: only one whose read permission is withheld does. Any other failure
/// is no answer and is returned: an entry that kept being replaced while it was opened (its
/// bounded retries ran out), a failed open, or a symlink swapped in since the file was found.
fn unopened_override_applies(err: HachiError) -> Result<bool> {
    match err {
        HachiError::Io { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied => {
            Ok(true)
        }
        err => Err(err),
    }
}

fn file_stem_string(rel: &str) -> String {
    Path::new(rel)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

/// Whether a Check-15 override at the same relative path as a stack rule is shadowed for listing
/// and selection: both must apply to active targets with the same active `[metadata] binds`.
fn same_path_override_shadowed(
    target: &str,
    stack: &toml::Value,
    ov: &toml::Value,
    active_set: &BTreeSet<&str>,
) -> bool {
    let stack = RuleBindings::read(target, stack);
    let ov = RuleBindings::read(target, ov);
    stack.applies(active_set)
        && ov.applies(active_set)
        && stack.active_targets(active_set) == ov.active_targets(active_set)
}

fn effective_rule_id_from_toml(parsed: &toml::Value, stem: &str) -> (String, String) {
    let meta_id = parsed
        .get("metadata")
        .and_then(|m| m.get("rule_id"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
        .to_string();
    let effective = if !meta_id.is_empty() {
        meta_id.clone()
    } else {
        stem.to_string()
    };
    (meta_id, effective)
}

/// Tool 1: `hachi_project_context(repo_path)`
pub fn project_context(repo_path: &Path, offline: bool) -> Result<ProjectContext> {
    let ctx = open_query(repo_path, offline)?;
    let mut budget = ResponseBudget::new();
    let ProductScope {
        config_name,
        active_targets,
        modules,
        warnings,
        ..
    } = load_product_scope(&ctx, true, &mut budget)?;
    let identity = load_project_identity(ctx.app.as_ref(), &mut budget)?;
    let stack_version = ctx
        .stack
        .read_optional("STACK.md")
        .ok()
        .flatten()
        .and_then(|text| stack_version_in_md(&text));
    budget.charge_all(stack_version.as_deref())?;

    let mut reading_order = vec![
        format!("{config_name}/config/project.toml"),
        format!("{config_name}/product/product.toml"),
        format!("stack/{ARBITER}/ (arbiter — wins over every target it binds)"),
    ];
    for t in &active_targets {
        if t != ARBITER {
            reading_order.push(format!(
                "stack/{t}/ (active target rules, folder-structures, templates)"
            ));
        }
    }
    reading_order.push(format!(
        "{config_name}/product/overrides/ (product-specific overrides)"
    ));
    budget.charge_all(reading_order.iter().map(String::as_str))?;

    let resolved = ctx.resolved;
    let contracts = crate::contracts_artifact::summarize_repo_contracts(&resolved.repo_root)?;
    Ok(ProjectContext {
        repo_root: resolved.repo_root.display().to_string(),
        resolution_mode: resolved.mode,
        pinned_version: resolved.version.clone(),
        stack_version,
        repo_url: resolved.repo_url.as_deref().map(redact_repo_url),
        sha256: resolved.sha256,
        stack_root: resolved.stack_root.display().to_string(),
        active_targets,
        reading_order,
        modules,
        identity,
        contracts,
        warnings,
    })
}

/// Tool 2: `hachi_list_rules(repo_path, target?, category?, query?, offset?, limit?)`
pub fn list_rules(
    repo_path: &Path,
    target: Option<&str>,
    filter: &RuleListFilter<'_>,
    offline: bool,
) -> Result<RuleListResponse> {
    let page = RulePageQuery::from_filter(filter)?;
    let ctx = open_query(repo_path, offline)?;
    let mut budget = ResponseBudget::new();
    let scope = load_product_scope(&ctx, false, &mut budget)?;
    let active_targets = &scope.active_targets;

    let target_trimmed = target.map(str::trim);
    let targets_to_scan: Vec<String> = match target_trimmed {
        Some(t) => {
            ensure_active_target(t, &scope)?;
            vec![t.to_string()]
        }
        None => active_targets.clone(),
    };

    let cat_filter = nonblank(filter.category).map(case_fold);
    let active_set: BTreeSet<&str> = active_targets.iter().map(String::as_str).collect();
    let mut rules = Vec::new();
    let mut warnings = Warnings::new();
    let app = ctx.app.as_ref();

    for t in &targets_to_scan {
        // Map stack relative path -> effective rule_id so same-path overrides with distinct
        // Check-15 rule_ids remain queryable while identical rule_ids are deduplicated.
        let mut stack_rule_ids_by_rel: BTreeMap<String, String> = BTreeMap::new();

        for rel in ctx
            .stack
            .list_files(&format!("{t}/design-rules"), &mut budget)?
        {
            if !is_toml(&rel) {
                continue;
            }
            let rel_under_target = rel_below(&rel, t).to_string();
            let text = match ctx.stack.read(&rel) {
                Ok(text) => text,
                Err(err) => {
                    warnings.push(&mut budget, unreadable_rule_warning(&rel, &err.to_string()))?;
                    continue;
                }
            };
            let parsed = match toml::from_str::<toml::Value>(&text) {
                Ok(parsed) => parsed,
                Err(err) => {
                    warnings.push(&mut budget, malformed_rule_warning(&rel, &text, &err))?;
                    continue;
                }
            };
            let stem = file_stem_string(&rel);
            let (_, effective_id) = effective_rule_id_from_toml(&parsed, &stem);
            // Kept for every rule, the ones a filter drops below included.
            budget.charge(rel_under_target.len().saturating_add(effective_id.len()))?;
            let product = listing_override(app, t, &rel_under_target, &active_set)?;
            // Only search a second file as part of this summary if it will be deduplicated.
            let extra = match &product {
                ListingOverride::Applicable { parsed: ov, text }
                    if page.needle.is_some()
                        && effective_rule_id_from_toml(ov, &stem).1 == effective_id
                        && same_path_override_shadowed(t, &parsed, ov, &active_set) =>
                {
                    Some(text.as_str())
                }
                _ => None,
            };
            stack_rule_ids_by_rel.insert(rel_under_target.clone(), effective_id);
            if let Some(summary) = build_rule_summary(
                &parsed,
                RuleBindings::for_listing(t, &parsed, &rel, &mut budget, &mut warnings)?,
                &stem,
                t,
                "stack",
                &rel_under_target,
                &rel,
                &active_set,
                cat_filter.as_deref(),
                &page,
                &[&text, extra.unwrap_or_default()],
                !matches!(product, ListingOverride::Absent),
            ) {
                charge_rule_summary(&mut budget, &summary)?;
                rules.push(summary);
            }
        }

        // First-class support for Check-15 product override rules under
        // `.code-generation-config/product/overrides/<target>/design-rules/`.
        let override_target_dir = format!("product/overrides/{t}");
        for rel in list_files_in(
            app,
            &format!("{override_target_dir}/design-rules"),
            &mut budget,
        )? {
            let Some(app) = app else { break };
            if !is_toml(&rel) {
                continue;
            }
            let rel_under_target = rel_below(&rel, &override_target_dir).to_string();
            let text = match app.read(&rel) {
                Ok(text) => text,
                Err(err) => {
                    warnings.push(&mut budget, unreadable_rule_warning(&rel, &err.to_string()))?;
                    continue;
                }
            };
            let parsed = match toml::from_str::<toml::Value>(&text) {
                Ok(parsed) => parsed,
                Err(err) => {
                    warnings.push(&mut budget, malformed_rule_warning(&rel, &text, &err))?;
                    continue;
                }
            };
            let stem = file_stem_string(&rel);
            let (_, effective_id) = effective_rule_id_from_toml(&parsed, &stem);

            // Deduplicate only when the override shares the stack rule's `rule_id` and bindings at
            // the same path. Distinct rule_ids, or the same id with different `[metadata] binds`,
            // remain first-class queryable entries.
            if let Some(stack_id) = stack_rule_ids_by_rel.get(&rel_under_target)
                && stack_id == &effective_id
            {
                let stack_rel = format!("{t}/{rel_under_target}");
                if let Some(stack_text) = ctx.stack.read_optional(&stack_rel)?
                    && let Ok(stack_parsed) = toml::from_str::<toml::Value>(&stack_text)
                    && same_path_override_shadowed(t, &stack_parsed, &parsed, &active_set)
                {
                    continue;
                }
            }

            if let Some(summary) = build_rule_summary(
                &parsed,
                RuleBindings::for_listing(t, &parsed, &rel, &mut budget, &mut warnings)?,
                &stem,
                t,
                "product-override",
                &rel_under_target,
                &rel,
                &active_set,
                cat_filter.as_deref(),
                &page,
                &[&text],
                true,
            ) {
                charge_rule_summary(&mut budget, &summary)?;
                rules.push(summary);
            }
        }
    }

    // Listings are deterministic (stack then override files, in name order), so a page is a
    // stable slice of the matches: the total counts every match before the slice.
    let total = rules.len();
    let page_rules: Vec<RuleSummary> = rules
        .into_iter()
        .skip(page.offset)
        .take(page.limit.unwrap_or(usize::MAX))
        .collect();
    let returned = page_rules.len();
    let has_more = page.offset.saturating_add(returned) < total;
    warnings.list.extend(scope.warnings);
    Ok(RuleListResponse {
        pinned_version: ctx.resolved.version,
        active_targets: scope.active_targets,
        filter_target: target_trimmed.map(ToString::to_string),
        filter_category: nonblank(filter.category).map(str::to_owned),
        filter_query: nonblank(filter.query).map(str::to_owned),
        total,
        returned,
        has_more,
        rules: page_rules,
        warnings: warnings.list,
    })
}

/// The warning for a rule TOML file whose text could not be read while listing it.
fn unreadable_rule_warning(rel: &str, error: &str) -> String {
    format!("rule file '{rel}' could not be read and was skipped: {error}")
}

/// Both the source line and the parser message can contain private keys or values.
fn rule_parse_error(text: &str, error: &toml::de::Error) -> String {
    format!("TOML syntax error{}", toml_error_position(text, error))
}

/// The warning for a rule TOML file that is not valid TOML, naming where the parser stopped.
fn malformed_rule_warning(rel: &str, text: &str, error: &toml::de::Error) -> String {
    format!(
        "rule file '{rel}' is not valid TOML and was skipped: {}",
        rule_parse_error(text, error)
    )
}

fn charge_rule_summary(budget: &mut ResponseBudget, summary: &RuleSummary) -> Result<()> {
    budget.charge_all([
        summary.target.as_str(),
        &summary.rule_id,
        &summary.category,
        &summary.severity,
        &summary.version,
        &summary.name,
        &summary.path,
    ])?;
    budget.charge_all(
        summary
            .binds_active_targets
            .iter()
            .flatten()
            .map(String::as_str),
    )
}

#[allow(clippy::too_many_arguments)]
fn build_rule_summary(
    parsed: &toml::Value,
    bindings: RuleBindings<'_>,
    stem: &str,
    target: &str,
    source: &str,
    rel_under_target: &str,
    display_path: &str,
    active_set: &BTreeSet<&str>,
    cat_filter: Option<&str>,
    page: &RulePageQuery,
    contents: &[&str],
    has_product_override: bool,
) -> Option<RuleSummary> {
    let meta = parsed.get("metadata").and_then(|v| v.as_table());
    let (_, rule_id) = effective_rule_id_from_toml(parsed, stem);
    let meta_category = meta
        .and_then(|m| m.get("category"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let severity = meta
        .and_then(|m| m.get("severity"))
        .and_then(|v| v.as_str())
        .unwrap_or("error")
        .to_string();
    let version = meta
        .and_then(|m| m.get("version"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let name = parsed
        .get("rule")
        .and_then(|r| r.get("name"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            parsed
                .get("metadata")
                .and_then(|m| m.get("description"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or_default()
        .to_string();

    let binds_active_targets = if matches!(bindings, RuleBindings::Unbound) {
        None
    } else {
        let active_binds: Vec<String> = bindings
            .targets()
            .filter(|bind| active_set.contains(bind))
            .map(ToString::to_string)
            .collect();
        if active_binds.is_empty() {
            return None;
        }
        Some(active_binds)
    };

    if let Some(filter) = cat_filter
        && !case_fold(&meta_category).contains(filter)
        && !case_fold(rel_under_target).contains(filter)
    {
        return None;
    }

    // A search looks through every listed field and the file's raw TOML text, so a term a rule
    // only carries inside its specification (a key such as `event_id`, a description) matches.
    if page.needle.is_some()
        && ![
            rule_id.as_str(),
            name.as_str(),
            meta_category.as_str(),
            rel_under_target,
            display_path,
        ]
        .into_iter()
        .chain(contents.iter().copied())
        .any(|text| page.matches(text))
    {
        return None;
    }

    Some(RuleSummary {
        target: target.to_string(),
        source: source.to_string(),
        rule_id,
        category: meta_category,
        severity,
        version,
        name,
        path: display_path.to_string(),
        binds_active_targets,
        has_product_override,
    })
}

/// A rule file that `hachi_get_rule` may select; its content is read again only once chosen, so a
/// target's rules are never all held in memory at once.
struct RuleCandidate {
    source: &'static str,
    /// Path of the file under its query root (stack or app).
    read_rel: String,
    rel_under_target: String,
    rel_under_rules: String,
    display_path: String,
    stem: String,
    meta_id: String,
    /// Valid cross-target bindings for diagnostics. Empty for a malformed or unbound rule.
    binds: Vec<String>,
    active_applicable: bool,
}

impl RuleCandidate {
    /// Every string the candidate holds, charged to the response budget when it is gathered.
    fn texts(&self) -> [&str; 6] {
        [
            &self.read_rel,
            &self.rel_under_target,
            &self.rel_under_rules,
            &self.display_path,
            &self.stem,
            &self.meta_id,
        ]
    }

    /// Whether `parsed` (the chosen file as read again) still has the `[metadata] rule_id` the
    /// candidate was selected by. The stem comes from the path, so the effective ID is equal too.
    fn reads_as(&self, parsed: &toml::Value) -> bool {
        effective_rule_id_from_toml(parsed, &self.stem).0 == self.meta_id
    }

    /// The ID a listing and a lookup use: the file's `[metadata] rule_id`, or its stem.
    fn effective_id(&self) -> &str {
        if self.meta_id.is_empty() {
            &self.stem
        } else {
            &self.meta_id
        }
    }
}

/// How many times `hachi_get_rule` selects again when the chosen rule file changed between the
/// read that selected it and the read that returns it.
const RULE_READ_ATTEMPTS: usize = 3;

/// Most candidates an ambiguous rule-stem error names.
const MAX_LISTED_CANDIDATES: usize = 20;

/// Tool 3: `hachi_get_rule(repo_path, target, rule_id)`
pub fn get_rule(
    repo_path: &Path,
    target: &str,
    rule_id: &str,
    offline: bool,
) -> Result<RuleDetailResponse> {
    let ctx = open_query(repo_path, offline)?;
    let scope = load_product_scope(&ctx, false, &mut ResponseBudget::new())?;
    ensure_active_target(target, &scope)?;
    let active_targets = &scope.active_targets;
    let target = target.trim();

    let query_id = rule_id.trim();
    if query_id.is_empty() {
        return Err(HachiError::InvalidArgument(
            "rule_id must be non-empty".to_string(),
        ));
    }

    let active_set: BTreeSet<&str> = active_targets.iter().map(String::as_str).collect();
    let app = ctx.app.as_ref();

    // The rule is selected by what its file held when the candidates were gathered, and read
    // again once chosen. A file edited in between could pair the selected ID with other content,
    // so the second read must still carry the selected ID; otherwise the selection is repeated.
    let mut attempts = 0;
    let (chosen, content, parsed, mut budget) = loop {
        attempts += 1;
        let mut budget = ResponseBudget::new();
        budget.charge_all(active_targets.iter().map(String::as_str))?;
        let chosen = select_rule(&ctx, target, query_id, &active_set, &scope, &mut budget)?;
        let chosen_root = if chosen.source == "stack" {
            &ctx.stack
        } else {
            app.ok_or_else(|| {
                HachiError::NotFound(format!("rule '{query_id}' is no longer present"))
            })?
        };
        if let Some(content) = chosen_root.read_optional(&chosen.read_rel)?
            && let Ok(parsed) = toml::from_str::<toml::Value>(&content)
            && chosen.reads_as(&parsed)
        {
            budget.charge(content.len())?;
            break (chosen, content, parsed, budget);
        }
        if attempts >= RULE_READ_ATTEMPTS {
            return Err(HachiError::InvalidManifest(format!(
                "rule file '{}' kept changing while it was being read; retry the call",
                chosen.display_path
            )));
        }
    };

    // Recheck the chosen file's bindings using the same validation as the listing.
    let bindings = RuleBindings::read(target, &parsed);
    if !bindings.applies(&active_set) {
        let binds: Vec<String> = bindings.targets().map(ToString::to_string).collect();
        return Err(HachiError::InactiveTarget {
            target: format!("{target}:{query_id} (binds no active target)"),
            active: active_targets.join(", "),
            remediation: inactive_rule_remediation(&binds, &scope),
        });
    }

    let meta = parsed.get("metadata").and_then(|v| v.as_table());
    let resolved_rule_id = if !chosen.meta_id.is_empty() {
        chosen.meta_id.clone()
    } else {
        chosen.stem.clone()
    };
    let category = meta
        .and_then(|m| m.get("category"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let severity = meta
        .and_then(|m| m.get("severity"))
        .and_then(|v| v.as_str())
        .unwrap_or("error")
        .to_string();
    budget.charge_all([category.as_str(), &severity])?;

    let binding_cross_target_rules = if target == ARBITER {
        Vec::new()
    } else {
        find_cross_target_bindings(&ctx, target, &mut budget)?
    };

    let precedence_note = if target == ARBITER {
        "_cross_target is the stack arbiter: its rules win over every target listed in [metadata] binds (L-110)."
            .to_string()
    } else if chosen.source == "product-override" {
        format!(
            "Product-override rule under product/overrides/{target}/; _cross_target rules binding '{target}' still take precedence on any conflict (L-110). {} binding _cross_target rule(s) apply to '{target}'.",
            binding_cross_target_rules.len()
        )
    } else {
        format!(
            "_cross_target rules binding '{target}' take precedence over target-local rules on any conflict (L-110). {} binding _cross_target rule(s) apply to '{target}'.",
            binding_cross_target_rules.len()
        )
    };

    let product_override = if chosen.source == "stack" {
        read_applicable_override(app, target, &chosen.rel_under_target, &active_set)?
    } else {
        None
    };
    if let Some(doc) = &product_override {
        budget.charge(doc.content.len())?;
    }

    Ok(RuleDetailResponse {
        pinned_version: ctx.resolved.version,
        target: target.to_string(),
        source: chosen.source.to_string(),
        rule_id: resolved_rule_id,
        category,
        severity,
        path: chosen.display_path,
        content,
        precedence_note,
        binding_cross_target_rules,
        product_override,
    })
}

/// Only matching broken files are relevant, and only if no usable candidate wins.
#[derive(Default)]
struct SkippedRules {
    shown: Vec<String>,
    total: usize,
}

impl SkippedRules {
    fn record(
        &mut self,
        budget: &mut ResponseBudget,
        query: &str,
        path: &str,
        under_target: &str,
        reason: impl FnOnce() -> String,
    ) -> Result<()> {
        if query != path
            && query != under_target
            && query != rel_below(under_target, "design-rules")
            && query != file_stem_string(path)
        {
            return Ok(());
        }
        self.total += 1;
        if self.shown.len() < MAX_LISTED_CANDIDATES {
            let source = if path.starts_with("product/overrides/") {
                "product-override"
            } else {
                "stack"
            };
            let diagnostic = format!("'{path}' ({source}, {})", reason());
            budget.charge(diagnostic.len())?;
            self.shown.push(diagnostic);
        }
        Ok(())
    }
}

/// Gather the rule files of `target` (stack rules and Check-15 product overrides) and select the
/// one `query_id` names, charging every candidate's strings to `budget` as it is gathered.
///
/// Strict precedence, every pass over the candidates that apply to an active target and only then
/// the next: an exact `[metadata] rule_id`, an exact relative path (or the path a listing shows),
/// a stripped spelling relative to the `design-rules/` directory, and finally an unambiguous file
/// stem (an ambiguous stem fails, naming at most `MAX_LISTED_CANDIDATES` active candidates). An
/// inactive or malformed rule never shadows an active one. It is consulted only after no active
/// candidate matched, to report the problem with its bindings.
fn select_rule(
    ctx: &QueryContext,
    target: &str,
    query_id: &str,
    active_set: &BTreeSet<&str>,
    scope: &ProductScope,
    budget: &mut ResponseBudget,
) -> Result<RuleCandidate> {
    let app = ctx.app.as_ref();
    let mut candidates = Vec::new();
    let mut skipped = SkippedRules::default();
    let mut stack_rule_ids_by_rel: BTreeMap<String, String> = BTreeMap::new();

    // 1. Gather stack rules for this target.
    let rules_dir = format!("{target}/design-rules");
    for rel in ctx.stack.list_files(&rules_dir, budget)? {
        if !is_toml(&rel) {
            continue;
        }
        let rel_under_target = rel_below(&rel, target).to_string();
        let display_path = format!("{target}/{rel_under_target}");
        let stem = file_stem_string(&rel);
        let content = match ctx.stack.read(&rel) {
            Ok(content) => content,
            Err(_) => {
                skipped.record(budget, query_id, &rel, &rel_under_target, || {
                    "it could not be read".to_string()
                })?;
                continue;
            }
        };
        let parsed = match toml::from_str::<toml::Value>(&content) {
            Ok(parsed) => parsed,
            Err(err) => {
                skipped.record(budget, query_id, &rel, &rel_under_target, || {
                    format!("it is not valid TOML: {}", rule_parse_error(&content, &err))
                })?;
                continue;
            }
        };
        let (meta_id, effective_id) = effective_rule_id_from_toml(&parsed, &stem);
        budget.charge(rel_under_target.len().saturating_add(effective_id.len()))?;
        stack_rule_ids_by_rel.insert(rel_under_target.clone(), effective_id);

        let bindings = RuleBindings::read(target, &parsed);
        let binds: Vec<String> = bindings.targets().map(ToString::to_string).collect();
        budget.charge_all(binds.iter().map(String::as_str))?;
        let candidate = RuleCandidate {
            source: "stack",
            display_path,
            rel_under_rules: rel_below(&rel, &rules_dir).to_string(),
            rel_under_target,
            read_rel: rel,
            stem,
            meta_id,
            binds,
            active_applicable: bindings.applies(active_set),
        };
        budget.charge_all(candidate.texts())?;
        candidates.push(candidate);
    }

    // 2. Gather Check-15 product override rules under `product/overrides/<target>/design-rules/`.
    let override_target_dir = format!("product/overrides/{target}");
    let override_rules_dir = format!("{override_target_dir}/design-rules");
    for rel in list_files_in(app, &override_rules_dir, budget)? {
        let Some(app) = app else { break };
        if !is_toml(&rel) {
            continue;
        }
        let rel_under_target = rel_below(&rel, &override_target_dir).to_string();
        let stem = file_stem_string(&rel);
        let content = match app.read(&rel) {
            Ok(content) => content,
            Err(_) => {
                skipped.record(budget, query_id, &rel, &rel_under_target, || {
                    "it could not be read".to_string()
                })?;
                continue;
            }
        };
        let parsed = match toml::from_str::<toml::Value>(&content) {
            Ok(parsed) => parsed,
            Err(err) => {
                skipped.record(budget, query_id, &rel, &rel_under_target, || {
                    format!("it is not valid TOML: {}", rule_parse_error(&content, &err))
                })?;
                continue;
            }
        };
        let (meta_id, effective_id) = effective_rule_id_from_toml(&parsed, &stem);

        // Deduplicate only when the override matches the stack rule's `rule_id` and active bindings.
        if let Some(stack_id) = stack_rule_ids_by_rel.get(&rel_under_target)
            && stack_id == &effective_id
        {
            let stack_rel = format!("{target}/{rel_under_target}");
            if let Some(stack_text) = ctx.stack.read_optional(&stack_rel)?
                && let Ok(stack_parsed) = toml::from_str::<toml::Value>(&stack_text)
                && same_path_override_shadowed(target, &stack_parsed, &parsed, active_set)
            {
                continue;
            }
        }

        let bindings = RuleBindings::read(target, &parsed);
        let binds: Vec<String> = bindings.targets().map(ToString::to_string).collect();
        budget.charge_all(binds.iter().map(String::as_str))?;
        let candidate = RuleCandidate {
            source: "product-override",
            display_path: rel.clone(),
            rel_under_rules: rel_below(&rel, &override_rules_dir).to_string(),
            rel_under_target,
            read_rel: rel,
            stem,
            meta_id,
            binds,
            active_applicable: bindings.applies(active_set),
        };
        budget.charge_all(candidate.texts())?;
        candidates.push(candidate);
    }

    if let Some(idx) = candidates
        .iter()
        .position(|c| c.active_applicable && c.meta_id == query_id)
    {
        return Ok(candidates.swap_remove(idx));
    }
    // An exact path spelling, from either root, before the spelling stripped of `design-rules/`:
    // a query such as `design-rules/arb.toml` must select the file at that path, never a nested
    // file whose path below its `design-rules/` directory merely reads the same.
    if let Some(idx) = candidates.iter().position(|c| {
        c.active_applicable && (c.rel_under_target == query_id || c.display_path == query_id)
    }) {
        return Ok(candidates.swap_remove(idx));
    }
    if let Some(idx) = candidates
        .iter()
        .position(|c| c.active_applicable && c.rel_under_rules == query_id)
    {
        return Ok(candidates.swap_remove(idx));
    }
    let active_stems: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| c.active_applicable && c.stem == query_id)
        .map(|(i, _)| i)
        .collect();
    match active_stems.len() {
        1 => return Ok(candidates.swap_remove(active_stems[0])),
        count if count > 1 => {
            let mut options: Vec<String> = active_stems
                .iter()
                .take(MAX_LISTED_CANDIDATES)
                .map(|&i| {
                    let c = &candidates[i];
                    let label = if !c.meta_id.is_empty() {
                        c.meta_id.as_str()
                    } else {
                        c.stem.as_str()
                    };
                    format!("{label} ({})", c.display_path)
                })
                .collect();
            if count > MAX_LISTED_CANDIDATES {
                options.push(format!("and {} more", count - MAX_LISTED_CANDIDATES));
            }
            return Err(HachiError::InvalidArgument(format!(
                "ambiguous rule stem '{query_id}' under target '{target}'; pass an exact rule_id or path: {}",
                options.join(", ")
            )));
        }
        _ => {}
    }

    // No active candidate matched by rule_id, path or stem. A matching inactive or malformed
    // rule is reported as such, never served and never allowed to hide an active one. The
    // inactive passes follow the active ones exactly, so an exact inactive path reports its
    // own rule instead of a nested rule whose stripped spelling merely reads the same.
    let inactive = candidates
        .iter()
        .find(|c| !c.active_applicable && c.meta_id == query_id)
        .or_else(|| {
            candidates.iter().find(|c| {
                !c.active_applicable
                    && (c.rel_under_target == query_id || c.display_path == query_id)
            })
        })
        .or_else(|| {
            candidates
                .iter()
                .find(|c| !c.active_applicable && c.rel_under_rules == query_id)
        })
        .or_else(|| {
            candidates
                .iter()
                .find(|c| !c.active_applicable && c.stem == query_id)
        });
    if let Some(candidate) = inactive {
        return Err(HachiError::InactiveTarget {
            target: format!(
                "{target}:{} (binds no active target)",
                candidate.effective_id()
            ),
            active: active_set.iter().copied().collect::<Vec<_>>().join(", "),
            remediation: inactive_rule_remediation(&candidate.binds, scope),
        });
    }

    // A file the lookup names but could not use is reported as broken, never as a missing rule.
    if skipped.total > 0 {
        if skipped.total > skipped.shown.len() {
            skipped
                .shown
                .push(format!("and {} more", skipped.total - skipped.shown.len()));
        }
        let shown = skipped.shown.join(", ");
        return Err(HachiError::InvalidManifest(format!(
            "rule '{query_id}' under active target '{target}' exists but was skipped: {shown}; fix that rule file, then retry (call hachi_list_rules for the rules that do parse)"
        )));
    }

    Err(HachiError::NotFound(format!(
        "rule '{query_id}' not found under active target '{target}'; call hachi_list_rules to see available rule_ids"
    )))
}

fn find_cross_target_bindings(
    ctx: &QueryContext,
    target: &str,
    budget: &mut ResponseBudget,
) -> Result<Vec<CrossTargetPrecedenceNote>> {
    let mut notes = Vec::new();

    // 1. Stack `_cross_target/design-rules/`
    for rel in ctx
        .stack
        .list_files(&format!("{ARBITER}/design-rules"), budget)?
    {
        let rel_under = rel_below(&rel, ARBITER).to_string();
        if let Some(note) =
            parse_arbiter_binding_note(&ctx.stack, &rel, &rel_under, ARBITER, target, budget)?
        {
            charge_binding_note(budget, &note)?;
            notes.push(note);
        }
    }

    // 2. Product override `product/overrides/_cross_target/design-rules/`
    let override_prefix = format!("product/overrides/{ARBITER}");
    if let Some(app) = ctx.app.as_ref() {
        for rel in app.list_files(&format!("{override_prefix}/design-rules"), budget)? {
            let rel_under = rel_below(&rel, &override_prefix).to_string();
            if let Some(note) =
                parse_arbiter_binding_note(app, &rel, &rel_under, &override_prefix, target, budget)?
            {
                charge_binding_note(budget, &note)?;
                notes.push(note);
            }
        }
    }

    Ok(notes)
}

fn charge_binding_note(
    budget: &mut ResponseBudget,
    note: &CrossTargetPrecedenceNote,
) -> Result<()> {
    // The exclusions were charged as they were gathered.
    budget.charge_all([
        note.rule_id.as_str(),
        &note.path,
        &note.name,
        &note.category,
    ])
}

fn parse_arbiter_binding_note(
    root: &QueryRoot,
    rel: &str,
    rel_under_base: &str,
    display_prefix: &str,
    target: &str,
    budget: &mut ResponseBudget,
) -> Result<Option<CrossTargetPrecedenceNote>> {
    if !is_toml(rel) {
        return Ok(None);
    }
    let Ok(text) = root.read(rel) else {
        return Ok(None);
    };
    let Ok(parsed) = toml::from_str::<toml::Value>(&text) else {
        return Ok(None);
    };
    let Some(meta) = parsed.get("metadata").and_then(|v| v.as_table()) else {
        return Ok(None);
    };
    if !RuleBindings::read(ARBITER, &parsed)
        .targets()
        .any(|bind| bind == target)
    {
        return Ok(None);
    }
    let stem = file_stem_string(rel);
    let (_, rule_id) = effective_rule_id_from_toml(&parsed, &stem);
    let category = meta
        .get("category")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let name = parsed
        .get("rule")
        .and_then(|r| r.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let mut inner_scope_exclusions = Vec::new();
    collect_inner_exclusions(&parsed, "", target, &mut inner_scope_exclusions, budget)?;
    Ok(Some(CrossTargetPrecedenceNote {
        rule_id,
        path: format!("{display_prefix}/{rel_under_base}"),
        name,
        category,
        inner_scope_exclusions,
    }))
}

/// Gather the `excludes.<target>` reasons of every nested table below `val`, each charged to
/// `budget` before it is kept (nested key paths can make them much longer than the file).
fn collect_inner_exclusions(
    val: &toml::Value,
    prefix: &str,
    target: &str,
    out: &mut Vec<String>,
    budget: &mut ResponseBudget,
) -> Result<()> {
    let Some(tbl) = val.as_table() else {
        return Ok(());
    };
    if !prefix.is_empty()
        && prefix != "metadata"
        && let Some(ex) = tbl.get("excludes").and_then(|v| v.as_table())
        && let Some(reason) = ex.get(target).and_then(|v| v.as_str())
    {
        let exclusion = format!("{prefix}: excluded ({reason})");
        budget.charge(exclusion.len())?;
        out.push(exclusion);
    }
    for (k, v) in tbl {
        if k == "metadata" || k == "excludes" {
            continue;
        }
        match v {
            toml::Value::Table(_) => {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                collect_inner_exclusions(v, &next, target, out, budget)?;
            }
            toml::Value::Array(arr) => {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                for (idx, item) in arr.iter().enumerate() {
                    if let Some(item_tbl) = item.as_table() {
                        let label = item_tbl
                            .get("id")
                            .and_then(|x| x.as_str())
                            .or_else(|| item_tbl.get("name").and_then(|x| x.as_str()))
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                            .unwrap_or_else(|| idx.to_string());
                        let elem_prefix = format!("{next}[{label}]");
                        collect_inner_exclusions(item, &elem_prefix, target, out, budget)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Tool 4: `hachi_get_folder_structure(repo_path, target, category?)`
pub fn get_folder_structure(
    repo_path: &Path,
    target: &str,
    category: Option<&str>,
    offline: bool,
) -> Result<FolderStructureResponse> {
    let ctx = open_query(repo_path, offline)?;
    let mut budget = ResponseBudget::new();
    let scope = load_product_scope(&ctx, false, &mut budget)?;
    ensure_active_target(target, &scope)?;
    let target = target.trim();
    let app = ctx.app.as_ref();

    let fs_dir = format!("{target}/folder-structures");
    let stack_files = ctx.stack.list_files(&fs_dir, &mut budget)?;
    let override_target_dir = format!("product/overrides/{target}");
    let override_fs_dir = format!("{override_target_dir}/folder-structures");
    let override_files = list_files_in(app, &override_fs_dir, &mut budget)?;

    let mut available_set: BTreeSet<String> = BTreeSet::new();
    for rel in stack_files.iter().filter(|rel| is_toml(rel)) {
        budget.insert(&mut available_set, rel_below(rel, &fs_dir).to_string())?;
    }
    for rel in override_files.iter().filter(|rel| is_toml(rel)) {
        budget.insert(
            &mut available_set,
            rel_below(rel, &override_fs_dir).to_string(),
        )?;
    }
    let available_files: Vec<String> = available_set.into_iter().collect();

    let cat_filter = nonblank(category).map(case_fold);

    let mut documents = Vec::new();
    let mut seen_rels: BTreeSet<String> = BTreeSet::new();

    for rel in &stack_files {
        if !is_toml(rel) {
            continue;
        }
        let rel_under_fs = rel_below(rel, &fs_dir);
        let rel_under_target = rel_below(rel, target).to_string();
        budget.insert(&mut seen_rels, rel_under_target.clone())?;
        if !matches_category_filter(rel, rel_under_fs, cat_filter.as_deref()) {
            continue;
        }
        let content = ctx.stack.read(rel)?;
        budget.charge(content.len())?;
        let parsed: Option<toml::Value> = toml::from_str(&content).ok();
        let (name, description) = extract_folder_structure_meta(parsed.as_ref());
        budget.charge_all(name.iter().chain(description.iter()).map(String::as_str))?;
        let product_override = read_override(app, target, &rel_under_target)?;
        if let Some(doc) = &product_override {
            budget.charge(doc.content.len())?;
        }

        documents.push(FolderStructureDoc {
            source: "stack".to_string(),
            path: rel.clone(),
            name,
            description,
            content,
            product_override,
        });
    }

    for rel in &override_files {
        let Some(app) = app else { break };
        if !is_toml(rel) {
            continue;
        }
        let rel_under_fs = rel_below(rel, &override_fs_dir);
        let rel_under_target = rel_below(rel, &override_target_dir);
        if seen_rels.contains(rel_under_target) {
            continue;
        }
        if !matches_category_filter(rel, rel_under_fs, cat_filter.as_deref()) {
            continue;
        }
        let content = app.read(rel)?;
        budget.charge(content.len())?;
        let parsed: Option<toml::Value> = toml::from_str(&content).ok();
        let (name, description) = extract_folder_structure_meta(parsed.as_ref());
        budget.charge_all(name.iter().chain(description.iter()).map(String::as_str))?;

        documents.push(FolderStructureDoc {
            source: "product-override".to_string(),
            path: rel.clone(),
            name,
            description,
            content,
            product_override: None,
        });
    }

    if let Some(ref cat) = cat_filter
        && documents.is_empty()
    {
        return Err(HachiError::NotFound(format!(
            "no folder-structure matching category '{cat}' under target '{target}'; available: {}",
            available_files.join(", ")
        )));
    }

    let module_file_rules_l148 = "L-148 module-file rule (enforced by `hachi module-files`): Rust mod.rs/lib.rs hold only mod declarations, use/pub use re-exports, attributes, comments, and blank lines (plus one uniffi::setup_scaffolding! in lib.rs; thin shared capability facade layer crates exempt); Python __init__.py holds only imports, __all__, docstring, and comments; Kotlin .kt holds at most one top-level non-private type declaration.".to_string();

    Ok(FolderStructureResponse {
        pinned_version: ctx.resolved.version,
        target: target.to_string(),
        category: category.map(|c| c.trim().to_string()),
        available_files,
        module_file_rules_l148,
        documents,
    })
}

fn extract_folder_structure_meta(parsed: Option<&toml::Value>) -> (Option<String>, Option<String>) {
    let Some(v) = parsed else {
        return (None, None);
    };
    let get_field = |key: &str| {
        v.get(key)
            .and_then(|x| x.as_str())
            .or_else(|| {
                v.get("category")
                    .and_then(|c| c.get(key))
                    .and_then(|x| x.as_str())
            })
            .or_else(|| {
                v.get("workspace")
                    .and_then(|w| w.get(key))
                    .and_then(|x| x.as_str())
            })
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    (get_field("name"), get_field("description"))
}

fn matches_category_filter(rel: &str, rel_under_fs: &str, filter: Option<&str>) -> bool {
    let Some(filter) = filter else {
        return true;
    };
    case_fold(&file_stem_string(rel)) == filter || case_fold(rel_under_fs).contains(filter)
}

fn is_template_root_path(path: &str) -> bool {
    matches!(
        path.split('/').next(),
        Some("code-structures" | "comment-structures")
    )
}

/// Strip only prefixes emitted in a resolved path. Other prefixes can name real subdirectories.
fn strip_template_root_prefix(target: &str, normalized: &str) -> Result<String> {
    let rest = normalized
        .strip_prefix(&format!("product/overrides/{target}/"))
        .or_else(|| normalized.strip_prefix(&format!("{target}/")));
    match rest {
        Some(path) if is_template_root_path(path) => normalize_relative_input(path),
        _ => Ok(normalized.to_string()),
    }
}

/// Tool 5: `hachi_get_template(repo_path, target, path)`
pub fn get_template(
    repo_path: &Path,
    target: &str,
    rel_path: &str,
    offline: bool,
) -> Result<TemplateResponse> {
    let ctx = open_query(repo_path, offline)?;
    let mut budget = ResponseBudget::new();
    let scope = load_product_scope(&ctx, false, &mut budget)?;
    ensure_active_target(target, &scope)?;
    let target = target.trim();

    // Validate caller path BEFORE prefixing any directory so absolute paths like "/etc/passwd"
    // or backslash traversal always fail with PathEscape. The path keeps its exact
    // spelling: `normal ` names a different file than `normal`.
    let normalized = normalize_relative_input(rel_path)?;
    // A `resolved_path` this tool returned must read back as `path`: it carries the target (and,
    // for a product override, the product directory) already passed alongside it, so that prefix
    // is stripped once, before the template directories are searched. The remainder is validated
    // again, so nothing a strip exposes can escape, and any other target's prefix, a path with
    // `..`, an absolute spelling or a symlink is still refused.
    let normalized = strip_template_root_prefix(target, &normalized)?;
    let parts = path_components(&normalized);
    // A write can stop before its staging file is journaled. Exclude it from
    // override reads and directory requests, even beside a real stack template.
    let app = ctx
        .app
        .as_ref()
        .filter(|_| !parts.iter().any(|name| is_init_artifact(name)));
    let joined = parts.join("/");
    let trimmed = joined.as_str();

    // The listing request is an omitted or empty `path` (or one naming the template root itself,
    // such as "."); it lists every code-structures and comment-structures template.
    if rel_path.is_empty() || trimmed.is_empty() {
        let available = list_target_templates(&ctx, target, &mut budget)?;
        return Ok(TemplateResponse {
            pinned_version: ctx.resolved.version,
            target: target.to_string(),
            source: None,
            requested_path: rel_path.to_string(),
            resolved_path: None,
            content: None,
            product_override: None,
            available_templates: Some(available),
        });
    }

    let candidate_paths: Vec<String> = if is_template_root_path(trimmed) {
        vec![trimmed.to_string()]
    } else {
        vec![
            format!("code-structures/{trimmed}"),
            format!("comment-structures/{trimmed}"),
        ]
    };

    let override_target_dir = format!("product/overrides/{target}");

    // A template file, in the stack or as a product-only override, is served before any
    // directory of the same name: the listing names every file, so each listed name must read
    // that file back, whatever directory the other location (or the next search location) holds
    // under the same name. Only a name that is no file anywhere lists a directory.
    for candidate_rel in &candidate_paths {
        let stack_rel = format!("{target}/{candidate_rel}");
        if let Some(content) = ctx.stack.read_optional(&stack_rel)? {
            budget.charge(content.len())?;
            let product_override = read_override(app, target, candidate_rel)?;
            if let Some(doc) = &product_override {
                budget.charge(doc.content.len())?;
            }
            return Ok(TemplateResponse {
                pinned_version: ctx.resolved.version,
                target: target.to_string(),
                source: Some("stack".to_string()),
                requested_path: rel_path.to_string(),
                resolved_path: Some(stack_rel),
                content: Some(content),
                product_override,
                available_templates: None,
            });
        }

        // Product-only override template file under `product/overrides/<target>/`.
        let override_rel = format!("{override_target_dir}/{candidate_rel}");
        if let Some(app) = app
            && let Some(content) = app.read_optional(&override_rel)?
        {
            budget.charge(content.len())?;
            return Ok(TemplateResponse {
                pinned_version: ctx.resolved.version,
                target: target.to_string(),
                source: Some("product-override".to_string()),
                requested_path: rel_path.to_string(),
                resolved_path: Some(override_rel),
                content: Some(content),
                product_override: None,
                available_templates: None,
            });
        }
    }

    for candidate_rel in &candidate_paths {
        let stack_rel = format!("{target}/{candidate_rel}");
        let override_rel = format!("{override_target_dir}/{candidate_rel}");
        let stack_is_dir = ctx.stack.is_dir(&stack_rel)?;
        let override_is_dir = match app {
            Some(app) => app.is_dir(&override_rel)?,
            None => false,
        };

        if stack_is_dir || override_is_dir {
            let mut merged: BTreeSet<String> = BTreeSet::new();
            if stack_is_dir {
                for rel in ctx.stack.list_files(&stack_rel, &mut budget)? {
                    budget.insert(&mut merged, rel_below(&rel, target).to_string())?;
                }
            }
            if override_is_dir {
                for rel in list_files_in(app, &override_rel, &mut budget)? {
                    budget.insert(
                        &mut merged,
                        rel_below(&rel, &override_target_dir).to_string(),
                    )?;
                }
            }
            // A directory without a template in it holds nothing to list: it must not hide a
            // directory of the same name in the next search location.
            if !merged.is_empty() {
                let (source, resolved_path) = if stack_is_dir {
                    ("stack".to_string(), stack_rel)
                } else {
                    ("product-override".to_string(), override_rel)
                };

                return Ok(TemplateResponse {
                    pinned_version: ctx.resolved.version,
                    target: target.to_string(),
                    source: Some(source),
                    requested_path: rel_path.to_string(),
                    resolved_path: Some(resolved_path),
                    content: None,
                    product_override: None,
                    available_templates: Some(merged.into_iter().collect()),
                });
            }
        }
    }

    let available = list_target_templates(&ctx, target, &mut ResponseBudget::new())?;
    Err(HachiError::NotFound(format!(
        "template '{rel_path}' not found under '{target}/code-structures/' or '{target}/comment-structures/' ({} template(s) available; pass path='' to list them)",
        available.len()
    )))
}

/// Every code-structures and comment-structures template of `target` (stack and product
/// overrides merged), each name charged to `budget` as it is gathered.
fn list_target_templates(
    ctx: &QueryContext,
    target: &str,
    budget: &mut ResponseBudget,
) -> Result<Vec<String>> {
    let mut listing: BTreeSet<String> = BTreeSet::new();
    let override_target_dir = format!("product/overrides/{target}");
    for sub in ["code-structures", "comment-structures"] {
        for rel in ctx.stack.list_files(&format!("{target}/{sub}"), budget)? {
            budget.insert(&mut listing, rel_below(&rel, target).to_string())?;
        }
        for rel in list_files_in(
            ctx.app.as_ref(),
            &format!("{override_target_dir}/{sub}"),
            budget,
        )? {
            budget.insert(
                &mut listing,
                rel_below(&rel, &override_target_dir).to_string(),
            )?;
        }
    }
    Ok(listing.into_iter().collect())
}

/// Tool 6: `hachi_get_compliance_checklist(repo_path, target, category?, query?)`
pub fn get_compliance_checklist(
    repo_path: &Path,
    target: &str,
    filter: &ComplianceFilter<'_>,
    offline: bool,
) -> Result<ComplianceChecklistResponse> {
    let ctx = open_query(repo_path, offline)?;
    let mut budget = ResponseBudget::new();
    let scope = load_product_scope(&ctx, false, &mut budget)?;
    ensure_active_target(target, &scope)?;
    let target = target.trim();

    let mut documents = Vec::new();
    for rel in ctx.stack.list_files(
        &format!("{target}/compliance-test-prompts-for-llm-agent"),
        &mut budget,
    )? {
        let content = ctx.stack.read(&rel)?;
        budget.charge_all(["stack", &rel, &content])?;
        documents.push(ComplianceDoc {
            source: "stack".to_string(),
            path: rel,
            content,
        });
    }

    // Read through the app root's descriptor, so a symlinked `product/` or `product/compliance/`
    // cannot escape `app_root`.
    let prod_comp_rel = format!("product/compliance/{target}.md");
    if let Some(app) = ctx.app.as_ref()
        && let Some(content) = app.read_optional(&prod_comp_rel)?
    {
        budget.charge_all(["product", &prod_comp_rel, &content])?;
        documents.push(ComplianceDoc {
            source: "product".to_string(),
            path: prod_comp_rel,
            content,
        });
    }

    if documents.is_empty() {
        return Err(HachiError::NotFound(format!(
            "no compliance prompts found for target '{target}'"
        )));
    }

    let cat_filter = nonblank(filter.category).map(case_fold);
    let query_filter = nonblank(filter.query).map(case_fold);
    let (documents, warnings) = narrow_compliance_documents(
        documents,
        cat_filter.as_deref(),
        query_filter.as_deref(),
        &mut budget,
    )?;
    if documents.is_empty() {
        let mut asked = Vec::new();
        if let Some(cat) = &cat_filter {
            asked.push(format!("category '{cat}'"));
        }
        if let Some(query) = &query_filter {
            asked.push(format!("query '{query}'"));
        }
        return Err(HachiError::NotFound(format!(
            "no compliance prompts for target '{target}' match {}",
            asked.join(" and ")
        )));
    }

    Ok(ComplianceChecklistResponse {
        pinned_version: ctx.resolved.version,
        target: target.to_string(),
        filter_category: nonblank(filter.category).map(str::to_owned),
        filter_query: nonblank(filter.query).map(str::to_owned),
        documents,
        warnings,
    })
}

/// Narrow compliance documents to the sections matching `category` and the table rows matching
/// `query` (both case-folded substrings), returning the kept documents and a warning for each that
/// lost its whole content.
///
/// With neither filter set the documents are returned unchanged. A `category` keeps a markdown
/// section (its heading and body) when either holds the category, and a document with no headings
/// is read as one section whose body is the whole text. A `query` then keeps only the table rows
/// holding it, and always with their header and separator row, so what is returned still renders
/// as the table it came from; text that is not part of a matching row is dropped. A section
/// narrowed to nothing is dropped, and a warning names it, so an empty answer is never explained
/// away as "no match".
fn narrow_compliance_documents(
    documents: Vec<ComplianceDoc>,
    category: Option<&str>,
    query: Option<&str>,
    budget: &mut ResponseBudget,
) -> Result<(Vec<ComplianceDoc>, Vec<String>)> {
    let Some(category) = category else {
        // A query alone narrows tables across every section.
        if query.is_none() {
            return Ok((documents, Vec::new()));
        }
        let narrowed = documents
            .into_iter()
            .filter_map(|doc| {
                narrow_markdown_tables(&doc.content, query)
                    .map(|content| ComplianceDoc { content, ..doc })
            })
            .collect();
        return Ok((narrowed, Vec::new()));
    };

    let mut kept = Vec::new();
    let mut warnings = Vec::new();
    for doc in documents {
        let (content, matched_sections) = narrow_markdown_sections(&doc.content, category, query);
        if matched_sections > 0
            && let Some(content) = content
        {
            kept.push(ComplianceDoc { content, ..doc });
            continue;
        }
        let mut asked = format!("category '{category}'");
        if let Some(query) = query {
            asked.push_str(&format!(" and query '{query}'"));
        }
        let warning = format!(
            "compliance document '{}' has no section or table row matching {asked}",
            doc.path
        );
        budget.charge(warning.len())?;
        warnings.push(warning);
    }
    Ok((kept, warnings))
}

/// Skip indented code and fenced code, including the fence delimiters.
fn in_markdown_code(active: &mut Option<(u8, usize)>, line: &str) -> bool {
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    let line = &line[indent..];
    if indent >= 4 || line.starts_with('\t') {
        return true;
    }
    let Some(marker @ (b'`' | b'~')) = line.as_bytes().first().copied() else {
        return active.is_some();
    };
    let len = line.bytes().take_while(|&b| b == marker).count();
    if let Some((opener, minimum)) = *active {
        if marker == opener && len >= minimum && line[len..].trim().is_empty() {
            *active = None;
        }
        true
    } else if len >= 3 && (marker != b'`' || !line[len..].contains('`')) {
        *active = Some((marker, len));
        true
    } else {
        false
    }
}

/// Split markdown into sections at its headings, the text before the first heading included when
/// it holds anything but whitespace, and keep the sections matching `category` (in heading or
/// body) with their tables narrowed to the `query` rows when one is given.
///
/// Returns the narrowed text (none when no section matched) and how many sections matched.
fn narrow_markdown_sections(
    content: &str,
    category: &str,
    query: Option<&str>,
) -> (Option<String>, usize) {
    struct Section<'a> {
        heading: Option<&'a str>,
        body: Vec<&'a str>,
    }
    let mut sections: Vec<Section<'_>> = Vec::new();
    let mut current = Section {
        heading: None,
        body: Vec::new(),
    };
    let mut fence = None;
    for line in content.lines() {
        if !in_markdown_code(&mut fence, line) && line.trim_start().starts_with('#') {
            sections.push(current);
            current = Section {
                heading: Some(line),
                body: Vec::new(),
            };
        } else {
            current.body.push(line);
        }
    }
    sections.push(current);

    let mut out = String::new();
    let mut matched = 0usize;
    for section in sections {
        let body = section.body.join("\n");
        let holds_category = section
            .heading
            .is_some_and(|heading| case_fold(heading).contains(category))
            || case_fold(&body).contains(category);
        // The text before the first heading is an introduction: it only matches by its body.
        if !holds_category {
            continue;
        }
        let Some(narrowed_body) = narrow_markdown_tables(&body, query) else {
            continue;
        };
        matched += 1;
        if let Some(heading) = section.heading {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(heading);
            out.push('\n');
        }
        out.push_str(narrowed_body.trim_end_matches('\n'));
        out.push('\n');
    }
    let kept = !out.trim().is_empty();
    (kept.then_some(out.trim_end().to_string()), matched)
}

/// Keep the markdown table rows of `body` matching `query` (a case-folded substring), each with the
/// header and separator row of its table, and drop every other table row. `body` is returned
/// unchanged when no query is given, and `None` when a query is given and no row matches.
fn narrow_markdown_tables(body: &str, query: Option<&str>) -> Option<String> {
    let Some(query) = query else {
        return Some(body.to_string());
    };
    /// The rows of the table being read: its header and separator when it has them, and its rows
    /// that matched.
    #[derive(Default)]
    struct Table<'a> {
        header: Option<&'a str>,
        separator: Option<&'a str>,
        rows: Vec<&'a str>,
    }
    impl Table<'_> {
        fn write(&self, out: &mut String) {
            if self.rows.is_empty() {
                return;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            for line in self.header.iter().chain(&self.separator).chain(&self.rows) {
                out.push_str(line);
                out.push('\n');
            }
        }
    }

    let mut out = String::new();
    let mut table = Table::default();
    let mut in_table = false;
    let mut fence = None;
    for line in body.lines() {
        if in_markdown_code(&mut fence, line) || !line.trim().starts_with('|') {
            table.write(&mut out);
            table = Table::default();
            in_table = false;
            continue;
        }
        if !in_table {
            in_table = true;
            table.header = Some(line);
            continue;
        }
        if table.separator.is_none() && is_markdown_separator_row(line.trim()) {
            table.separator = Some(line);
            continue;
        }
        if case_fold(line).contains(query) {
            table.rows.push(line);
        }
    }
    table.write(&mut out);
    (!out.trim().is_empty()).then_some(out)
}

/// Whether `row` (a `|`-led table line, trimmed) is the `|---|---|` separator under a header.
fn is_markdown_separator_row(row: &str) -> bool {
    row.starts_with('|')
        && row
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
        && row.contains('-')
}

/// Tool 7: `hachi_run_gates(repo_path, gate)`, where `gate` is exactly one of the gate names
/// [`run_named_gate`] dispatches.
pub fn run_gates(repo_path: &Path, gate: &str, offline: bool) -> Result<GateOutput> {
    let resolved = resolve_repo_and_stack(repo_path, offline)?;
    run_named_gate(&resolved, gate, offline)
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use super::*;

    #[test]
    fn module_layers_enforce_domain_and_no_public_skip() {
        for (targets, public) in [
            (
                &[
                    "rust-sdk",
                    "rust-backend",
                    "rust-runtime",
                    "wasm-runtime",
                    "cpp-backend",
                    "cpp-runtime",
                    "c-backend",
                    "c-runtime",
                    "goose-backend",
                    "goose-runtime",
                ][..],
                "presentation",
            ),
            (
                &[
                    "kotlin-sdk",
                    "swift-sdk",
                    "typescript-sdk",
                    "cpp-sdk",
                    "c-sdk",
                    "goose-sdk",
                ][..],
                "api",
            ),
        ] {
            for target in targets {
                assert!(valid_module_layers(target, &["domain"].into()));
                assert!(valid_module_layers(
                    target,
                    &["domain", "infrastructure"].into()
                ));
                assert!(valid_module_layers(
                    target,
                    &["domain", "application", public].into()
                ));
                assert!(!valid_module_layers(target, &["application"].into()));
                assert!(!valid_module_layers(target, &["domain", public].into()));
                let wrong_public = if public == "api" {
                    "presentation"
                } else {
                    "api"
                };
                assert!(!valid_module_layers(
                    target,
                    &["domain", "application", wrong_public].into()
                ));
                assert!(!valid_module_layers(
                    target,
                    &["domain", "composition"].into()
                ));
            }
        }
        assert!(valid_module_layers("kotlin-app", &["presentation"].into()));
    }

    fn scratch(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hachi-query-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn write(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, content).expect("write");
    }

    #[test]
    fn reads_refuse_a_symlink_anywhere_on_the_path() {
        let base = scratch("symlinks");
        let root = base.join("root");
        let outside = base.join("outside");
        write(&root.join("sub/file.toml"), "inside");
        write(&outside.join("file.toml"), "outside");
        symlink(&outside, root.join("linked-dir")).expect("dir symlink");
        symlink(outside.join("file.toml"), root.join("sub/linked-file.toml")).expect("symlink");

        let query = QueryRoot::open(&root).expect("open root");
        assert_eq!(query.read("sub/file.toml").expect("read"), "inside");
        for rel in ["linked-dir/file.toml", "sub/linked-file.toml"] {
            let err = query
                .read_optional(rel)
                .expect_err("symlink must be refused");
            assert!(err.to_string().contains("symlink"), "{rel}: {err}");
        }
        for absent in [
            "sub/missing.toml",
            "missing/file.toml",
            "sub/file.toml/below",
            "sub",
        ] {
            assert_eq!(
                query.read_optional(absent).expect("no error"),
                None,
                "{absent}"
            );
        }
        let escape = query
            .read_optional("../outside/file.toml")
            .expect_err("traversal");
        assert!(escape.to_string().contains("traversal"), "{escape}");
        let err = QueryRoot::open(&root.join("linked-dir"))
            .err()
            .expect("symlinked root");
        assert!(err.to_string().contains("symlink"), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_directory_swapped_for_a_symlink_mid_query_never_redirects_a_read() {
        let base = scratch("swap");
        let root = base.join("root");
        let outside = base.join("outside");
        write(&root.join("sub/file.toml"), "inside");
        write(&outside.join("file.toml"), "outside");
        let query = QueryRoot::open(&root).expect("open root");

        let stop = Arc::new(AtomicBool::new(false));
        let swapper = {
            let (stop, root, outside) = (Arc::clone(&stop), root.clone(), outside.clone());
            std::thread::spawn(move || {
                let (sub, parked) = (root.join("sub"), root.join("sub-real"));
                while !stop.load(Ordering::Relaxed) {
                    fs::rename(&sub, &parked).expect("park the directory");
                    symlink(&outside, &sub).expect("swap in a symlink");
                    std::thread::yield_now();
                    fs::remove_file(&sub).expect("remove the symlink");
                    fs::rename(&parked, &sub).expect("restore the directory");
                }
            })
        };
        let mut served = 0;
        for _ in 0..3000 {
            match query.read_optional("sub/file.toml") {
                Ok(Some(text)) => {
                    assert_eq!(text, "inside", "a read was redirected outside the root");
                    served += 1;
                }
                Ok(None) => {}
                // Refused as a symlink, or given up on while it kept being swapped.
                Err(err) => assert!(
                    err.to_string().contains("symlink") || err.to_string().contains("changed"),
                    "{err}"
                ),
            }
        }
        stop.store(true, Ordering::Relaxed);
        swapper.join().expect("swapper");
        assert!(served > 0, "the real file was never read");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn graph_index_and_query_results_have_separate_bounded_budgets() {
        let mut query = ResponseBudget::new();
        let mut graph = ResponseBudget::for_graph();
        let eight_mib = 8 * 1024 * 1024;
        query.charge(eight_mib).unwrap();
        assert!(query.charge(1).is_err());
        graph.charge(eight_mib + 1).unwrap();
        graph
            .charge(MAX_GRAPH_INDEX_BYTES as usize - eight_mib - 1)
            .unwrap();
        let error = graph.charge(1).unwrap_err();
        assert!(error.to_string().contains("index limit"), "{error}");
    }

    #[test]
    fn every_module_list_element_is_charged_its_storage() {
        let table: toml::Table =
            toml::from_str("layers = [\"\", \"\", \"ab\", 3]\n").expect("toml");
        let mut budget = ResponseBudget::new();
        let layers = charged_strings(&table, "layers", &mut budget).expect("charged");
        assert_eq!(layers, ["", "", "ab"]);
        assert_eq!(
            budget.used,
            u64::try_from(3 * std::mem::size_of::<String>() + 2).expect("fits")
        );
        // An empty element is not free: one more is refused once the budget is spent.
        let mut spent = ResponseBudget::new();
        spent
            .charge(usize::try_from(MAX_QUERY_RESPONSE_BYTES).expect("fits"))
            .expect("exactly the limit");
        let empty: toml::Table = toml::from_str("layers = [\"\"]\n").expect("toml");
        let err = charged_strings(&empty, "layers", &mut spent).expect_err("over the limit");
        assert!(err.to_string().contains("byte limit"), "{err}");
    }

    #[test]
    fn only_a_withheld_read_permission_makes_an_unopened_override_apply() {
        let path = Path::new("product/overrides/_cross_target/design-rules/r.toml");
        let failed = |source: std::io::Error| HachiError::io(path, source);
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert!(unopened_override_applies(failed(denied)).expect("a withheld read permission"));
        // The bounded open retries running out (see `Dir::open_file`), and any other failure,
        // are errors rather than answers.
        for source in [
            std::io::Error::other("the entry kept being changed while it was opened"),
            std::io::Error::from_raw_os_error(libc::EIO),
            std::io::Error::from_raw_os_error(libc::EMFILE),
        ] {
            let shown = source.to_string();
            let err = unopened_override_applies(failed(source)).expect_err(&shown);
            assert!(err.to_string().contains(&shown), "{err}");
        }
        let refused = HachiError::PathEscape("symlink refused".to_string());
        assert!(unopened_override_applies(refused).is_err());
    }

    #[test]
    fn an_override_swapped_while_it_is_opened_is_never_reported_as_applying() {
        let base = scratch("override-swap");
        let rules = base.join("product/overrides/_cross_target/design-rules");
        // As written, the override binds no active target; the symlink's target would.
        let inactive = "[metadata]\nbinds = [\"inactive\"]\n";
        write(&rules.join("r.toml"), inactive);
        write(
            &base.join("outside.toml"),
            "[metadata]\nbinds = [\"rust-backend\"]\n",
        );
        let app = QueryRoot::open(&base).expect("open root");
        let active: BTreeSet<&str> = [ARBITER, "rust-backend"].into_iter().collect();

        let stop = Arc::new(AtomicBool::new(false));
        let swapper = {
            let (stop, rules, outside) =
                (Arc::clone(&stop), rules.clone(), base.join("outside.toml"));
            std::thread::spawn(move || {
                let (file, parked) = (rules.join("r.toml"), rules.join("parked.toml"));
                while !stop.load(Ordering::Relaxed) {
                    fs::rename(&file, &parked).expect("park the override");
                    symlink(&outside, &file).expect("swap in a symlink");
                    std::thread::yield_now();
                    fs::remove_file(&file).expect("remove the symlink");
                    fs::rename(&parked, &file).expect("restore the override");
                }
            })
        };
        for _ in 0..3000 {
            match listing_override(Some(&app), ARBITER, "design-rules/r.toml", &active) {
                Ok(found) => assert!(
                    matches!(found, ListingOverride::Absent),
                    "an override binding no active target applied"
                ),
                // Refused as a symlink, or given up on while it kept being swapped.
                Err(err) => assert!(
                    err.to_string().contains("symlink") || err.to_string().contains("changed"),
                    "{err}"
                ),
            }
        }
        stop.store(true, Ordering::Relaxed);
        swapper.join().expect("swapper");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn response_budget_refuses_past_the_limit() {
        let mut budget = ResponseBudget::new();
        let limit = usize::try_from(MAX_QUERY_RESPONSE_BYTES).expect("fits");
        budget.charge(limit).expect("exactly the limit");
        let err = budget.charge(1).expect_err("one byte over");
        assert!(err.to_string().contains("byte limit"), "{err}");
    }

    #[test]
    fn listings_are_charged_as_they_are_gathered() {
        let base = scratch("budget");
        for i in 0..50 {
            write(&base.join(format!("dir/f{i:02}.toml")), "x");
        }
        let root = QueryRoot::open(&base).expect("open root");
        let mut ample = ResponseBudget::new();
        assert_eq!(root.list_files("dir", &mut ample).expect("list").len(), 50);
        let mut nearly_spent = ResponseBudget::new();
        let limit = usize::try_from(MAX_QUERY_RESPONSE_BYTES).expect("fits");
        nearly_spent.charge(limit - 20).expect("charge");
        let err = root
            .list_files("dir", &mut nearly_spent)
            .expect_err("the listing passes the limit");
        assert!(err.to_string().contains("byte limit"), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn listings_and_reads_stay_in_the_opened_root_after_its_path_is_replaced() {
        let base = scratch("listing-anchor");
        let root_path = base.join("root");
        write(&root_path.join("sub/inside.toml"), "inside");
        let root = QueryRoot::open(&root_path).expect("open root");
        fs::rename(&root_path, base.join("moved")).expect("move the root away");
        write(&root_path.join("sub/impostor.toml"), "impostor");
        let mut budget = ResponseBudget::new();
        assert_eq!(
            root.list_files("sub", &mut budget).expect("list"),
            ["sub/inside.toml"]
        );
        assert_eq!(root.read("sub/inside.toml").expect("read"), "inside");
        assert!(root.is_dir("sub").expect("is_dir"));
        assert_eq!(root.read_optional("sub/impostor.toml").expect("read"), None);
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_rule_read_again_must_still_carry_the_selected_id() {
        let candidate = RuleCandidate {
            source: "stack",
            read_rel: "t/design-rules/a.toml".to_string(),
            rel_under_target: "design-rules/a.toml".to_string(),
            rel_under_rules: "a.toml".to_string(),
            display_path: "t/design-rules/a.toml".to_string(),
            stem: "a".to_string(),
            meta_id: "rule-a".to_string(),
            binds: Vec::new(),
            active_applicable: true,
        };
        let parse = |text: &str| toml::from_str::<toml::Value>(text).expect("toml");
        assert!(candidate.reads_as(&parse("[metadata]\nrule_id = \"rule-a\"\n")));
        assert!(!candidate.reads_as(&parse("[metadata]\nrule_id = \"rule-b\"\n")));
        assert!(!candidate.reads_as(&parse("[rule]\nname = \"no id\"\n")));
    }

    #[test]
    fn every_component_is_validated_before_it_is_joined() {
        // Interior drive prefixes and alternate data streams are refused wherever they appear:
        // a native join on Windows would read `C:b` as a drive-relative path and leave the root.
        for bad in [
            "a/C:b",
            "a/C:\\Windows\\win.ini",
            "a/file.toml:stream",
            "C:b",
            "code-structures/../x",
            "a/./../b",
            "/etc/passwd",
            "\\\\server\\share\\x",
        ] {
            let err = normalize_relative_input(bad).expect_err(bad);
            assert!(matches!(err, HachiError::PathEscape(_)), "{bad}: {err}");
        }
        assert_eq!(
            normalize_relative_input("a/./b//c").expect("valid"),
            "a/./b//c"
        );
        assert_eq!(path_components("a/./b//c"), ["a", "b", "c"]);

        let base = scratch("components");
        write(&base.join("root/a/b.toml"), "inside");
        let root = QueryRoot::open(&base.join("root")).expect("open");
        for bad in ["a/C:b", "a/C:\\Windows\\win.ini", "a/b.toml:stream"] {
            assert!(root.read_optional(bad).is_err(), "{bad}");
            assert!(root.is_dir(bad).is_err(), "{bad}");
            assert!(
                root.list_files(bad, &mut ResponseBudget::new()).is_err(),
                "{bad}"
            );
        }
        assert_eq!(root.read("a/b.toml").expect("read"), "inside");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_listed_name_never_reads_a_nested_sibling() {
        let base = scratch("backslash");
        let root_path = base.join("root");
        // A Unix file named `a\b`, the nested file `a/b`, and a name holding a colon.
        write(&root_path.join("cs/a\\b"), "literal");
        write(&root_path.join("cs/a/b"), "nested");
        write(&root_path.join("cs/x:y"), "colon");
        let root = QueryRoot::open(&root_path).expect("open");
        let listed = root
            .list_files("cs", &mut ResponseBudget::new())
            .expect("list");
        assert_eq!(
            listed,
            ["cs/a/b"],
            "names a query cannot ask for are left out"
        );
        // A backslash separates components in a query path, so `a\b` asks for the nested file.
        assert_eq!(root.read("cs/a\\b").expect("read"), "nested");
        for path in &listed {
            assert_ne!(root.read(path).expect("read"), "literal", "{path}");
        }
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn same_path_override_shadowing_follows_binding_sets() {
        let active: BTreeSet<&str> = ["_cross_target", "rust-backend"].into_iter().collect();
        let stack: toml::Value =
            toml::from_str("[metadata]\nrule_id = \"id\"\nbinds = [\"graphics\"]\n")
                .expect("stack");
        let ov: toml::Value =
            toml::from_str("[metadata]\nrule_id = \"id\"\nbinds = [\"rust-backend\"]\n")
                .expect("override");
        assert!(!same_path_override_shadowed(ARBITER, &stack, &ov, &active));
        let same: toml::Value =
            toml::from_str("[metadata]\nrule_id = \"id\"\nbinds = [\"rust-backend\"]\n")
                .expect("same");
        assert!(same_path_override_shadowed(ARBITER, &ov, &same, &active));
    }

    #[test]
    fn directory_paths_and_depth_are_charged_during_listings() {
        let base = scratch("dir-charge");
        let deep = base.join("deep");
        fs::create_dir_all(deep.join("a/b")).expect("mkdir");
        fs::write(deep.join("a/b/file.toml"), "x").expect("write");
        let root = QueryRoot::open(&deep).expect("open");
        let mut budget = ResponseBudget::new();
        let limit = usize::try_from(MAX_QUERY_RESPONSE_BYTES).expect("fits");
        budget.charge(limit - 40).expect("charge");
        let err = root
            .list_files("", &mut budget)
            .expect_err("directory path bytes must be charged");
        assert!(err.to_string().contains("byte limit"), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn inner_exclusion_collection_does_not_build_paths_for_scalars() {
        let val: toml::Value = toml::from_str(
            r#"
            [metadata]
            [layer]
            note = "ignored scalar"
            [layer.child]
            excludes = { rust-backend = "skip" }
            "#,
        )
        .expect("toml");
        let mut out = Vec::new();
        collect_inner_exclusions(
            &val,
            "",
            "rust-backend",
            &mut out,
            &mut ResponseBudget::new(),
        )
        .expect("collect");
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("layer.child"));
        assert!(!out[0].contains("note"));
    }

    #[test]
    fn a_listing_is_refused_while_its_names_pass_the_limit() {
        // Over 8 MiB of 255-byte names, all of empty directories: none would ever be returned,
        // so only charging each name as it is read refuses the listing before it is all held.
        let base = scratch("huge-listing");
        let many = base.join("many");
        fs::create_dir_all(&many).expect("mkdir");
        let limit = usize::try_from(MAX_QUERY_RESPONSE_BYTES).expect("fits");
        for i in 0..(limit / 255 + 64) {
            fs::create_dir(many.join(format!("{i:0>255}"))).expect("mkdir entry");
        }
        let root = QueryRoot::open(&base).expect("open");
        let err = root
            .list_files("many", &mut ResponseBudget::new())
            .expect_err("over the limit");
        assert!(err.to_string().contains("byte limit"), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn skipped_names_are_charged_as_they_are_listed() {
        let base = scratch("skipped-names");
        let dir = base.join("dir");
        fs::create_dir_all(dir.join(format!("{:0>60}", "empty"))).expect("mkdir");
        write(&dir.join(format!("{:0>58}:x", "colon")), "never listed");
        let root = QueryRoot::open(&base).expect("open");
        let mut ample = ResponseBudget::new();
        assert!(root.list_files("dir", &mut ample).expect("list").is_empty());
        let mut nearly_spent = ResponseBudget::new();
        let limit = usize::try_from(MAX_QUERY_RESPONSE_BYTES).expect("fits");
        nearly_spent.charge(limit - 100).expect("charge");
        let err = root
            .list_files("dir", &mut nearly_spent)
            .expect_err("120 bytes of names past a 100-byte remainder");
        assert!(err.to_string().contains("byte limit"), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_query_reads_the_configuration_and_stack_its_resolution_opened() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("held-config");
        let repo = base.join("repo");
        let config = repo.join(".code-generation-config");
        let registry = "[targets._cross_target]\nstatus = \"active\"\n[targets.rust-backend]\nstatus = \"active\"\n";
        write(
            &config.join("stack/_cross_target/folder-structures/repo.toml"),
            registry,
        );
        write(&config.join("stack/STACK.md"), "Stack version 0.10.0.\n");
        write(
            &config.join("product/product.toml"),
            "[targets]\nactive = [\"_cross_target\", \"rust-backend\"]\n",
        );
        let ctx = open_query(&repo, true).expect("resolve");
        assert_eq!(ctx.resolved.mode, ResolutionMode::LegacySubtree);

        // The configuration directory is replaced once the resolution has opened it.
        fs::rename(&config, base.join("moved")).expect("move away");
        write(&config.join("stack/STACK.md"), "Stack version 9.9.9.\n");
        write(
            &config.join("stack/_cross_target/folder-structures/repo.toml"),
            "",
        );
        write(
            &config.join("product/product.toml"),
            "[targets]\nactive = [\"_cross_target\"]\n",
        );
        let scope = load_product_scope(&ctx, false, &mut ResponseBudget::new()).expect("scope");
        assert_eq!(scope.active_targets, ["_cross_target", "rust-backend"]);
        assert_eq!(
            ctx.stack.read("STACK.md").expect("read"),
            "Stack version 0.10.0.\n"
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_template_path_keeps_its_surrounding_whitespace() {
        assert_eq!(
            normalize_relative_input("code-structures/normal ").expect("valid"),
            "code-structures/normal "
        );
        assert_eq!(normalize_relative_input(" a/b").expect("valid"), " a/b");
        assert!(normalize_relative_input("../x").is_err());
    }

    /// A legacy-subtree repository at `base/repo` whose vendored stack holds `repo.toml`,
    /// `product/product.toml` and the given rule files (root-relative to the stack).
    fn legacy_query_app(
        base: &Path,
        registry: &str,
        product: &str,
        rules: &[(&str, &str)],
    ) -> PathBuf {
        let repo = base.join("repo");
        let config = repo.join(".code-generation-config");
        write(
            &config.join("stack/_cross_target/folder-structures/repo.toml"),
            registry,
        );
        write(&config.join("stack/STACK.md"), "Stack version 0.10.0.\n");
        write(&config.join("product/product.toml"), product);
        for (rel, text) in rules {
            write(&config.join("stack").join(rel), text);
        }
        repo
    }

    /// A product file activating `_cross_target` and `rust-backend`; `graphics` stays registered
    /// but inactive.
    const ACTIVE_PRODUCT: &str = "[targets]\nactive = [\"_cross_target\", \"rust-backend\"]\n";

    const REGISTRY: &str = "name = \"repo\"\n[targets._cross_target]\nstatus = \"active\"\n[targets.rust-backend]\nstatus = \"active\"\n[targets.graphics]\nstatus = \"active\"\n";

    #[test]
    fn arbiter_aliases_cannot_bypass_active_bindings() {
        let base = scratch("arbiter-aliases");
        let repo = legacy_query_app(
            &base,
            "[targets._CROSS_TARGET]\nstatus = \"active\"\n[targets.\"_croß_target\"]\n",
            "[targets]\nactive = [\"_CROSS_TARGET\", \"_croß_target\"]\n",
            &[
                ("_cross_target/design-rules/global.toml", "[metadata]\n"),
                (
                    "_cross_target/design-rules/inactive.toml",
                    "[metadata]\nbinds = [\"graphics\"]\n",
                ),
            ],
        );
        let listed =
            list_rules(&repo, None, &RuleListFilter::default(), true).expect("unfiltered list");
        assert_eq!(listed.active_targets, [ARBITER]);
        assert_eq!(listed.total, 1);
        assert_eq!(listed.rules[0].rule_id, "global");
        for alias in ["_CROSS_TARGET", "_croß_target"] {
            assert!(
                listed.warnings.iter().any(|warning| {
                    warning.contains(alias) && warning.contains("reserved target")
                })
            );
            for err in [
                list_rules(&repo, Some(alias), &RuleListFilter::default(), true)
                    .expect_err("alias filter"),
                get_rule(&repo, alias, "inactive", true).expect_err("alias lookup"),
            ] {
                assert!(matches!(
                    err,
                    HachiError::InactiveTarget { target, remediation, .. }
                        if target == alias && remediation.contains(ARBITER)
                ));
            }
        }
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn unlisted_arbiter_bindings_require_the_exact_reserved_spelling() {
        let base = scratch("arbiter-binding-spelling");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            "[targets]\nactive = [\"_cross_target\", \"unregistered\"]\n",
            &[
                (
                    "_cross_target/design-rules/alias.toml",
                    "[metadata]\nbinds = [\"_CROSS_TARGET\"]\n",
                ),
                (
                    "_cross_target/design-rules/mixed.toml",
                    "[metadata]\nbinds = [\"unregistered\", \"_croß_target\"]\n",
                ),
            ],
        );
        for id in ["alias", "mixed"] {
            let err = get_rule(&repo, ARBITER, id, true).expect_err("inactive binding");
            assert!(matches!(
                err,
                HachiError::InactiveTarget { remediation, .. }
                    if remediation.contains("exact spelling '_cross_target'")
                        && !remediation.contains("product.toml")
            ));
        }
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn malformed_binds_are_reported_and_excluded_while_absent_binds_stay_global() {
        let base = scratch("malformed-binds");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            ACTIVE_PRODUCT,
            &[
                (
                    "_cross_target/design-rules/global.toml",
                    "[metadata]\nrule_id = \"global\"\n",
                ),
                (
                    "_cross_target/design-rules/scalar.toml",
                    "[metadata]\nbinds = \"ui\"\n",
                ),
                (
                    "_cross_target/design-rules/mixed.toml",
                    "[metadata]\nbinds = [\"rust-backend\", 3]\n",
                ),
                (
                    "rust-backend/design-rules/local.toml",
                    "[metadata]\nrule_id = \"local\"\n",
                ),
            ],
        );
        let listed =
            list_rules(&repo, Some(ARBITER), &RuleListFilter::default(), true).expect("list");
        assert_eq!(listed.total, 1);
        assert_eq!(listed.rules[0].rule_id, "global");
        assert_eq!(listed.rules[0].binds_active_targets, None);
        get_rule(&repo, ARBITER, "global", true).expect("unbound rule");
        assert_eq!(listed.warnings.len(), 2);
        for stem in ["scalar", "mixed"] {
            let path = format!("_cross_target/design-rules/{stem}.toml");
            assert!(
                listed
                    .warnings
                    .iter()
                    .any(|w| w.contains(&path) && w.contains("malformed metadata.binds")),
                "{:?}",
                listed.warnings
            );
            let err = get_rule(&repo, ARBITER, stem, true).expect_err("invalid bindings");
            assert!(
                err.to_string().contains("malformed metadata.binds"),
                "{err}"
            );
        }
        let local = get_rule(&repo, "rust-backend", "local", true).expect("local rule");
        assert!(local.binding_cross_target_rules.is_empty());
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn non_table_metadata_never_makes_a_rule_or_override_unrestricted() {
        let base = scratch("non-table-metadata");
        let inactive = "_cross_target/design-rules/inactive.toml";
        let scalar = "_cross_target/design-rules/scalar.toml";
        let shared = "rust-backend/design-rules/shared.toml";
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            ACTIVE_PRODUCT,
            &[
                (inactive, "[[metadata]]\nbinds = [\"graphics\"]\n"),
                (scalar, "metadata = false\n"),
                (shared, "[rule]\nname = \"No metadata\"\n"),
            ],
        );
        let override_path = format!("product/overrides/{shared}");
        write(
            &repo.join(".code-generation-config").join(&override_path),
            "[[metadata]]\nbinds = []\n",
        );

        let listed = list_rules(&repo, None, &RuleListFilter::default(), true).expect("list");
        assert_eq!(listed.total, 1);
        assert_eq!(listed.rules[0].path, shared);
        assert!(!listed.rules[0].has_product_override);
        let rule = get_rule(&repo, "rust-backend", "shared", true).expect("stack rule");
        assert!(rule.product_override.is_none());
        for (target, path) in [
            (ARBITER, inactive),
            (ARBITER, scalar),
            ("rust-backend", override_path.as_str()),
        ] {
            assert!(
                listed.warnings.iter().any(|warning| {
                    warning.contains(path) && warning.contains("malformed metadata.binds")
                }),
                "{:?}",
                listed.warnings
            );
            let err = get_rule(&repo, target, path, true).expect_err("non-table metadata");
            assert!(
                err.to_string().contains("malformed metadata.binds"),
                "{err}"
            );
        }
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn malformed_local_binds_exclude_rules_and_same_path_overrides() {
        let base = scratch("malformed-local-binds");
        let invalid = "rust-backend/design-rules/invalid.toml";
        let shared = "rust-backend/design-rules/shared.toml";
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            ACTIVE_PRODUCT,
            &[
                (invalid, "[metadata]\nbinds = [\"rust-backend\", \" \"]\n"),
                (shared, "[metadata]\nbinds = [\"graphics\"]\n"),
            ],
        );
        let override_path = format!("product/overrides/{shared}");
        write(
            &repo.join(".code-generation-config").join(&override_path),
            "[metadata]\nbinds = []\n",
        );
        let listed = list_rules(
            &repo,
            Some("rust-backend"),
            &RuleListFilter::default(),
            true,
        )
        .expect("list");
        assert_eq!(listed.total, 1);
        assert_eq!(listed.rules[0].path, shared);
        assert_eq!(listed.rules[0].binds_active_targets, None);
        assert!(!listed.rules[0].has_product_override);
        assert_eq!(listed.warnings.len(), 2);
        for path in [invalid, override_path.as_str()] {
            assert!(
                listed
                    .warnings
                    .iter()
                    .any(|w| w.contains(path) && w.contains("malformed metadata.binds")),
                "{:?}",
                listed.warnings
            );
            let err = get_rule(&repo, "rust-backend", path, true).expect_err("invalid bindings");
            let message = err.to_string();
            assert!(message.contains("rust-backend:"), "{message}");
            assert!(message.contains("malformed metadata.binds"), "{message}");
        }
        let rule = get_rule(&repo, "rust-backend", "shared", true).expect("stack rule");
        assert!(rule.product_override.is_none());
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn malformed_binds_never_make_an_override_apply() {
        let base = scratch("malformed-override");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            ACTIVE_PRODUCT,
            &[(
                "_cross_target/design-rules/shared.toml",
                "[metadata]\nrule_id = \"shared\"\nbinds = [\" rust-backend \"]\n",
            )],
        );
        let path = "product/overrides/_cross_target/design-rules/shared.toml";
        write(
            &repo.join(".code-generation-config").join(path),
            "[metadata]\nrule_id = \"shared\"\nbinds = \"ui\"\n",
        );
        let listed = list_rules(&repo, None, &RuleListFilter::default(), true).expect("list");
        assert_eq!(listed.total, 1);
        assert_eq!(listed.rules[0].source, "stack");
        assert!(!listed.rules[0].has_product_override);
        assert_eq!(listed.warnings.len(), 1);
        assert!(listed.warnings[0].contains(path));
        let rule = get_rule(&repo, ARBITER, "shared", true).expect("stack rule");
        assert_eq!(rule.source, "stack");
        assert!(rule.product_override.is_none());
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn an_active_rule_is_never_shadowed_by_an_inactive_one_in_any_selection_pass() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("active-before-inactive");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            ACTIVE_PRODUCT,
            &[
                // Inactive by its binds; its metadata ID is also the stem of the active rule.
                (
                    "_cross_target/design-rules/security/inactive.toml",
                    "[metadata]\nrule_id = \"scope\"\ncategory = \"security\"\nbinds = [\"graphics\"]\n[rule]\nname = \"Inactive scope\"\n",
                ),
                // Active: no metadata rule_id, so its effective ID is its stem `scope`.
                (
                    "_cross_target/design-rules/security/scope.toml",
                    "[metadata]\ncategory = \"security\"\n[rule]\nname = \"Active scope\"\n",
                ),
                // Two ambiguous active stems and one inactive stem of the same name.
                (
                    "_cross_target/design-rules/a/dup.toml",
                    "[metadata]\nrule_id = \"dup-a\"\n[rule]\nname = \"Dup A\"\n",
                ),
                (
                    "_cross_target/design-rules/b/dup.toml",
                    "[metadata]\nrule_id = \"dup-b\"\n[rule]\nname = \"Dup B\"\n",
                ),
                (
                    "_cross_target/design-rules/c/dup.toml",
                    "[metadata]\nrule_id = \"dup-c\"\nbinds = [\"graphics\"]\n[rule]\nname = \"Dup C\"\n",
                ),
                // Only reachable when inactive: reported as an inactive target, never served.
                (
                    "_cross_target/design-rules/security/ghost.toml",
                    "[metadata]\nrule_id = \"ghost\"\nbinds = [\"graphics\"]\n",
                ),
            ],
        );

        // The listing shows the active stem rule and hides the inactive metadata match.
        let listed =
            list_rules(&repo, Some(ARBITER), &RuleListFilter::default(), true).expect("list");
        let paths: Vec<&str> = listed.rules.iter().map(|rule| rule.path.as_str()).collect();
        assert!(
            paths.contains(&"_cross_target/design-rules/security/scope.toml"),
            "{paths:?}"
        );
        assert!(
            !paths.contains(&"_cross_target/design-rules/security/inactive.toml"),
            "{paths:?}"
        );

        // A lookup by the active rule's stem must find it, though an inactive rule owns its ID.
        let scope = get_rule(&repo, ARBITER, "scope", true).expect("the active rule");
        assert_eq!(scope.rule_id, "scope");
        assert_eq!(scope.path, "_cross_target/design-rules/security/scope.toml");

        // An ambiguous stem names the active candidates only, never the inactive one.
        let err = get_rule(&repo, ARBITER, "dup", true).expect_err("ambiguous");
        let message = err.to_string();
        assert!(message.contains("ambiguous rule stem 'dup'"), "{message}");
        assert!(
            message.contains("_cross_target/design-rules/a/dup.toml"),
            "{message}"
        );
        assert!(
            message.contains("_cross_target/design-rules/b/dup.toml"),
            "{message}"
        );
        assert!(
            !message.contains("_cross_target/design-rules/c/dup.toml"),
            "an inactive rule was offered as an active candidate: {message}"
        );

        // With no active match, an inactive one is diagnosed as such.
        let err = get_rule(&repo, ARBITER, "ghost", true).expect_err("inactive");
        assert!(matches!(err, HachiError::InactiveTarget { .. }), "{err}");
        assert!(err.to_string().contains("binds no active target"), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn an_exact_rule_path_outranks_a_stripped_spelling() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("exact-path-precedence");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            "[targets]\nactive = [\"_cross_target\"]\n",
            &[
                // Below its own `design-rules/`, this nested stack rule's path reads
                // `design-rules/arb.toml` -- the query -- but not as an exact relative path.
                (
                    "_cross_target/design-rules/design-rules/arb.toml",
                    "[metadata]\nrule_id = \"nested-arb\"\n[rule]\nname = \"Nested arb\"\n",
                ),
            ],
        );
        write(
            &repo.join(
                ".code-generation-config/product/overrides/_cross_target/design-rules/arb.toml",
            ),
            "[metadata]\nrule_id = \"top-level-arb\"\n[rule]\nname = \"Top-level arb\"\n",
        );

        let chosen = get_rule(&repo, ARBITER, "design-rules/arb.toml", true).expect("rule");
        assert_eq!(chosen.source, "product-override");
        assert_eq!(chosen.rule_id, "top-level-arb");
        assert_eq!(
            chosen.path,
            "product/overrides/_cross_target/design-rules/arb.toml"
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn project_context_leaves_out_modules_of_inactive_targets_and_says_so() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("inactive-modules");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            "[targets]\nactive = [\"_cross_target\", \"rust-backend\"]\n\n\
             [[modules]]\nname = \"kept\"\ntarget = \"rust-backend\"\n\n\
             [[modules]]\nname = \"dropped\"\ntarget = \"graphics\"\n\n\
             [[modules]]\nname = \"no-target\"\n",
            &[],
        );
        let ctx = project_context(&repo, true).expect("project context");
        let names: Vec<&str> = ctx
            .modules
            .iter()
            .map(|module| module.name.as_str())
            .collect();
        assert_eq!(names, ["kept", "no-target"]);
        assert!(
            ctx.warnings.iter().any(|warning| warning
                .contains("ignoring module 'dropped' for inactive target 'graphics'")),
            "{:?}",
            ctx.warnings
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn malformed_module_targets_are_skipped_while_omitted_targets_are_kept() {
        let base = scratch("non-string-module-target");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            "[targets]\nactive = [\"rust-backend\"]\n\n\
             [[modules]]\nname = \"malformed\"\ntarget = [\"graphics\"]\n\n\
             [[modules]]\nname = \"legacy\"\n",
            &[],
        );
        let ctx = project_context(&repo, true).expect("context");
        assert_eq!(ctx.modules.len(), 1);
        assert_eq!(ctx.modules[0].name, "legacy");
        assert_eq!(
            ctx.warnings,
            [
                "ignoring module 'malformed' with non-string target in product/product.toml [[modules]]"
            ]
        );
        fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    fn non_string_active_targets_are_skipped_with_one_warning() {
        let base = scratch("non-string-targets");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            "[targets]\nactive = [42, \"rust-backend\", false]\n",
            &[],
        );
        let ctx = project_context(&repo, true).expect("context");
        let listed = list_rules(&repo, None, &RuleListFilter::default(), true).expect("list");
        assert_eq!(ctx.active_targets, [ARBITER, "rust-backend"]);
        assert_eq!(listed.active_targets, ctx.active_targets);
        assert_eq!(
            ctx.warnings,
            ["ignoring non-string entry in product/product.toml [targets] active"]
        );
        assert_eq!(listed.warnings, ctx.warnings);
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn invalid_target_identifiers_never_enter_the_active_scope() {
        let base = scratch("invalid-target-id");
        let repo = legacy_query_app(
            &base,
            "[targets.\"backend/\"]\n[targets.\"name..part\"]\n[targets.\"drive:name\"]\n[targets.rust-backend]\n",
            "[targets]\nactive = [\"backend/\", \"name..part\", \"drive:name\", \" rust-backend \"]\n\n\
             [[modules]]\nname = \"bad\"\ntarget = \"backend/\"\n",
            &[
                ("backend/design-rules/hidden.toml", "[metadata]\n"),
                ("rust-backend/design-rules/visible.toml", "[metadata]\n"),
            ],
        );
        let ctx = project_context(&repo, true).expect("context");
        assert_eq!(ctx.active_targets, [ARBITER, "rust-backend"]);
        assert!(ctx.modules.is_empty());
        let listed =
            list_rules(&repo, None, &RuleListFilter::default(), true).expect("unfiltered list");
        assert_eq!(listed.active_targets, ctx.active_targets);
        assert_eq!(listed.total, 1);
        assert_eq!(listed.rules[0].rule_id, "visible");
        for id in ["backend/", "name..part", "drive:name"] {
            let problem = format!("invalid target identifier '{id}'");
            for warnings in [&ctx.warnings, &listed.warnings] {
                assert!(
                    warnings.iter().any(|w| w.contains(&problem)),
                    "{warnings:?}"
                );
            }
            for err in [
                list_rules(&repo, Some(id), &RuleListFilter::default(), true)
                    .expect_err("invalid filter"),
                get_rule(&repo, id, "hidden", true).expect_err("invalid lookup"),
            ] {
                assert!(matches!(err, HachiError::PathEscape(_)), "{err}");
                assert!(err.to_string().contains(&problem), "{err}");
            }
        }
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn malformed_registry_rows_never_activate_a_target() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let product = "[targets]\nactive = [\"_cross_target\", \"rust-backend\", \"graphics\"]\n\n\
             [[modules]]\nname = \"kept\"\ntarget = \"rust-backend\"\n\n\
             [[modules]]\nname = \"dropped\"\ntarget = \"graphics\"\n";
        for (label, registry, expected) in [
            (
                "registry-non-table-row",
                "name = \"repo\"\n[targets]\ngraphics = false\n[targets._cross_target]\nstatus = \"active\"\n[targets.rust-backend]\nstatus = \"active\"\n",
                "ignoring malformed target 'graphics'",
            ),
            (
                "registry-non-string-status",
                "name = \"repo\"\n[targets._cross_target]\nstatus = \"active\"\n[targets.rust-backend]\nstatus = \"active\"\n[targets.graphics]\nstatus = false\n",
                "`status` is a TOML boolean",
            ),
            (
                "registry-unknown-status",
                "name = \"repo\"\n[targets._cross_target]\nstatus = \"active\"\n[targets.rust-backend]\nstatus = \"active\"\n[targets.graphics]\nstatus = \"enabled\"\n",
                "unknown `status` string",
            ),
        ] {
            let base = scratch(label);
            let repo = legacy_query_app(&base, registry, product, &[]);
            let ctx = open_query(&repo, true).expect("resolve");
            let scope = load_product_scope(&ctx, true, &mut ResponseBudget::new()).expect("scope");
            assert_eq!(
                scope.active_targets,
                ["_cross_target", "rust-backend"],
                "{label}"
            );
            assert!(
                scope
                    .warnings
                    .iter()
                    .any(|warning| warning.contains(expected) && warning.contains("graphics")),
                "{label}: {:?}",
                scope.warnings
            );
            let names: Vec<&str> = scope
                .modules
                .iter()
                .map(|module| module.name.as_str())
                .collect();
            assert_eq!(names, ["kept"], "{label}");
            fs::remove_dir_all(&base).expect("cleanup");
        }
    }

    #[test]
    fn a_listed_target_kept_inactive_by_a_malformed_registry_row_points_at_the_registry() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("malformed-registry-remediation");
        let repo = legacy_query_app(
            &base,
            "name = \"repo\"\n[targets]\ngraphics = false\n[targets._cross_target]\nstatus = \"active\"\n[targets.rust-backend]\nstatus = \"active\"\n",
            "[targets]\nactive = [\"_cross_target\", \"rust-backend\", \"graphics\"]\n",
            &[(
                "_cross_target/design-rules/arb.toml",
                "[metadata]\nrule_id = \"arb-graphics\"\nbinds = [\"graphics\"]\n[rule]\nname = \"Arbiter graphics\"\n",
            )],
        );
        // The target is already in the product activation list: every tool that refuses it
        // must name its malformed registry entry, never the list it is already on.
        for err in [
            list_rules(&repo, Some("graphics"), &RuleListFilter::default(), true)
                .expect_err("listed but inactive"),
            get_rule(&repo, "graphics", "anything", true).expect_err("listed but inactive"),
        ] {
            assert!(matches!(err, HachiError::InactiveTarget { .. }), "{err}");
            let message = err.to_string();
            assert!(message.contains("already listed"), "{message}");
            assert!(message.contains("malformed"), "{message}");
            assert!(
                message.contains("_cross_target/folder-structures/repo.toml")
                    && message.contains("[targets.graphics]"),
                "{message}"
            );
            assert!(
                !message.contains("[targets] active to enable it"),
                "told to add an already-listed target: {message}"
            );
        }
        // So must an arbiter rule that binds only that target.
        let err = get_rule(&repo, ARBITER, "arb-graphics", true).expect_err("inactive rule");
        assert!(matches!(err, HachiError::InactiveTarget { .. }), "{err}");
        let message = err.to_string();
        assert!(message.contains("binds 'graphics'"), "{message}");
        assert!(message.contains("already listed"), "{message}");
        assert!(message.contains("malformed"), "{message}");
        assert!(
            message.contains("_cross_target/folder-structures/repo.toml")
                && message.contains("[targets.graphics]"),
            "{message}"
        );
        assert!(
            !message.contains("[targets] active to enable it"),
            "told to add an already-listed target: {message}"
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn module_targets_are_trimmed_like_active_targets() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("padded-module-target");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            "[targets]\nactive = [\"_cross_target\", \"rust-backend\"]\n\n\
             [[modules]]\nname = \"kept\"\ntarget = \" rust-backend \"\n\n\
             [[modules]]\nname = \"dropped\"\ntarget = \" graphics \"\n",
            &[],
        );
        let ctx = project_context(&repo, true).expect("project context");
        let names: Vec<&str> = ctx
            .modules
            .iter()
            .map(|module| module.name.as_str())
            .collect();
        assert_eq!(names, ["kept"]);
        assert_eq!(ctx.modules[0].target, "rust-backend");
        assert!(
            ctx.warnings.iter().any(|warning| warning
                .contains("ignoring module 'dropped' for inactive target 'graphics'")),
            "{:?}",
            ctx.warnings
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn an_exact_inactive_rule_path_reports_its_own_rule() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("inactive-exact-path-precedence");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            "[targets]\nactive = [\"_cross_target\"]\n",
            &[(
                "_cross_target/design-rules/design-rules/arb.toml",
                "[metadata]\nrule_id = \"nested-arb\"\nbinds = [\"graphics\"]\n[rule]\nname = \"Nested arb\"\n",
            )],
        );
        write(
            &repo.join(
                ".code-generation-config/product/overrides/_cross_target/design-rules/arb.toml",
            ),
            "[metadata]\nrule_id = \"top-level-arb\"\nbinds = [\"graphics\"]\n[rule]\nname = \"Top-level arb\"\n",
        );
        let err = get_rule(&repo, ARBITER, "design-rules/arb.toml", true).expect_err("inactive");
        assert!(matches!(err, HachiError::InactiveTarget { .. }), "{err}");
        assert!(err.to_string().contains("top-level-arb"), "{err}");
        assert!(!err.to_string().contains("nested-arb"), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_malformed_target_registry_is_reported_not_only_cross_target() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("malformed-registry");
        // The `]` closing the table header is missing: valid TOML? No.
        let repo = legacy_query_app(
            &base,
            "[targets.rust-backend\nstatus = \"active\"\n",
            ACTIVE_PRODUCT,
            &[],
        );
        let ctx = open_query(&repo, true).expect("resolve");
        let scope = load_product_scope(&ctx, false, &mut ResponseBudget::new()).expect("scope");
        assert_eq!(scope.active_targets, ["_cross_target"]);
        assert!(
            scope
                .warnings
                .iter()
                .any(|warning| warning.contains("failed to parse")
                    && warning.contains("_cross_target/folder-structures/repo.toml")
                    && warning.contains("TOML syntax error")
                    && warning.contains("treating only '_cross_target' as registered")),
            "{:?}",
            scope.warnings
        );
        // The product target is still reported unregistered, now next to the reason its registry
        // could not be read.
        assert!(
            scope
                .warnings
                .iter()
                .any(|warning| warning.contains("ignoring unregistered target 'rust-backend'")),
            "{:?}",
            scope.warnings
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

    /// A legacy-subtree repository over the shared [`REGISTRY`]/[`ACTIVE_PRODUCT`] pair whose
    /// vendored stack ships six parseable rules of two categories plus one `_cross_target` rule.
    fn listing_query_app(base: &Path) -> PathBuf {
        legacy_query_app(
            base,
            REGISTRY,
            ACTIVE_PRODUCT,
            &[
                (
                    "rust-backend/design-rules/contracts/domain-events.toml",
                    "[metadata]\nrule_id = \"domain-events\"\ncategory = \"contracts\"\nseverity = \"error\"\nversion = \"1.0.0\"\n[rule]\nname = \"Domain events carry event_id\"\npayload = \"every emitted event carries an event_id field\"\n",
                ),
                (
                    "rust-backend/design-rules/organization/layers.toml",
                    "[metadata]\nrule_id = \"backend-layers\"\ncategory = \"organization\"\nseverity = \"error\"\nversion = \"1.0.0\"\n[rule]\nname = \"Backend four layers\"\n",
                ),
                (
                    "rust-backend/design-rules/organization/naming/casing.toml",
                    "[metadata]\nrule_id = \"rust-casing\"\ncategory = \"organization\"\nseverity = \"error\"\nversion = \"1.0.0\"\n[rule]\nname = \"Rust naming\"\nmotif = \"snake_case identifiers\"\n",
                ),
                (
                    "rust-backend/design-rules/security/secrets.toml",
                    "[metadata]\nrule_id = \"no-secrets\"\ncategory = \"security\"\nseverity = \"error\"\nversion = \"1.0.0\"\n[rule]\nname = \"No secrets in source\"\n",
                ),
                (
                    "rust-backend/design-rules/security/audit.toml",
                    "[metadata]\nrule_id = \"audit-log\"\ncategory = \"security\"\nseverity = \"warning\"\nversion = \"1.0.0\"\n[rule]\nname = \"Audit log\"\n",
                ),
                (
                    "_cross_target/design-rules/organization/monorepo-layout.toml",
                    "[metadata]\nrule_id = \"monorepo-layout\"\ncategory = \"cross-target\"\nseverity = \"error\"\nversion = \"1.0.0\"\n[rule]\nname = \"Monorepo layout\"\n",
                ),
            ],
        )
    }

    fn listed_ids(response: &RuleListResponse) -> Vec<String> {
        response
            .rules
            .iter()
            .map(|rule| rule.rule_id.clone())
            .collect()
    }

    fn search(query: &str) -> RuleListFilter<'_> {
        RuleListFilter {
            query: Some(query),
            ..RuleListFilter::default()
        }
    }

    #[test]
    fn rule_folder_and_compliance_filters_use_full_case_folding() {
        let base = scratch("case-fold");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            ACTIVE_PRODUCT,
            &[
                (
                    "rust-backend/design-rules/example.toml",
                    "[metadata]\ncategory = 'Straße'\n[rule]\nname = 'ΟΣΑ'\n",
                ),
                (
                    "rust-backend/folder-structures/Straße.toml",
                    "name = 'example'\n",
                ),
                (
                    "rust-backend/compliance-test-prompts-for-llm-agent/check.md",
                    "# ΟΣΑ\n| Rule |\n|---|\n| Straße |\n",
                ),
            ],
        );
        let filter = RuleListFilter {
            category: Some("STRASSE"),
            ..search("ΟΣ")
        };
        let rules = list_rules(&repo, Some("rust-backend"), &filter, true).unwrap();
        assert_eq!(listed_ids(&rules), ["example"]);
        let folders = get_folder_structure(&repo, "rust-backend", Some("STRASSE"), true).unwrap();
        assert_eq!(folders.documents.len(), 1);
        let filter = ComplianceFilter {
            category: Some("ΟΣ"),
            query: Some("STRASSE"),
        };
        let compliance = get_compliance_checklist(&repo, "rust-backend", &filter, true).unwrap();
        assert!(compliance.documents[0].content.contains("| Straße |"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_query_searches_every_listed_field_and_the_raw_rule_text() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("list-query");
        let repo = listing_query_app(&base);

        // By rule_id.
        let by_id = list_rules(&repo, None, &search("domain-events"), true).expect("by rule_id");
        assert_eq!(listed_ids(&by_id), ["domain-events"]);
        assert_eq!(by_id.filter_query.as_deref(), Some("domain-events"));

        // By raw rule text only the specification carries (`payload` is absent from every field
        // but the TOML itself).
        let by_content =
            list_rules(&repo, None, &search("EVENT_ID"), true).expect("by raw content");
        assert_eq!(listed_ids(&by_content), ["domain-events"]);
        assert_eq!(by_content.total, 1);

        // By name, case-insensitively.
        let by_name = list_rules(&repo, None, &search("audit LOG"), true).expect("by name");
        assert_eq!(listed_ids(&by_name), ["audit-log"]);

        // By the rule file path a listing shows.
        let by_path = list_rules(&repo, None, &search("naming/casing"), true).expect("by path");
        assert_eq!(listed_ids(&by_path), ["rust-casing"]);

        // A query and a category filter combine: both must match.
        let combined = list_rules(
            &repo,
            None,
            &RuleListFilter {
                category: Some("security"),
                query: Some("event_id"),
                ..RuleListFilter::default()
            },
            true,
        )
        .expect("combined filters");
        assert_eq!(combined.total, 0, "{:?}", listed_ids(&combined));

        // Across targets, the _cross_target rule is searched too.
        let arbiter = list_rules(&repo, None, &search("monorepo"), true).expect("arbiter rule");
        assert_eq!(listed_ids(&arbiter), ["monorepo-layout"]);

        // A blank query is no filter at all.
        let blank = RuleListFilter {
            query: Some("  "),
            category: Some("  "),
            offset: None,
            limit: None,
        };
        let all = list_rules(&repo, None, &blank, true).expect("blank query");
        assert_eq!(all.total, 6, "a blank query narrows nothing");
        assert_eq!(all.filter_query, None);
        assert_eq!(all.filter_category, None);
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_listing_is_paged_with_offset_and_limit_and_says_whether_more_follow() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("list-pages");
        let repo = listing_query_app(&base);
        let all = list_rules(&repo, None, &RuleListFilter::default(), true).expect("full listing");
        assert_eq!(all.total, 6);
        assert_eq!(all.returned, 6);
        assert!(!all.has_more);
        assert_eq!(all.rules.len(), all.returned);

        let first = list_rules(
            &repo,
            None,
            &RuleListFilter {
                limit: Some(2),
                ..RuleListFilter::default()
            },
            true,
        )
        .expect("first page");
        assert_eq!((first.total, first.returned), (6, 2));
        assert!(first.has_more);
        assert_eq!(first.rules.len(), 2);

        let last = list_rules(
            &repo,
            None,
            &RuleListFilter {
                offset: Some(4),
                limit: Some(2),
                ..RuleListFilter::default()
            },
            true,
        )
        .expect("last page");
        assert_eq!((last.total, last.returned), (6, 2));
        assert!(!last.has_more);

        // Pages partition the full listing in its order, with no rule repeated or dropped.
        let mut paged = Vec::new();
        for offset in [0, 2, 4] {
            let page = list_rules(
                &repo,
                None,
                &RuleListFilter {
                    offset: Some(offset),
                    limit: Some(2),
                    ..RuleListFilter::default()
                },
                true,
            )
            .expect("page");
            paged.extend(listed_ids(&page));
        }
        let mut whole = listed_ids(&all);
        whole.sort();
        paged.sort();
        assert_eq!(paged, whole);

        // An offset past the end is an empty page that still reports the total and no more.
        let beyond = list_rules(
            &repo,
            None,
            &RuleListFilter {
                offset: Some(99),
                ..RuleListFilter::default()
            },
            true,
        )
        .expect("beyond the end");
        assert_eq!((beyond.total, beyond.returned), (6, 0));
        assert!(!beyond.has_more);

        // Paging applies to the searched set, and a page stays within it.
        let searched = list_rules(
            &repo,
            None,
            &RuleListFilter {
                query: Some("organization"),
                limit: Some(1),
                ..RuleListFilter::default()
            },
            true,
        )
        .expect("paged search");
        assert_eq!(searched.total, 3, "the three organization rules");
        assert_eq!(searched.returned, 1);
        assert!(searched.has_more);

        // A zero limit is refused with a fix, never treated as "no limit".
        let err = list_rules(
            &repo,
            None,
            &RuleListFilter {
                limit: Some(0),
                ..RuleListFilter::default()
            },
            true,
        )
        .expect_err("zero limit");
        assert!(
            matches!(err, HachiError::InvalidArgument(ref msg) if msg.contains("limit")),
            "{err}"
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn the_unsearched_unpaged_listing_keeps_its_answer_shape() {
        let base = scratch("list-shape");
        let repo = listing_query_app(&base);
        let response = list_rules(&repo, None, &RuleListFilter::default(), true).expect("listing");
        let json = serde_json::to_value(&response).expect("serialize");
        // Backward compatible: the fields a caller already read are unchanged...
        for key in ["pinned_version", "active_targets", "total", "rules"] {
            assert!(json.get(key).is_some(), "missing {key}: {json}");
        }
        assert!(json.get("filter_query").is_none(), "{json}");
        // ...the paging fields say exactly what an unpaged answer means...
        assert_eq!(json["returned"], json["rules"].as_array().unwrap().len());
        assert_eq!(json["has_more"], false);
        // ...and no warning field is written when there is no warning.
        assert!(json.get("warnings").is_none(), "{json}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_malformed_rule_file_is_warned_about_at_listing_and_reported_at_lookup() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("list-malformed");
        let repo = listing_query_app(&base);
        let stack = repo.join(".code-generation-config/stack");
        write(
            &stack.join("rust-backend/design-rules/contracts/broken.toml"),
            "[metadata]\nrule_id = \"broken\n",
        );
        write(
            &stack.join("rust-backend/design-rules/contracts/wrong.toml"),
            "[metadata\nrule_id = \"wrong\"\n",
        );
        write(
            &repo.join(".code-generation-config/product/overrides/rust-backend/design-rules/organization/over-broken.toml"),
            "metadata = [\n",
        );

        let listed = list_rules(
            &repo,
            Some("rust-backend"),
            &RuleListFilter::default(),
            true,
        )
        .expect("listing");
        // The parseable rules still list; the broken files are named, with their parse errors.
        assert_eq!(listed.total, 5, "{:?}", listed_ids(&listed));
        let warnings = listed.warnings.join("\n");
        assert!(warnings.contains("contracts/broken.toml"), "{warnings}");
        assert!(warnings.contains("contracts/wrong.toml"), "{warnings}");
        assert!(warnings.contains("over-broken.toml"), "{warnings}");
        assert!(warnings.contains("line 2, column 1"), "{warnings}");
        assert!(warnings.contains("not valid TOML"), "{warnings}");
        assert!(
            listed
                .warnings
                .iter()
                .all(|warning| warning.contains("was skipped")),
            "{warnings}"
        );

        // A lookup naming the broken file reports the parse error, never a missing rule...
        let err = get_rule(&repo, "rust-backend", "broken", true).expect_err("broken rule");
        let message = err.to_string();
        assert!(matches!(err, HachiError::InvalidManifest(_)), "{message}");
        assert!(
            message.contains("contracts/broken.toml")
                && message.contains("not valid TOML")
                && message.contains("line 2"),
            "{message}"
        );
        // ...and so does one naming the broken product override by its path.
        let err = get_rule(&repo, "rust-backend", "organization/over-broken.toml", true)
            .expect_err("broken override");
        assert!(matches!(err, HachiError::InvalidManifest(_)), "{err}");
        let err = get_rule(
            &repo,
            "rust-backend",
            "design-rules/organization/over-broken.toml",
            true,
        )
        .expect_err("broken override by target-relative path");
        assert!(matches!(err, HachiError::InvalidManifest(_)), "{err}");

        // A rule that is missing everywhere keeps the plain not-found answer.
        let err = get_rule(&repo, "rust-backend", "no-such-rule", true).expect_err("missing");
        assert!(matches!(err, HachiError::NotFound(_)), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn broken_rule_diagnostics_are_bounded_and_charged() {
        for text in [
            "private_key = 1\nprivate_key = 2",
            "private_key = 1\nprivate_key.child = 2",
        ] {
            let err = toml::from_str::<toml::Value>(text).unwrap_err();
            let diagnostic = rule_parse_error(text, &err);
            assert!(!diagnostic.contains("private_key"), "{diagnostic}");
            assert!(diagnostic.contains("line 2"), "{diagnostic}");
        }
        let mut spent = ResponseBudget {
            used: MAX_QUERY_RESPONSE_BYTES,
            limit: MAX_QUERY_RESPONSE_BYTES,
        };
        let mut skipped = SkippedRules::default();
        assert!(
            skipped
                .record(
                    &mut spent,
                    "bad",
                    "t/design-rules/bad.toml",
                    "design-rules/bad.toml",
                    || "error".into()
                )
                .is_err()
        );
        assert!(
            Warnings::new()
                .push(
                    &mut ResponseBudget {
                        used: MAX_QUERY_RESPONSE_BYTES,
                        limit: MAX_QUERY_RESPONSE_BYTES,
                    },
                    "error".into()
                )
                .is_err()
        );

        let base = scratch("bad-candidates");
        let repo = legacy_query_app(&base, REGISTRY, ACTIVE_PRODUCT, &[]);
        let rules = repo.join(".code-generation-config/stack/rust-backend/design-rules");
        for i in 0..MAX_LISTED_CANDIDATES + 2 {
            write(&rules.join(format!("{i}/bad.toml")), "invalid = [");
        }
        let err = get_rule(&repo, "rust-backend", "bad", true)
            .unwrap_err()
            .to_string();
        assert_eq!(err.matches("/bad.toml").count(), MAX_LISTED_CANDIDATES);
        assert!(err.contains("and 2 more"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn deduplicated_overrides_are_searchable_with_unicode_filters() {
        let base = scratch("override-query");
        let path = "rust-backend/design-rules/org/sample.toml";
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            ACTIVE_PRODUCT,
            &[(path, "[metadata]\nrule_id='sample'\ncategory='SÉCURITÉ'\n")],
        );
        let product = repo
            .join(".code-generation-config/product/overrides")
            .join(path);
        write(
            &product,
            "[metadata]\nrule_id='sample'\n[rule]\nname='ZÜRICH'\n",
        );
        let filter = RuleListFilter {
            query: Some("zürich"),
            category: Some("sécurité"),
            ..Default::default()
        };
        let result = list_rules(&repo, None, &filter, true).unwrap();
        assert_eq!(listed_ids(&result), ["sample"]);
        assert_eq!(result.rules[0].source, "stack");
        write(
            &product,
            "[metadata]\nrule_id='different'\n[rule]\nname='ZÜRICH'\n",
        );
        let result = list_rules(&repo, None, &search("zürich"), true).unwrap();
        assert_eq!(listed_ids(&result), ["different"]);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn compliance_counts_filtered_out_files_and_omits_blank_filters() {
        let base = scratch("compliance-gather");
        let repo = compliance_query_app(&base);
        let result = get_compliance_checklist(
            &repo,
            "rust-backend",
            &ComplianceFilter {
                category: Some("  "),
                query: Some("\t"),
            },
            true,
        )
        .unwrap();
        assert!(result.filter_query.is_none() && result.filter_category.is_none());
        let config = repo.join(".code-generation-config");
        let dir = config.join("stack/rust-backend/compliance-test-prompts-for-llm-agent");
        let text = "x".repeat(MAX_QUERY_FILE_BYTES as usize);
        for i in 0..3 {
            write(&dir.join(format!("{i}.md")), &text);
        }
        write(&config.join("product/compliance/rust-backend.md"), &text);
        let err = get_compliance_checklist(
            &repo,
            "rust-backend",
            &ComplianceFilter {
                category: None,
                query: Some("audit"),
            },
            true,
        )
        .unwrap_err();
        assert!(
            matches!(err, HachiError::InvalidArgument(_)) && err.to_string().contains("byte limit")
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn inline_code_and_indented_fences_leave_compliance_sections_visible() {
        let section = "## Security\n| Rule |\n|---|\n| audit |";
        for example in ["```code```", "    ```md", "\t~~~md"] {
            let doc = format!("# Examples\n{example}\n{section}");
            assert_eq!(
                narrow_markdown_sections(&doc, "security", Some("audit")),
                (Some(section.to_string()), 1),
                "{example:?}"
            );
        }
    }

    #[test]
    fn indented_examples_neither_split_sections_nor_supply_table_rows() {
        for indent in ["    ", "\t", "  \t"] {
            let table = "   | Rule |\n   |---|\n   | real match |";
            let doc = format!(
                "   # Rules\n\n{indent}# Example\n{indent}| Fake |\n{indent}|---|\n{indent}| fake match |\n\n{table}\n\n# Other\nend"
            );
            assert_eq!(
                narrow_markdown_tables(&doc, Some("match")),
                Some(format!("{table}\n"))
            );
            assert_eq!(
                narrow_markdown_sections(&doc, "rules", Some("match")),
                (Some(format!("   # Rules\n{table}")), 1)
            );
        }
    }

    #[test]
    fn fenced_examples_neither_split_sections_nor_supply_table_rows() {
        for (opening, closing) in [("~~~md", "~~~~  "), ("````md", "````")] {
            let section = format!(
                "# Rules\n{opening}\n```\n# Example\n~~~~ text\n```` text\n| Fake |\n|---|\n| match |\n{closing}\n| Real |\n|---|\n| match |"
            );
            let doc = format!("{section}\n# Other\nend");
            assert_eq!(
                narrow_markdown_sections(&doc, "rules", None),
                (Some(section), 1)
            );
            let table = "| Real |\n|---|\n| match |";
            assert_eq!(
                narrow_markdown_tables(&doc, Some("match")),
                Some(format!("{table}\n"))
            );
            assert_eq!(
                narrow_markdown_sections(&doc, "rules", Some("match")),
                (Some(format!("# Rules\n{table}")), 1)
            );
        }
    }

    #[test]
    fn markdown_filters_keep_fenced_headings_and_separate_tables() {
        let doc = "# Équipe\n```sh\n# comment\n```\n| A |\n|---|\n| ÉTÉ |\n\n| B |\n|---|\n| été |\n# Équipe two\nno row";
        let (whole, _) = narrow_markdown_sections(doc, "équipe", None);
        assert!(whole.unwrap().contains("```sh\n# comment\n```"));
        let (filtered, count) = narrow_markdown_sections(doc, "équipe", Some("été"));
        assert_eq!(count, 1);
        assert_eq!(
            filtered.unwrap(),
            "# Équipe\n| A |\n|---|\n| ÉTÉ |\n\n| B |\n|---|\n| été |"
        );
        assert_eq!(
            narrow_markdown_sections(doc, "équipe", Some("missing")),
            (None, 0)
        );
    }

    #[test]
    fn a_malformed_warning_is_reported_once_when_the_same_file_is_listed_twice() {
        let base = scratch("list-malformed-once");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            "[targets]\nactive = [\"_cross_target\", \"rust-backend\", \"graphics\"]\n",
            &[(
                "rust-backend/design-rules/contracts/broken.toml",
                "[metadata\n",
            )],
        );
        let listed = list_rules(
            &repo,
            Some("rust-backend"),
            &RuleListFilter::default(),
            true,
        )
        .expect("listing");
        let broken = listed
            .warnings
            .iter()
            .filter(|warning| warning.contains("broken.toml"))
            .count();
        assert_eq!(broken, 1, "{:?}", listed.warnings);
        fs::remove_dir_all(&base).expect("cleanup");
    }

    /// A legacy-subtree repository whose target ships one compliance checklist and whose product
    /// adds a second compliance document, both markdown with headings and rule tables.
    fn compliance_query_app(base: &Path) -> PathBuf {
        let repo = legacy_query_app(base, REGISTRY, ACTIVE_PRODUCT, &[]);
        let config = repo.join(".code-generation-config");
        write(
            &config.join("stack/rust-backend/compliance-test-prompts-for-llm-agent/design-rules-compliance-prompts.md"),
            "# Design Rules Compliance Checks\n\nUse these prompts to check the workspace.\n\n## Organization\n\nLayout guidance for every crate.\n\n| Rule ID | Description |\n|---|---|\n| backend-layers | Backend four layers |\n| rust-casing | Snake case identifiers |\n\n## Security\n\nSecret handling.\n\n| Rule ID | Description |\n|---|---|\n| no-secrets | No secrets in source |\n| audit-log | Audit log entries |\n",
        );
        write(
            &config.join("product/compliance/rust-backend.md"),
            "# Product rust-backend compliance\n\n| Rule ID | Description |\n|---|---|\n| product-audit-log | Product audit logging policy |\n",
        );
        repo
    }

    fn compliance_contents(response: &ComplianceChecklistResponse) -> String {
        response
            .documents
            .iter()
            .map(|doc| format!("## {}\n{}", doc.path, doc.content))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_unfiltered_compliance_checklist_returns_every_document_whole() {
        assert!(
            std::env::var_os(crate::pin::ENV_LOCAL_PATH).is_none(),
            "unset HACHI_LOCAL_PATH to run the tests"
        );
        let base = scratch("compliance-whole");
        let repo = compliance_query_app(&base);
        let response =
            get_compliance_checklist(&repo, "rust-backend", &ComplianceFilter::default(), true)
                .expect("whole checklist");
        assert_eq!(response.documents.len(), 2);
        let stack_doc = &response.documents[0];
        assert!(stack_doc.content.contains("## Security"));
        assert!(!stack_doc.content.contains("| product-audit-log"));
        assert!(
            response
                .documents
                .iter()
                .any(|doc| doc.source == "product" && doc.content.contains("product-audit-log"))
        );
        let json = serde_json::to_value(&response).expect("serialize");
        assert!(json.get("filter_category").is_none(), "{json}");
        assert!(json.get("filter_query").is_none(), "{json}");
        assert!(json.get("warnings").is_none(), "{json}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_category_keeps_the_matching_sections_with_their_tables_whole() {
        let base = scratch("compliance-category");
        let repo = compliance_query_app(&base);
        let response = get_compliance_checklist(
            &repo,
            "rust-backend",
            &ComplianceFilter {
                category: Some("organization"),
                query: None,
            },
            true,
        )
        .expect("category filter");
        let text = compliance_contents(&response);
        assert!(text.contains("## Organization"), "{text}");
        assert!(text.contains("backend-layers"), "{text}");
        assert!(text.contains("rust-casing"), "{text}");
        assert!(!text.contains("| no-secrets |"), "{text}");
        assert!(!text.contains("## Security"), "{text}");
        // The first line of the document (its title heading) matched too and stays; the
        // product document holds no 'organization' section at all.
        assert!(!text.contains("product-audit-log"), "{text}");
        assert!(
            response.warnings.iter().any(|warning| warning
                .contains("product/compliance/rust-backend.md")
                && warning.contains("category 'organization'")),
            "{:?}",
            response.warnings
        );
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_query_keeps_only_matching_table_rows_with_their_header() {
        let base = scratch("compliance-query");
        let repo = compliance_query_app(&base);
        let response = get_compliance_checklist(
            &repo,
            "rust-backend",
            &ComplianceFilter {
                category: None,
                query: Some("AUDIT-LOG"),
            },
            true,
        )
        .expect("query filter");
        let text = compliance_contents(&response);
        assert!(text.contains("| Rule ID | Description |"), "{text}");
        assert!(text.contains("|---|---|"), "{text}");
        assert!(text.contains("| audit-log | Audit log entries |"), "{text}");
        assert!(!text.contains("| no-secrets |"), "{text}");
        assert!(!text.contains("| backend-layers |"), "{text}");
        // Both tables in the stack document now hold a matching row, and the tables still carry
        // their header rows.
        assert_eq!(
            text.matches("| Rule ID | Description |").count(),
            2,
            "{text}"
        );
        // A query searches every document: the product row matches as well.
        assert!(text.contains("product-audit-log"), "{text}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_category_and_a_query_narrow_together() {
        let base = scratch("compliance-both");
        let repo = compliance_query_app(&base);
        let response = get_compliance_checklist(
            &repo,
            "rust-backend",
            &ComplianceFilter {
                category: Some("security"),
                query: Some("audit-log"),
            },
            true,
        )
        .expect("both filters");
        let text = compliance_contents(&response);
        assert!(text.contains("## Security"), "{text}");
        assert!(text.contains("| audit-log |"), "{text}");
        assert!(!text.contains("| no-secrets |"), "{text}");
        assert!(!text.contains("## Organization"), "{text}");
        assert!(!text.contains("backend-layers"), "{text}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_filter_matching_nothing_is_a_not_found_naming_the_filter() {
        let base = scratch("compliance-none");
        let repo = compliance_query_app(&base);
        let err = get_compliance_checklist(
            &repo,
            "rust-backend",
            &ComplianceFilter {
                category: Some("no-such-section"),
                query: None,
            },
            true,
        )
        .expect_err("no section");
        assert!(matches!(err, HachiError::NotFound(_)), "{err}");
        assert!(
            err.to_string().contains("category 'no-such-section'"),
            "{err}"
        );

        let err = get_compliance_checklist(
            &repo,
            "rust-backend",
            &ComplianceFilter {
                category: None,
                query: Some("no-such-row"),
            },
            true,
        )
        .expect_err("no row");
        assert!(matches!(err, HachiError::NotFound(_)), "{err}");
        assert!(err.to_string().contains("query 'no-such-row'"), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn template_roots_round_trip_and_other_prefixes_remain_literal() {
        let base = scratch("template-prefix");
        let repo = legacy_query_app(
            &base,
            REGISTRY,
            ACTIVE_PRODUCT,
            &[
                ("rust-backend/code-structures/top.rs", "top"),
                (
                    "rust-backend/code-structures/product/overrides/rust-backend/top.rs",
                    "nested",
                ),
            ],
        );
        write(
            &repo.join(
                ".code-generation-config/product/overrides/rust-backend/comment-structures/doc.txt",
            ),
            "doc",
        );
        for root in ["code-structures", "comment-structures"] {
            let first = get_template(&repo, "rust-backend", root, true).unwrap();
            let path = first.resolved_path.as_deref().unwrap();
            let again = get_template(&repo, "rust-backend", path, true).unwrap();
            assert_eq!(again.resolved_path, first.resolved_path);
            assert_eq!(again.available_templates, first.available_templates);
        }
        let literal = get_template(
            &repo,
            "rust-backend",
            "product/overrides/rust-backend/top.rs",
            true,
        )
        .unwrap();
        assert_eq!(literal.content.as_deref(), Some("nested"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_template_resolved_path_reads_back_as_the_path() {
        let base = scratch("template-roundtrip");
        let repo = legacy_query_app(&base, REGISTRY, ACTIVE_PRODUCT, &[]);
        let config = repo.join(".code-generation-config");
        let template_rel = "rust-backend/code-structures/rust/modules/domain/events.toml";
        write(
            &config.join("stack").join(template_rel),
            "schema_version = 2\n[template]\nname = \"domain events\"\n",
        );
        write(
            &config
                .join("product/overrides/rust-backend/code-structures/comment-structures/doc.txt"),
            "product-only comment template",
        );

        let first = get_template(
            &repo,
            "rust-backend",
            "code-structures/rust/modules/domain/events.toml",
            true,
        )
        .expect("first fetch");
        let resolved = first.resolved_path.clone().expect("resolved path");
        assert_eq!(resolved, template_rel);

        // The resolved path, passed back as `path`, reads the same template.
        let round_trip = get_template(&repo, "rust-backend", &resolved, true).expect("round trip");
        assert_eq!(round_trip.content, first.content);
        assert_eq!(round_trip.resolved_path.as_deref(), Some(template_rel));

        // A product override's resolved path round-trips too.
        let override_rel =
            "product/overrides/rust-backend/code-structures/comment-structures/doc.txt";
        let product = get_template(&repo, "rust-backend", override_rel, true)
            .expect("product template by its resolved path");
        assert_eq!(product.source.as_deref(), Some("product-override"));
        assert_eq!(
            product.content.as_deref(),
            Some("product-only comment template")
        );

        // The strip is the caller's own target only: another target's prefix is not a template
        // path, and traversal stays refused however it is spelled.
        let err = get_template(
            &repo,
            "rust-backend",
            "kotlin-app/code-structures/x.toml",
            true,
        )
        .expect_err("another target's prefix");
        assert!(matches!(err, HachiError::NotFound(_)), "{err}");
        for escape in [
            "rust-backend/../../etc/passwd",
            "rust-backend//etc/passwd",
            "./rust-backend/../secret",
        ] {
            assert!(
                get_template(&repo, "rust-backend", escape, true).is_err(),
                "escape '{escape}' was served"
            );
        }
        // A caller-supplied paths keeps working exactly as before.
        let plain = get_template(
            &repo,
            "rust-backend",
            "code-structures/rust/modules/domain/events.toml",
            true,
        )
        .expect("plain path");
        assert_eq!(plain.resolved_path.as_deref(), Some(template_rel));
        fs::remove_dir_all(&base).expect("cleanup");
    }
}
