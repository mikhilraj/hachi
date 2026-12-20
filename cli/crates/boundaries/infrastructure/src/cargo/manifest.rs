use crate::paths;
use boundaries_domain::{
    Finding,
    cargo::{Dependency, Kind, Manifest},
};
use shared_serialization_infrastructure::cargo_toml::{Document, Item, TableLike};

struct Reader<'a> {
    dir: &'a str,
    root: &'a str,
    links: &'a dyn crate::paths::Links,
    lines: Vec<usize>,
    out: Manifest,
}

fn item<'a>(table: &'a dyn TableLike, key: &str) -> Option<&'a dyn TableLike> {
    table.get(key).and_then(Item::as_table_like)
}

impl Reader<'_> {
    fn field(
        &self,
        table: &dyn TableLike,
        key: &str,
        line: usize,
    ) -> Result<Option<String>, Finding> {
        table
            .get(key)
            .map(|v| {
                v.as_str().map(str::to_owned).ok_or_else(|| Finding {
                    line,
                    message: format!("expected a string for Cargo {key}"),
                })
            })
            .transpose()
    }
    fn line(&self, at: usize) -> usize {
        self.lines.partition_point(|&offset| offset < at) + 1
    }

    fn error(&self, v: &Item) -> Finding {
        Finding {
            line: self.line(v.span().map_or(0, |s| s.start)),
            message: "invalid Cargo dependency table".into(),
        }
    }
    fn section(&mut self, section: &Item, kind: Kind) -> Result<(), Finding> {
        let Some(deps) = section.as_table_like() else {
            return Err(self.error(section));
        };
        for (key, value) in deps.iter() {
            let line = self.line(
                deps.key(key)
                    .and_then(|key| key.span())
                    .or_else(|| value.span())
                    .map_or(0, |s| s.start),
            );
            let mut dep = Dependency {
                line,
                key: key.into(),
                name: if kind == Kind::Replace {
                    key.split(':').next().unwrap_or(key).into()
                } else {
                    key.into()
                },
                kind,
                inherit: false,
                cabi: false,
                cli: false,
                path: None,
                destination: None,
            };
            if let Some(t) = value.as_table_like() {
                if let Some(name) = self.field(t, "package", line)? {
                    dep.name = name;
                }
                if let Some(raw) = self.field(t, "path", line)? {
                    dep.destination = paths::project(self.root, self.dir, &raw, self.links);
                    dep.path = Some(raw);
                }
                dep.inherit = t.get("workspace").and_then(Item::as_bool) == Some(true);
                let feature = |name| {
                    t.get("features")
                        .and_then(Item::as_array)
                        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(name)))
                };
                dep.cabi = feature("cabi");
                dep.cli = feature("cli");
            } else if value.as_str().is_none() {
                return Err(self.error(value));
            }
            self.out.dependencies.push(dep);
        }
        Ok(())
    }
    fn groups(&mut self, table: &dyn TableLike) -> Result<(), Finding> {
        for (name, section) in table.iter() {
            let kind = match name {
                "dependencies" => Kind::Normal,
                "build-dependencies" | "build_dependencies" => Kind::Build,
                "dev-dependencies" | "dev_dependencies" => Kind::Dev,
                _ => continue,
            };
            self.section(section, kind)?;
        }
        Ok(())
    }
}

pub(super) fn read(
    text: &str,
    path: &str,
    root: &str,
    links: &dyn crate::paths::Links,
) -> Result<Manifest, Finding> {
    let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
    let mut r = Reader {
        dir,
        root,
        links,
        lines: text.match_indices('\n').map(|(i, _)| i).collect(),
        out: Manifest::default(),
    };
    let doc = Document::parse(text).map_err(|e| Finding {
        line: r.line(e.span().map_or(0, |s| s.start)),
        message: format!("cannot parse Cargo.toml: {}", e.message()),
    })?;
    let top = doc.as_table();
    if let Some(package) = item(top, "package") {
        r.out.package = r.field(package, "name", 1)?;
        if let Some(dir) = r.field(package, "workspace", 1)? {
            r.out.workspace =
                Some(
                    paths::project(root, r.dir, &dir, links).ok_or_else(|| Finding {
                        line: 1,
                        message: format!("Cargo workspace '{dir}' resolves outside the repo"),
                    })?,
                );
        }
    }
    if let Some(lib) = item(top, "lib") {
        r.out.lib = r.field(lib, "name", 1)?;
    }
    r.groups(top)?;
    if let Some(ws) = item(top, "workspace") {
        r.out.is_workspace = true;
        if let Some(deps) = ws.get("dependencies") {
            r.section(deps, Kind::Workspace)?;
        }
    }
    if let Some(targets) = item(top, "target") {
        for (_, table) in targets.iter() {
            if let Some(t) = table.as_table_like() {
                r.groups(t)?;
            }
        }
    }
    if let Some(patches) = item(top, "patch") {
        for (_, table) in patches.iter() {
            r.section(table, Kind::Patch)?;
        }
    }
    if let Some(table) = top.get("replace") {
        r.section(table, Kind::Replace)?;
    }
    // Cargo also enables dependency features via a package's [features].
    if let Some(features) = item(top, "features") {
        let requests = features
            .iter()
            .filter_map(|(_, value)| value.as_array())
            .flat_map(|array| array.iter())
            .filter_map(|entry| entry.as_str()?.strip_suffix("/cli"))
            .map(|name| name.trim_end_matches('?'))
            .collect::<std::collections::BTreeSet<_>>();
        for dep in &mut r.out.dependencies {
            if dep.kind != Kind::Workspace && requests.contains(dep.key.as_str()) {
                dep.cli = true;
            }
        }
    }
    Ok(r.out)
}
