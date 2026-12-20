use super::*;
use shared_serialization_infrastructure::toml_edit;

// Preserve both membership and eligibility for workflows and contract
// selectors. The compiler and the graph use the same split-feature rules.
pub(in crate::query::graph) fn feature_index(
    text: &str,
    budget: &mut ResponseBudget,
) -> Result<(BTreeMap<String, bool>, bool)> {
    let mut active = BTreeMap::new();
    let Ok(doc) = toml_edit::ImDocument::parse(text) else {
        return Ok((active, true));
    };
    let features = contracts::FeatureScope::new(Some(&doc), "");
    let mut pending = false;
    // Workflows check every feature. Module membership is checked in the selected graph scope.
    features.check_decisions(&doc, "", &[], |_, _, _| pending = true);
    for row in &features.rows {
        if let Some(id) = row.get("id").and_then(toml_edit::Item::as_str) {
            budget.charge(id.len())?;
            active.insert(id.to_owned(), features.eligible(id));
        }
    }
    Ok((active, pending))
}

pub(super) type Args = Map<String, Value>;

pub(super) fn arg<'a>(args: &'a Args, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub(super) fn invalid(reason: &str) -> HachiError {
    HachiError::InvalidArgument(reason.into())
}

// Git's core.protectHFS treats these characters as ignorable in a name.
fn hfs_ignorable(c: char) -> bool {
    matches!(c,
        '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}'
    )
}

pub(crate) fn path(raw: &str) -> Result<String> {
    let path = relative(raw)?;
    if path.contains(char::is_control)
        || path.split('/').any(|part| {
            let folded;
            let name = if part.is_ascii() {
                part
            } else {
                folded = part.replace(hfs_ignorable, "");
                &folded
            };
            let name = name.trim_end_matches(['.', ' ']);
            name.eq_ignore_ascii_case(".git")
                || name.split_once('~').is_some_and(|(stem, digits)| {
                    stem.eq_ignore_ascii_case("git")
                        && !digits.is_empty()
                        && digits.bytes().all(|b| b.is_ascii_digit())
                })
        })
    {
        return Err(invalid("invalid repository path"));
    }
    Ok(path)
}

pub(super) fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}

pub(super) fn parse(text: &str, source: &str) -> Result<Toml> {
    text.parse()
        .map_err(|_| HachiError::InvalidManifest(format!("invalid TOML in {source}")))
}

#[derive(Serialize)]
struct PlannedFileOp {
    path: String,
    action: &'static str,
    owner_target: String,
    pre_sha256: Option<String>,
    base_sha256: Option<String>,
    post_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<String>,
    provenance: BTreeSet<String>,
}

#[derive(Default, Serialize)]
struct Summary {
    create: usize,
    update: usize,
    noop: usize,
    warnings: usize,
    unresolved_questions: usize,
}

#[derive(Serialize)]
pub(super) struct ChangePlan {
    schema_version: &'static str,
    snapshot_id: String,
    contract_fingerprint: String,
    pub(super) scope: Value,
    idempotent: bool,
    summary: Summary,
    operations: Vec<PlannedFileOp>,
    pub(super) next_questions: Vec<Value>,
    pub(super) warnings: Vec<Value>,
}

impl ChangePlan {
    pub(super) fn question(&mut self, kind: &str, source: &str, prompt: &str) {
        self.next_questions
            .push(json!({"kind":kind,"source":source,"prompt":prompt,"value_type":"string"}));
    }

    pub(super) fn warn(&mut self, code: &str, source: &str, message: &str) {
        self.warnings
            .push(json!({"code":code,"source":source,"message":message}));
    }

    pub(super) fn issue(&mut self, code: &str, path: &str, message: &str) {
        self.warn(code, path, message);
        self.question(code, path, message);
    }

    pub(super) fn finish(&mut self) -> Result<Value> {
        self.summary = Summary::default();
        self.operations.sort_by(|a, b| a.path.cmp(&b.path));
        let mut seen = BTreeSet::new();
        for op in &self.operations {
            if !seen.insert(crate::casefold::name_key(&op.path)) {
                return Err(invalid("multiple operations for the same path"));
            }
            match op.action {
                "create" => self.summary.create += 1,
                "update" => self.summary.update += 1,
                _ => self.summary.noop += 1,
            }
        }
        self.summary.warnings = self.warnings.len();
        self.summary.unresolved_questions = self.next_questions.len();
        Ok(json!(self))
    }
}

// A single contiguous hunk, trimming the common prefix and suffix except
// for three context lines. Linear even for large entirely different files.
fn diff(path: &str, old: Option<&str>, new: &str) -> String {
    if old == Some(new) {
        return String::new();
    }
    let before: Vec<_> = old.unwrap_or_default().split_inclusive('\n').collect();
    let after: Vec<_> = new.split_inclusive('\n').collect();
    let common = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let tail = before[common..]
        .iter()
        .rev()
        .zip(after[common..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let start = common.saturating_sub(3);
    let skip = tail.saturating_sub(3);
    let range = |len: usize| {
        let count = len - skip - start;
        format!("{},{count}", start + usize::from(count > 0))
    };
    let from = old.map_or_else(|| "/dev/null".into(), |_| format!("a/{path}"));
    let mut result = format!(
        "--- {from}\n+++ b/{path}\n@@ -{} +{} @@\n",
        range(before.len()),
        range(after.len())
    );
    for (prefix, lines) in [
        (' ', &before[start..common]),
        ('-', &before[common..before.len() - tail]),
        ('+', &after[common..after.len() - tail]),
        (' ', &after[after.len() - tail..after.len() - skip]),
    ] {
        for line in lines {
            result.push(prefix);
            result.push_str(line);
            if !line.ends_with('\n') {
                result.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    result
}

pub(in crate::query::graph) struct Compiler {
    pub(in crate::query::graph) graph: Arc<ArchGraph>,
    pub(in crate::query::graph) ctx: QueryContext,
    pub(super) repo: QueryRoot,
    pub(super) budget: ResponseBudget,
    budget_reads: bool,
    diff_bytes: usize,
    pub(super) plan: ChangePlan,
}

impl Compiler {
    // Audits and traces scan evidence one file at a time. Previews and
    // artifact inspections retain their existing aggregate input bound.
    pub(super) fn charge_read(&mut self, text: &str) -> Result<()> {
        if self.budget_reads {
            self.budget.charge(text.len())?;
        }
        Ok(())
    }

    pub(super) fn source(&mut self, source: &str) -> Result<String> {
        check_cancelled()?;
        let root = if source.starts_with("product/") || source.starts_with("config/") {
            self.ctx
                .app
                .as_ref()
                .ok_or_else(|| invalid("missing product root"))?
        } else {
            &self.ctx.stack
        };
        let text = root.read(source)?;
        self.charge_read(&text)?;
        Ok(text)
    }

    pub(super) fn metadata(&mut self, source: &str) -> Result<Toml> {
        parse(&self.source(source)?, source)
    }

    pub(super) fn optional_source(&mut self, source: &str) -> Result<Option<String>> {
        check_cancelled()?;
        let Some(app) = &self.ctx.app else {
            return Ok(None);
        };
        let text = app.read_optional(source)?;
        if let Some(text) = &text {
            self.charge_read(text)?;
        }
        Ok(text)
    }

    pub(super) fn optional_metadata(&mut self, source: &str) -> Result<Option<Toml>> {
        self.optional_source(source)?
            .map(|text| parse(&text, source))
            .transpose()
    }

    pub(super) fn existing(&mut self, raw: &str) -> Result<Option<String>> {
        check_cancelled()?;
        let path = path(raw)?;
        let parts = path_components(&path);
        let (file, dirs) = parts.split_last().unwrap();
        let mut parent = self.repo.dir.try_clone()?;
        for part in dirs {
            match parent.kind(part)? {
                None => return Ok(None),
                Some(EntryKind::Dir) => {
                    parent = parent
                        .open_dir(part)?
                        .ok_or_else(|| invalid("directory changed"))?
                }
                _ => return Err(HachiError::PathEscape(path)),
            }
        }
        match parent.kind(file)? {
            None => return Ok(None),
            Some(EntryKind::File) => (),
            _ => return Err(HachiError::PathEscape(path)),
        }
        let text = self.repo.read(&path)?;
        self.charge_read(&text)?;
        if text.contains('\0') {
            return Err(invalid("expected text without NUL"));
        }
        Ok(Some(text))
    }

    pub(super) fn propose(
        &mut self,
        raw: &str,
        target: &str,
        old: Option<&str>,
        content: String,
        sources: impl IntoIterator<Item = String>,
    ) -> Result<()> {
        self.propose_inner(raw, target, old, content, sources, false)
    }

    pub(super) fn propose_compact_noop(
        &mut self,
        raw: &str,
        target: &str,
        old: Option<&str>,
        content: String,
        sources: impl IntoIterator<Item = String>,
    ) -> Result<()> {
        self.propose_inner(raw, target, old, content, sources, true)
    }

    fn propose_inner(
        &mut self,
        raw: &str,
        target: &str,
        old: Option<&str>,
        content: String,
        sources: impl IntoIterator<Item = String>,
        omit_noop_content: bool,
    ) -> Result<()> {
        check_cancelled()?;
        let path = path(raw)?;
        if content.len() as u64 > MAX_QUERY_FILE_BYTES || content.contains('\0') {
            return Err(invalid("invalid or oversized proposed file"));
        }
        self.budget.charge(content.len() + path.len())?;
        let action = match old {
            None => "create",
            Some(s) if s == content => "noop",
            _ => "update",
        };
        // Optional hunks must never consume space needed for later edits.
        let diff = diff(&path, old, &content);
        let diff = if self.diff_bytes + diff.len() <= MAX_QUERY_RESPONSE_BYTES as usize / 2 {
            self.diff_bytes += diff.len();
            Some(diff)
        } else {
            None
        };
        let base_sha256 = old.map(hash);
        let post_sha256 = hash(&content);
        let content = (!(omit_noop_content && action == "noop")).then_some(content);
        self.plan.operations.push(PlannedFileOp {
            path,
            action,
            owner_target: target.into(),
            pre_sha256: base_sha256.clone(),
            base_sha256,
            post_sha256,
            content,
            diff,
            provenance: sources.into_iter().collect(),
        });
        Ok(())
    }
}
impl ArchGraph {
    pub(super) fn declared_roots(&self, target: &str) -> impl Iterator<Item = &str> {
        let idx = self.index[&key(Kind::Target, target, "")];
        self.graph
            .edges(idx)
            .filter_map(|edge| match &edge.weight().relation {
                Relation::OwnsPath { root, .. } if edge.weight().provenance == Declared => {
                    Some(root.as_str())
                }
                _ => None,
            })
    }
}
impl Compiler {
    pub(super) fn roots(&self, target: &str) -> Vec<String> {
        let mut roots: BTreeSet<_> = self
            .graph
            .declared_roots(target)
            .filter_map(|root| root.strip_suffix('/').map(str::to_owned))
            .collect();
        if roots.is_empty() {
            roots.insert(target.to_owned());
        }
        roots.into_iter().collect()
    }
}

impl GraphCache {
    pub(crate) fn apply_plan(
        &self,
        repo: &Path,
        args: &Args,
        input_closed: &std::sync::atomic::AtomicBool,
    ) -> Result<Value> {
        apply::run(self, repo, args, input_closed)
    }

    pub(in crate::query::graph) fn compiler(
        &self,
        repo: &Path,
        name: &str,
        args: &Args,
    ) -> Result<Compiler> {
        let resolved = Self::resolve(repo)?;
        let graph = self.load(&resolved)?.0;
        let target = arg(args, "target");
        if args.contains_key("target") {
            if target.trim() != target || target.is_empty() {
                return Err(invalid("invalid target selector"));
            }
            ensure_active_target(target, &graph.scope)?;
        }
        let scope = if !arg(args, "feature").is_empty() {
            "feature"
        } else if target.is_empty() {
            "repository"
        } else {
            "target"
        };
        let plan = ChangePlan {
            schema_version: "hachi.change_plan/v1",
            snapshot_id: graph.snapshot_id.clone(),
            contract_fingerprint: graph.contract_fingerprint.clone(),
            scope: json!({"kind":scope,"target":args.get("target"),"feature":args.get("feature"),"contract":args.get("contract")}),
            idempotent: true,
            summary: Summary::default(),
            operations: vec![],
            next_questions: vec![],
            warnings: vec![],
        };
        Ok(Compiler {
            graph,
            ctx: query_context(resolved)?,
            repo: QueryRoot {
                dir: Dir::open(repo)?,
            },
            budget: ResponseBudget::new(),
            budget_reads: !matches!(name, "hachi_audit" | "hachi_trace" | "hachi_review_diff"),
            diff_bytes: 0,
            plan,
        })
    }

    pub(crate) fn compile_tool(&self, repo: &Path, name: &str, args: &Args) -> Result<Value> {
        let mut compiler = self.compiler(repo, name, args)?;
        match name {
            "hachi_trace" => compiler.trace(args),
            "hachi_audit" => compiler.audit(args)?.format(arg(args, "format")),
            "hachi_resolve_contract" | "hachi_finalize_product" => {
                compiler.contracts(args, name == "hachi_finalize_product")
            }
            "hachi_inspect_artifacts" | "hachi_docs" => compiler.docs(args, false),
            "hachi_scaffold" => compiler.scaffold(args),
            "hachi_render_artifact" => compiler.render(args),
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn git_aliases_are_rejected_at_component_boundaries() {
        for name in [".git.", ".GiT . ", "GIT~1", "git~007", "GiT~21.. "] {
            assert!(path(&format!("src/{name}/file")).is_err());
        }
        for c in ('\u{200c}'..='\u{200f}')
            .chain('\u{202a}'..='\u{202e}')
            .chain('\u{206a}'..='\u{206f}')
            .chain(['\u{feff}'])
        {
            for alias in [format!(".g{c}it"), format!("{c}.GIT"), format!(".git{c}. ")] {
                assert!(path(&format!("{alias}/config")).is_err());
            }
        }
        for name in ["git", ".github", "git~", "git~1a", "legit~1"] {
            assert!(path(&format!("src/{name}/file")).is_ok());
        }
    }

    #[test]
    fn unified_hunks_cover_empty_and_unterminated_files() {
        assert_eq!(
            diff("a", None, "x\n"),
            "--- /dev/null\n+++ b/a\n@@ -0,0 +1,1 @@\n+x\n"
        );
        assert_eq!(diff("x", Some("a"), "a"), "");
        assert_eq!(
            diff("x", Some("a\nb"), "a\nc\n"),
            "--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+c\n"
        );
    }
}
