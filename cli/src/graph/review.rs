//! Path ownership and guidance shared by single-file and diff reviews.
use super::*;
use shared_serialization_infrastructure::serde_json::{Value, json};
use std::cmp::Reverse;

pub(crate) fn relative(raw: &str) -> Result<String> {
    let path = path_components(&normalize_relative_input(raw)?).join("/");
    if path.trim().is_empty() {
        return Err(HachiError::InvalidArgument(
            "expected a non-empty relative path".into(),
        ));
    }
    Ok(path)
}

pub(super) fn checked_path(root: &Dir, raw: &str) -> Result<(String, bool)> {
    let path = relative(raw)?;
    let parts = path_components(&path);
    let (file, parents) = parts.split_last().unwrap();
    let exists = match root.walk(parents)? {
        Some(dir) => dir.is_file(file)?,
        None => false,
    };
    Ok((path, exists))
}

fn under_root<'a>(path: &'a str, prefix: Option<&str>) -> Option<&'a str> {
    match prefix? {
        "" => Some(path),
        root => path.strip_prefix(root)?.strip_prefix('/'),
    }
}

pub(super) fn is_contract(path: &str) -> bool {
    path.starts_with("product/contracts/") && is_toml(path)
}

fn is_reserved_config(path: &str) -> bool {
    crate::pin::strip_config_prefix(path).is_some()
}

// Return repository-root suggestions. Commands are fixed, never read from
// project or stack metadata. The worker directory is validated separately.
fn review_checks<'a>(
    target: &'a str,
    worker_dir: Option<&'a str>,
    android: &'a [&'a str],
) -> Option<(&'a str, &'a [&'a str])> {
    const CARGO: &[&str] = &[
        "cargo fmt --check",
        "cargo clippy --all-targets -- -D warnings",
        "cargo test --workspace",
    ];
    // Xcode test plans depend on generated project names. Only the SDK
    // can use swift test without selecting an app workspace and scheme.
    const APP_CHECKS: &str = "./scripts/check-manifests.sh && ./scripts/check-boundaries.sh";
    Some(match target {
        "rust-backend" => ("backend", CARGO),
        "rust-sdk" => ("sdk", CARGO),
        "desktop" => ("desktop", CARGO),
        "graphics" => (
            "graphics",
            &[
                "cargo fmt --all --check",
                "cargo clippy --workspace --exclude android-presentation --exclude android-cdylib --exclude webgpu-infrastructure --exclude webgpu-presentation --exclude webgpu-cdylib --all-targets -- -D warnings",
                "cargo test --workspace --exclude android-presentation --exclude android-cdylib --exclude webgpu-infrastructure --exclude webgpu-presentation --exclude webgpu-cdylib",
            ],
        ),
        "rust-runtime" => ("runtime", super::target_checks(target)),
        "wasm-runtime" => ("wasm", super::target_checks(target)),
        "typescript-sdk" => ("ts-sdk", super::target_checks(target)),
        "python-worker" => (
            worker_dir?,
            &[
                "ruff check . && ruff format --check . && mypy --strict src tests",
                "pytest",
            ],
        ),
        "browser-extension" => (
            "web/extensions/browser-extension",
            &["pnpm run typecheck", "pnpm test"],
        ),
        "react-web" => (
            "web",
            &[
                "pnpm -r run typecheck && pnpm exec eslint .",
                "pnpm -r run test",
            ],
        ),
        "kotlin-app" | "kotlin-sdk" | "wear-app" => ("android", android),
        "swift-sdk" => (
            "ios/swift-sdk",
            &[
                "xcrun swift-format lint --strict --recursive Sources Tests Fixture Package.swift && python3 Scripts/check_boundaries.py",
                "swift test",
            ],
        ),
        "swift-app" => (
            "ios/swift-app",
            &[
                "xcrun swift-format lint --strict --recursive Sources Tests App Extensions UITests Package.swift",
                APP_CHECKS,
            ],
        ),
        "macos-app" => (
            "macos/macos-app",
            &[
                "xcrun swift-format lint --strict --recursive App Sources Tests UITests Package.swift",
                APP_CHECKS,
                "./scripts/check-entitlements.sh",
            ],
        ),
        "watchos-app" => (
            "ios/watchos-app",
            &[
                "xcrun swift-format lint --strict --recursive App Sources Tests Widgets Package.swift",
                APP_CHECKS,
            ],
        ),
        "c-lib" => (
            "c",
            &[
                "cmake -S . -B build && cmake --build build --target check-format",
                "cmake -S . -B build && cmake --build build --config Release && ctest --test-dir build -C Release --output-on-failure",
            ],
        ),
        "cpp-backend" | "cpp-sdk" | "cpp-runtime" | "c-backend" | "c-sdk" | "c-runtime" => (
            target,
            &[
                "cmake --preset lint && cmake --build --preset lint",
                "cmake --preset test && cmake --build --preset test && ctest --preset test --output-on-failure",
            ],
        ),
        "goose-backend" | "goose-runtime" => (
            target,
            &[
                "goose format --check . && goose check main.goose",
                "goose build main.goose && goose run tests/all_tests.goose",
            ],
        ),
        "goose-sdk" => (
            target,
            &[
                "goose format --check . && goose check sdk.goose",
                "goose build --shared --header api/generated_sdk.h sdk.goose && goose run tests/all_tests.goose",
            ],
        ),
        _ => return None,
    })
}

// One invocation per shared Gradle build. Keep each contributor's tasks in
// the order specified by justfile_recipes.fan_out.android.
fn android_check(targets: &BTreeSet<&str>) -> String {
    let sdk = targets.contains("kotlin-sdk");
    let app = targets.contains("kotlin-app");
    let wear = targets.contains("wear-app");
    let mut command = String::from("./gradlew lint ktlintCheck");
    if sdk || app {
        command.push_str(" konsistCheck");
    }
    if sdk {
        command.push_str(
            " checkDependencyOwners checkLayerEdges checkBindingsDrift checkNativeLibraries",
        );
    }
    if app || wear {
        command.push_str(" localeParityCheck check16KbAlignment");
    }
    if wear {
        command.push_str(" wearCheck");
    }
    command.push_str(" test");
    if app {
        command.push_str(" screenshotCheck");
    }
    if wear {
        command.push_str(" wearScreenshotCheck tileCheck");
    }
    command
}

fn is_resource_path(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or_default();
    file == "strings.xml"
        || file.ends_with(".xcstrings")
        || parts.any(|part| part == "res" || part.eq_ignore_ascii_case("resources"))
}

pub(super) fn is_test_path(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or_default();
    if parts.any(|part| {
        matches!(
            part,
            "test"
                | "tests"
                | "Tests"
                | "__tests__"
                | "androidTest"
                | "screenshotTest"
                | "commonTest"
                | "jvmTest"
        )
    }) {
        return true;
    }
    match file.rsplit_once('.') {
        Some((stem, "kt" | "java")) => stem.ends_with("Test"),
        Some((stem, "swift")) => stem.ends_with("Tests"),
        Some((stem, "rs" | "go")) => stem.ends_with("_test"),
        Some((stem, "py")) => stem.starts_with("test_") || stem.ends_with("_test"),
        Some((stem, "ts" | "tsx" | "js" | "jsx")) => {
            stem.ends_with(".test") || stem.ends_with(".spec")
        }
        _ => false,
    }
}

#[derive(Default)]
pub(super) struct Ownership<'a> {
    pub(super) targets: BTreeMap<&'a str, EdgeProvenance>,
    pub(super) matched_declared_root: bool,
    pub(super) layer: Option<&'a str>,
    inferred_layer: bool,
    pub(super) document: Option<NodeIndex>,
    pub(super) filtered: bool,
    pub(super) checklist: Option<&'a Checklist>,
    contract: bool,
}

#[derive(Default)]
pub(super) struct Selection<'a> {
    pub(super) targets: BTreeSet<&'a str>,
    pub(super) nodes: BTreeSet<NodeIndex>,
}

impl<'a> Selection<'a> {
    // Keep source ownership separate from the scope of the guidance. A
    // shared rule can govern several targets, including through a checklist.
    pub(super) fn add(&mut self, arch: &'a ArchGraph, owner: &Ownership<'a>) {
        self.targets.extend(owner.targets.keys().copied());
        if let Some(i) = owner.document {
            match arch.graph[i].kind {
                Kind::Rule => self.add_rule(arch, i),
                Kind::FolderStructure | Kind::Template => {
                    self.nodes.insert(i);
                }
                _ => {}
            }
        }
        if let Some(checklist) = owner.checklist {
            for &row in &checklist.rows {
                if self.nodes.insert(row) {
                    for rule in arch.governing_rules(row) {
                        if arch.graph[row].target == ARBITER {
                            self.add_rule(arch, rule);
                        } else {
                            // A local checklist selects its shared rules without
                            // selecting every other target those rules govern.
                            self.nodes.insert(rule);
                        }
                    }
                }
            }
        }
    }

    fn add_rule(&mut self, arch: &'a ArchGraph, rule: NodeIndex) {
        self.nodes.insert(rule);
        self.targets.extend(
            arch.graph
                .edges(rule)
                .filter(|e| e.weight().relation == Relation::AppliesTo)
                .map(|e| arch.graph[e.target()].target.as_str()),
        );
    }
}

impl Ownership<'_> {
    fn provenance(&self) -> EdgeProvenance {
        if self.inferred_layer {
            Inferred
        } else {
            self.targets.values().copied().max().unwrap_or(Inferred)
        }
    }

    pub(super) fn value(&self) -> Value {
        json!({"targets":self.targets.keys().collect::<Vec<_>>(), "layer":self.layer,
            "provenance":self.provenance().label(), "is_contract":self.contract})
    }
}

impl ArchGraph {
    fn stack_document_target<'p>(&self, path: &'p str) -> Option<&'p str> {
        let (target, rest) = path.split_once('/')?;
        let (folder, file) = rest.split_once('/')?;
        if target != ARBITER && !self.registered_targets.contains(target) {
            return None;
        }
        (folder == CHECKLIST && file.ends_with(".md") || is_content_dir(folder) && is_toml(file))
            .then_some(target)
    }

    // A physical path must be under the root that supplied that kind of document.
    pub(super) fn physical_document_path<'p>(&self, path: &'p str) -> Option<&'p str> {
        if let Some(relative) = under_root(path, self.app_prefix.as_deref())
            && (is_app_path(relative) || relative == "hachi.toml" || relative == "contracts.toml")
        {
            return Some(relative);
        }
        let relative = under_root(path, self.stack_prefix.as_deref())?;
        self.stack_document_target(relative)?;
        Some(relative)
    }

    // Shorthand may omit a root, but an explicit stack/ cannot name an app document.
    pub(super) fn reference_path<'p>(&self, path: &'p str) -> Option<&'p str> {
        self.physical_document_path(path)
            .or_else(|| Self::shorthand_path(path))
    }

    fn shorthand_path(path: &str) -> Option<&str> {
        let path = crate::pin::strip_config_prefix(path).unwrap_or(path);
        match path.strip_prefix("stack/") {
            Some(local) => (!is_app_path(local)).then_some(local),
            None => Some(path),
        }
    }

    pub(super) fn document_at(&self, path: &str) -> Option<NodeIndex> {
        if is_contract(path) {
            return self.index.get(&key(Kind::Contract, ARBITER, path)).copied();
        }
        let (target, _) = rel_below(path, "product/overrides").split_once('/')?;
        // A template override can also govern checks and cite other rules.
        self.index
            .get(&key(Kind::Rule, target, path))
            .or_else(|| self.rule_aliases.get(path))
            .or_else(|| self.index.get(&key(Kind::Template, target, path)))
            .or_else(|| self.index.get(&key(Kind::FolderStructure, target, path)))
            .copied()
    }

    // Deleted or filtered documents may still have an active target.
    fn architecture_target(&self, path: &str) -> Option<&str> {
        let target = if let Some(name) = path.strip_prefix("product/compliance/") {
            name.strip_suffix(".md")?
        } else if let Some(rest) = path.strip_prefix("product/overrides/") {
            rest.split_once('/')?.0
        } else {
            self.stack_document_target(path)?
        };
        let &i = self.index.get(&key(Kind::Target, target, ""))?;
        Some(&self.graph[i].target)
    }

    // None distinguishes a conflicting root from an ordinary unowned source file.
    pub(super) fn ownership(&self, path: &str, exists: bool) -> Option<Ownership<'_>> {
        if let Some(document) = self.physical_document_path(path) {
            return Some(self.document_ownership(document));
        }
        let source = self.source_ownership(path);
        // A declared root identifies a source even when its owner is inactive.
        if (exists || source.matched_declared_root) && !is_reserved_config(path) {
            return Some(source);
        }
        let reference = Self::shorthand_path(path)?;
        if !exists {
            let owner = self.document_ownership(reference);
            if owner.document.is_some()
                || owner.filtered
                || owner.checklist.is_some()
                || owner.contract
            {
                return Some(owner);
            }
        }
        Some(source)
    }

    fn contract_owners(&self, contract: NodeIndex) -> impl Iterator<Item = (&str, EdgeProvenance)> {
        self.graph
            .edges_directed(contract, petgraph::Incoming)
            .filter(|edge| {
                edge.weight().provenance != Unresolved
                    && matches!(
                        edge.weight().relation,
                        Relation::Produces | Relation::Consumes
                    )
            })
            .map(|edge| {
                (
                    self.graph[edge.source()].target.as_str(),
                    edge.weight().provenance,
                )
            })
    }

    fn document_ownership(&self, path: &str) -> Ownership<'_> {
        if let Some(checklist) = self.checklists.get(path) {
            return Ownership {
                targets: BTreeMap::from([(self.graph[checklist.owner].target.as_str(), Derived)]),
                checklist: Some(checklist),
                ..Default::default()
            };
        }
        let mut result = Ownership {
            document: self.document_at(path),
            filtered: self.filtered_documents.contains(path),
            contract: is_contract(path),
            ..Default::default()
        };
        if let Some(i) = result.document {
            let n = &self.graph[i];
            if n.kind == Kind::Contract {
                for (target, p) in self.contract_owners(i) {
                    result
                        .targets
                        .entry(target)
                        .and_modify(|v| *v = (*v).min(p))
                        .or_insert(p);
                }
            } else {
                result.targets.insert(&n.target, Derived);
                result.layer = nonblank(Some(&n.layer));
            }
            return result;
        }
        if result.contract {
            result.targets.insert(ARBITER, Inferred);
        } else if let Some(target) = self.architecture_target(path) {
            result.targets.insert(target, Derived);
        }
        result
    }

    fn source_ownership(&self, path: &str) -> Ownership<'_> {
        let mut result = Ownership::default();
        // Registry roots never cover the reserved configuration tree.
        if is_reserved_config(path) {
            return result;
        }
        let matches = |root: &str| {
            path == root.trim_end_matches('/') || root.ends_with('/') && path.starts_with(root)
        };
        // Inactive owners participate in the longest match without becoming
        // graph targets. Only an equally specific or longer declaration can win.
        let mut best = self
            .inactive_roots
            .iter()
            .filter(|root| matches(root))
            .map(|root| (true, root.len()))
            .max()
            .unwrap_or_default();
        for target in &self.scope.active_targets {
            let idx = self.index[&key(Kind::Target, target, "")];
            for edge in self.graph.edges(idx) {
                let Relation::OwnsPath { root, .. } = &edge.weight().relation else {
                    continue;
                };
                let p = edge.weight().provenance;
                let priority = (p == Declared, root.len());
                if p == Derived || priority < best || !matches(root) {
                    continue;
                }
                if priority > best {
                    best = priority;
                    result.targets.clear();
                }
                result.targets.insert(target, p);
            }
        }
        result.matched_declared_root = best.0;
        let mut layer_len = best.1;
        for (&target, provenance) in &mut result.targets {
            if *provenance != Declared {
                continue;
            }
            let idx = self.index[&key(Kind::Target, target, "")];
            for edge in self.graph.edges(idx) {
                if let Relation::OwnsPath { root, layer } = &edge.weight().relation
                    && edge.weight().provenance == Derived
                    && root.len() >= layer_len
                    && matches(root)
                {
                    layer_len = root.len();
                    result.layer = Some(layer);
                    *provenance = Derived;
                }
            }
        }
        if result.layer.is_none() {
            // A familiar directory outside a declared module layout is only a hint.
            const LAYERS: [&str; 7] = [
                "domain",
                "application",
                "infrastructure",
                "presentation",
                "api",
                "data",
                "ui",
            ];
            result.layer = path[best.1.min(path.len())..]
                .split('/')
                .rev()
                .skip(1)
                .find_map(|part| LAYERS.into_iter().find(|&layer| layer == part));
            result.inferred_layer = result.layer.is_some();
        }
        result
    }
}

#[derive(Default)]
struct SourceChanges<'a> {
    rule_layers: BTreeSet<&'a str>,
    layers: BTreeSet<&'a str>,
    unrestricted: bool,
    confirmed: bool,
}

impl<'a> SourceChanges<'a> {
    fn for_target(arch: &'a ArchGraph, target: &str) -> Self {
        let owner = arch.index[&key(Kind::Target, target, "")];
        let rule_layers = arch
            .graph
            .edges_directed(owner, petgraph::Incoming)
            .map(|edge| &arch.graph[edge.source()])
            .filter(|n| n.kind == Kind::Rule && n.target == target)
            .map(|n| n.layer.as_str())
            .collect();
        Self {
            rule_layers,
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub(super) struct Review<'a> {
    selection: Selection<'a>,
    worker_projects: BTreeSet<&'a str>,
    confirmed: BTreeSet<&'a str>,
    sources: BTreeMap<&'a str, SourceChanges<'a>>,
    contracts: BTreeSet<NodeIndex>,
    terms: BTreeMap<&'a str, pack::Terms<'a>>,
    unowned: Vec<&'a str>,
    missing_contracts: Vec<&'a str>,
    missing_documents: Vec<&'a str>,
}

impl<'a> Review<'a> {
    fn finding(out: &mut Output, code: &str, message: String, p: EdgeProvenance, error: bool) {
        let severity = if error && p != Inferred {
            "error"
        } else {
            "warning"
        };
        out.push(
            "findings",
            json!({"code":code, "message":message, "severity":severity, "provenance":p.label()}),
        );
    }

    pub(super) fn add(
        &mut self,
        arch: &'a ArchGraph,
        path: &'a str,
        removed: bool,
    ) -> Ownership<'a> {
        let document_path = arch.physical_document_path(path);
        let owner = if let Some(document) = document_path {
            let owner = arch.document_ownership(document);
            if removed && !owner.contract && !owner.targets.is_empty() {
                self.missing_documents.push(path);
            }
            owner
        } else {
            arch.source_ownership(path)
        };
        // Tests and resources add guidance without replacing module ownership.
        let testing = (document_path.is_none() && is_test_path(path)).then_some("testing");
        let resources = (document_path.is_none() && is_resource_path(path)).then_some("resources");
        let layers = owner.layer.into_iter().chain(testing).chain(resources);
        self.selection.add(arch, &owner);
        self.confirmed.extend(
            owner
                .targets
                .iter()
                .filter(|(_, p)| **p != Inferred)
                .map(|(&t, _)| t),
        );
        if owner.contract {
            self.selection.targets.insert(ARBITER);
            if let Some(i) = owner.document {
                self.contracts.insert(i);
            } else {
                self.missing_contracts.push(path);
            }
        } else if document_path.is_none() && !is_reserved_config(path) {
            if owner.targets.contains_key("python-worker")
                && let Some((package, _)) = path
                    .strip_prefix("workers/")
                    .and_then(|p| p.split_once('/'))
                && let Some(project) = package.strip_suffix("_worker")
            {
                self.worker_projects.insert(project);
            }
            for (&target, &provenance) in &owner.targets {
                let changes = self
                    .sources
                    .entry(target)
                    .or_insert_with(|| SourceChanges::for_target(arch, target));
                let confirmed = matches!(provenance, Declared | Derived);
                changes.confirmed |= confirmed;
                // Every changed file must have a known module layer before
                // the union of those layers can restrict this target's rules.
                changes.unrestricted |= !confirmed
                    || owner.inferred_layer
                    || owner
                        .layer
                        .is_none_or(|layer| !changes.rule_layers.contains(layer));
                changes.layers.extend(layers.clone());
            }
            if owner.targets.is_empty()
                && matches!(
                    path.rsplit_once('.').map(|(_, ext)| ext),
                    Some(
                        "rs" | "kt"
                            | "kts"
                            | "java"
                            | "swift"
                            | "ts"
                            | "tsx"
                            | "js"
                            | "jsx"
                            | "py"
                            | "c"
                            | "h"
                            | "cpp"
                            | "hpp"
                            | "goose"
                            | "go"
                    )
                )
            {
                self.unowned.push(path);
            }
        }
        // Layer names also occur in path keywords. Keep both local to the
        // owner while allowing shared guidance to match any changed file.
        for target in owner.targets.keys().copied().chain([ARBITER]) {
            self.terms
                .entry(target)
                .or_default()
                .add_review_file(path, layers.clone());
        }
        owner
    }

    pub(super) fn complete(
        &mut self,
        arch: &'a ArchGraph,
        diff: bool,
        out: &mut Output,
    ) -> Result<()> {
        if self.selection.targets.is_empty()
            && self.terms.is_empty()
            && self.unowned.is_empty()
            && self.missing_contracts.is_empty()
        {
            return Ok(());
        }
        self.selection.targets.insert(ARBITER);
        let reserve = out.remaining * 2 / 3;
        if diff {
            self.diff_summary(arch, out);
        }
        for path in &self.missing_documents {
            out.push("warnings", json!(format!(
                "{path} is absent. Ownership comes from its path, but historical governing relationships could not be recovered."
            )));
        }
        let terms: BTreeMap<_, _> = std::mem::take(&mut self.terms)
            .into_iter()
            .map(|(target, terms)| (target, terms.ranked()))
            .collect();
        let terms_for = |target: &str| terms.get(target).map_or(&[][..], Vec::as_slice);
        let [mut rules, mut templates, rows, _] = arch.rank(&self.selection, terms_for, None)?;
        let relevant = |n: &GraphNode| {
            n.target == ARBITER
                || n.layer.is_empty()
                || n.layer.starts_with('_')
                || n.layer.eq_ignore_ascii_case("cross_cutting")
                || n.layer.eq_ignore_ascii_case("cross-cutting")
                || self.sources.get(n.target.as_str()).is_none_or(|changes| {
                    changes.unrestricted || changes.layers.contains(n.layer.as_str())
                })
        };
        // An unrelated source layer cannot narrow an explicit document selection.
        let selected = &self.selection.nodes;
        rules.retain(|(n, _)| {
            relevant(n)
                || !selected.is_empty()
                    && selected.contains(&arch.index[&key(n.kind, &n.target, &n.path)])
        });
        templates.retain(|(n, _)| relevant(n));
        self.diagnostics(arch, &rules, out);
        let tail = out.defer_tail("findings", reserve);
        let checks = self.checklist(arch, &rows, relevant);
        // Keep space for local guidance even when the arbiter has many matches.
        const RULE_LIMIT: usize = 24;
        const CHECK_LIMIT: usize = 10;
        const TEMPLATE_LIMIT: usize = 10;
        let shared_limit = if self.selection.targets.len() > 1 {
            8
        } else {
            RULE_LIMIT
        };
        let shared = rules.iter().filter(|(n, _)| n.target == ARBITER).count();
        if rules.len() > RULE_LIMIT
            || shared > shared_limit
            || checks.len() > CHECK_LIMIT
            || (!diff && templates.len() > TEMPLATE_LIMIT)
        {
            out.value["budget"]["truncated"] = json!(true);
        }
        if shared > shared_limit {
            let mut kept_shared = 0usize;
            rules.retain(|(n, _)| {
                if n.target != ARBITER {
                    return true;
                }
                if kept_shared < shared_limit {
                    kept_shared += 1;
                    true
                } else {
                    false
                }
            });
        }
        let mut rules = rules.into_iter();
        let mut templates = templates
            .into_iter()
            .take(if diff { 0 } else { TEMPLATE_LIMIT });
        let mut checks = checks.into_iter().take(CHECK_LIMIT);
        for _ in 0..RULE_LIMIT {
            check_cancelled()?;
            if let Some((n, r)) = rules.next() {
                out.push("rules", json!({"path":n.path,"target":n.target,"category":n.category,"provenance":r.provenance.label()}));
            }
            if let Some(n) = checks.next() {
                out.push(
                    "compliance",
                    json!({"path":n.path,"target":n.target,"rule_id":n.id,"summary":n.summary}),
                );
            }
            if let Some((n, _)) = templates.next() {
                out.push("templates", json!(n.path));
            }
        }
        for item in tail.into_iter().rev() {
            out.push("findings", item);
        }
        Ok(())
    }

    fn worker_dir(&self, arch: &ArchGraph) -> Option<String> {
        // A legacy app may have no project identity. Never guess between
        // multiple packages or interpolate unchecked Git paths into commands.
        let name = match arch.project_name.as_deref() {
            Some(project) => project,
            None if self.worker_projects.len() == 1 => self.worker_projects.first()?,
            None => return None,
        };
        (name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
        .then(|| format!("workers/{name}_worker"))
    }

    fn diff_summary(&self, arch: &ArchGraph, out: &mut Output) {
        let worker_dir = self.worker_dir(arch);
        let android = android_check(&self.selection.targets);
        let android_checks = [android.as_str()];
        let mut seen = BTreeSet::new();
        for &target in &self.selection.targets {
            out.push("affected_targets", json!(target));
            let Some((dir, commands)) =
                review_checks(target, worker_dir.as_deref(), &android_checks)
            else {
                continue;
            };
            for command in commands {
                if seen.insert((dir, *command)) {
                    out.push(
                        "recommended_commands",
                        json!(format!("cd {dir} && {command}")),
                    );
                }
            }
        }
        for &i in &self.contracts {
            let contract = &arch.graph[i];
            let missing: BTreeSet<_> = arch
                .contract_owners(i)
                .filter_map(|(target, p)| matches!(p, Declared | Derived).then_some(target))
                .filter(|t| *t != ARBITER && !self.sources.get(t).is_some_and(|s| s.confirmed))
                .collect();
            if !missing.is_empty() {
                Self::finding(
                    out,
                    "contract_without_target_changes",
                    format!(
                        "{} changed without changes in {}",
                        contract.path,
                        missing.into_iter().collect::<Vec<_>>().join(", ")
                    ),
                    Derived,
                    false,
                );
            }
        }
    }

    pub(super) fn has_errors(&self, arch: &ArchGraph) -> bool {
        self.confirmed.iter().any(|t| {
            let owner = arch.index[&key(Kind::Target, t, "")];
            arch.unresolved(owner)
        })
    }

    fn diagnostics(&self, arch: &ArchGraph, rules: &[(&GraphNode, pack::Rank)], out: &mut Output) {
        let mut diagnostics = self.contracts.clone();
        diagnostics.extend(&self.selection.nodes);
        diagnostics.extend(
            self.selection
                .targets
                .iter()
                .map(|t| arch.index[&key(Kind::Target, t, "")]),
        );
        diagnostics.extend(
            rules
                .iter()
                .map(|(n, _)| arch.index[&key(n.kind, &n.target, &n.path)]),
        );
        for i in diagnostics {
            let n = &arch.graph[i];
            if arch.unresolved(i) {
                let (code, source) = match n.kind {
                    Kind::Target => ("unresolved_contract", &n.target),
                    Kind::Contract => ("unresolved_target", &n.path),
                    _ => ("unresolved_rule", &n.path),
                };
                Self::finding(
                    out,
                    code,
                    format!("{source} has unresolved references"),
                    Derived,
                    n.kind == Kind::Target && self.confirmed.contains(n.target.as_str()),
                );
            }
        }
        for path in &self.missing_contracts {
            Self::finding(
                out,
                "unresolved_contract",
                format!("{path} is not in the current contract index"),
                Inferred,
                false,
            );
        }
        for path in &self.unowned {
            if out.remaining < 64 {
                out.value["budget"]["truncated"] = json!(true);
                break;
            }
            Self::finding(
                out,
                "unowned_source",
                format!("No active target owns {path}"),
                Inferred,
                false,
            );
        }
    }

    fn checklist(
        &self,
        arch: &'a ArchGraph,
        rows: &[(&GraphNode, pack::Rank)],
        relevant: impl Fn(&GraphNode) -> bool,
    ) -> Vec<&'a GraphNode> {
        // Rank linked and keyword-matched checks ahead of the target's other rows.
        let scores: BTreeMap<_, _> = rows
            .iter()
            .map(|(n, r)| (n.path.as_str(), r.score))
            .collect();
        let mut checks = Vec::new();
        for i in arch.graph.node_indices() {
            let n = &arch.graph[i];
            if n.kind == Kind::ChecklistRow
                && arch.applicable(i, &self.selection, |rule| {
                    self.selection.nodes.contains(&i) || relevant(rule)
                })
            {
                checks.push(n);
            }
        }
        checks.sort_by_key(|n| {
            (
                Reverse(scores.get(n.path.as_str()).copied().unwrap_or(0)),
                n.target == ARBITER,
                &n.path,
            )
        });
        checks
    }
}

impl GraphCache {
    pub(crate) fn check_file(&self, repo: &Path, raw: &str, max: usize) -> Result<String> {
        let (path, exists) = checked_path(&Dir::open(repo)?, raw)?;
        let arch = self.snapshot(repo)?;
        let mut review = Review::default();
        let owner = review.add(&arch, &path, !exists);
        let mut out = Output::response(
            json!({
                "snapshot_id":arch.snapshot_id,"repo_dir":repo,"path":path,"exists":exists,"ownership":owner.value(),
                "findings":[],"rules":[],"templates":[],"compliance":[]
            }),
            max,
        );
        review.complete(&arch, false, &mut out)?;
        for warning in &arch.warnings {
            out.push("warnings", json!(warning));
        }
        Ok(out.finish())
    }
}
