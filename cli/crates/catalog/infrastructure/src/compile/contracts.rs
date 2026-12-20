use super::super::bindings::{Binding, Bindings, unanswered};
use super::*;
use shared_serialization_infrastructure::{serialized_len, toml_edit};
use toml_edit::{ImDocument, Item};

pub(super) const FEATURES: &str = "product/features/feature-scope.toml";
pub(super) const PRODUCT: &str = "product/product.toml";

type Owners<'a> = BTreeMap<String, Vec<&'a str>>;

pub(super) struct FeatureScope<'a> {
    active: Option<BTreeSet<&'a str>>,
    deferred: BTreeSet<&'a str>,
    pub(super) deferred_backend: BTreeSet<&'a str>,
    pub(super) rows: Vec<&'a Item>,
    pub(super) owners: BTreeMap<&'a str, Owners<'a>>,
}

pub(super) fn items(item: &Item) -> impl Iterator<Item = &Item> {
    // A single table/value, an array of tables or an inline array.
    std::iter::once(item)
        .filter(|i| !i.is_array() && !i.is_array_of_tables())
        .chain((0..).map_while(|i| item.get(i)))
}

impl<'a> FeatureScope<'a> {
    pub(super) fn new(lock: Option<&'a ImDocument<impl AsRef<str>>>, feature: &str) -> Self {
        let list = |key: &str| {
            lock?.get("phases")?.get(key)?.as_array().map(|values| {
                values
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect::<BTreeSet<_>>()
            })
        };
        let mut deferred = list("phase_2").unwrap_or_default();
        for id in list("split").unwrap_or_default() {
            deferred.remove(id);
        }
        let mut rows = vec![];
        let mut owners = BTreeMap::<_, Owners>::new();
        for row in lock
            .and_then(|doc| doc.get("features"))
            .into_iter()
            .flat_map(items)
        {
            let id = row
                .get("id")
                .and_then(Item::as_str)
                .unwrap_or_default()
                .trim();
            if row.get("phase").is_some_and(|p| {
                p.as_integer() != Some(1) && p.as_str().is_none_or(|s| s.trim() != "1")
            }) {
                deferred.insert(id);
            }
            if !feature.is_empty() && id != feature {
                continue;
            }
            rows.push(row);
            let owners = owners.entry(id).or_default();
            if let Some(table) = row.get("owners").and_then(Item::as_table_like) {
                for (alias, value) in table.iter() {
                    let target = if alias == "backend" {
                        "rust-backend".into()
                    } else {
                        alias.replace('_', "-")
                    };
                    owners
                        .entry(target)
                        .or_default()
                        .push(value.as_str().unwrap_or_default());
                }
            }
        }
        Self {
            active: list("phase_1"),
            deferred,
            deferred_backend: list("phase_2_backend_modules").unwrap_or_default(),
            rows,
            owners,
        }
    }

    pub(super) fn check_decisions(
        &self,
        doc: &ImDocument<impl AsRef<str>>,
        id: &str,
        modules: &[&ModuleSummary],
        mut issue: impl FnMut(&str, &str, &str),
    ) {
        let text = doc.raw();
        let known: BTreeSet<_> = doc
            .get("features")
            .into_iter()
            .flat_map(items)
            .filter_map(|row| row.get("id")?.as_str())
            .collect();
        if doc.get("phases").and_then(|p| p.get("phase_1")).is_none() {
            issue("feature_scope", FEATURES, "Declare phases.phase_1");
        }
        if let Some(phases) = doc.get("phases") {
            let scope = if id.is_empty() { "the product" } else { id };
            if !phases.is_table_like() || trailing_marker(phases, text) {
                issue(
                    "feature_scope",
                    FEATURES,
                    &format!("Confirm phases for {scope}"),
                );
            }
            for (key, list) in phases.as_table_like().into_iter().flat_map(|t| t.iter()) {
                let invalid_list = matches!(
                    key,
                    "phase_1" | "phase_2" | "split" | "phase_2_backend_modules"
                ) && list.as_array().is_none_or(|array| {
                    array.iter().any(|v| {
                        v.as_str().is_none_or(|value| {
                            unanswered(value)
                                || value.trim() != value
                                || key != "phase_2_backend_modules" && !known.contains(value)
                        })
                    })
                });
                let pending = if key == "phase_2_backend_modules" && !id.is_empty() {
                    modules
                        .iter()
                        .filter(|m| {
                            m.target == "rust-backend" && m.features.iter().any(|f| f == id)
                        })
                        .map(|m| m.name.as_str())
                        .chain(
                            self.owners
                                .get(id)
                                .and_then(|o| o.get("rust-backend"))
                                .into_iter()
                                .flatten()
                                .copied(),
                        )
                        .any(|name| marked_selection(list, text, name))
                } else {
                    marked_selection(list, text, id)
                };
                if invalid_list || pending {
                    issue(
                        "feature_scope",
                        FEATURES,
                        &format!("Confirm phases.{key} for {scope}"),
                    );
                }
            }
        }
        if doc
            .get("features")
            .is_some_and(|list| list_marker(list, text))
        {
            let scope = if id.is_empty() { "the product" } else { id };
            issue(
                "feature_scope",
                FEATURES,
                &format!("Confirm feature definitions for {scope}"),
            );
        }
        for module in modules {
            for feature in &module.features {
                // A selected ID has its own missing-definition or out-of-scope
                // diagnostic. Check the other memberships even in filtered plans.
                if !known.contains(feature.as_str()) {
                    if feature != id {
                        issue(
                            "feature_scope",
                            PRODUCT,
                            &format!("Use a declared feature ID for module {}", module.name),
                        );
                    }
                } else if module.phase != "2" && !self.eligible(feature) {
                    issue(
                        "feature_scope",
                        PRODUCT,
                        &format!(
                            "Remove deferred feature {feature} from active module {}",
                            module.name
                        ),
                    );
                }
            }
        }
        let mut seen = BTreeSet::new();
        for row in &self.rows {
            let id = row.get("id").and_then(Item::as_str).unwrap_or(id);
            if !seen.insert(id) || unanswered(id) || id.trim() != id {
                issue(
                    "feature_scope",
                    FEATURES,
                    &format!("Provide one feature definition for {id}"),
                );
            }
            if trailing_marker(row, text) {
                issue(
                    "feature_scope",
                    FEATURES,
                    &format!("Complete the definition of {id}"),
                );
            }
            let missing_name =
                unanswered(row.get("name").and_then(Item::as_str).unwrap_or_default());
            if missing_name && (row.get("name").is_some() || self.eligible(id)) {
                issue("missing_domain", FEATURES, "Supply a feature name");
            }
            for (key, value) in row.as_table_like().into_iter().flat_map(|t| t.iter()) {
                if marked(value, text) && !(key == "name" && missing_name)
                    || key == "phase" && !matches!(value.as_integer(), Some(1 | 2))
                {
                    issue("feature_scope", FEATURES, &format!("Supply {key} for {id}"));
                }
            }
        }
    }

    pub(super) fn declares(&self, feature: &str) -> bool {
        !self.rows.is_empty()
            || self.deferred.contains(feature)
            || self
                .active
                .as_ref()
                .is_some_and(|ids| ids.contains(feature))
    }

    pub(super) fn eligible(&self, feature: &str) -> bool {
        !self.deferred.contains(feature)
            && self.active.as_ref().is_none_or(|ids| ids.contains(feature))
    }

    pub(super) fn module_eligible(&self, m: &ModuleSummary) -> bool {
        m.confirmed()
            && matches!(m.phase.as_str(), "" | "1")
            && !(m.target == "rust-backend" && self.deferred_backend.contains(m.name.as_str()))
            && m.features.iter().all(|f| self.eligible(f))
    }
}

// An array can have a decision on the whole list or on an individual ID.
pub(super) fn marked_selection(list: &Item, text: &str, id: &str) -> bool {
    list_marker(list, text)
        || items(list)
            .any(|entry| (id.is_empty() || entry.as_str() == Some(id)) && marked(entry, text))
}

impl Bindings {
    fn report(&self) -> Value {
        json!({"owners":self.names("owner"),"producers":self.names("producer"),"consumers":self.names("consumer"),"bindings":self.0})
    }
}

impl Compiler {
    pub(super) fn feature_lock(&mut self) -> Result<Option<ImDocument<String>>> {
        self.optional_source(FEATURES)?
            .map(|text| {
                ImDocument::parse(text)
                    .map_err(|_| HachiError::InvalidManifest(format!("invalid TOML in {FEATURES}")))
            })
            .transpose()
    }

    pub(super) fn check_modules<'a>(
        &mut self,
        candidates: impl Iterator<Item = &'a ModuleSummary>,
        feature: &str,
        name: Option<&str>,
    ) -> Vec<&'a ModuleSummary> {
        if self.graph.scope.pending_targets {
            self.plan
                .issue("feature_scope", PRODUCT, "Confirm the active targets");
        }
        // Identity belongs to the target, even for disjoint feature lists.
        let mut identities = BTreeSet::new();
        let mut modules = Vec::new();
        for m in candidates {
            if !identities.insert((&m.target, &m.name)) {
                self.plan.issue(
                    "feature_scope",
                    PRODUCT,
                    &format!("Declare {} on {} only once", m.name, m.target),
                );
            }
            if name.is_none_or(|n| m.name == n)
                && (m.invalid_features
                    || feature.is_empty()
                    || m.features.iter().any(|f| f == feature))
            {
                modules.push(m);
            }
        }
        if self.graph.scope.invalid_modules {
            self.plan.issue(
                "feature_scope",
                PRODUCT,
                "Confirm the module list and supply table rows with string targets",
            );
        }
        if modules.iter().any(|m| m.invalid_features) {
            self.plan.issue(
                "feature_scope",
                PRODUCT,
                "Supply a nonempty list of module feature IDs",
            );
        }
        for m in modules.iter().filter(|m| m.invalid_layers) {
            self.plan.issue(
                "feature_scope",
                PRODUCT,
                &format!(
                    "Supply valid module layers for {} (received {:?})",
                    m.name, m.layers
                ),
            );
        }
        for m in modules.iter().filter(|m| m.invalid_exports) {
            let requirement = if m.target == "rust-sdk" {
                "set exports to true if the module has a presentation layer and false otherwise"
            } else {
                "supply a boolean for exports"
            };
            self.plan.issue(
                "feature_scope",
                PRODUCT,
                &format!("For {} on {}, {requirement}", m.name, m.target),
            );
        }
        for m in modules.iter().filter(|m| m.pending_identity) {
            self.plan.issue(
                "feature_scope",
                PRODUCT,
                &format!("Confirm module name and target for {:?}", m.name),
            );
        }
        if modules.iter().any(|m| m.invalid_phase) {
            self.plan.issue(
                "feature_scope",
                PRODUCT,
                "Supply an integer module phase of 1 or 2",
            );
        }
        modules
    }

    fn feature(&mut self, id: &str, target_filter: &str, module_filter: &str) -> Result<Bindings> {
        if !id.is_empty() && unanswered(id) {
            self.plan
                .issue("feature_scope", FEATURES, "Supply a feature ID");
            return Ok(Bindings::default());
        }
        let doc = self.feature_lock()?;
        let mut scope = FeatureScope::new(doc.as_ref(), id);
        let app_modules = if scope.owners.values().any(|o| o.contains_key("kotlin-app")) {
            self.optional_metadata(scaffold::APP_MODULES)?
        } else {
            None
        };
        let graph = self.graph.clone();
        let modules = self.check_modules(
            graph
                .scope
                .modules
                .iter()
                .filter(|m| target_filter.is_empty() || m.target == target_filter),
            id,
            (!module_filter.is_empty()).then_some(module_filter),
        );
        if !module_filter.is_empty() {
            // A contributor can share a feature with a different canonical owner.
            let relevant = |id: &str| {
                modules.iter().any(|m| m.features.iter().any(|f| f == id))
                    || scope.owners.get(id).is_some_and(|owners| {
                        owners.iter().any(|(t, names)| {
                            (target_filter.is_empty() || t == target_filter)
                                && names.contains(&module_filter)
                        })
                    })
            };
            let selected: BTreeSet<_> = scope
                .owners
                .keys()
                .copied()
                .filter(|id| relevant(id))
                .collect();
            scope.rows.retain(|row| {
                row.get("id")
                    .and_then(Item::as_str)
                    .is_some_and(|id| selected.contains(id))
            });
            scope.owners.retain(|id, _| selected.contains(id));
        }
        if let Some(doc) = &doc {
            scope.check_decisions(doc, id, &modules, |code, path, message| {
                self.plan.issue(code, path, message)
            });
        }
        if !id.is_empty() && scope.rows.is_empty() {
            // Still check contributors for a requested but undefined feature.
            scope.owners.entry(id).or_default();
            self.plan.issue(
                "feature_scope",
                FEATURES,
                &format!("Provide one feature definition for {id}"),
            );
        }
        let mut memberships = BTreeMap::<&str, Vec<&ModuleSummary>>::new();
        for m in &modules {
            for feature in &m.features {
                if id.is_empty() || feature == id {
                    memberships.entry(feature).or_default().push(m);
                }
            }
        }
        // Keep product-wide diagnostics separate from the selected feature's bindings.
        let filtered = !id.is_empty();
        for (&id, declarations) in &scope.owners {
            if !filtered && scope.deferred.contains(id) {
                continue;
            }
            let mut current = Bindings::default();
            let modules = memberships.get(id).map(Vec::as_slice).unwrap_or_default();
            let targets: BTreeSet<_> = modules.iter().map(|m| m.target.as_str()).collect();
            for target in &targets {
                current.add(target, "binding", PRODUCT, "Declared");
            }
            for (target, owners) in declarations {
                if !target_filter.is_empty() && target != target_filter {
                    continue;
                }
                let [module] = owners.as_slice() else {
                    self.plan.issue(
                        "conflicting_owners",
                        FEATURES,
                        &format!("Choose one {target} owner for {id}"),
                    );
                    current.add(target, "owner", FEATURES, "Unresolved");
                    continue;
                };
                if *module == "none" && !targets.contains(target.as_str()) {
                    continue;
                }
                let app_active = target != "kotlin-app"
                    || app_modules
                        .as_ref()
                        .is_some_and(|rules| scaffold::active_app_owner(rules, module, id));
                if !app_active
                    || !scope.eligible(id)
                    || !graph.scope.modules.iter().any(|m| {
                        m.target == *target
                            && m.name == *module
                            && m.features.iter().any(|f| f == id)
                            && scope.module_eligible(m)
                    })
                {
                    self.plan.issue(
                        "missing_binding",
                        FEATURES,
                        &format!("Identify the active {target} module for {id}"),
                    );
                    current.add(target, "owner", FEATURES, "Unresolved");
                } else {
                    current.0.insert(Binding {
                        target: target.clone(),
                        role: "owner",
                        source: FEATURES.into(),
                        module: Some((*module).into()),
                        provenance: "Declared",
                        invalid_at: None,
                    });
                }
            }
            for target in targets {
                if !declarations.contains_key(target) {
                    self.plan.issue(
                        "missing_owner",
                        FEATURES,
                        &format!("Choose the {target} owner of {id}"),
                    );
                }
            }
            if filtered {
                return Ok(current);
            }
        }
        if doc.is_some() && id.is_empty() {
            let mut unknown = BTreeMap::<&str, BTreeSet<&str>>::new();
            for m in &modules {
                for feature in &m.features {
                    if !unanswered(feature) && !scope.owners.contains_key(feature.as_str()) {
                        unknown
                            .entry(feature.as_str())
                            .or_default()
                            .insert(m.target.as_str());
                    }
                }
            }
            for (feature, targets) in unknown {
                for target in targets {
                    if target_filter.is_empty() || target == target_filter {
                        self.plan.issue(
                            "missing_owner",
                            FEATURES,
                            &format!("Choose the {target} owner of {feature}"),
                        );
                    }
                }
            }
        }
        Ok(Bindings::default())
    }

    pub(super) fn contracts(&mut self, args: &Args, finalize: bool) -> Result<Value> {
        let (feature, target, filter) = (
            args.feature.as_deref().unwrap_or_default(),
            args.target.as_deref().unwrap_or_default(),
            args.contract.as_deref().unwrap_or_default(),
        );
        if let Some(source) = self.graph.declarations.invalid_source {
            return Err(HachiError::InvalidManifest(format!(
                "invalid TOML in {source}"
            )));
        }
        let mut all = self.feature(feature, target, args.module.as_deref().unwrap_or_default())?;
        let feature_targets: BTreeSet<_> = all.0.iter().map(|b| b.target.clone()).collect();
        let graph = self.graph.clone();
        let mut contracts = vec![];
        let mut matched = BTreeSet::new();
        let selected = graph.contract_index(filter);
        let ambiguous = selected.is_none() && graph.ambiguous_contract_stem(filter);
        if ambiguous {
            self.plan.issue(
                "ambiguous_contract",
                filter,
                "Select a contract by its full path",
            );
        }
        let declared = &graph.declarations;
        let app = self
            .ctx
            .app
            .as_ref()
            .ok_or_else(|| invalid("product configuration required"))?;
        let paths = app.list_files("product/contracts", &mut self.budget)?;
        for path in paths.into_iter().filter(|p| is_toml(p)) {
            check_cancelled()?;
            let Some(idx) = graph.document_at(&path) else {
                if filter.is_empty()
                    || selected.is_none() && (filter == path || filter == file_stem_string(&path))
                {
                    self.plan
                        .issue("invalid_contract", &path, "Correct malformed contract TOML");
                }
                continue;
            };
            if !filter.is_empty() && selected != Some(idx) {
                continue;
            }
            let id = &graph.graph[idx].id;
            let mut bindings = declared.resolved.get(&idx).cloned().unwrap_or_default();
            let text = self.source(&path)?;
            let doc = ImDocument::parse(text.as_str())
                .map_err(|_| HachiError::InvalidManifest(format!("invalid TOML in {path}")))?;
            // A nested contract owns the selector. Root fields still require valid
            // answers, but cannot override or broaden the contract's feature scope.
            let row = doc.get("contract").unwrap_or(doc.as_item());
            let feature_keys = ["feature", "feature_id", "features", "feature_ids"];
            let mut references = feature_keys.iter().filter_map(|k| row.get(*k));
            let refs: Vec<_> = references
                .clone()
                .flat_map(items)
                .filter_map(Item::as_str)
                .collect();
            let invalid_fields = declared
                .invalid_fields
                .get(&idx)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let missing_feature = invalid_fields.iter().any(|k| feature_keys.contains(k))
                || refs.iter().any(|reference| unanswered(reference))
                || references.any(|v| marked(v, &text));
            // A misplaced root selector does not make a nested contract
            // global. Only a reference on the contract itself can match.
            let scoped = !refs.is_empty()
                || doc.get("contract").is_some()
                    && feature_keys.iter().any(|k| doc.contains_key(k));
            if !feature.is_empty() && scoped && !missing_feature && !refs.contains(&feature) {
                continue;
            }
            let mut inferred = None;
            for edge in graph.graph.edges_directed(idx, directed::Incoming) {
                let source = &graph.graph[edge.source()];
                match edge.weight().relation {
                    Relation::Produces if edge.weight().provenance == Inferred => {
                        inferred = Some(source.target.as_str())
                    }
                    Relation::MustRead if source.kind != Kind::Contract => {
                        if source.binds.is_empty() {
                            bindings.add(&source.target, "consumer", &source.path, "Derived");
                        } else {
                            for t in &source.binds {
                                bindings.add(t, "consumer", &source.path, "Derived");
                            }
                        }
                    }
                    _ => {}
                }
            }
            let explicit = doc.get("contract").is_some()
                || row.get("id").is_some()
                || doc.get("metadata").and_then(|m| m.get("id")).is_some();
            if bindings.names("producer").is_empty()
                && bindings.names("owner").is_empty()
                && let Some(t) = inferred
                && (t != ARBITER || (!explicit && !bindings.0.is_empty()))
            {
                bindings.add(t, "producer", &path, "Inferred");
            }
            if bindings.names("owner").is_empty() {
                for t in bindings.names("producer") {
                    bindings.add(&t, "owner", &path, "Derived");
                }
            }
            if bindings.names("producer").is_empty() {
                for t in bindings.names("owner") {
                    bindings.add(&t, "producer", &path, "Derived");
                }
            }
            if !target.is_empty() && !bindings.0.iter().any(|b| b.target == target) {
                continue;
            }
            if !feature.is_empty()
                && !explicit
                && !text.contains(feature)
                && !bindings
                    .0
                    .iter()
                    .any(|b| b.target == ARBITER || feature_targets.contains(&b.target))
            {
                continue;
            }
            matched.insert(idx);
            let before = self.plan.warnings.len();
            let duplicate = declared.duplicates.contains(id)
                || (explicit && row.get("id").is_none() && graph.contract_index(id) != Some(idx));
            if duplicate {
                self.plan.issue(
                    "duplicate_contract",
                    &path,
                    &format!("Disambiguate contract ID {id}"),
                );
            }
            let owners = bindings.names("owner");
            if bindings.conflicting_owners() {
                self.plan.issue(
                    "conflicting_owners",
                    &path,
                    "Choose a single canonical producer",
                );
            }
            if owners.is_empty() {
                self.plan.issue(
                    if bindings.0.is_empty() {
                        "orphan_contract"
                    } else {
                        "missing_owner"
                    },
                    &path,
                    "Identify the canonical owner",
                );
            }
            for b in &bindings.0 {
                if let Some(location) = &b.invalid_at {
                    self.plan.issue(
                        "invalid_binding",
                        &b.source,
                        &format!("Supply a target and valid role at {location} (owner, producer, consumer or binding)"),
                    );
                } else if b.provenance == "Unresolved" {
                    self.plan.issue(
                        "undeclared_target",
                        &b.source,
                        &format!("Resolve target {}", b.target),
                    );
                }
            }
            if (explicit
                || row.get("consumers").is_some()
                || row.get("bindings").is_some()
                || owners.is_empty() && row.get("owners").is_some())
                && bindings.names("consumer").is_empty()
            {
                self.plan
                    .issue("missing_binding", &path, "Identify consuming targets");
            }
            if invalid_fields.contains(&"id") {
                self.plan.issue(
                    "invalid_contract",
                    &path,
                    "Supply a nonempty string for the contract ID",
                );
            }
            if missing_feature {
                self.plan
                    .issue("feature_scope", &path, "Supply the feature reference");
            }
            if doc
                .get("contract")
                .is_some_and(|item| trailing_marker(item, &text))
            {
                self.plan.issue(
                    "incomplete_contract",
                    &path,
                    &format!("Complete the contract for {id}"),
                );
            }
            let domain = row.get("domain").or_else(|| doc.get("domain"));
            if invalid_fields.contains(&"domain")
                || (explicit && domain.is_none())
                || domain.and_then(Item::as_str).is_some_and(unanswered)
                || domain.is_some_and(|v| marked(v, &text))
                || doc.is_empty()
            {
                self.plan
                    .issue("missing_domain", &path, "Supply the domain definition");
            }
            for (key, value) in doc.iter().filter(|(k, _)| *k != "contract").chain(
                doc.get("contract")
                    .and_then(Item::as_table_like)
                    .into_iter()
                    .flat_map(|r| r.iter()),
            ) {
                if key != "domain" && !feature_keys.contains(&key) && marked(value, &text) {
                    self.plan.issue(
                        "incomplete_contract",
                        &path,
                        &format!("Supply {key} for {id}"),
                    );
                }
            }
            if finalize
                && explicit
                && !graph.unresolved(idx)
                && !duplicate
                && owners.len() == 1
                && !self.plan.warnings[before..]
                    .iter()
                    .any(|w| matches!(w.code.as_str(), "undeclared_target" | "conflicting_owners"))
            {
                let root_has_id = doc.contains_key("id");
                let bindings_to_fill = [("producers", "producer"), ("consumers", "consumer")].map(
                    |(plural, singular)| {
                        let at_root = doc.contains_key("contract")
                            && (doc.contains_key(plural) || doc.contains_key(singular));
                        (plural, singular, at_root)
                    },
                );
                let root_has_owner = doc.contains_key("owner")
                    || doc.contains_key("owners")
                    || doc.contains_key("canonical_owner");
                let mut edit = doc.into_mut();
                let table = if edit.contains_key("contract") {
                    edit["contract"].as_table_like_mut()
                } else {
                    Some(edit.as_table_mut() as &mut dyn toml_edit::TableLike)
                };
                if let Some(table) = table {
                    if !root_has_id && !table.contains_key("id") {
                        table.insert("id", toml_edit::value(id.as_str()));
                    }
                    if !root_has_owner
                        && !table.contains_key("owner")
                        && !table.contains_key("owners")
                        && !table.contains_key("canonical_owner")
                    {
                        table.insert("owner", toml_edit::value(owners.first().unwrap()));
                    }
                    for (k, role, at_root) in bindings_to_fill {
                        let names = bindings.names(role);
                        if at_root || names.is_empty() || table.contains_key(role) {
                            continue;
                        }
                        if let Some(item) = table.get_mut(k) {
                            if let Some(array) =
                                item.as_array_mut().filter(|array| array.is_empty())
                            {
                                array.extend(names);
                            }
                        } else {
                            table.insert(
                                k,
                                toml_edit::value(names.into_iter().collect::<toml_edit::Array>()),
                            );
                        }
                    }
                    let output = edit.to_string();
                    parse(&output, &path)?;
                    let dest = match graph.app_prefix.as_deref() {
                        Some("") => path.clone(),
                        Some(p) => format!("{p}/{path}"),
                        None => return Err(invalid("product outside repository")),
                    };
                    let old = self.existing(&dest)?;
                    if old.as_deref() != Some(&text) {
                        return Err(invalid("contract changed during planning"));
                    }
                    self.propose_compact_noop(
                        &dest,
                        ARBITER,
                        Some(&text),
                        output,
                        std::iter::once(path.clone())
                            .chain(bindings.0.iter().map(|b| b.source.clone())),
                    )?;
                }
            }
            let mut item = bindings.report();
            item["id"] = json!(id);
            item["path"] = json!(path);
            self.budget.charge(serialized_len(&item))?;
            contracts.push(item);
            all.0.extend(bindings.0);
        }
        for (id, missing) in &declared.missing {
            if (filter.is_empty() || filter == id)
                && (target.is_empty() || missing.0.iter().any(|b| b.target == target))
            {
                self.plan
                    .issue("missing_contract", id, "Provide the referenced contract");
                all.0.extend(
                    missing
                        .0
                        .iter()
                        .filter(|b| target.is_empty() || b.target == target)
                        .cloned(),
                );
            }
        }
        for (source, location) in &declared.invalid_tables {
            if source.starts_with("product/contracts/") {
                if !graph
                    .document_at(source)
                    .is_some_and(|idx| matched.contains(&idx))
                {
                    continue;
                }
            } else if let Some(id) = location.strip_prefix("contracts.") {
                let idx = graph.contract_index(id);
                if (!target.is_empty() && !idx.is_some_and(|i| matched.contains(&i)))
                    || (!filter.is_empty()
                        && id != filter
                        && (selected.is_none() || idx != selected))
                {
                    continue;
                }
            } else if !target.is_empty()
                && location
                    .strip_prefix("targets.")
                    .is_some_and(|t| t != target)
            {
                continue;
            }
            self.plan.issue(
                "invalid_binding",
                source,
                &format!("Declare {location} as a single table"),
            );
        }
        for (location, malformed) in &declared.malformed {
            for b in &malformed.0 {
                if target.is_empty() || b.target == target {
                    self.plan.issue(
                        "invalid_binding",
                        &b.source,
                        &format!(
                            "Supply a contract reference at targets.{}.{location}",
                            b.target
                        ),
                    );
                    all.0.insert(b.clone());
                }
            }
        }
        if contracts.is_empty() && !ambiguous {
            self.plan.issue(
                "no_contracts",
                "product/contracts",
                "Identify contracts matching this scope",
            );
        }
        if finalize {
            return plan::finish(&mut self.plan);
        }
        let mut report = all.report();
        report["snapshot_id"] = json!(graph.snapshot_id);
        report["contracts"] = json!(contracts);
        report["conflicts"] = plan::warnings(&self.plan);
        report["warnings"] = plan::warnings(&self.plan);
        Ok(report)
    }
}
