//! Resolve references in their declaring module. A method is implemented only
//! if every possible provider supplies a callable member.
use super::{index::Results, scan::Sample};
use declarations_domain::{
    model::{Corpus, Finding, Member},
    typescript::{self, Module, Symbol, Value},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
struct Binding<'a> {
    file: usize,
    at: usize,
    symbol: Option<&'a Symbol>,
    value: &'a Value,
}
impl<'a> Binding<'a> {
    fn symbol(file: usize, s: &'a Symbol) -> Self {
        Self {
            file,
            at: s.at,
            symbol: Some(s),
            value: &s.value,
        }
    }
    fn field(self, value: &'a Value) -> Self {
        Self {
            symbol: None,
            value,
            ..self
        }
    }
}

pub struct Graph<'a> {
    samples: &'a [Sample<'a>],
    modules: BTreeMap<usize, Module>,
    providers: BTreeMap<&'a str, Vec<usize>>,
    by_stem: BTreeMap<&'a str, Vec<usize>>,
    by_export: BTreeMap<String, Vec<usize>>,
    by_name: BTreeMap<String, Vec<usize>>,
}

fn stem(path: &str) -> &str {
    let leaf = path.rsplit('/').next().unwrap_or(path);
    leaf.rsplit_once('.').map_or(leaf, |(base, _)| base)
}

impl<'a> Graph<'a> {
    pub fn new(samples: &'a [Sample<'a>], corpus: &Corpus) -> Self {
        let mut graph = Self {
            samples,
            modules: BTreeMap::new(),
            providers: BTreeMap::new(),
            by_stem: BTreeMap::new(),
            by_export: BTreeMap::new(),
            by_name: BTreeMap::new(),
        };
        for (i, sample) in samples
            .iter()
            .enumerate()
            .filter(|(_, s)| s.tokens.lang == "typescript")
        {
            let source = sample.tokens.source;
            let module = typescript::parse(&sample.tokens);
            if source.template() {
                if source.module {
                    graph.by_stem.entry(stem(&source.file)).or_default().push(i);
                }
                for name in module.exports.keys() {
                    graph.by_export.entry(name.clone()).or_default().push(i);
                }
                // A provider is queried at position zero. Keep overload selection
                // in Module::lookup and visit each candidate file only once.
                for sym in &module.symbols {
                    if sym.scope.contains(&0) {
                        let files = graph.by_name.entry(sym.name.clone()).or_default();
                        if files.last() != Some(&i) {
                            files.push(i);
                        }
                    }
                }
            }
            graph.modules.insert(i, module);
            graph.providers.entry(&source.target).or_insert_with(|| {
                let mut work = vec![&source.target];
                let mut deps = BTreeSet::new();
                while let Some(target) = work.pop() {
                    if deps.insert(target) {
                        work.extend(corpus.edges.get(target).into_iter().flatten())
                    }
                }
                samples
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| {
                        s.tokens.lang == "typescript"
                            && s.tokens.source.template()
                            && deps.contains(&s.tokens.source.target)
                    })
                    .map(|(idx, _)| idx)
                    .collect()
            });
        }
        graph
    }

    // Both lists are in sample order, so narrowing a search preserves the
    // original precedence of providers visible to this target.
    fn visible<'g>(
        &'g self,
        owner: usize,
        files: Option<&'g Vec<usize>>,
    ) -> impl Iterator<Item = usize> + 'g {
        let target = self.samples[owner].tokens.source.target.as_str();
        let providers = &self.providers[target];
        files
            .into_iter()
            .flatten()
            .copied()
            .filter(|i| providers.binary_search(i).is_ok())
    }

    fn matched(&self, owner: usize, path: &str) -> Option<&Vec<usize>> {
        let files = self.by_stem.get(stem(path))?;
        self.visible(owner, Some(files)).next().map(|_| files)
    }

    fn imported(
        &self,
        id: usize,
        path: &str,
        key: &[String],
        runtime: bool,
        depth: usize,
    ) -> Vec<Binding<'_>> {
        if key.is_empty() || depth > 32 {
            return vec![];
        }
        let mut values = Vec::new();
        let mut seen = BTreeSet::new();
        let mut work = vec![(id, path, key.to_vec())];
        while let Some((owner, path, key)) = work.pop() {
            if key.is_empty() {
                values.push(Binding {
                    file: owner,
                    at: 0,
                    symbol: None,
                    value: &Value::Data,
                });
                continue;
            }
            // A visible named module shadows the fallback even when it does
            // not export the requested name.
            let targets = self
                .matched(owner, path)
                .or_else(|| self.by_export.get(&key[0]));
            for i in self.visible(owner, targets) {
                if i == owner {
                    continue;
                }
                let provider = &self.modules[&i];
                let Some(link) = provider.exports.get(&key[0]) else {
                    continue;
                };
                if !seen.insert((i, key[0].clone())) {
                    continue;
                }
                if runtime && link.typed {
                    return vec![];
                }
                let mut parts = Vec::new();
                if link.name != "*" {
                    parts.push(link.name.clone());
                }
                parts.extend_from_slice(&key[1..]);
                if !link.module.is_empty() {
                    work.push((i, &link.module, parts));
                    continue;
                }
                if let Some(remote) = provider.imports.get(&link.name) {
                    if runtime && remote.typed {
                        return vec![];
                    }
                    if remote.name == "*" {
                        parts.remove(0);
                    } else {
                        parts[0] = remote.name.clone();
                    }
                    work.push((i, &remote.module, parts));
                    continue;
                }
                if parts.is_empty() {
                    continue;
                }
                let mut found = Vec::new();
                for sym in provider.lookup(&parts[0], 0) {
                    if runtime && !sym.runtime() {
                        continue;
                    }
                    found.extend(self.members(
                        Binding::symbol(i, sym),
                        &parts[1..],
                        runtime,
                        depth + 1,
                    ));
                }
                if runtime
                    && found.is_empty()
                    && (parts.len() == 1
                        || provider.lookup(&parts[0], 0).iter().any(|s| {
                            s.kind == "class"
                                || s.kind == "namespace"
                                    && provider.symbols.iter().any(|m| m.key == parts)
                        }))
                {
                    return vec![];
                }
                values.extend(found);
            }
        }
        values
    }
    fn lookup(
        &self,
        id: usize,
        at: usize,
        key: &[String],
        runtime: bool,
        depth: usize,
    ) -> Vec<Binding<'_>> {
        if key.is_empty() || depth > 32 {
            return vec![];
        }
        let module = &self.modules[&id];
        let mut local = module.lookup(&key[0], at);
        if local.is_empty()
            && let Some(link) = module.imports.get(&key[0])
        {
            if runtime && link.typed {
                return vec![];
            }
            let mut name = Vec::new();
            if link.name != "*" {
                name.push(link.name.clone());
            }
            name.extend_from_slice(&key[1..]);
            return self.imported(id, &link.module, &name, runtime, depth + 1);
        }
        let mut found = Vec::new();
        if local.is_empty() {
            for i in self.visible(id, self.by_name.get(&key[0])) {
                if i == id {
                    continue;
                }
                for sym in self.modules[&i].lookup(&key[0], 0) {
                    if runtime && !sym.runtime() {
                        continue;
                    }
                    found.extend(self.members(
                        Binding::symbol(i, sym),
                        &key[1..],
                        runtime,
                        depth + 1,
                    ));
                }
            }
        } else {
            if runtime {
                local.retain(|s| s.runtime());
            }
            for sym in local {
                if sym.kind == "namespace" && sym.body.contains(&at) && key.len() > 1 {
                    let mut full = sym.key.clone();
                    full.extend_from_slice(&key[1..]);
                    found.extend(
                        module
                            .symbols
                            .iter()
                            .filter(|s| {
                                s.key == full && s.scope.contains(&at) && (!runtime || s.runtime())
                            })
                            .map(|s| Binding::symbol(id, s)),
                    );
                }
                found.extend(self.members(Binding::symbol(id, sym), &key[1..], runtime, depth + 1));
            }
        }
        found
    }
    fn members<'g>(
        &'g self,
        b: Binding<'g>,
        suffix: &[String],
        runtime: bool,
        depth: usize,
    ) -> Vec<Binding<'g>> {
        if depth > 32 {
            return vec![];
        }
        if suffix.is_empty() {
            return vec![b];
        }
        let (first, rest) = suffix.split_first().unwrap();
        let module = &self.modules[&b.file];
        if let Some(s) = b.symbol {
            if s.kind == "namespace" {
                if s.key.len() > 1 && s.key.last() == Some(first) && s.name == s.key[0] {
                    return self.members(b, rest, runtime, depth + 1);
                }
                let mut key = s.key.clone();
                key.push(first.clone());
                return module
                    .symbols
                    .iter()
                    .filter(|m| m.key == key && m.published && (!runtime || m.runtime()))
                    .flat_map(|m| {
                        self.members(Binding::symbol(b.file, m), rest, runtime, depth + 1)
                    })
                    .collect();
            }
            if s.kind == "class" && first == "prototype" && rest.is_empty() {
                return vec![b];
            }
            if let Some(value) = s.statics.get(first) {
                return self.members(b.field(value), rest, runtime, depth + 1);
            }
            if let Some(parent) = &s.parent {
                return self
                    .lookup(b.file, b.at, parent, runtime, depth + 1)
                    .into_iter()
                    .flat_map(|base| self.members(base, suffix, runtime, depth + 1))
                    .collect();
            }
        }
        match b.value {
            Value::Object(entries) => entries.get(first).map_or_else(Vec::new, |v| {
                self.members(b.field(v), rest, runtime, depth + 1)
            }),
            Value::Ref(key, typed) => {
                let mut path = key.clone();
                path.extend_from_slice(suffix);
                self.lookup(b.file, b.at, &path, runtime && !*typed, depth + 1)
            }
            Value::Rest(source, removed) if !removed.contains(first) => self
                .dereference(b.field(source), runtime, depth + 1)
                .into_iter()
                .filter(|item| {
                    item.symbol
                        .is_none_or(|s| s.kind != "class" || s.enumerable.contains(first))
                })
                .flat_map(|item| self.members(item, suffix, runtime, depth + 1))
                .collect(),
            Value::Class(at) if b.symbol.is_none_or(|s| s.kind != "class") => module
                .symbols
                .iter()
                .find(|s| s.at == *at && s.kind == "class")
                .map_or_else(Vec::new, |s| {
                    self.members(Binding::symbol(b.file, s), suffix, runtime, depth + 1)
                }),
            _ => vec![],
        }
    }
    fn dereference<'g>(&'g self, b: Binding<'g>, runtime: bool, depth: usize) -> Vec<Binding<'g>> {
        if depth > 32 {
            return vec![];
        }
        match b.value {
            Value::Ref(key, typed) => self
                .lookup(b.file, b.at, key, runtime && !*typed, depth + 1)
                .into_iter()
                .flat_map(|v| self.dereference(v, runtime, depth + 1))
                .collect(),
            Value::Class(at) => self.modules[&b.file]
                .symbols
                .iter()
                .filter(|s| s.kind == "class" && s.at == *at)
                .map(|s| Binding::symbol(b.file, s))
                .collect(),
            _ => vec![b],
        }
    }
    fn callable(&self, b: Binding<'_>, depth: usize) -> bool {
        if depth > 32 {
            return false;
        }
        match b.value {
            Value::Callable => true,
            Value::Annotated(value, annotation) => {
                if let Value::Ref(path, typed) = value.as_ref()
                    && self.lookup(b.file, b.at, path, !*typed, 0).is_empty()
                    && !self.modules[&b.file].imports.contains_key(&path[0])
                    && self.modules[&b.file].lookup(&path[0], b.at).is_empty()
                    && !matches!(path[0].as_str(), "undefined" | "Infinity" | "NaN")
                {
                    return self.callable(b.field(annotation), depth + 1);
                }
                self.callable(b.field(value), depth + 1)
            }
            Value::Ref(key, typed) => {
                let found = self.lookup(b.file, b.at, key, !*typed, depth + 1);
                !found.is_empty() && found.into_iter().all(|item| self.callable(item, depth + 1))
            }
            _ => b.symbol.is_some_and(|s| {
                s.kind == "interface"
                    && s.bases.iter().any(|key| {
                        let refs = self.lookup(b.file, b.at, key, false, depth + 1);
                        !refs.is_empty()
                            && refs.into_iter().all(|item| self.callable(item, depth + 1))
                    })
            }),
        }
    }
    fn inherited(&self, id: usize, child: &Symbol) -> BTreeSet<Member> {
        let mut work = vec![(id, child, BTreeMap::<String, bool>::new(), BTreeSet::new())];
        let mut common: Option<BTreeSet<Member>> = None;
        while let Some((file, sym, mut inherited, mut seen)) = work.pop() {
            seen.insert((file, sym.at));
            for (name, value) in &sym.members {
                if sym.optional.contains(name) {
                    continue;
                }
                inherited
                    .entry(name.clone())
                    .or_insert_with(|| self.callable(Binding::symbol(file, sym).field(value), 0));
            }
            let mut branch = false;
            if let Some(key) = &sym.parent {
                for b in self
                    .lookup(file, sym.at, key, true, 0)
                    .into_iter()
                    .flat_map(|b| self.dereference(b, true, 0))
                {
                    if let Some(parent) = b.symbol
                        && parent.kind == "class"
                        && !seen.contains(&(b.file, parent.at))
                    {
                        work.push((b.file, parent, inherited.clone(), seen.clone()));
                        branch = true;
                    }
                }
            }
            if !branch {
                let mut members = BTreeSet::new();
                for (name, method) in inherited {
                    if method {
                        members.insert((name.clone(), "method"));
                    }
                    members.insert((name, "property"));
                }
                if let Some(items) = &mut common {
                    items.retain(|m| members.contains(m))
                } else {
                    common = Some(members)
                }
            }
        }
        common.unwrap_or_default()
    }
    pub fn check(&self, id: usize, structured: Option<&BTreeSet<Member>>, out: &mut Results<'_>) {
        let t = &self.samples[id].tokens;
        let s = t.source;
        if s.excerpt {
            return;
        }
        let module = &self.modules[&id];
        for class in module
            .symbols
            .iter()
            .filter(|sym| sym.kind == "class" && !sym.abstract_type && !sym.bases.is_empty())
        {
            let mut provided = self.inherited(id, class);
            if let Some(members) = structured {
                provided.extend(members.iter().cloned());
            }
            let mut work = vec![(id, class)];
            let mut seen = BTreeSet::new();
            while let Some((file, d)) = work.pop() {
                if !seen.insert((file, d.at)) {
                    continue;
                }
                for base in &d.bases {
                    for b in self.lookup(file, d.at, base, false, 0) {
                        if let Some(parent) = b.symbol {
                            work.push((b.file, parent));
                        }
                    }
                }
                if d.kind != "interface" {
                    continue;
                }
                let mut required = BTreeSet::new();
                for (name, value) in &d.members {
                    if d.optional.contains(name) {
                        continue;
                    }
                    let kind = if self.callable(Binding::symbol(file, d).field(value), 0) {
                        "method"
                    } else {
                        "property"
                    };
                    required.insert((name.clone(), kind));
                }
                if required.is_empty() || self.samples[file].tokens.source.excerpt {
                    out.stats.k2_skipped += 1;
                    continue;
                }
                out.stats.k2_checked += 1;
                let name = if class.name == "<anonymous class>" {
                    class.name.clone()
                } else {
                    class.qualified()
                };
                let context = format!("{name} conforms to {}", d.qualified());
                let mut missing = required.difference(&provided).peekable();
                if !class.has_members && missing.peek().is_some() {
                    out.errors.push(Finding::at(
                        s,
                        t.physical(class.at),
                        "K2",
                        &name,
                        format!("{context} but declares none of its required members"),
                    ));
                } else {
                    for (member, kind) in missing {
                        out.errors.push(Finding::at(
                            s,
                            t.physical(class.at),
                            "K2",
                            member,
                            format!("{context} does not implement {kind} `{member}`"),
                        ));
                    }
                }
            }
        }
    }
}

mod references;

impl Graph<'_> {
    pub(crate) fn publish(&self, index: &mut crate::index::Index) {
        for (&id, module) in &self.modules {
            let s = self.samples[id].tokens.source;
            if !s.template() {
                continue;
            }
            for sym in &module.symbols {
                if sym.scope.start != 0 || sym.name == "default" || sym.kind == "parameter" {
                    continue;
                }
                let d = declarations_domain::declaration::Declaration {
                    name: sym.name.clone(),
                    kind: sym.kind,
                    line: s.line,
                    exported: true,
                    complete: !s.excerpt,
                    ..Default::default()
                };
                index.add(s, &d);
            }
        }
    }
}
