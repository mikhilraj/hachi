use super::*;
use crate::index::{Fallback, Scope};
use declarations_domain::{
    rules::{primitive, type_name},
    uses::Site,
};

impl Graph<'_> {
    fn location(&self, id: usize) -> String {
        let s = self.samples[id].tokens.source;
        format!("{}:{} ({})", s.file, s.line, s.target)
    }
    fn matched(&self, id: usize, path: &str) -> bool {
        let s = self.samples[id].tokens.source;
        self.providers[s.target.as_str()].iter().any(|&i| {
            let other = self.samples[i].tokens.source;
            other.module && stem(&other.file) == stem(path)
        })
    }
    fn reference(
        &self,
        id: usize,
        mut site: Site,
        allow: &declarations_domain::model::Sources,
    ) -> Option<(Site, Option<usize>)> {
        let t = &self.samples[id].tokens;
        let module = &self.modules[&id];
        let i = site.at;
        let name = &site.name;
        let link = module.imports.get(name);
        if site.context == "import" {
            let path = site
                .module
                .as_deref()
                .or_else(|| link.map(|l| l.module.as_str()))?;
            let default = link.is_some_and(|l| l.name == "default") || name == "default";
            let requested = if default { "default" } else { name };
            let matched = self.matched(id, path);
            if default && name == "default" && !matched {
                return None;
            }
            let origin = self
                .imported(id, path, &[requested.into()], false, 0)
                .iter()
                .find_map(|b| {
                    let provider = &self.modules[&b.file];
                    if default
                        && provider.default_at.iter().any(|&at| {
                            let key = &self.samples[b.file].tokens[at];
                            type_name(key, "typescript")
                                && provider.lookup(key, at).is_empty()
                                && !provider.imports.contains_key(key)
                                && !allow.contains_key(key)
                        })
                    {
                        None
                    } else {
                        Some(b.file)
                    }
                });
            site.unbound = matched && origin.is_none();
            return Some((site, origin));
        }
        if module.method_names.contains(&i) || module.ignored.contains(&i) {
            return None;
        }
        let local = module.lookup(name, i);
        if site.context == "export" {
            if link.is_some() {
                return None;
            }
            site.unbound =
                local.is_empty() && (!module.default_at.contains(&i) || !allow.contains_key(name));
            return Some((site, (!local.is_empty()).then_some(id)));
        }
        let (mut key, mut after) = typescript::path(t, i);
        if site.context == "ctor" {
            while &t[after] == ")" {
                after += 1;
                if &t[after] == "." {
                    let (parts, next) = typescript::path(t, after + 1);
                    key.extend(parts);
                    after = next;
                }
            }
        }
        if site.context == "heritage" && &t[i + 1] == "[" {
            key.truncate(1);
        }
        if site.context == "ctor" && key.len() > 1 && local.is_empty() && link.is_none() {
            let root = self.lookup(id, i, &key[..1], false, 0);
            if root.iter().any(|b| {
                b.symbol
                    .is_some_and(|sym| matches!(sym.kind, "namespace" | "enum"))
            }) {
                let origin = self.lookup(id, i, &key, true, 0).first().map(|b| b.file);
                site.unbound = origin.is_none();
                site.name = key.join(".");
                return Some((site, origin));
            }
        }
        if matches!(site.context, "jsx" | "receiver" | "call" | "alias") {
            key.truncate(1);
        }
        if link.is_some_and(|l| l.name != "*")
            && site.context == "generic"
            && t.prev(i, 1) == "/"
            && key.len() > 1
        {
            return Some((site, None));
        }
        if link.is_some() && key.len() == 1 && local.is_empty() {
            return None;
        }
        let query = site.context == "typeof";
        let heritage = site.context == "heritage";
        let value = matches!(site.context, "call" | "ctor" | "jsx" | "receiver" | "alias");
        if key.len() == 1
            && (value || heritage && t.prev(i, 1) == "extends")
            && local.iter().any(|s| s.runtime())
        {
            return None;
        }
        if key.len() == 1
            && site.context == "call"
            && matches!(&t[t.after(t.call(i))], ":" | "{")
            && matches!(&t[i - 1], "{" | "," | ";" | "}" | "async" | "get" | "set")
        {
            return None;
        }
        let root = self.lookup(id, i, &key[..1], false, 0);
        let mut qualified = query && !root.is_empty()
            || heritage
            || local.iter().any(|s| matches!(s.kind, "namespace" | "enum"));
        if let Some(link) = link
            && local.is_empty()
        {
            if link.name == "*" {
                if key.len() < 2
                    || !self.matched(id, &link.module)
                        && self
                            .imported(id, &link.module, &key[1..2], false, 0)
                            .is_empty()
                {
                    return None;
                }
                qualified = true;
            } else if key.len() > 1 {
                qualified |= link.name == "default"
                    || self
                        .imported(id, &link.module, std::slice::from_ref(&link.name), false, 0)
                        .iter()
                        .any(|b| {
                            b.symbol
                                .is_none_or(|s| matches!(s.kind, "enum" | "namespace"))
                        });
            }
        }
        if key.len() > 1 && !qualified {
            if link.is_some() {
                return None;
            }
            key.truncate(1);
        }
        if key.len() > 1 || query {
            let mut resolved = self.lookup(id, i, &key, query || site.context == "ctor", 0);
            if query && resolved.is_empty() {
                resolved = self
                    .lookup(id, i, &key, false, 0)
                    .into_iter()
                    .filter(|b| b.symbol.is_none_or(Symbol::runtime))
                    .collect();
            }
            if heritage
                && module.symbols.iter().any(|s| {
                    s.kind == "class"
                        && s.parent.as_ref() == Some(&key)
                        && s.at < i
                        && i < s.body.start
                })
                && root
                    .iter()
                    .any(|b| b.symbol.is_some_and(|s| s.kind == "class"))
            {
                resolved.retain(|b| b.symbol.is_none_or(Symbol::runtime));
            }
            if query && local.is_empty() && link.is_none() {
                resolved.retain(|binding| !self.modules[&binding.file].external);
            }
            if !query && !heritage && !value {
                resolved.retain(|b| {
                    b.symbol
                        .is_none_or(|s| matches!(s.kind, "class" | "enum" | "interface" | "type"))
                });
            }
            if resolved.is_empty()
                && let Some(owner) = local.first()
                && owner.kind == "namespace"
                && owner.body.contains(&i)
            {
                let mut full = owner.key.clone();
                full.extend_from_slice(&key[1..]);
                if module.symbols.iter().any(|s| s.key == full) {
                    return Some((site, Some(id)));
                }
            }
            if let Some(owner) = local.first()
                && owner.key.len() > 1
                && owner.name == *owner.key.last().unwrap()
            {
                key[0] = owner.qualified();
            } else if let Some(link) = link
                && link.name != "*"
                && link.name != "default"
            {
                key[0] = link.name.clone();
            }
            site.name = key.join(".");
            let origin = resolved.first().map(|b| b.file);
            site.unbound = origin.is_none() && key.len() > 1;
            return Some((site, origin));
        }
        if module.symbols.iter().any(|s| {
            s.name == *name
                && s.published
                && s.key.len() > 1
                && module.symbols.iter().any(|ns| {
                    ns.kind == "namespace"
                        && ns.body.contains(&i)
                        && ns.key == s.key[..s.key.len() - 1]
                })
        }) {
            return Some((site, Some(id)));
        }
        if !local.is_empty() && !local.iter().all(|d| d.kind == "parameter") {
            return Some((site, Some(id)));
        }
        Some((site, None))
    }
    pub(crate) fn references(
        &self,
        id: usize,
        view: &Scope<'_>,
        fallback: &Fallback<'_>,
        out: &mut Results<'_>,
    ) {
        let sample = &self.samples[id];
        let t = &sample.tokens;
        let s = t.source;
        let module = &self.modules[&id];
        let empty = Default::default();
        let allow = fallback.allow.get(&s.target).unwrap_or(&empty);
        let heritage = module
            .heritage
            .iter()
            .filter(|&&i| {
                type_name(&t[i], "typescript")
                    && !primitive("typescript", &t[i])
                    && !sample.uses.sites.iter().any(|s| s.at == i)
            })
            .map(|&i| Site {
                name: t[i].into(),
                at: i,
                context: "heritage",
                module: None,
                unbound: false,
                offset: None,
            });
        let extra = module
            .default_at
            .iter()
            .filter(|&&i| type_name(&t[i], "typescript") && !primitive("typescript", &t[i]))
            .map(|&i| Site {
                name: t[i].into(),
                at: i,
                context: "export",
                module: None,
                unbound: false,
                offset: None,
            });
        for site in sample
            .uses
            .sites
            .iter()
            .filter(|site| !module.default_at.contains(&site.at))
            .cloned()
            .chain(heritage)
            .chain(extra)
        {
            let Some((site, origin)) = self.reference(id, site, allow) else {
                continue;
            };
            if let Some(file) = origin {
                *out.stats
                    .accepted
                    .entry((
                        s.target.clone(),
                        site.name,
                        s.language,
                        "template",
                        self.location(file),
                    ))
                    .or_default() += 1;
            } else {
                view.resolve(sample, &site, fallback, out)
            }
        }
    }
}
