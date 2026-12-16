use super::*;
use toml_edit::{DocumentMut, Table, value};

fn pascal(name: &str) -> String {
    name.split(['-', '_'])
        .filter_map(|part| {
            let mut chars = part.chars();
            Some(format!(
                "{}{}",
                chars.next()?.to_ascii_uppercase(),
                chars.as_str()
            ))
        })
        .collect()
}

fn workspace(text: &str, members: &BTreeSet<String>) -> Result<String> {
    let mut doc = text
        .parse::<DocumentMut>()
        .map_err(|_| invalid("invalid Cargo workspace"))?;
    if !doc.contains_key("workspace") {
        doc["workspace"] = toml_edit::Item::Table(Table::new());
    }
    let table = doc["workspace"]
        .as_table_like_mut()
        .ok_or_else(|| invalid("invalid workspace table"))?;
    if !table.contains_key("members") {
        table.insert("members", value(toml_edit::Array::new()));
    }
    let array = table
        .get_mut("members")
        .and_then(toml_edit::Item::as_array_mut)
        .ok_or_else(|| invalid("invalid workspace members"))?;
    for member in members {
        if !array.iter().any(|v| v.as_str() == Some(member)) {
            array.push(member.as_str());
        }
    }
    Ok(doc.to_string())
}

impl Compiler {
    fn seed(&mut self, path: &str, target: &str, text: String, sources: &[String]) -> Result<()> {
        let old = self.existing(path)?;
        if old.as_ref().is_some_and(|s| s != &text) {
            self.plan
                .warn("existing_file", path, "Preserving existing implementation");
        }
        self.propose(
            path,
            target,
            old.as_deref(),
            old.clone().unwrap_or(text),
            sources.iter().cloned(),
        )
    }

    fn layout(&self, target: &str, layer: &str) -> Result<(String, String)> {
        let prefix = format!("{target}/folder-structures/{layer}/");
        let category = match (target, layer) {
            ("kotlin-app", _) => "screens",
            ("kotlin-sdk", "domain") => "specifications",
            (_, "domain") => "entities",
            (_, "application") => "dtos",
            ("rust-sdk", "presentation") => "callbacks",
            ("kotlin-sdk", "infrastructure") => "constants",
            (_, "infrastructure") => "adapters",
            (_, "api") => "models",
            _ => "requests",
        };
        let lang = if target.starts_with("kotlin") {
            "kotlin"
        } else {
            "rust"
        };
        let section = if target == "kotlin-app" {
            "features"
        } else {
            "modules"
        };
        let mut candidates = vec![];
        for n in self
            .graph
            .graph
            .node_weights()
            .filter(|n| n.kind == Kind::FolderStructure)
        {
            let folder = n.path.strip_prefix("product/overrides/").unwrap_or(&n.path);
            let Some(rel) = folder.strip_prefix(&prefix) else {
                continue;
            };
            let code = format!("{target}/code-structures/{lang}/{section}/_template/{layer}/{rel}");
            let over = format!("product/overrides/{code}");
            let code = if self.graph.document_at(&over).is_some() {
                over
            } else {
                code
            };
            if self.graph.document_at(&code).is_some() {
                candidates.push((n.id != category, folder == n.path, n.path.clone(), code));
            }
        }
        candidates
            .into_iter()
            .min()
            .map(|(_, _, folder, code)| (folder, code))
            .ok_or_else(|| invalid("no matching folder and code template for layer"))
    }

    pub(super) fn scaffold(mut self, args: &Args) -> Result<Value> {
        let (target, kind, name, feature) = (
            arg(args, "target"),
            arg(args, "kind"),
            arg(args, "name"),
            arg(args, "feature"),
        );
        let prefix = if args.contains_key("output_dir") {
            format!("{}/", path(arg(args, "output_dir"))?)
        } else {
            String::new()
        };
        let scope = match kind {
            "repo" => "repository",
            "workspace" | "target" => "target",
            "layer" => "module",
            s => s,
        };
        self.plan.scope =
            json!({"kind":scope,"target":target,"name":name,"feature":args.get("feature")});
        let targets = if kind == "repo" {
            self.graph.active_targets().to_vec()
        } else {
            vec![target.into()]
        };
        let mut settings = BTreeSet::new();
        for t in targets {
            check_cancelled()?;
            let mut members = BTreeSet::new();
            let kotlin = t.starts_with("kotlin-");
            let root = match t.as_str() {
                ARBITER => "contracts".into(),
                "kotlin-sdk" | "kotlin-app" => "android".into(),
                _ => self
                    .roots(&t)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| t.clone()),
            };
            if t == ARBITER {
                let folder = "_cross_target/folder-structures/contracts/api_domain.toml";
                let doc = self.metadata(folder)?;
                let krate = doc
                    .get("crate")
                    .ok_or_else(|| invalid("missing crate layout"))?;
                let dir = field(krate, "path");
                let package = field(krate, "package");
                members.insert(
                    dir.strip_prefix("contracts/")
                        .ok_or_else(|| invalid("invalid contracts layout"))?
                        .into(),
                );
                let sources = [folder.into(), REGISTRY.into()];
                self.seed(
                    &format!("{prefix}{dir}/{}", field(krate, "manifest_file")),
                    &t,
                    manifest(package),
                    &sources,
                )?;
                self.seed(
                    &format!("{prefix}{dir}/{}", field(krate, "main_file")),
                    &t,
                    format!("//! Shared {name} contracts.\n"),
                    &sources,
                )?;
            } else {
                let mut modules: Vec<_> = self
                    .graph
                    .scope
                    .modules
                    .iter()
                    .filter(|m| {
                        m.target == t
                            && (feature.is_empty() || m.features.iter().any(|f| f == feature))
                            && (kind != "module" || m.name == name)
                    })
                    .map(|m| (m.name.clone(), m.layers.clone()))
                    .collect();
                if modules.is_empty() || (kind == "feature" && feature.is_empty()) {
                    modules = vec![(
                        name.into(),
                        vec![if t == "kotlin-app" {
                            "presentation".into()
                        } else {
                            "domain".into()
                        }],
                    )];
                }
                if matches!(kind, "artifact" | "layer") {
                    modules.truncate(1);
                }
                let package = if kotlin {
                    let project = self
                        .ctx
                        .app
                        .as_ref()
                        .map(|a| a.read_optional("config/project.toml"))
                        .transpose()?
                        .flatten();
                    let doc = project
                        .as_deref()
                        .map(|text| parse(text, "config/project.toml"))
                        .transpose()?;
                    doc.as_ref()
                        .and_then(|v| v.get("project"))
                        .map(|v| field(v, "kotlin_base_package"))
                        .filter(|v| !v.is_empty())
                        .ok_or_else(|| invalid("missing kotlin_base_package"))?
                        .to_owned()
                } else {
                    String::new()
                };
                for (module, mut layers) in modules {
                    if dir::component_problem(&module).is_some() {
                        return Err(invalid("invalid module name"));
                    }
                    if kind == "layer" {
                        layers = vec![name.into()];
                    }
                    if kind == "artifact" {
                        layers.truncate(1);
                    }
                    for layer in layers {
                        let (folder, code) = self.layout(&t, &layer)?;
                        let layout = self.metadata(&folder)?;
                        let template = self.metadata(&code)?;
                        let sources =
                            [folder, code, REGISTRY.into(), "product/product.toml".into()];
                        let paths = layout
                            .get("paths")
                            .ok_or_else(|| invalid("missing layout paths"))?;
                        let pattern = field(
                            paths,
                            if t == "kotlin-app" {
                                "feature_path"
                            } else {
                                "app_path"
                            },
                        );
                        let dir = pattern
                            .replace("{module}", &module)
                            .replace("{layer}", &layer)
                            .replace("{feature}", &module)
                            .replace("{project_package_path}", &package.replace('.', "/"));
                        if dir.is_empty() || dir.contains('{') {
                            return Err(invalid("unresolved folder layout"));
                        }
                        let artifact = if matches!(kind, "artifact" | "feature") {
                            name
                        } else {
                            &module
                        };
                        let ty = pascal(artifact);
                        let mut slots = Map::new();
                        let mut missing = BTreeSet::new();
                        let raw = render::template(&template, "skeleton")?;
                        let file = layout
                            .get("files")
                            .map(|f| {
                                if kotlin && field(f, "name_pattern").ends_with(".kt") {
                                    field(f, "name_pattern")
                                } else {
                                    field(f, "main_file")
                                }
                            })
                            .unwrap_or("");
                        render::substitute(&format!("{raw} {file}"), &slots, &mut missing)?;
                        for slot in &missing {
                            slots.insert(
                                slot.clone(),
                                json!(if slot.starts_with(char::is_uppercase) {
                                    ty.clone()
                                } else {
                                    artifact.replace('-', "_").to_lowercase()
                                }),
                            );
                        }
                        let body = render::substitute(&raw, &slots, &mut missing)?;
                        let file = render::substitute(file, &slots, &mut missing)?;
                        if file.is_empty() || dir::component_problem(&file).is_some() {
                            return Err(invalid("invalid artifact filename in layout"));
                        }
                        if kotlin {
                            let (project, tail) = dir
                                .split_once("/src/")
                                .ok_or_else(|| invalid("missing Kotlin source set"))?;
                            let namespace = tail
                                .split_once("/kotlin/")
                                .ok_or_else(|| invalid("missing Kotlin package"))?
                                .1
                                .replace('/', ".");
                            settings.insert(
                                project
                                    .strip_prefix("android/")
                                    .ok_or_else(|| invalid("invalid Android root"))?
                                    .replace('/', ":"),
                            );
                            self.seed(
                                &format!("{prefix}{project}/build.gradle.kts"),
                                &t,
                                format!(
                                    "plugins {{\n    {}\n}}\n",
                                    match field(paths, "project_kind") {
                                        "" => "kotlin(\"android\")",
                                        "com.android.library" => "id(\"com.android.library\")",
                                        s => s,
                                    }
                                ),
                                &sources,
                            )?;
                            self.seed(
                                &format!("{prefix}{dir}/{file}"),
                                &t,
                                format!("package {namespace}\n\n{body}"),
                                &sources,
                            )?;
                        } else {
                            let (project, tail) = dir
                                .split_once("/src/")
                                .ok_or_else(|| invalid("missing crate source directory"))?;
                            let project_root = format!("{prefix}{root}/{project}");
                            members.insert(project.into());
                            self.seed(
                                &format!("{project_root}/Cargo.toml"),
                                &t,
                                manifest(&format!("{module}-{layer}")),
                                &sources,
                            )?;
                            let mut parent = format!("{project_root}/src");
                            let mut index = "lib.rs";
                            for component in tail.split('/').chain(file.strip_suffix(".rs")) {
                                let dest = format!("{parent}/{index}");
                                let old = self.existing(&dest)?;
                                let declaration = format!("pub mod {component};");
                                let mut content = old.clone().unwrap_or_default();
                                if !content.lines().any(|l| {
                                    l.trim() == declaration
                                        || l.trim() == format!("mod {component};")
                                }) {
                                    if !content.is_empty() && !content.ends_with('\n') {
                                        content.push('\n');
                                    }
                                    content.push_str(&format!("{declaration}\n"));
                                }
                                self.propose(&dest, &t, old.as_deref(), content, sources.clone())?;
                                parent.push_str(&format!("/{component}"));
                                index = "mod.rs";
                            }
                            self.seed(&format!("{prefix}{root}/{dir}/{file}"), &t, body, &sources)?;
                        }
                    }
                }
            }
            if !members.is_empty() {
                let dest = format!("{prefix}{root}/Cargo.toml");
                let old = self.existing(&dest)?;
                let content = workspace(
                    old.as_deref().unwrap_or("[workspace]\nresolver = \"2\"\n"),
                    &members,
                )?;
                self.propose(&dest, &t, old.as_deref(), content, [REGISTRY.into()])?;
            }
        }
        if !settings.is_empty() {
            let dest = format!("{prefix}android/settings.gradle.kts");
            let old = self.existing(&dest)?;
            let mut content = old.clone().unwrap_or_default();
            for id in settings {
                let line = format!("include(\":{id}\")");
                if !content.lines().any(|l| l.trim() == line) {
                    if !content.is_empty() && !content.ends_with('\n') {
                        content.push('\n');
                    }
                    content.push_str(&format!("{line}\n"));
                }
            }
            self.propose(&dest, ARBITER, old.as_deref(), content, [REGISTRY.into()])?;
        }
        self.plan.finish()
    }
}

fn manifest(package: &str) -> String {
    format!("[package]\nname = {package:?}\nversion = \"0.1.0\"\nedition = \"2024\"\n")
}
