use super::*;

const FEATURES: &str = "product/features/feature-scope.toml";
const PRODUCT: &str = "product/product.toml";

#[derive(Serialize, Clone, Ord, PartialOrd, Eq, PartialEq)]
struct Binding {
    target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    module: Option<String>,
    role: &'static str,
    source: String,
    provenance: &'static str,
}

#[derive(Default)]
struct Bindings(BTreeSet<Binding>);

impl Bindings {
    fn add(&mut self, target: &str, role: &'static str, source: &str, provenance: &'static str) {
        self.0.insert(Binding {
            target: target.into(),
            module: None,
            role,
            source: source.into(),
            provenance,
        });
    }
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
    fn declarations(&mut self, row: &Toml, source: &str) {
        for (key, role) in [
            ("owner", "owner"),
            ("owners", "owner"),
            ("canonical_owner", "owner"),
            ("producer", "producer"),
            ("producers", "producer"),
            ("produced_by", "producer"),
            ("consumer", "consumer"),
            ("consumers", "consumer"),
            ("consumed_by", "consumer"),
            ("binds", "binding"),
            ("targets", "binding"),
        ] {
            if let Some(value) = row.get(key) {
                for name in string_entries(key, value) {
                    match name {
                        Ok(t) => self.add(t.trim(), role, source, "Declared"),
                        Err(t) => self.add(&t, role, source, "Unresolved"),
                    }
                }
            }
        }
        if let Some(rows) = row.get("bindings") {
            for r in entries(rows) {
                if let Some(t) = r.as_str() {
                    self.add(t, "binding", source, "Declared");
                } else if !field(r, "target").is_empty() {
                    self.add(
                        field(r, "target"),
                        role(field(r, "role")),
                        source,
                        "Declared",
                    );
                } else if let Some(table) = r.as_table() {
                    for (t, v) in table {
                        self.add(
                            t,
                            role(v.as_str().unwrap_or_else(|| field(v, "role"))),
                            source,
                            "Declared",
                        );
                    }
                }
            }
        }
    }
}

fn role(s: &str) -> &'static str {
    match s {
        "producer" | "produces" => "producer",
        "consumer" | "consumes" => "consumer",
        "owner" => "owner",
        _ => "binding",
    }
}

impl ChangePlan {
    fn issue(&mut self, code: &str, path: &str, message: &str) {
        self.warn(code, path, message);
        self.question(code, path, message);
    }
}

impl Compiler {
    fn feature(&mut self, id: &str) -> Result<Bindings> {
        let mut result = Bindings::default();
        if id.is_empty() {
            return Ok(result);
        }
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
        let text = self
            .ctx
            .app
            .as_ref()
            .map(|a| a.read_optional(FEATURES))
            .transpose()?
            .flatten();
        self.budget.charge(text.as_ref().map_or(0, String::len))?;
        let doc = text.as_deref().map(|s| parse(s, FEATURES)).transpose()?;
        let rows: Vec<_> = doc
            .as_ref()
            .and_then(|d| d.get("features"))
            .into_iter()
            .flat_map(entries)
            .filter(|r| field(r, "id") == id)
            .collect();
        if rows.len() != 1 {
            self.plan.issue(
                "feature_scope",
                FEATURES,
                &format!("Provide one feature definition for {id}"),
            );
        }
        for row in rows {
            if field(row, "name").is_empty() {
                self.plan
                    .issue("missing_domain", FEATURES, "Supply a feature name");
            }
            if let Some(owners) = row.get("owners").and_then(Toml::as_table) {
                for (alias, module) in owners {
                    let t = if alias == "backend" {
                        "rust-backend".into()
                    } else {
                        alias.replace('_', "-")
                    };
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

    fn declarations(&mut self) -> Result<BTreeMap<String, Bindings>> {
        let mut result: BTreeMap<String, Bindings> = BTreeMap::new();
        for (root, source) in [
            (Some(&self.ctx.stack), "stack.toml"),
            (Some(&self.ctx.stack), REGISTRY),
            (self.ctx.app.as_ref(), "stack.toml"),
            (self.ctx.app.as_ref(), "hachi.toml"),
            (self.ctx.app.as_ref(), PRODUCT),
        ] {
            let Some(root) = root else { continue };
            let Some(text) = root.read_optional(source)? else {
                continue;
            };
            self.budget.charge(text.len())?;
            let doc = parse(&text, source)?;
            if let Some(contracts) = doc.get("contracts").and_then(Toml::as_table) {
                for (id, row) in contracts {
                    result
                        .entry(id.clone())
                        .or_default()
                        .declarations(row, source);
                }
            }
            if let Some(targets) = doc.get("targets").and_then(Toml::as_table) {
                for (target, row) in targets {
                    for key in ["produces", "consumes"] {
                        if let Some(value) = row.get(key) {
                            for reference in string_entries(key, value).flatten() {
                                let id = self
                                    .graph
                                    .contract_index(reference)
                                    .map(|i| self.graph.graph[i].id.as_str())
                                    .unwrap_or(reference);
                                result.entry(id.into()).or_default().add(
                                    target,
                                    role(key),
                                    source,
                                    "Declared",
                                );
                            }
                        }
                    }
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
        let mut all = self.feature(feature)?;
        let feature_targets: BTreeSet<_> = all.0.iter().map(|b| b.target.clone()).collect();
        let mut declared = self.declarations()?;
        let graph = self.graph.clone();
        let mut contracts = vec![];
        let mut ids = BTreeSet::new();
        let mut duplicates = BTreeSet::new();
        for node in graph
            .graph
            .node_weights()
            .filter(|n| n.kind == Kind::Contract)
        {
            if !ids.insert(&node.id) {
                duplicates.insert(&node.id);
            }
        }
        let app = self
            .ctx
            .app
            .as_ref()
            .ok_or_else(|| invalid("product configuration required"))?;
        let paths = app.list_files("product/contracts", &mut self.budget)?;
        for path in paths.into_iter().filter(|p| is_toml(p)) {
            check_cancelled()?;
            let stem = file_stem_string(&path);
            let Some(idx) = graph.document_at(&path) else {
                if filter.is_empty() || filter == path || filter == stem {
                    self.plan
                        .issue("invalid_contract", &path, "Correct malformed contract TOML");
                }
                continue;
            };
            let id = &graph.graph[idx].id;
            let mut bindings = declared.remove(id).unwrap_or_default();
            if !filter.is_empty()
                && filter != id
                && filter != path
                && filter != stem
                && graph.contract_index(filter) != Some(idx)
            {
                continue;
            }
            let text = self.source(&path)?;
            let doc = parse(&text, &path)?;
            let row = doc.get("contract").unwrap_or(&doc);
            if !feature.is_empty() {
                let refs: Vec<_> = ["feature", "feature_id", "features", "feature_ids"]
                    .iter()
                    .filter_map(|k| row.get(*k))
                    .flat_map(entries)
                    .filter_map(Toml::as_str)
                    .collect();
                if !refs.is_empty() && !refs.contains(&feature) {
                    continue;
                }
            }
            for table in std::iter::once(&doc)
                .chain(doc.get("contract"))
                .chain(doc.get("metadata"))
            {
                bindings.declarations(table, &path);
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
            if duplicates.contains(id) {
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
            for b in std::mem::take(&mut bindings.0) {
                let mut b = b;
                if !graph.active_targets().contains(&b.target) || b.provenance == "Unresolved" {
                    self.plan.issue(
                        "undeclared_target",
                        &path,
                        &format!("Resolve target {}", b.target),
                    );
                    b.provenance = "Unresolved";
                }
                bindings.0.insert(b);
            }
            if (explicit || row.get("consumers").is_some() || row.get("bindings").is_some())
                && bindings.names("consumer").is_empty()
            {
                self.plan
                    .issue("missing_binding", &path, "Identify consuming targets");
            }
            if (explicit && row.get("domain").is_none() && doc.get("domain").is_none())
                || row.get("domain").is_some_and(|v| {
                    v.as_str()
                        .is_some_and(|s| matches!(s.trim(), "" | "?" | "TBD" | "TODO"))
                })
                || doc.as_table().is_some_and(|t| t.is_empty())
            {
                self.plan
                    .issue("missing_domain", &path, "Supply the domain definition");
            }
            if finalize
                && explicit
                && !duplicates.contains(id)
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
                        let missing = table.get(k).is_none_or(|item| {
                            item.as_array().is_some_and(toml_edit::Array::is_empty)
                        });
                        if !names.is_empty() && missing && !table.contains_key(role) {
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
        for (id, missing) in declared {
            if filter.is_empty() || filter == id {
                self.plan
                    .issue("missing_contract", &id, "Provide the referenced contract");
                all.0.extend(missing.0.into_iter().map(|mut b| {
                    b.provenance = "Unresolved";
                    b
                }));
            }
        }
        if contracts.is_empty() {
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
