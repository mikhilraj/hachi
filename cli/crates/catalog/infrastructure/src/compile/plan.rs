use super::*;
pub use catalog_domain::paths::path;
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

pub(super) fn decode(args: &Map<String, Value>) -> Args {
    let string = |k: &str| {
        args.get(k)
            .map(|v| v.as_str().unwrap_or_default().to_owned())
    };
    Args {
        scope: string("scope"),
        target: string("target"),
        module: string("module"),
        feature: string("feature"),
        from: string("from"),
        to: string("to"),
        format: string("format"),
        path: string("path"),
        symbol: string("symbol"),
        rule: string("rule"),
        contract: string("contract"),
        kind: string("kind"),
        name: string("name"),
        license: string("license"),
        output_dir: string("output_dir"),
        template_path: string("template_path"),
        output_path: string("output_path"),
        mode: string("mode"),
        action: string("action"),
        symbol_kind: string("symbol_kind"),
        paths: args.get("paths").and_then(Value::as_array).map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or_default().to_owned())
                .collect()
        }),
        include_comments: args.get("include_comments").and_then(Value::as_bool),
        include_symbols: args.get("include_symbols").and_then(Value::as_bool),
        substitutions: args
            .get("substitutions")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
            .collect(),
    }
}

pub(super) fn invalid(reason: &str) -> HachiError {
    HachiError::InvalidArgument(reason.into())
}

pub(super) fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}

pub(super) fn parse(text: &str, source: &str) -> Result<Toml> {
    text.parse()
        .map_err(|_| HachiError::InvalidManifest(format!("invalid TOML in {source}")))
}

// The public ChangePlan protocol distinguishes absent content from a null hash.
pub(super) fn warnings(plan: &ChangePlan) -> Value {
    Value::Array(
        plan.warnings
            .iter()
            .map(|w| json!({"code":w.code,"source":w.source,"message":w.message}))
            .collect(),
    )
}

pub(super) fn finish(plan: &mut ChangePlan) -> Result<Value> {
    plan.finish(shared_text_infrastructure::casefold::name_key)?;
    let scope = match &plan.scope {
        Scope::Repository => json!({"kind":"repository"}),
        Scope::Selection {
            kind,
            target,
            feature,
            contract,
        } => json!({"kind":kind,"target":target,"feature":feature,"contract":contract}),
        Scope::Scaffold {
            kind,
            target,
            name,
            feature,
        } => json!({"kind":kind,"target":target,"name":name,"feature":feature}),
        Scope::Artifact { target, path } => json!({"kind":"artifact","target":target,"path":path}),
    };
    let operations = plan
        .operations
        .iter()
        .map(|op| {
            let mut record = json!({
                "path": op.path,
                "action": op.action.label(),
                "owner_target": op.owner_target,
                "pre_sha256": op.pre_sha256,
                "base_sha256": op.base_sha256,
                "post_sha256": op.post_sha256,
                "provenance": op.provenance,
            });
            if let Some(content) = &op.content {
                record["content"] = json!(content);
            }
            if let Some(diff) = &op.diff {
                record["diff"] = json!(diff);
            }
            record
        })
        .collect::<Vec<_>>();
    let questions = plan
        .next_questions
        .iter()
        .map(|q| json!({"kind":q.kind,"source":q.source,"prompt":q.prompt,"value_type":"string"}))
        .collect::<Vec<_>>();
    let summary = &plan.summary;
    Ok(
        json!({"schema_version":"hachi.change_plan/v1","snapshot_id":plan.snapshot_id,"contract_fingerprint":plan.contract_fingerprint,
        "scope":scope,"idempotent":true,"summary":{"create":summary.create,"update":summary.update,"noop":summary.noop,
        "warnings":summary.warnings,"unresolved_questions":summary.unresolved_questions},
        "operations":operations,"next_questions":questions,"warnings":warnings(plan)}),
    )
}

pub(in crate::query::graph) struct Compiler {
    pub(in crate::query::graph) graph: Arc<ArchGraph>,
    pub(in crate::query::graph) ctx: QueryContext,
    pub(super) repo: QueryRoot,
    pub(super) budget: ResponseBudget,
    budget_reads: bool,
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
        self.plan.propose(
            &mut self.budget,
            hash,
            raw,
            target,
            old,
            content,
            sources,
            omit_noop_content,
        )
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
    pub fn apply_plan(
        &self,
        repo: &Path,
        args: &Map<String, Value>,
        input_closed: &std::sync::atomic::AtomicBool,
    ) -> Result<catalog_application::apply::Report> {
        apply::run(self, repo, args, input_closed)
    }

    pub(in crate::query::graph) fn compiler(
        &self,
        repo: &Path,
        budget_reads: bool,
        args: &Args,
    ) -> Result<Compiler> {
        let resolved = Self::resolve(repo)?;
        let graph = self.load(&resolved)?.0;
        if let Some(target) = args.target_selector()? {
            ensure_active_target(target, &graph.scope)?;
        }
        let scope = args.plan_scope();
        let plan = ChangePlan::new(
            graph.snapshot_id.clone(),
            graph.contract_fingerprint.clone(),
            Scope::Selection {
                kind: scope,
                target: args.target.clone(),
                feature: args.feature.clone(),
                contract: args.contract.clone(),
            },
        );
        Ok(Compiler {
            graph,
            ctx: query_context(resolved)?,
            repo: QueryRoot {
                dir: Dir::open(repo)?,
            },
            budget: ResponseBudget::new(),
            budget_reads,
            plan,
        })
    }

    pub fn compile_tool(
        &self,
        repo: &Path,
        command: Command,
        input: &Map<String, Value>,
    ) -> Result<Value> {
        let args = &decode(input);
        let mut compiler = self.compiler(repo, command.budget_reads(), args)?;
        match command {
            Command::Trace => compiler.trace(args),
            Command::Audit => compiler
                .audit(args)?
                .format(args.format.as_deref().unwrap_or_default()),
            Command::ResolveContract | Command::FinalizeProduct => {
                compiler.contracts(args, command == Command::FinalizeProduct)
            }
            Command::Docs => compiler.docs(args, false),
            Command::Scaffold => compiler.scaffold(args),
            Command::Render => compiler.render(args),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use catalog_domain::preview::diff;
    #[test]
    fn compact_noop_omits_content_and_create_preserves_null_preimages() {
        let mut preview = ChangePlan::new("snapshot".into(), "contract".into(), Scope::Repository);
        let mut budget = ResponseBudget::new();
        for (path, old) in [("b", Some("content")), ("a", None)] {
            preview
                .propose(
                    &mut budget,
                    hash,
                    path,
                    "api",
                    old,
                    "content".into(),
                    [],
                    true,
                )
                .unwrap();
        }
        let wire = finish(&mut preview).unwrap();
        let ops = wire["operations"].as_array().unwrap();
        assert_eq!(ops[0]["action"], "create");
        assert_eq!(ops[0].get("base_sha256"), Some(&Value::Null));
        assert_eq!(ops[0].get("pre_sha256"), Some(&Value::Null));
        assert_eq!(ops[1]["action"], "noop");
        assert!(ops[1].get("content").is_none());
        assert_eq!(wire["summary"]["create"], 1);
        assert_eq!(wire["summary"]["noop"], 1);
    }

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
