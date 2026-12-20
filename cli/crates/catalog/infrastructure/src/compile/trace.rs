//! Source paths are live evidence. Keep them out of the cached architecture
//! snapshot so editing an implementation never invalidates its governing plan.
use super::*;
use shared_serialization_infrastructure::serialized_len;

pub(super) struct Source<'a> {
    pub path: String,
    pub target: &'a str,
    pub module: Option<&'a ModuleSummary>,
    pub layer: Option<&'a str>,
    pub kind: &'static str,
}

// Git cannot match a pathspec inside a nested repository. Select the
// enclosing repository in this index and narrow the path in its own index.
fn git_pathspec<'a>(dir: &Dir, local: &'a str) -> Result<&'a str> {
    let mut parent = dir.try_clone()?;
    for (i, _) in local.match_indices('/') {
        let name = local[..i].rsplit('/').next().unwrap();
        let Some(child) = parent.open_dir(name)? else {
            break;
        };
        if child.kind(".git")?.is_some() {
            return Ok(&local[..i]);
        }
        parent = child;
    }
    Ok(local)
}

// Only use Git for selection. Files are still discovered and opened through
// held repository handles, so a stale index cannot redirect a read.
pub fn git_sources(root: &Dir, roots: &BTreeSet<String>) -> Result<Option<BTreeSet<String>>> {
    if roots.is_empty() || !root.path().ancestors().any(|p| p.join(".git").exists()) {
        return Ok(None);
    }
    let mut selected = BTreeSet::new();
    let mut pending = vec![String::new()];
    let mut budget = ResponseBudget::new();
    while let Some(prefix) = pending.pop() {
        check_cancelled()?;
        let Some(dir) = root.walk(&path_components(&prefix))? else {
            continue;
        };
        if !prefix.is_empty()
            && !matches!(dir.kind(".git")?, Some(EntryKind::File | EntryKind::Dir))
        {
            continue; // uninitialized submodule
        }
        let mut specs = BTreeSet::new();
        for raw in roots {
            let base = raw.trim_end_matches('/');
            if base == "." || !prefix.is_empty() && under(&prefix, base) {
                specs.insert(".");
                break;
            }
            if prefix.is_empty() || under(base, &prefix) {
                specs.insert(git_pathspec(&dir, rel_below(base, &prefix))?);
            }
        }
        if specs.is_empty() {
            continue;
        }
        // Keep arbitrary untracked names separate from Git's stage records.
        // A tab in a filename must never select a different (possibly ignored) file.
        for (mode, flag) in [("--cached", "--stage"), ("--others", "--exclude-standard")] {
            let mut args = vec!["--literal-pathspecs", "ls-files", "-z", mode, flag, "--"];
            args.extend(&specs);
            let paths = crate::graph::diff::git(dir.path(), &args, &BTreeSet::new())?;
            budget.charge(paths.len())?;
            for entry in paths.split_terminator('\0') {
                let (meta, name) = if mode == "--cached" {
                    entry
                        .split_once('\t')
                        .ok_or_else(|| invalid("invalid Git stage record"))?
                } else {
                    ("", entry)
                };
                let nested = meta.starts_with("160000 ") || name.ends_with('/');
                let name = name.trim_end_matches('/');
                let file = if prefix.is_empty() {
                    name.to_owned()
                } else {
                    format!("{prefix}/{name}")
                };
                // Cached gitlinks have mode 160000. Git lists untracked
                // repositories with a trailing slash and no stage metadata.
                if nested
                    && !selected.contains(&file)
                    && path(&file).is_ok_and(|p| p == file)
                    && !file
                        .split('/')
                        .any(shared_stack_domain::pin::is_config_dir_name)
                    && path_components(&file).len() <= MAX_QUERY_DIRECTORY_DEPTH
                {
                    pending.push(file.clone());
                }
                selected.insert(file);
            }
        }
    }
    Ok(Some(selected))
}

fn source_entry(file: &str, git: Option<&BTreeSet<String>>) -> bool {
    if file
        .split('/')
        .any(|p| p == ".git" || shared_stack_domain::pin::is_config_dir_name(p))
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
        warnings: Option<&mut Vec<Value>>,
    ) -> Result<Vec<Value>> {
        let Some(lang) = symbols::language(&self.path) else {
            return Ok(vec![]);
        };
        let symbols = match root.read(&self.path).and_then(|text| {
            if text.contains('\0') {
                return Err(invalid("expected text without NUL"));
            }
            symbols::scan(&text, lang)
        }) {
            Ok(symbols) => symbols,
            Err(HachiError::Cancelled) => return Err(HachiError::Cancelled),
            Err(e) => {
                if let Some(warnings) = warnings {
                    let message = e.to_string();
                    budget.charge(self.path.len() + message.len() + 64)?;
                    warnings.push(
                        json!({"code":"source_unavailable","source":self.path,"message":message}),
                    );
                }
                return Ok(vec![]);
            }
        };
        let mut declarations = vec![];
        for s in symbols {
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

// S-66: commands is a product role inside the fixed shell-presentation crate.
// Neither the role nor the product's module name creates a Cargo member.
fn desktop_commands(module: &ModuleSummary) -> bool {
    module.target == "desktop" && module.layers == ["commands"]
}

// Live module layouts refine registry ownership for audits and traces only.
// Dependency provenance continues to come from the graph's literal roots.
fn module_base(prefix: &str, module: &ModuleSummary, project: Option<&str>) -> Option<String> {
    if dir::component_problem(&module.name).is_some() {
        return None;
    }
    Some(match module.target.as_str() {
        "desktop" if desktop_commands(module) => {
            format!("{prefix}/crates/shell/presentation/src/commands")
        }
        "rust-backend" | "rust-sdk" | "rust-runtime" | "wasm-runtime" | "desktop" => {
            format!("{prefix}/crates/{}", module.name)
        }
        "cpp-backend" | "cpp-sdk" | "cpp-runtime" | "c-backend" | "c-sdk" | "c-runtime"
        | "goose-backend" | "goose-sdk" | "goose-runtime" => {
            format!("{prefix}/modules/{}", module.name)
        }
        "typescript-sdk" => format!("{prefix}/src/modules/{}", module.name),
        "python-worker" => format!("{prefix}/{0}/src/{0}", module.name),
        "graphics" if prefix != "android/graphics" && !prefix.contains("/build-logic/") => {
            format!("{prefix}/crates/{}", module.name)
        }
        "graphics" => return None,
        "react-web" if module.layers.iter().any(|l| l == "features") => {
            format!("{prefix}/apps/{{app}}/src/features/{}", module.name)
        }
        "react-web" if module.layers.iter().any(|l| l == "entities") => {
            format!("{prefix}/apps/{{app}}/src/entities/{}", module.name)
        }
        "react-web" => format!("{prefix}/apps/{}", module.name),
        "swift-sdk" => {
            // Resolve the entire SwiftPM name before testing either existence
            // or ownership. A suffix alone cannot distinguish overlapping names.
            let sdk = project
                .filter(|name| scaffold::valid_name(name, "swift-sdk", false))
                .map_or_else(
                    || "{swift_module_prefix}".into(),
                    |name| format!("{}Sdk", scaffold::pascal(name)),
                );
            format!("{prefix}/Sources/{sdk}{}", scaffold::pascal(&module.name))
        }
        "watchos-app" => format!("{prefix}/Sources/{{Project}}WatchUI"),
        "swift-app" | "macos-app" => format!(
            "{prefix}/Sources/{{Project}}Feature{}",
            scaffold::pascal(&module.name)
        ),
        "wear-app" if prefix.contains("/build-logic/") => return None,
        "wear-app" => format!("{prefix}/feature/{}", module.name),
        "kotlin-app" if prefix != "android/feature" && prefix != "kotlin-app" => return None,
        "kotlin-sdk" if prefix.contains("/build-logic/") => return None,
        _ => format!("{prefix}/{}", module.name),
    })
}

pub(super) fn separate_layer_dirs(module: &ModuleSummary) -> bool {
    !scaffold::swift_target(&module.target)
        && !desktop_commands(module)
        && !matches!(module.target.as_str(), "wear-app" | "kotlin-app")
        && !(module.target == "react-web"
            && module
                .layers
                .iter()
                .any(|l| matches!(l.as_str(), "features" | "entities")))
}

// Module templates can have a live app or project name. Match one
// component only, including when selecting an ancestor for a path audit.
pub(super) fn module_matches(base: &str, path: &str, ancestors: bool) -> bool {
    let mut parts = path.split('/');
    let mut app_selected = false;
    for part in base.trim_end_matches('/').split('/') {
        let Some(actual) = parts.next() else {
            // A slice is declared once across apps. A particular app does
            // not have to contain every slice declared by its siblings.
            return ancestors && !app_selected;
        };
        if part == "{app}" && !actual.is_empty() {
            app_selected = true;
            continue;
        }
        // With no project metadata, the Sdk marker still fixes the module
        // boundary. Older packages without that marker use a bare prefix.
        if let Some(suffix) = part.strip_prefix("{swift_module_prefix}") {
            if let Some((project, rest)) = actual.split_once("Sdk") {
                if project.is_empty() || rest != suffix {
                    return false;
                }
            } else if actual.len() <= suffix.len() || !actual.ends_with(suffix) {
                return false;
            }
            continue;
        }
        if let Some(suffix) = part.strip_prefix("{Project}")
            && actual.len() > suffix.len()
            && actual.ends_with(suffix)
        {
            continue;
        }
        if actual != part {
            return false;
        }
    }
    true
}

impl ArchGraph {
    pub(super) fn module_paths<'a>(&self, m: &'a ModuleSummary) -> Vec<(String, Option<&'a str>)> {
        let mut roots = self
            .declared_roots(&m.target)
            .filter_map(|p| p.strip_suffix('/'))
            .peekable();
        let fallback = roots.peek().is_none().then_some(m.target.as_str());
        let mut paths = Vec::new();
        for base in roots
            .chain(fallback)
            .filter_map(|p| module_base(p, m, self.project_name.as_deref()))
        {
            if m.target == "swift-sdk" {
                for layer in &m.layers {
                    if dir::component_problem(layer).is_none() {
                        paths.push((
                            format!("{base}{}", scaffold::pascal(layer)),
                            Some(layer.as_str()),
                        ));
                    }
                }
            } else {
                let layer =
                    (!separate_layer_dirs(m) && m.layers.len() == 1).then(|| m.layers[0].as_str());
                paths.push((base, layer));
            }
        }
        paths
    }

    /// A host adapter is optional additional evidence for its SDK module.
    /// Only the primary paths above can satisfy the required module layout.
    pub(super) fn source_paths<'a>(&self, m: &'a ModuleSummary) -> Vec<(String, Option<&'a str>)> {
        let mut paths = self.module_paths(m);
        if m.target == "rust-sdk" && paths.iter().any(|(p, _)| p.starts_with("sdk/crates/")) {
            let host = shared_architecture_domain::paths::SDK_HOST;
            paths.push((format!("{host}/crates/{}", m.name), None));
        }
        paths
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
        let tracked = git_sources(&root.dir, &roots)?;
        let include = |file: &str| source_entry(file, tracked.as_ref());
        let mut files = BTreeSet::new();
        for raw in roots {
            let base = path(&raw)?;
            if !include(&base) {
                continue;
            }
            if (raw.ends_with('/') || !paths.is_empty()) && root.is_dir(&base)? {
                files.extend(root.list_filtered(&base, budget, &include)?);
            } else if !raw.ends_with('/') && review::checked_path(&root.dir, &base)?.1 {
                files.insert(base);
            }
        }
        self.classify_sources(targets, files, budget)
    }

    // A diff already has a Git-selected set of paths, including paths from HEAD
    // which need not exist in the working tree.
    pub(super) fn classify_sources<'a>(
        &'a self,
        targets: &BTreeSet<&str>,
        files: BTreeSet<String>,
        budget: &mut ResponseBudget,
    ) -> Result<Vec<Source<'a>>> {
        let mut modules = Vec::new();
        for m in self
            .scope
            .modules
            .iter()
            .filter(|m| targets.contains(m.target.as_str()))
        {
            for (base, layer) in self.source_paths(m) {
                if m.target == "python-worker"
                    && let Some((prefix, _)) = base.rsplit_once("/src/")
                {
                    let tests = format!("{prefix}/tests");
                    budget.charge(tests.len())?;
                    modules.push((tests, m, layer));
                }
                if scaffold::swift_target(&m.target)
                    && let Some((prefix, name)) = base.rsplit_once("/Sources/")
                {
                    let tests = format!("{prefix}/Tests/{name}Tests");
                    budget.charge(tests.len())?;
                    modules.push((tests, m, layer));
                }
                budget.charge(base.len())?;
                modules.push((base, m, layer));
            }
        }
        let shared_watch = self
            .scope
            .modules
            .iter()
            .filter(|m| m.target == "watchos-app")
            .nth(1)
            .is_some();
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
                let location = modules
                    .iter()
                    .filter(|(base, m, _)| m.target == target && module_matches(base, &file, false))
                    .filter_map(|entry @ (base, m, _)| {
                        // Watch screens share one SwiftPM target. A more specific
                        // screen name owns its own view model and companion files.
                        if shared_watch && target == "watchos-app" {
                            let screen = scaffold::pascal(&m.name);
                            let name = file.rsplit('/').next()?;
                            name.starts_with(&screen).then_some((screen.len(), entry))
                        } else {
                            Some((base.len(), entry))
                        }
                    })
                    .max_by_key(|(len, _)| *len)
                    .map(|(_, entry)| entry);
                let module = location.map(|(_, m, _)| *m);
                let layer = location
                    .and_then(|(base, m, layer)| {
                        if layer.is_some() {
                            return *layer;
                        }
                        let local = rel_below(&file, base);
                        let local = if target == "react-web" {
                            local.strip_prefix("src/")?
                        } else {
                            local
                        };
                        let (part, _) = local.split_once('/')?;
                        m.layers.iter().find(|l| *l == part).map(String::as_str)
                    })
                    .or(owner.layer);
                budget.charge(file.len() + std::mem::size_of::<Source>())?;
                result.push(Source {
                    path: file.clone(),
                    target,
                    module,
                    layer,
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
        }) || rule.is_some_and(|i| {
            !graph.rule_targets(i).any(|t| t == source.target)
                || !governs(&graph.graph[i], source.layer)
                || source
                    .module
                    .is_some_and(|m| !governs_module(&graph.graph[i], m))
        }) {
            continue;
        }
        if !out.push_trace("traced_files", source.record()) {
            break;
        }
        for symbol in source.symbols(&root, &mut budget, "", None)? {
            if !out.push_trace("traced_symbols", symbol) {
                break;
            }
        }
    }
    Ok(())
}

fn governs(rule: &GraphNode, layer: Option<&str>) -> bool {
    rule.layer.is_empty()
        || rule.layer.starts_with('_')
        || matches!(rule.layer.as_str(), "cross_cutting" | "cross-cutting")
        || layer.is_none_or(|l| l == rule.layer)
}

fn governs_module(rule: &GraphNode, module: &ModuleSummary) -> bool {
    module.layers.is_empty() || module.layers.iter().any(|layer| governs(rule, Some(layer)))
}

impl Compiler {
    pub(super) fn trace(mut self, args: &Args) -> Result<Value> {
        let graph = self.graph.clone();
        let target = args.target.as_deref().unwrap_or_default();
        let module = args.module.as_deref().unwrap_or_default();
        let feature = args.feature.as_deref().unwrap_or_default();
        let symbol = args.symbol.as_deref().unwrap_or_default();
        let rule = args.rule.as_deref().unwrap_or_default();
        let contract = args.contract.as_deref().unwrap_or_default();
        let mut targets: BTreeSet<_> = graph
            .active_targets()
            .iter()
            .map(String::as_str)
            .filter(|t| target.is_empty() || *t == target)
            .collect();
        let selected_rule = if rule.is_empty() {
            None
        } else {
            let by_path = relative(rule)
                .ok()
                .as_deref()
                .and_then(|path| graph.reference_path(path))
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
        let mut resolution = self.contracts(args, false)?;
        let mut warnings = std::mem::take(resolution["warnings"].as_array_mut().unwrap());
        let prior_warnings = warnings.len();
        let mut contracts = std::mem::take(resolution["contracts"].as_array_mut().unwrap());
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
        if let Some(raw) = args.path.as_deref() {
            let file = path(raw)?;
            if !review::checked_path(&self.repo.dir, &file)?.1 && !self.repo.is_dir(&file)? {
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
                    && selected_rule.is_none_or(|id| governs_module(&graph.graph[id], m))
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
                || (refs.is_some() || selected_rule.is_some()) && source.module.is_some())
                && !source.belongs_to(&modules)
                || selected_rule.is_some_and(|id| !governs(&graph.graph[id], source.layer))
            {
                continue;
            }
            let found =
                source.symbols(&self.repo, &mut self.budget, symbol, Some(&mut warnings))?;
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
            self.budget.charge(serialized_len(&record))?;
            files.push(record);
        }
        if !paths.is_empty() {
            if !symbol.is_empty() && files.is_empty() && warnings.len() == prior_warnings {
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
            targets.iter().any(|t| {
                if !bound(c, t) {
                    return false;
                }
                if selected_rule.is_some() {
                    return ids.is_none_or(|ids| {
                        modules.iter().any(|m| {
                            m.target == *t
                                && m.features
                                    .iter()
                                    .any(|id| features.contains(id) && ids.contains(id))
                        })
                    });
                }
                !contract.is_empty()
                    || features.is_empty()
                    || ids.is_none_or(|ids| features.iter().any(|f| ids.contains(*f)))
            })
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
                        && if !paths.is_empty() {
                            layers
                                .iter()
                                .any(|(owner, l)| *owner == t && governs(n, *l))
                        } else if !module.is_empty() || !feature.is_empty() || refs.is_some() {
                            modules
                                .iter()
                                .any(|m| m.target == t && governs_module(n, m))
                        } else {
                            true
                        }
                })
            {
                let row = json!({"id":n.id,"path":n.path,"layer":n.layer});
                self.budget.charge(serialized_len(&row))?;
                rules.push(row);
            }
        }
        let mut response = json!({
            "snapshot_id": graph.snapshot_id,
            "contract_fingerprint": graph.contract_fingerprint,
            "targets": targets,
            "modules": modules,
            "features": features,
            "contracts": contracts,
            "consumers": consumers,
            "rules": rules,
            "files": files,
            "symbols": declarations,
            "tests": tests,
            "docs": docs,
            "warnings": warnings,
        });
        // S-74: Optional local Trakr symbol intelligence when already indexed.
        if crate::trakr_bridge::has_local_index(self.repo.path()) {
            let focus: Vec<&str> = paths.iter().map(String::as_str).collect();
            let mut query_terms = Vec::new();
            if !symbol.is_empty() {
                query_terms.push(symbol.to_owned());
            }
            if !module.is_empty() {
                query_terms.push(module.to_owned());
            }
            if !contract.is_empty() {
                query_terms.push(contract.to_owned());
            }
            if let Some(intel) =
                crate::trakr_bridge::task_code_intelligence(self.repo.path(), &focus, &query_terms)
            {
                response["code_intelligence"] = intel;
            }
        }
        Ok(response)
    }
}
