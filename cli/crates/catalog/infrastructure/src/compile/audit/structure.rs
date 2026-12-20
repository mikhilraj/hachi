use super::*;
use regex::Regex;
use shared_text_infrastructure::regex;
use std::sync::LazyLock;

// Escape literal stack text first. A placeholder matches one segment,
// except for a package path which can span several directories.
fn pattern(value: &str) -> Result<Regex> {
    static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(\w+)\}").unwrap());
    let mut result = String::from("^");
    let mut end = 0;
    for slot in SLOT.captures_iter(value) {
        let span = slot.get(0).unwrap();
        result.push_str(&regex::escape(&value[end..span.start()]));
        result.push_str(if slot[1].ends_with("_path") {
            ".+"
        } else {
            "[^/]+"
        });
        end = span.end();
    }
    result.push_str(&regex::escape(&value[end..]));
    result.push('$');
    Regex::new(&result).map_err(|_| invalid("invalid layout pattern"))
}

fn filenames(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(|c: char| !(c.is_alphanumeric() || "_-.{}".contains(c)))
        .map(|word| word.trim_matches('.'))
        .filter(|word| symbols::language(word).is_some())
}

struct Layout {
    folder: Regex,
    files: Vec<Regex>,
    barrel: Option<Regex>,
}

// S-66 fixes these shell sources independently of any product commands.
// IPC's commands.rs holds wire constants, not command handlers.
fn fixed_shell_source(rel: &str) -> bool {
    let Some((layer, path)) = rel
        .strip_prefix("crates/shell/")
        .and_then(|p| p.split_once("/src/"))
    else {
        return false;
    };
    match layer {
        "domain" | "application" | "infrastructure" => true,
        "presentation" => path == "lib.rs" || path.starts_with("ipc/"),
        _ => false,
    }
}

impl Compiler {
    fn layouts(&mut self, target: &str, layer: &str) -> Result<Vec<Layout>> {
        let graph = self.graph.clone();
        let mut result = vec![];
        for n in graph.graph.node_weights().filter(|n| {
            n.target == target && (n.kind == Kind::FolderStructure || n.is_layout_rule())
        }) {
            let relative = rel_below(&n.path, "product/overrides");
            let directory = relative.split('/').nth(2).unwrap_or("");
            if !directory.ends_with(".toml") && directory != layer {
                continue;
            }
            let doc = self.metadata(&n.path)?;
            let Some(paths) = doc.get("paths") else {
                continue;
            };
            let declared = doc
                .get("category")
                .map(|c| field(c, "layer"))
                .unwrap_or_default();
            if !declared.is_empty() && declared != layer {
                continue;
            }
            let Some(folder) = ["feature_path", "app_path", "sources_path", "ui_path"]
                .into_iter()
                .map(|key| field(paths, key))
                .find(|v| !v.is_empty())
            else {
                continue;
            };
            let files = doc
                .get("files")
                .and_then(Toml::as_table)
                .into_iter()
                .flat_map(|t| t.values())
                .filter_map(Toml::as_str)
                .flat_map(filenames)
                .map(pattern)
                .collect::<Result<Vec<_>>>()?;
            result.push(Layout {
                folder: pattern(&folder.replace("{layer}", layer))?,
                files,
                barrel: doc
                    .get("barrel")
                    .map(|b| field(b, "path"))
                    .filter(|p| !p.is_empty())
                    .map(pattern)
                    .transpose()?,
            });
        }
        Ok(result)
    }

    fn module_exists(&self, base: &str, paths: &[String]) -> Result<bool> {
        let Some((parent, _)) = base.split_once("/{") else {
            return self.repo.is_dir(base);
        };
        let Some(dir) = self.repo.dir.walk(&path_components(parent))? else {
            return Ok(false);
        };
        let mut found = false;
        dir.for_each_entry(&mut |name| {
            check_cancelled()?;
            if let Some(name) = name.to_str()
                && !found
                && dir::component_problem(name).is_none()
                && dir.kind(name)? == Some(EntryKind::Dir)
            {
                let actual = if base.contains("{app}") {
                    base.replace("{app}", name)
                } else {
                    format!("{parent}/{name}")
                };
                found = module_matches(base, &actual, false)
                    && (paths.is_empty()
                        || paths.iter().any(|p| under(&actual, p) || under(p, &actual)))
                    && self.repo.is_dir(&actual)?;
            }
            Ok(())
        })?;
        Ok(found)
    }

    pub(super) fn structure(
        &mut self,
        modules: &[&ModuleSummary],
        files: &[Source<'_>],
        paths: &[String],
        report: &mut Report,
    ) -> Result<()> {
        let selected =
            |base: &str| paths.is_empty() || paths.iter().any(|p| module_matches(base, p, true));
        for &m in modules {
            if m.phase == "2" || m.pending_identity {
                continue;
            }
            let bases = self.graph.module_paths(m);
            let mut found = false;
            let mut missing = Vec::new();
            for (base, layer) in &bases {
                if !selected(base) {
                    continue;
                }
                if !self.module_exists(base, paths)? {
                    if m.target == "swift-sdk"
                        && let Some(layer) = layer
                    {
                        missing.push((base, layer));
                    }
                    continue;
                }
                found = true;
                if !separate_layer_dirs(m) {
                    continue;
                }
                for layer in &m.layers {
                    if dir::component_problem(layer).is_some() {
                        continue;
                    }
                    let dir = if m.target == "react-web" {
                        format!("{base}/src/{layer}")
                    } else {
                        format!("{base}/{layer}")
                    };
                    if selected(&dir) && !self.repo.is_dir(&dir)? {
                        report.add(
                            "structural",
                            "error",
                            "missing_layer",
                            &dir,
                            1,
                            &format!("Missing {layer} layer for {}", m.name),
                        );
                    }
                }
            }
            // Each Swift SDK layer is a sibling SwiftPM target. One existing
            // target must not hide a missing sibling.
            if found {
                for (base, layer) in missing {
                    report.add(
                        "structural",
                        "error",
                        "missing_layer",
                        base,
                        1,
                        &format!("Missing {layer} layer for {}", m.name),
                    );
                }
            } else if let Some((base, _)) = bases.iter().find(|(b, _)| selected(b)) {
                report.add(
                    "structural",
                    "error",
                    "missing_module",
                    base,
                    1,
                    &format!("Missing {} module for {}", m.name, m.target),
                );
            }
        }
        self.file_layouts(modules, files, report)
    }

    pub(in crate::query::graph) fn diff_layouts(
        &mut self,
        paths: BTreeSet<String>,
    ) -> Result<Vec<Value>> {
        let graph = self.graph.clone();
        let targets = graph.active_targets().iter().map(String::as_str).collect();
        let files = graph.classify_sources(&targets, paths, &mut self.budget)?;
        let modules: Vec<_> = graph.scope.modules.iter().collect();
        let mut report = Report::default();
        self.file_layouts(&modules, &files, &mut report)?;
        Ok(report.findings)
    }

    fn file_layouts(
        &mut self,
        modules: &[&ModuleSummary],
        files: &[Source<'_>],
        report: &mut Report,
    ) -> Result<()> {
        let mut cache = BTreeMap::new();
        for file in files.iter().filter(|f| f.kind == "source") {
            let target = file.target;
            let roots = self.roots(target);
            let rel = roots
                .iter()
                .filter(|r| under(&file.path, r))
                .max_by_key(|r| r.len())
                .map_or(file.path.as_str(), |root| rel_below(&file.path, root));
            // Apply the same folder patterns in both SDK workspaces. Keep
            // the real path in findings, traces and source reads.
            let rel = if target == "rust-sdk" {
                file.path
                    .strip_prefix(shared_architecture_domain::paths::SDK_HOST)
                    .and_then(|s| s.strip_prefix('/'))
                    .filter(|s| s.starts_with("crates/"))
                    .unwrap_or(rel)
            } else {
                rel
            };
            let Some(module) = file.module else {
                if target == "desktop" && fixed_shell_source(rel) {
                    continue;
                }
                let misplaced = modules
                    .iter()
                    .any(|m| m.target == target && rel.split('/').any(|part| part == m.name));
                if misplaced
                    || matches!(
                        target,
                        "rust-backend" | "rust-sdk" | "rust-runtime" | "wasm-runtime" | "desktop"
                    ) && rel.starts_with("crates/")
                        && !rel.starts_with("crates/shared/")
                        && rel.split('/').count() >= 3
                    || matches!(
                        target,
                        "cpp-backend"
                            | "cpp-sdk"
                            | "cpp-runtime"
                            | "c-backend"
                            | "c-sdk"
                            | "c-runtime"
                            | "goose-backend"
                            | "goose-sdk"
                            | "goose-runtime"
                    ) && rel.starts_with("modules/")
                        && !rel.starts_with("modules/shared/")
                        && rel.split('/').count() >= 3
                {
                    report.add(
                        "structural",
                        "error",
                        if misplaced {
                            "misplaced_module"
                        } else {
                            "undeclared_module"
                        },
                        &file.path,
                        1,
                        "File is outside the declared module layout",
                    );
                }
                continue;
            };
            let Some(layer) = file.layer else {
                if !module.layers.is_empty() && rel.contains("/src/") {
                    report.add(
                        "structural",
                        "warning",
                        "undeclared_file",
                        &file.path,
                        1,
                        "Source outside a declared layer",
                    );
                }
                continue;
            };
            if !module.layers.iter().any(|l| l == layer) {
                report.add(
                    "structural",
                    "error",
                    "undeclared_layer",
                    &file.path,
                    1,
                    &format!("Layer {layer} is absent from the module manifest"),
                );
                continue;
            }
            let Some((dir, name)) = file.path.rsplit_once('/') else {
                continue;
            };
            if matches!(
                name,
                "mod.rs" | "lib.rs" | "main.rs" | "build.rs" | "build.gradle.kts"
            ) {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(entry) = cache.entry((target, layer))
            {
                entry.insert(self.layouts(target, layer)?);
            }
            let layouts = &cache[&(target, layer)];
            let local_dir = rel.rsplit_once('/').map_or("", |p| p.0);
            if !layouts.is_empty()
                && !layouts.iter().any(|l| {
                    l.barrel
                        .as_ref()
                        .is_some_and(|b| b.is_match(rel) || b.is_match(&file.path))
                        || (l.folder.is_match(dir) || l.folder.is_match(local_dir))
                            && (l.files.is_empty() || l.files.iter().any(|p| p.is_match(name)))
                })
            {
                report.add(
                    "structural",
                    "warning",
                    "undeclared_file",
                    &file.path,
                    1,
                    &format!("No {target} {layer} folder structure declares this file"),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prose_extracts_each_file_template_and_preserves_compound_extensions() {
        let names = filenames(
            "{Feature}Navigation.kt holds the builder, {Screen}Key.kt and {Name}.test.tsx.",
        )
        .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "{Feature}Navigation.kt",
                "{Screen}Key.kt",
                "{Name}.test.tsx"
            ]
        );
    }

    #[test]
    fn layout_slots_obey_directory_boundaries_and_literal_extensions() {
        let rule = pattern("crates/{module}/src/{name}.rs").unwrap();
        assert!(rule.is_match("crates/items/src/list.rs"));
        for path in [
            "crates/a/b/src/list.rs",
            "crates/a/src/listXrs",
            "crates/a/src/list.rs.bak",
        ] {
            assert!(!rule.is_match(path));
        }
        assert!(
            pattern("src/{project_package_path}/{module}")
                .unwrap()
                .is_match("src/org/example/items")
        );
    }
}
