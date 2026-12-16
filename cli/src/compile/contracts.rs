use super::super::bindings::{Binding, Bindings};
use super::*;
use toml_edit::Item;

pub(super) const FEATURES: &str = "product/features/feature-scope.toml";
pub(super) const PRODUCT: &str = "product/product.toml";

pub(super) fn owner_target(alias: &str) -> String {
    if alias == "backend" {
        "rust-backend".into()
    } else {
        alias.replace('_', "-")
    }
}

fn has_fill(value: &str) -> bool {
    value.split('[').skip(1).any(|part| {
        part.split_once(']')
            .is_some_and(|(marker, _)| marker.trim().eq_ignore_ascii_case("fill"))
    })
}

fn unanswered(value: &str) -> bool {
    matches!(value.trim(), "" | "?" | "TBD" | "TODO") || has_fill(value)
}

fn table_marker(item: &Item) -> bool {
    item.as_table()
        .and_then(|table| table.decor().suffix())
        .and_then(toml_edit::RawString::as_str)
        .is_some_and(has_fill)
}

impl Bindings {
    fn names(&self, role: &str) -> BTreeSet<String> {
        self.0
            .iter()
            .filter(|b| b.role == role && b.provenance != "Unresolved")
            .map(|b| b.target.clone())
            .collect()
    }
    fn report(&self) -> Value {
        json!({"owners":self.names("owner"),"producers":self.names("producer"),"consumers":self.names("consumer"),"bindings":self.0})
    }
}

impl Compiler {
    fn feature(&mut self, id: &str) -> Result<Bindings> {
        let mut result = Bindings::default();
        if id.is_empty() {
            return Ok(result);
        }
        if unanswered(id) {
            self.plan
                .issue("feature_scope", FEATURES, "Supply a feature ID");
            return Ok(result);
        }
        // Preserve trailing comments on numeric, boolean and array answers.
        let doc = self
            .optional_source(FEATURES)?
            .unwrap_or_default()
            .parse::<toml_edit::DocumentMut>()
            .map_err(|_| HachiError::InvalidManifest(format!("invalid TOML in {FEATURES}")))?;
        let modules: Vec<_> = self
            .graph
            .scope
            .modules
            .iter()
            .filter(|m| m.features.iter().any(|f| f == id))
            .collect();
        let mut targets = BTreeSet::new();
        for m in &modules {
            targets.insert(m.target.as_str());
            result.add(&m.target, "binding", PRODUCT, "Declared");
        }
        let rows: Vec<_> = doc
            .get("features")
            .into_iter()
            // A single table, an array of tables and an inline array all retain their decor.
            .flat_map(|item| std::iter::once(item).chain((0..).map_while(|i| item.get(i))))
            .filter(|r| r.get("id").and_then(Item::as_str).map(str::trim) == Some(id))
            .collect();
        if rows.len() != 1 {
            self.plan.issue(
                "feature_scope",
                FEATURES,
                &format!("Provide one feature definition for {id}"),
            );
        }
        for row in rows {
            if table_marker(row) {
                self.plan.issue(
                    "feature_scope",
                    FEATURES,
                    &format!("Complete the definition of {id}"),
                );
            }
            let Some(row) = row.as_table_like() else {
                continue;
            };
            let missing_name =
                unanswered(row.get("name").and_then(Item::as_str).unwrap_or_default());
            if missing_name {
                self.plan
                    .issue("missing_domain", FEATURES, "Supply a feature name");
            }
            for (key, value) in row.iter() {
                if !(key == "name" && missing_name)
                    && (table_marker(value)
                        || value.as_str().is_some_and(has_fill)
                        || has_fill(&value.to_string()))
                {
                    self.plan
                        .issue("feature_scope", FEATURES, &format!("Supply {key} for {id}"));
                }
            }
            if let Some(owners) = row.get("owners").and_then(Item::as_table_like) {
                for (alias, module) in owners.iter() {
                    let t = owner_target(alias);
                    if module.as_str() == Some("none") && !targets.contains(t.as_str()) {
                        continue;
                    }
                    if !modules
                        .iter()
                        .any(|m| m.target == t && Some(m.name.as_str()) == module.as_str())
                    {
                        self.plan.issue(
                            "missing_binding",
                            FEATURES,
                            &format!("Identify the active {t} module for {id}"),
                        );
                        result.add(&t, "owner", FEATURES, "Unresolved");
                    } else {
                        result.0.insert(Binding {
                            target: t,
                            role: "owner",
                            source: FEATURES.into(),
                            module: module.as_str().map(str::to_owned),
                            provenance: "Declared",
                        });
                    }
                }
            }
            for t in &targets {
                if !result.names("owner").contains(*t) {
                    self.plan.issue(
                        "missing_owner",
                        FEATURES,
                        &format!("Choose the {t} owner of {id}"),
                    );
                }
            }
        }
        Ok(result)
    }

    pub(super) fn contracts(mut self, args: &Args, finalize: bool) -> Result<Value> {
        let (feature, target, filter) = (
            arg(args, "feature"),
            arg(args, "target"),
            arg(args, "contract"),
        );
        if let Some(source) = self.graph.declarations.invalid_source {
            return Err(HachiError::InvalidManifest(format!(
                "invalid TOML in {source}"
            )));
        }
        let mut all = self.feature(feature)?;
        let feature_targets: BTreeSet<_> = all.0.iter().map(|b| b.target.clone()).collect();
        let graph = self.graph.clone();
        let mut contracts = vec![];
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
            let doc = parse(&text, &path)?;
            let row = doc.get("contract").unwrap_or(&doc);
            let refs: Vec<_> = ["feature", "feature_id", "features", "feature_ids"]
                .iter()
                .filter_map(|k| row.get(*k))
                .flat_map(entries)
                .filter_map(Toml::as_str)
                .collect();
            let missing_feature = refs.iter().any(|reference| unanswered(reference));
            if !feature.is_empty()
                && !refs.is_empty()
                && !missing_feature
                && !refs.contains(&feature)
            {
                continue;
            }
            let mut inferred = None;
            for edge in graph.graph.edges_directed(idx, petgraph::Incoming) {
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
            if owners.len() > 1
                || (!owners.is_empty() && owners.is_disjoint(&bindings.names("producer")))
            {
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
                if b.provenance == "Unresolved" {
                    self.plan.issue(
                        "undeclared_target",
                        &b.source,
                        &format!("Resolve target {}", b.target),
                    );
                }
            }
            if (explicit || row.get("consumers").is_some() || row.get("bindings").is_some())
                && bindings.names("consumer").is_empty()
            {
                self.plan
                    .issue("missing_binding", &path, "Identify consuming targets");
            }
            if missing_feature {
                self.plan
                    .issue("feature_scope", &path, "Supply the feature reference");
            }
            let domain = row.get("domain").or_else(|| doc.get("domain"));
            if (explicit && domain.is_none())
                || domain.and_then(Toml::as_str).is_some_and(unanswered)
                || doc.as_table().is_some_and(|t| t.is_empty())
            {
                self.plan
                    .issue("missing_domain", &path, "Supply the domain definition");
            }
            if finalize
                && explicit
                && !duplicate
                && owners.len() == 1
                && !self.plan.warnings[before..].iter().any(|w| {
                    matches!(
                        w["code"].as_str(),
                        Some("undeclared_target" | "conflicting_owners")
                    )
                })
            {
                let mut edit = text
                    .parse::<toml_edit::DocumentMut>()
                    .map_err(|_| invalid("cannot edit contract"))?;
                let table = if edit.contains_key("contract") {
                    edit["contract"].as_table_like_mut()
                } else {
                    Some(edit.as_table_mut() as &mut dyn toml_edit::TableLike)
                };
                if let Some(table) = table {
                    for (k, v) in [("id", id.as_str()), ("owner", owners.first().unwrap())] {
                        if !table.contains_key(k) {
                            table.insert(k, toml_edit::value(v));
                        }
                    }
                    for (k, role) in [("producers", "producer"), ("consumers", "consumer")] {
                        let names = bindings.names(role);
                        if names.is_empty() || table.contains_key(role) {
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
                    self.propose(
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
            self.budget.charge(item.to_string().len())?;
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
            if !target.is_empty()
                && location
                    .strip_prefix("targets.")
                    .is_some_and(|t| t != target)
                || !filter.is_empty()
                    && location.strip_prefix("contracts.").is_some_and(|id| {
                        id != filter && (selected.is_none() || graph.contract_index(id) != selected)
                    })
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
            return self.plan.finish();
        }
        let mut report = all.report();
        report["snapshot_id"] = json!(graph.snapshot_id);
        report["contracts"] = json!(contracts);
        report["conflicts"] = json!(self.plan.warnings);
        report["warnings"] = json!(self.plan.warnings);
        Ok(report)
    }
}
