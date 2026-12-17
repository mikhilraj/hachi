//! Source paths are live evidence. Keep them out of the cached architecture
//! snapshot so editing an implementation never invalidates its governing plan.
use super::*;

pub(super) struct Source<'a> {
    pub path: String,
    pub target: &'a str,
    pub module: Option<&'a ModuleSummary>,
    pub layer: Option<&'a str>,
    pub kind: &'static str,
}

// Only use Git for selection. Files are still discovered and opened through
// held repository handles, so a stale index cannot redirect a read.
fn git_sources(root: &QueryRoot, roots: &BTreeSet<String>) -> Result<Option<BTreeSet<String>>> {
    if roots.is_empty() || !root.path().ancestors().any(|p| p.join(".git").exists()) {
        return Ok(None);
    }
    let mut args = vec![
        "--literal-pathspecs",
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
    ];
    args.extend(roots.iter().map(String::as_str));
    let paths = crate::graph::diff::git(root.path(), &args, &BTreeSet::new())?;
    Ok(Some(
        paths.split_terminator('\0').map(str::to_owned).collect(),
    ))
}

fn source_entry(file: &str, git: Option<&BTreeSet<String>>) -> bool {
    if file
        .split('/')
        .any(|p| matches!(p, ".git" | ".code-generation-config"))
    {
        return false;
    }
    if let Some(paths) = git {
        let prefix = format!("{file}/");
        return paths.contains(file)
            || paths
                .range(prefix.clone()..)
                .next()
                .is_some_and(|p| p.starts_with(&prefix));
    }
    // Without an index, avoid dependency caches but allow source modules
    // named build or target below a source directory.
    !file.split('/').take_while(|p| *p != "src").any(|p| {
        matches!(
            p,
            "target" | "build" | ".build" | "node_modules" | ".gradle" | ".venv"
        )
    })
}

impl Source<'_> {
    pub(super) fn belongs_to(&self, modules: &[&ModuleSummary]) -> bool {
        self.module.is_some_and(|m| {
            modules
                .iter()
                .any(|other| m.name == other.name && m.target == other.target)
        })
    }

    fn record(&self) -> Value {
        json!({"path":self.path,"target":self.target,"module":self.module.map(|m| &m.name),
            "layer":self.layer,"kind":self.kind,"features":self.module.map_or(&[][..],|m| &m.features)})
    }

    fn symbols(
        &self,
        root: &QueryRoot,
        budget: &mut ResponseBudget,
        name: &str,
    ) -> Result<Vec<Value>> {
        let Some(lang) = symbols::language(&self.path) else {
            return Ok(vec![]);
        };
        let text = root.read(&self.path)?;
        let mut declarations = vec![];
        for s in symbols::scan(&text, lang)? {
            if name.is_empty() || s.name == name {
                budget.charge(self.path.len() + s.name.len() + s.kind.len() + 64)?;
                declarations
                    .push(json!({"path":self.path,"name":s.name,"kind":s.kind,"line":s.line}));
            }
        }
        Ok(declarations)
    }
}

pub(super) fn under(file: &str, base: &str) -> bool {
    file == base || file.strip_prefix(base).is_some_and(|s| s.starts_with('/'))
}

impl ArchGraph {
    pub(super) fn module_paths(&self, m: &ModuleSummary) -> Vec<String> {
        let mut roots = self
            .declared_roots(&m.target)
            .filter_map(|p| p.strip_suffix('/'))
            .peekable();
        if roots.peek().is_none() {
            return module_base(&m.target, m).into_iter().collect();
        }
        roots.filter_map(|p| module_base(p, m)).collect()
    }

    pub(super) fn inventory<'a>(
        &'a self,
        root: &QueryRoot,
        targets: &BTreeSet<&str>,
        paths: &[String],
        budget: &mut ResponseBudget,
    ) -> Result<Vec<Source<'a>>> {
        let mut roots = BTreeSet::new();
        if paths.is_empty() {
            for &target in targets {
                let declared: Vec<_> = self.declared_roots(target).collect();
                if declared.is_empty() {
                    roots.insert(format!("{target}/"));
                }
                roots.extend(declared.into_iter().map(str::to_owned));
            }
        } else {
            roots.extend(paths.iter().cloned());
        }
        let tracked = git_sources(root, &roots)?;
        let include = |file: &str| source_entry(file, tracked.as_ref());
        let mut files = BTreeSet::new();
        for raw in roots {
            let base = path(&raw)?;
            if !include(&base) {
                continue;
            }
            if (raw.ends_with('/') || !paths.is_empty()) && root.is_dir(&base)? {
                files.extend(root.list_filtered(&base, budget, &include)?);
            } else if !raw.ends_with('/') && root.open_file(&base)?.is_some() {
                files.insert(base);
            }
        }
        let mut modules = Vec::new();
        for m in self
            .scope
            .modules
            .iter()
            .filter(|m| targets.contains(m.target.as_str()))
        {
            for base in self.module_paths(m) {
                budget.charge(base.len())?;
                modules.push((base, m));
            }
        }
        let mut result = Vec::new();
        for file in files {
            check_cancelled()?;
            let kind = if file.ends_with(".md") || file.ends_with(".rst") {
                "doc"
            } else if review::is_test_path(&file) {
                "test"
            } else if symbols::language(&file).is_some()
                || matches!(
                    file.rsplit_once('.').map(|p| p.1),
                    Some("java" | "go" | "js" | "jsx")
                )
            {
                "source"
            } else {
                continue;
            };
            let owner = self.ownership(&file, true).unwrap_or_default();
            for &target in owner.targets.keys().filter(|t| targets.contains(**t)) {
                let module = modules
                    .iter()
                    .filter(|(base, m)| m.target == target && module_matches(base, &file, false))
                    .max_by_key(|(base, _)| base.len())
                    .map(|(_, m)| *m);
                budget.charge(file.len() + std::mem::size_of::<Source>())?;
                result.push(Source {
                    path: file.clone(),
                    target,
                    module,
                    layer: owner.layer,
                    kind,
                });
            }
        }
        Ok(result)
    }

    fn rule_targets(&self, id: NodeIndex) -> impl Iterator<Item = &str> {
        self.graph
            .edges(id)
            .filter(|e| {
                e.weight().relation == Relation::AppliesTo && e.weight().provenance != Unresolved
            })
            .map(|e| self.graph[e.target()].target.as_str())
    }
}

pub(in crate::query::graph) fn impact(
    graph: &ArchGraph,
    dir: Dir,
    targets: &BTreeSet<&str>,
    filter: &ImpactFilter<'_>,
    out: &mut Output,
) -> Result<()> {
    let root = QueryRoot { dir };
    let mut budget = ResponseBudget::new();
    let selected = filter.paths.is_empty() && filter.target.is_none();
    let features = filter
        .contract
        .filter(|_| selected && filter.rule.is_none())
        .and_then(|name| graph.contract_index(name))
        .and_then(|i| graph.declarations.features.get(&i));
    let rule = filter
        .rule
        .filter(|_| selected && filter.contract.is_none())
        .and_then(|name| graph.reference_path(name))
        .and_then(|p| graph.document_at(p));
    let mut files = graph.inventory(&root, targets, &[], &mut budget)?;
    // Keep explicitly requested files ahead of their dependents within the budget.
    let seeds = filter
        .paths
        .iter()
        .map(|p| relative(p))
        .collect::<Result<BTreeSet<_>>>()?;
    files.sort_by_key(|f| !seeds.contains(&f.path));
    for source in files {
        if features.is_some_and(|ids| {
            source
                .module
                .is_some_and(|m| !m.features.iter().any(|id| ids.contains(id)))
        }) || rule.is_some_and(|i| !governs(&graph.graph[i], source.layer))
        {
            continue;
        }
        if !out.push_trace("traced_files", source.record()) {
            break;
        }
        for symbol in source.symbols(&root, &mut budget, "")? {
            if !out.push_trace("traced_symbols", symbol) {
                break;
            }
        }
    }
    Ok(())
}

fn governs(rule: &GraphNode, layer: Option<&str>) -> bool {
    rule.target == ARBITER
        || rule.layer.is_empty()
        || rule.layer.starts_with('_')
        || matches!(rule.layer.as_str(), "cross_cutting" | "cross-cutting")
        || layer.is_none_or(|l| l == rule.layer)
}

impl Compiler {
    pub(super) fn trace(mut self, args: &Args) -> Result<Value> {
        let graph = self.graph.clone();
        let target = arg(args, "target");
        let module = arg(args, "module");
        let feature = arg(args, "feature");
        let symbol = arg(args, "symbol");
        let rule = arg(args, "rule");
        let contract = arg(args, "contract");
        let mut targets: BTreeSet<_> = graph
            .active_targets()
            .iter()
            .map(String::as_str)
            .filter(|t| target.is_empty() || *t == target)
            .collect();
        let selected_rule = if rule.is_empty() {
            None
        } else {
            let by_path = graph
                .reference_path(rule)
                .and_then(|p| graph.document_at(p))
                .filter(|&i| graph.graph[i].kind == Kind::Rule);
            let mut matches = graph.graph.node_indices().filter(|&i| {
                let n = &graph.graph[i];
                n.kind == Kind::Rule
                    && n.id == rule
                    && graph.rule_targets(i).any(|t| targets.contains(t))
            });
            let id = by_path
                .or_else(|| matches.next().filter(|_| matches.next().is_none()))
                .ok_or_else(|| invalid("unknown or ambiguous rule, supply an active rule path"))?;
            targets.retain(|t| graph.rule_targets(id).any(|r| r == *t));
            Some(id)
        };
        if !contract.is_empty() && graph.contract_index(contract).is_none() {
            return Err(invalid("unknown or ambiguous contract"));
        }
        let resolution = self.contracts(args, false)?;
        let mut contracts = resolution["contracts"].as_array().unwrap().clone();
        let bound = |c: &Value, t: &str| {
            c["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["target"] == t && b["provenance"] != "Unresolved")
        };
        if !contract.is_empty() {
            targets.retain(|t| contracts.iter().any(|c| bound(c, t)));
        }
        let refs = graph
            .contract_index(contract)
            .and_then(|i| graph.declarations.features.get(&i));
        let mut paths = vec![];
        if let Some(raw) = args.get("path").and_then(Value::as_str) {
            let file = path(raw)?;
            if self.repo.open_file(&file)?.is_none() && !self.repo.is_dir(&file)? {
                return Err(HachiError::NotFound(file));
            }
            paths.push(file);
        }
        let mut modules: Vec<_> = graph
            .scope
            .modules
            .iter()
            .filter(|m| {
                targets.contains(m.target.as_str())
                    && (module.is_empty() || m.name == module)
                    && (feature.is_empty() || m.features.iter().any(|f| f == feature))
                    && refs.is_none_or(|ids| m.features.iter().any(|f| ids.contains(f)))
            })
            .collect();
        if !module.is_empty() || !feature.is_empty() {
            targets.retain(|t| modules.iter().any(|m| m.target == *t));
        }
        let mut files = vec![];
        let mut declarations = vec![];
        let mut tests = vec![];
        let mut docs = vec![];
        let mut layers = BTreeSet::new();
        let mut owners = BTreeSet::new();
        let mut located = BTreeSet::new();
        for source in graph.inventory(&self.repo, &targets, &paths, &mut self.budget)? {
            if (!module.is_empty()
                || !feature.is_empty()
                || refs.is_some() && source.module.is_some())
                && !source.belongs_to(&modules)
                || selected_rule.is_some_and(|id| !governs(&graph.graph[id], source.layer))
            {
                continue;
            }
            let found = source.symbols(&self.repo, &mut self.budget, symbol)?;
            if !symbol.is_empty() && found.is_empty() {
                continue;
            }
            declarations.extend(found);
            owners.insert(source.target);
            layers.insert((source.target, source.layer));
            if let Some(m) = source.module {
                located.insert((source.target, m.name.as_str()));
            }
            if source.kind == "test" {
                tests.push(source.path.clone());
            }
            if source.kind == "doc" {
                docs.push(source.path.clone());
            }
            let record = source.record();
            self.budget.charge(record.to_string().len())?;
            files.push(record);
        }
        if !paths.is_empty() {
            if !symbol.is_empty() && files.is_empty() {
                return Err(invalid("symbol not found at path"));
            }
            targets = owners;
            modules.retain(|m| located.contains(&(m.target.as_str(), m.name.as_str())));
        }
        let features: BTreeSet<_> = modules
            .iter()
            .flat_map(|m| &m.features)
            .filter(|f| feature.is_empty() || *f == feature)
            .collect();
        contracts.retain(|c| {
            let ids = graph
                .document_at(c["path"].as_str().unwrap())
                .and_then(|i| graph.declarations.features.get(&i));
            targets.iter().any(|t| bound(c, t))
                && (!contract.is_empty()
                    || features.is_empty()
                    || ids.is_none_or(|ids| features.iter().any(|f| ids.contains(*f))))
        });
        let consumers: BTreeSet<_> = contracts
            .iter()
            .flat_map(|c| c["consumers"].as_array().unwrap())
            .filter_map(Value::as_str)
            .collect();
        let mut rules = vec![];
        for i in graph.graph.node_indices() {
            let n = &graph.graph[i];
            if n.kind == Kind::Rule
                && selected_rule.is_none_or(|r| r == i)
                && graph.rule_targets(i).any(|t| {
                    targets.contains(t)
                        && (paths.is_empty()
                            || layers
                                .iter()
                                .any(|(owner, l)| *owner == t && governs(n, *l)))
                })
            {
                let row = json!({"id":n.id,"path":n.path,"layer":n.layer});
                self.budget.charge(row.to_string().len())?;
                rules.push(row);
            }
        }
        Ok(
            json!({"snapshot_id":graph.snapshot_id,"contract_fingerprint":graph.contract_fingerprint,
            "targets":targets,"modules":modules,"features":features,"contracts":contracts,"consumers":consumers,
            "rules":rules,"files":files,"symbols":declarations,"tests":tests,"docs":docs,"warnings":resolution["warnings"]}),
        )
    }
}
