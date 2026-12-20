use crate::scan::Sample;
use declarations_domain::{
    declaration::{Declaration, path},
    model::{Finding, Language, Snippet, Sources, Stats},
    uses::{Site, dotted},
};
use std::collections::{BTreeMap, BTreeSet};

pub struct Results<'a> {
    pub stats: &'a mut Stats,
    pub errors: &'a mut Vec<Finding>,
}
pub struct Fallback<'a> {
    pub contract: &'a Sources,
    pub data: &'a BTreeMap<String, BTreeMap<Language, Sources>>,
    pub allow: &'a BTreeMap<String, Sources>,
}
pub struct Entry {
    pub d: Declaration,
    file: String,
    location: String,
}
#[derive(Default)]
struct Table {
    types: BTreeMap<String, Entry>,
    functions: BTreeMap<String, Entry>,
    extensions: BTreeSet<(String, String, String)>,
}
#[derive(Default)]
pub struct Index {
    targets: BTreeMap<String, BTreeMap<Language, Table>>,
}

impl Index {
    pub fn add(&mut self, s: &Snippet, d: &Declaration) {
        let table = self
            .targets
            .entry(s.target.clone())
            .or_default()
            .entry(s.language)
            .or_default();
        let line = if s.language == "typescript" {
            s.line
        } else {
            d.line
        };
        let location = format!("{}:{line} ({})", s.file, s.target);
        if !d.receiver.is_empty() {
            if d.start != 0 {
                return;
            }
            table.extensions.insert((
                d.receiver.clone(),
                d.name.clone(),
                if d.exported {
                    String::new()
                } else {
                    s.file.clone()
                },
            ));
        }
        let entries = if d.kind == "fun" {
            &mut table.functions
        } else {
            &mut table.types
        };
        let key = d.qualified();
        if let Some(old) = entries.get_mut(&key) {
            if old.d.kind == "extension" && d.kind != "extension"
                || s.language == "rust" && old.d.kind == "typealias" && d.kind != "typealias"
            {
                old.location = location;
                old.file = s.file.clone();
                if s.language == "rust" {
                    old.d = d.clone();
                }
            }
            old.d.merge(d);
        } else {
            entries.insert(
                key,
                Entry {
                    d: d.clone(),
                    file: s.file.clone(),
                    location,
                },
            );
        }
    }
    pub fn variants(&mut self) {
        for table in self
            .targets
            .values_mut()
            .flat_map(|langs| langs.values_mut())
        {
            let mut variants = Vec::new();
            let mut ordered = table.types.values().collect::<Vec<_>>();
            ordered.sort_by_key(|e| (&e.file, e.d.line));
            for e in ordered {
                for name in &e.d.cases {
                    let d = Declaration {
                        name: name.clone(),
                        kind: "variant",
                        line: e.d.line,
                        exported: e.d.exported,
                        complete: true,
                        ..Declaration::default()
                    };
                    variants.push(Entry {
                        d,
                        location: e.location.clone(),
                        file: e.file.clone(),
                    });
                }
            }
            for e in variants {
                table.types.entry(e.d.name.clone()).or_insert(e);
            }
        }
    }
}

#[derive(Default)]
pub struct Scope<'a> {
    types: BTreeMap<&'a str, &'a Entry>,
    functions: BTreeMap<&'a str, &'a Entry>,
    tables: Vec<&'a Table>,
    bindings: Sources,
}

impl<'a> Scope<'a> {
    pub fn new(
        index: &'a Index,
        s: &Snippet,
        binds: &[String],
        edges: &BTreeMap<String, Vec<String>>,
    ) -> Self {
        let mut todo = vec![&s.target];
        if s.target == "_cross_target" {
            todo.extend(binds);
        }
        let mut visible = BTreeSet::new();
        while let Some(target) = todo.pop() {
            if visible.insert(target) {
                todo.extend(edges.get(target).into_iter().flatten());
            }
        }
        visible.remove(&s.target);
        let mut out = Self::default();
        for target in std::iter::once(&s.target).chain(visible) {
            let Some(langs) = index.targets.get(target) else {
                continue;
            };
            if s.target != "_cross_target"
                && let Some(producer) = langs.get("rust")
            {
                for e in producer
                    .types
                    .values()
                    .filter(|e| e.file.contains("/presentation/") && e.d.kind != "typealias")
                {
                    let file = e.file.rsplit('/').next().unwrap();
                    let suffix = match (target.as_str(), s.language, file) {
                        (
                            "rust-sdk",
                            "kotlin" | "swift",
                            "records.toml" | "errors.toml" | "exports.toml" | "callbacks.toml",
                        ) => "bindings",
                        ("rust-backend", "typescript", "requests.toml" | "responses.toml") => {
                            "staff wire types"
                        }
                        _ => continue,
                    };
                    let name = if s.language == "kotlin" && e.d.name.ends_with("Error") {
                        format!("{}Exception", e.d.name.strip_suffix("Error").unwrap())
                    } else {
                        e.d.name.clone()
                    };
                    out.bindings
                        .entry(name)
                        .or_insert_with(|| format!("{}:{} ({target} {suffix})", e.file, e.d.line));
                }
            }
            let Some(table) = langs.get(s.language) else {
                continue;
            };
            out.tables.push(table);
            let mut ordered = table.types.iter().collect::<Vec<_>>();
            ordered.sort_by_key(|(_, e)| (&e.file, e.d.line));
            for (name, e) in ordered {
                if e.d.kind == "extension" || target != &s.target && !e.d.exported {
                    continue;
                }
                out.types.entry(name).or_insert(e);
                if name != &e.d.name && !table.types.contains_key(&e.d.name) {
                    out.types.entry(&e.d.name).or_insert(e);
                }
            }
            for (name, e) in &table.functions {
                if target == &s.target || e.d.exported {
                    out.functions.entry(name).or_insert(e);
                }
            }
        }
        out
    }
    pub fn extension(&self, owner: &str, member: &str, file: &str) -> bool {
        self.tables.iter().any(|table| {
            table.extensions.iter().any(|(typ, name, origin)| {
                typ == owner && name == member && (origin.is_empty() || origin == file)
            })
        })
    }
    pub fn lookup(&self, name: &str) -> Option<&'a Declaration> {
        self.types.get(name).map(|entry| &entry.d)
    }
    pub fn scoped(&self, name: &str, mut namespace: &str) -> Option<&'a Declaration> {
        let (root, suffix) = name.split_once('.').unwrap_or((name, ""));
        let mut owner = None;
        while !namespace.is_empty() {
            owner = self.lookup(&format!("{namespace}.{root}"));
            if owner.is_some() {
                break;
            }
            namespace = namespace.rsplit_once('.').map_or("", |(head, _)| head);
        }
        let mut d = owner.or_else(|| self.lookup(root));
        let mut aliases = BTreeSet::new();
        while let Some(alias) = d
            && alias.kind == "typealias"
            && aliases.insert(&alias.name)
            && let Some(base) = alias.bases.first()
            && let Some(original) = self.lookup(base)
        {
            d = Some(original)
        }
        if suffix.is_empty() {
            d
        } else if let Some(owner) = d {
            self.lookup(&format!("{}.{suffix}", owner.qualified()))
        } else {
            self.lookup(name)
        }
    }
    pub fn ancestors(&self, d: &Declaration) -> Vec<&'a Declaration> {
        let mut out = Vec::new();
        let mut visited = BTreeSet::new();
        let mut todo = d
            .bases
            .iter()
            .rev()
            .map(|base| (base, &d.namespace))
            .collect::<Vec<_>>();
        while let Some((name, scope)) = todo.pop() {
            if let Some(base) = self.scoped(name, scope)
                && visited.insert(base.qualified())
            {
                out.push(base);
                todo.extend(base.bases.iter().rev().map(|name| (name, &base.namespace)));
            }
        }
        out
    }
    pub fn resolve(
        &self,
        sample: &Sample<'_>,
        site: &Site,
        fallback: &Fallback<'_>,
        out: &mut Results<'_>,
    ) {
        let t = &sample.tokens;
        let s = t.source;
        let mut name = site.name.clone();
        let mut context = site.context;
        if matches!(s.language, "swift" | "kotlin")
            && matches!(site.context, "type" | "extension" | "typealias")
            && &t[site.at + 1] == "."
        {
            let (full, _) = path(t, site.at);
            if let Some(suffix) = full.strip_prefix(&name).filter(|s| !s.is_empty())
                && let Some(owner) = self.scoped(&name, &sample.namespace(site.at))
                && sample
                    .uses
                    .imports
                    .get(&name)
                    .is_none_or(|p| p.ends_with(&format!(".{}", owner.qualified())))
            {
                name = owner.qualified() + suffix;
                if s.language == "swift"
                    && let Some((head, tail)) = name.rsplit_once('.')
                    && (matches!(tail, "Type" | "Protocol")
                        || self.lookup(head).is_some_and(|d| d.cases.contains(tail)))
                {
                    name = head.to_owned();
                }
            }
        }
        if s.language == "kotlin" && context == "receiver" {
            let member = &t[dotted(t, site.at)];
            if self.tables.first().is_some_and(|table| {
                table.types.values().any(|e| {
                    e.d.name == member
                        && e.d.kind == "class"
                        && e.d.namespace.split('.').any(|n| {
                            n.strip_prefix("Placeholder").is_some_and(|suffix| {
                                !suffix.is_empty()
                                    && name.len() > suffix.len()
                                    && name.ends_with(suffix)
                                    && e.d.bases.contains(n)
                            })
                        })
                })
            }) {
                name = member.into();
                context = "ctor";
            }
        }
        if name.contains("Placeholder") {
            return;
        }
        let mut source = if s.language == "typescript" && context == "typeof" {
            None
        } else {
            self.types
                .get(name.as_str())
                .map(|e| ("template", &e.location))
        };
        let block = site.unbound;
        if block {
            source = None;
        }
        if source.is_none() && !block {
            if matches!(context, "ctor" | "import") {
                source = self
                    .functions
                    .get(name.as_str())
                    .map(|e| ("template", &e.location));
            }
            source = source
                .or_else(|| self.bindings.get(&name).map(|s| ("template", s)))
                .or_else(|| fallback.contract.get(&name).map(|s| ("contract", s)))
                .or_else(|| {
                    fallback
                        .data
                        .get(&s.target)?
                        .get(s.language)?
                        .get(&name)
                        .map(|s| ("data", s))
                })
                .or_else(|| {
                    fallback
                        .allow
                        .get(&s.target)?
                        .get(&name)
                        .map(|s| ("allow", s))
                });
        }
        if let Some((kind, detail)) = source {
            *out.stats
                .accepted
                .entry((s.target.clone(), name, s.language, kind, detail.clone()))
                .or_default() += 1;
        } else {
            out.errors.push(Finding::at(
                s,
                site.offset
                    .map_or_else(|| t.physical(site.at), |pos| s.line_at(pos)),
                "K1",
                &name,
                format!("undeclared type `{name}` ({context})"),
            ));
        }
    }
}
impl Sample<'_> {
    pub fn namespace(&self, i: usize) -> String {
        self.decls
            .iter()
            .rev()
            .find(|d| d.kind != "fun" && d.start < i && i < d.end)
            .map_or_else(String::new, Declaration::qualified)
    }
}
