//! Resolve declarations once against the snapshot's ID and path index. The same
//! evidence drives graph verification and contract previews, including bad entries.
use super::*;
use toml::Value as Toml;

#[derive(Serialize, Clone, Ord, PartialOrd, Eq, PartialEq)]
pub(super) struct Binding {
    pub(super) target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) module: Option<String>,
    pub(super) role: &'static str,
    pub(super) source: String,
    pub(super) provenance: &'static str,
}

#[derive(Default, Clone)]
pub(super) struct Bindings(pub(super) BTreeSet<Binding>);

#[derive(Default)]
pub(super) struct Declarations {
    pub(super) invalid_source: Option<&'static str>,
    pub(super) invalid_tables: BTreeSet<(String, String)>,
    pub(super) resolved: BTreeMap<NodeIndex, Bindings>,
    pub(super) missing: BTreeMap<String, Bindings>,
    pub(super) malformed: BTreeMap<String, Bindings>,
    pub(super) duplicates: BTreeSet<String>,
}

impl Bindings {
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
        });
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

    pub(super) fn declarations(&mut self, doc: &Toml, source: &str) -> Result<()> {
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
                for key in ["produces", "consumes"] {
                    let Some(value) = row.get(key) else { continue };
                    for entry in string_entries(key, value) {
                        let reference = match &entry {
                            Ok(name) => self.arch.contract_ref(name),
                            Err(location) => ContractRef::Malformed(location),
                        };
                        self.bind(reference, source, role(key), Ok(target))?;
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
        // Value erases the distinction between an inline list of bindings
        // and repeated [[bindings]] containers. Check syntax only for lists.
        let syntax = std::cell::LazyCell::new(|| toml_edit::ImDocument::parse(text));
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
            let reference = ContractRef::Resolved(idx);
            self.binding_fields(reference, path, row)?;
            for container in ["targets", "bindings"] {
                let Some(value) = row.get(container) else {
                    continue;
                };
                let inline_list = value.is_array()
                    && syntax.as_ref().is_ok_and(|parsed| {
                        let row = if key.is_empty() {
                            Some(parsed.as_item())
                        } else {
                            parsed.get(key)
                        };
                        row.and_then(|r| r.get(container))
                            .is_some_and(toml_edit::Item::is_array)
                    });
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
        if let Some(value) = row.get("targets") {
            for name in string_entries("targets", value) {
                self.bind(
                    reference,
                    source,
                    "binding",
                    name.as_deref().map_err(String::as_str),
                )?;
            }
        }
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
            if let Some(value) = row.get(key) {
                for name in string_entries(key, value) {
                    self.bind(
                        reference,
                        source,
                        role,
                        name.as_deref().map_err(String::as_str),
                    )?;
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
                self.bind(reference, source, "binding", Ok(t))?;
            } else if row.get("target").is_some() || row.get("role").is_some() {
                let valid = !field(row, "target").is_empty()
                    && row
                        .get("role")
                        .is_none_or(|_| !field(row, "role").is_empty());
                let t = valid.then(|| field(row, "target")).ok_or(location.as_str());
                self.bind(reference, source, role(field(row, "role")), t)?;
            } else if let Some(table) = row.as_table().filter(|t| !t.is_empty()) {
                for (t, v) in table {
                    let label = v.as_str().unwrap_or_else(|| field(v, "role")).trim();
                    let valid = !t.trim().is_empty() && !label.is_empty();
                    let key = format!("{location}.{t}");
                    self.bind(
                        reference,
                        source,
                        role(label),
                        valid.then_some(t.as_str()).ok_or(key.as_str()),
                    )?;
                }
            } else {
                self.bind(reference, source, "binding", Err(&location))?;
            }
        }
        Ok(())
    }

    fn bind(
        &mut self,
        reference: ContractRef<'_>,
        source: &str,
        role: &'static str,
        target: std::result::Result<&str, &str>,
    ) -> Result<()> {
        let name = target.unwrap_or_else(|location| location).trim();
        self.budget
            .charge(name.len() + source.len() + std::mem::size_of::<Binding>())?;
        let owner = target.ok().and_then(|_| self.target(name));
        let bindings = match reference {
            ContractRef::Resolved(i) => {
                if let Some(owner) = owner {
                    if matches!(role, "producer" | "consumer") {
                        self.edge(owner, i, relation(role), Declared)?;
                    }
                } else {
                    self.unresolved(i, source, relation(role), name)?;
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
        bindings.add(
            name,
            role,
            source,
            if owner.is_some() && matches!(reference, ContractRef::Resolved(_)) {
                "Declared"
            } else {
                "Unresolved"
            },
        );
        Ok(())
    }
}
