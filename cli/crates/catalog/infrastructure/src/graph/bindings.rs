//! Resolve declarations once against the snapshot's ID and path index. The same
//! evidence drives graph verification and contract previews, including bad entries.
use super::*;
use shared_serialization_infrastructure::{toml, toml_edit};
use toml::Value as Toml;

#[derive(Serialize, Clone, Ord, PartialOrd, Eq, PartialEq)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub(super) struct Binding {
    pub(super) target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) module: Option<String>,
    pub(super) role: &'static str,
    pub(super) source: String,
    pub(super) provenance: &'static str,
    #[serde(skip)]
    pub(super) invalid_at: Option<String>,
}

#[derive(Default, Clone)]
pub(super) struct Bindings(pub(super) BTreeSet<Binding>);

#[derive(Default)]
pub(super) struct Declarations {
    pub(super) features: BTreeMap<NodeIndex, BTreeSet<String>>,
    pub(super) invalid_source: Option<&'static str>,
    pub(super) invalid_fields: BTreeMap<NodeIndex, Vec<&'static str>>,
    pub(super) invalid_tables: BTreeSet<(String, String)>,
    pub(super) resolved: BTreeMap<NodeIndex, Bindings>,
    pub(super) missing: BTreeMap<String, Bindings>,
    pub(super) malformed: BTreeMap<String, Bindings>,
    pub(super) duplicates: BTreeSet<String>,
}

impl Bindings {
    pub(super) fn names(&self, role: &str) -> BTreeSet<String> {
        self.0
            .iter()
            .filter(|b| b.role == role && b.provenance != "Unresolved")
            .map(|b| b.target.clone())
            .collect()
    }

    pub(super) fn conflicting_owners(&self) -> bool {
        let owners = self.names("owner");
        let producers = self.names("producer");
        owners.len() > 1
            || (owners.is_empty() && producers.len() > 1)
            || (!owners.is_empty() && !producers.is_empty() && owners.is_disjoint(&producers))
    }

    pub(super) fn add(
        &mut self,
        target: &str,
        role: &'static str,
        source: &str,
        provenance: &'static str,
    ) {
        self.0.insert(Binding {
            target: target.into(),
            module: None,
            role,
            source: source.into(),
            provenance,
            invalid_at: None,
        });
    }
}

pub(super) fn unanswered(value: &str) -> bool {
    matches!(value.trim(), "" | "?" | "TBD" | "TODO") || has_fill(value)
}

fn role(s: &str) -> Option<&'static str> {
    match s.trim() {
        "producer" | "produces" => Some("producer"),
        "consumer" | "consumes" => Some("consumer"),
        "owner" => Some("owner"),
        "binding" => Some("binding"),
        _ => None,
    }
}

fn tagged_role(row: &toml::Table) -> Option<&'static str> {
    if row.keys().any(|k| !matches!(k.as_str(), "target" | "role")) {
        return None;
    }
    match row.get("role") {
        Some(value) => role(value.as_str()?),
        None => Some("binding"),
    }
}

fn mapped_role(value: &Toml) -> Option<&'static str> {
    match value {
        Toml::String(label) => role(label),
        Toml::Table(table) if table.len() == 1 => role(table.get("role")?.as_str()?),
        _ => None,
    }
}

fn relation(role: &str) -> Relation {
    match role {
        "producer" => Relation::Produces,
        "consumer" => Relation::Consumes,
        _ => Relation::AppliesTo,
    }
}

#[derive(Clone, Copy)]
enum ContractRef<'a> {
    Resolved(NodeIndex),
    Missing(&'a str),
    Malformed(&'a str),
}

impl ArchGraph {
    fn contract_ref<'a>(&self, name: &'a str) -> ContractRef<'a> {
        self.contract_index(name)
            .map_or(ContractRef::Missing(name), ContractRef::Resolved)
    }
}

impl Builder {
    fn invalid_table(
        &mut self,
        source: &str,
        location: String,
        node: Option<NodeIndex>,
    ) -> Result<()> {
        self.budget.charge(source.len() + location.len())?;
        if let Some(node) = node {
            self.unresolved(node, source, Relation::AppliesTo, &location)?;
        } else {
            self.arch.invalid_contracts = true;
        }
        self.arch
            .declarations
            .invalid_tables
            .insert((source.into(), location));
        Ok(())
    }

    pub(super) fn declarations(&mut self, doc: &Toml, text: &str, source: &str) -> Result<()> {
        let syntax = toml_edit::ImDocument::parse(text)
            .map_err(|_| HachiError::InvalidManifest(format!("invalid TOML in {source}")))?;
        for key in ["contracts", "targets"] {
            if doc.get(key).is_some_and(|item| !item.is_table()) {
                self.invalid_table(source, key.into(), None)?;
            }
        }
        if let Some(rows) = doc.get("contracts").and_then(Toml::as_table) {
            for (name, row) in rows {
                check_cancelled()?;
                if !row.is_table() {
                    self.invalid_table(
                        source,
                        format!("contracts.{name}"),
                        self.arch.contract_index(name),
                    )?;
                    continue;
                }
                let reference = self.arch.contract_ref(name);
                if marked(&syntax["contracts"][name], text)
                    || trailing_marker(&syntax["contracts"], text)
                {
                    self.bind(
                        reference,
                        source,
                        "binding",
                        "",
                        Some(&format!("contracts.{name}")),
                    )?;
                }
                self.binding_table(reference, source, row)?;
                if let ContractRef::Missing(name) = reference
                    && !self.arch.declarations.missing.contains_key(name)
                {
                    self.arch.invalid_contracts = true;
                    self.budget.charge(name.len())?;
                    self.arch
                        .declarations
                        .missing
                        .entry(name.to_owned())
                        .or_default();
                }
            }
        }
        if let Some(rows) = doc.get("targets").and_then(Toml::as_table) {
            for (target, row) in rows {
                check_cancelled()?;
                // Product scope metadata shares this namespace with target declarations.
                if row.is_array() && matches!(target.as_str(), "active" | "exemptions") {
                    continue;
                }
                let owner = self.target(target);
                if owner.is_none() && self.arch.registered_targets.contains(target) {
                    continue;
                }
                if !row.is_table() {
                    self.invalid_table(source, format!("targets.{target}"), owner)?;
                    continue;
                }
                for (key, role) in [("produces", "producer"), ("consumes", "consumer")] {
                    let Some(value) = row.get(key) else { continue };
                    let declaration = &syntax["targets"][target];
                    let list = &declaration[key];
                    let pending = trailing_marker(&syntax["targets"], text)
                        || trailing_marker(declaration, text)
                        || list_marker(list, text);
                    if pending && value.as_array().is_some_and(Vec::is_empty) {
                        self.bind(ContractRef::Malformed(key), source, role, target, None)?;
                    }
                    for (i, entry) in string_entries(key, value).enumerate() {
                        let reference = match &entry {
                            Ok(name) => self.arch.contract_ref(name),
                            Err(location) => ContractRef::Malformed(location),
                        };
                        let decision = pending || marked(list.get(i).unwrap_or(list), text);
                        self.bind(reference, source, role, target, decision.then_some(key))?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn contract(
        &mut self,
        idx: NodeIndex,
        path: &str,
        doc: &Toml,
        text: &str,
    ) -> Result<()> {
        let contract = doc.get("contract").unwrap_or(doc);
        for key in ["feature", "feature_id", "features", "feature_ids"] {
            for id in contract
                .get(key)
                .into_iter()
                .flat_map(entries)
                .filter_map(Toml::as_str)
            {
                self.budget.charge(id.len())?;
                self.arch
                    .declarations
                    .features
                    .entry(idx)
                    .or_default()
                    .insert(id.to_owned());
            }
        }
        // Inspect the original spans before accepting answers. TOML values
        // alone lose both decision comments and the form of binding lists.
        let syntax = toml_edit::ImDocument::parse(text)
            .map_err(|_| HachiError::InvalidManifest(format!("invalid TOML in {path}")))?;
        for (key, row) in [
            ("", Some(doc)),
            ("contract", doc.get("contract")),
            ("metadata", doc.get("metadata")),
        ] {
            let Some(row) = row else { continue };
            if !row.is_table() {
                self.invalid_table(path, key.into(), Some(idx))?;
                continue;
            }
            let source_row = if key.is_empty() {
                syntax.as_item()
            } else {
                &syntax[key]
            };
            // A single unresolved edge blocks the contract even for a
            // pending decision outside the typed identity/selector fields.
            let pending = source_row.as_table_like().and_then(|table| {
                table
                    .iter()
                    .find_map(|(field, item)| marked(item, text).then_some(field))
            });
            if let Some(field) = pending {
                self.unresolved(idx, path, Relation::AppliesTo, field)?;
            }
            for field in [
                "id",
                "domain",
                "feature",
                "feature_id",
                "features",
                "feature_ids",
            ] {
                let Some(value) = row.get(field) else {
                    continue;
                };
                // Product module maps use a separate [feature_ids] index.
                if field == "feature_ids"
                    && key.is_empty()
                    && doc.get("feature_modules").is_some()
                    && value.is_table()
                {
                    continue;
                }
                let answered = |v: &Toml| {
                    v.as_str().is_some_and(|s| {
                        !unanswered(s)
                            && (matches!(field, "domain" | "id")
                                || s.trim() == s
                                    && self
                                        .arch
                                        .feature_ids
                                        .as_ref()
                                        .is_none_or(|ids| ids.contains_key(s)))
                    })
                };
                let valid = if matches!(field, "features" | "feature_ids") {
                    value
                        .as_array()
                        .is_some_and(|ids| !ids.is_empty() && ids.iter().all(answered))
                } else {
                    answered(value)
                };
                if !valid || source_row.get(field).is_some_and(|v| marked(v, text)) {
                    if pending.is_none() {
                        self.unresolved(idx, path, Relation::AppliesTo, field)?;
                    }
                    self.arch
                        .declarations
                        .invalid_fields
                        .entry(idx)
                        .or_default()
                        .push(field);
                }
            }
            let reference = ContractRef::Resolved(idx);
            self.binding_fields(reference, path, row)?;
            for container in ["targets", "bindings"] {
                let Some(value) = row.get(container) else {
                    continue;
                };
                let inline_list = value.is_array()
                    && source_row
                        .get(container)
                        .is_some_and(toml_edit::Item::is_array);
                if !value.is_table() && !inline_list {
                    let location = if key.is_empty() {
                        container.into()
                    } else {
                        format!("{key}.{container}")
                    };
                    self.invalid_table(path, location, Some(idx))?;
                    continue;
                }
                self.binding_rows(reference, path, container, value)?;
            }
        }
        Ok(())
    }

    fn binding_table(
        &mut self,
        reference: ContractRef<'_>,
        source: &str,
        row: &Toml,
    ) -> Result<()> {
        self.binding_fields(reference, source, row)?;
        self.binding_field(reference, source, row, "targets", "binding")?;
        if let Some(rows) = row.get("bindings") {
            self.binding_rows(reference, source, "bindings", rows)?;
        }
        Ok(())
    }

    fn binding_fields(
        &mut self,
        reference: ContractRef<'_>,
        source: &str,
        row: &Toml,
    ) -> Result<()> {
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
        ] {
            self.binding_field(reference, source, row, key, role)?;
        }
        Ok(())
    }

    fn binding_field(
        &mut self,
        reference: ContractRef<'_>,
        source: &str,
        row: &Toml,
        key: &str,
        role: &'static str,
    ) -> Result<()> {
        if let Some(value) = row.get(key) {
            for name in string_entries(key, value) {
                match name {
                    Ok(t) => self.bind(reference, source, role, t, None)?,
                    Err(loc) => self.bind(reference, source, role, "", Some(&loc))?,
                }
            }
        }
        Ok(())
    }

    fn binding_rows(
        &mut self,
        reference: ContractRef<'_>,
        source: &str,
        container: &str,
        rows: &Toml,
    ) -> Result<()> {
        for (i, row) in entries(rows).iter().enumerate() {
            let location = if rows.is_array() {
                format!("{container}[{i}]")
            } else {
                container.into()
            };
            if let Some(t) = row.as_str().filter(|t| !t.trim().is_empty()) {
                self.bind(reference, source, "binding", t, None)?;
            } else if let Some(table) = row.as_table().filter(|t| !t.is_empty()) {
                if table.contains_key("target") || table.contains_key("role") {
                    // A tagged row and a target-to-role map are distinct forms.
                    let target = field(row, "target");
                    if let Some(label) = tagged_role(table)
                        && !target.is_empty()
                    {
                        self.bind(reference, source, label, target, None)?;
                    } else {
                        self.bind(reference, source, "binding", target, Some(&location))?;
                    }
                    continue;
                }
                for (t, v) in table {
                    if let Some(label) = mapped_role(v)
                        && !t.trim().is_empty()
                    {
                        self.bind(reference, source, label, t, None)?;
                    } else {
                        self.bind(
                            reference,
                            source,
                            "binding",
                            t,
                            Some(&format!("{location}.{t}")),
                        )?;
                    }
                }
            } else {
                self.bind(reference, source, "binding", "", Some(&location))?;
            }
        }
        Ok(())
    }

    fn bind(
        &mut self,
        reference: ContractRef<'_>,
        source: &str,
        role: &'static str,
        target: &str,
        invalid_at: Option<&str>,
    ) -> Result<()> {
        let name = target.trim();
        let diagnostic = invalid_at.unwrap_or(name);
        self.budget.charge(
            name.len()
                + invalid_at.map_or(0, str::len)
                + source.len()
                + std::mem::size_of::<Binding>(),
        )?;
        let owner = self.target(name).filter(|_| invalid_at.is_none());
        let bindings = match reference {
            ContractRef::Resolved(i) => {
                if let Some(owner) = owner {
                    if matches!(role, "producer" | "consumer") {
                        self.edge(owner, i, relation(role), Declared)?;
                    }
                } else {
                    self.unresolved(i, source, relation(role), diagnostic)?;
                }
                self.arch.declarations.resolved.entry(i).or_default()
            }
            ContractRef::Missing(key) | ContractRef::Malformed(key) => {
                if let Some(owner) = owner {
                    self.unresolved(owner, name, relation(role), key)?;
                } else {
                    self.arch.invalid_contracts = true;
                }
                self.budget.charge(key.len())?;
                let map = if matches!(reference, ContractRef::Missing(_)) {
                    &mut self.arch.declarations.missing
                } else {
                    &mut self.arch.declarations.malformed
                };
                map.entry(key.to_owned()).or_default()
            }
        };
        bindings.0.insert(Binding {
            target: name.into(),
            module: None,
            role,
            source: source.into(),
            provenance: if owner.is_some() && matches!(reference, ContractRef::Resolved(_)) {
                "Declared"
            } else {
                "Unresolved"
            },
            invalid_at: invalid_at.map(str::to_owned),
        });
        Ok(())
    }
}
