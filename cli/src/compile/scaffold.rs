use super::*;
use contracts::{FEATURES, PRODUCT};
use regex::Regex;
use std::sync::LazyLock;
use toml_edit::{DocumentMut, Table, value};

const PROJECT: &str = "config/project.toml";
const APP_MODULES: &str = "product/contracts/kotlin-app-modules.toml";
const SDK_SETUP: &str =
    "kotlin-sdk/design-rules/_cross_cutting/organization/new-project-setup.toml";

pub(crate) const NAME_PATTERN: &str = "^_*[A-Za-z][A-Za-z0-9_-]*$";
const RUST_KEYWORDS: &str = "as break const continue crate else enum extern false fn for if impl in \
    let loop match mod move mut pub ref return self Self static struct super trait true type unsafe \
    use where while async await dyn abstract become box do final macro override priv typeof unsized \
    virtual yield try gen";
const KOTLIN_KEYWORDS: &str = "as break class continue do else false for fun if in interface is null \
    object package return super this throw true try typealias typeof val var when while";

fn identifier(name: &str, kotlin: bool) -> bool {
    let keywords = if kotlin {
        KOTLIN_KEYWORDS
    } else {
        RUST_KEYWORDS
    };
    !name.trim_matches('_').is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !keywords.split_ascii_whitespace().any(|word| word == name)
}

// Rust filenames become lowercase module identifiers. JSON Schema uses
// ECMAScript regexes, so make the case folding explicit for clients too.
pub(crate) fn reserved_names(kotlin: bool) -> &'static Regex {
    static KOTLIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!("^(?:{})$", KOTLIN_KEYWORDS.replace(' ', "|"))).unwrap()
    });
    static RUST: LazyLock<Regex> = LazyLock::new(|| {
        let mut pattern = String::from("^(?:_*[Ss]elf[-_]*");
        for word in RUST_KEYWORDS
            .split_ascii_whitespace()
            .filter(|word| *word != "Self")
        {
            pattern.push('|');
            for c in word.chars() {
                pattern.extend(['[', c, c.to_ascii_uppercase(), ']']);
            }
        }
        pattern.push_str(")$");
        Regex::new(&pattern).unwrap()
    });
    if kotlin { &KOTLIN } else { &RUST }
}

pub(crate) fn valid_name(name: &str, target: &str) -> bool {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(NAME_PATTERN).unwrap());
    let kotlin = target.starts_with("kotlin-");
    NAME.is_match(name)
        && !reserved_names(kotlin).is_match(name)
        && identifier(&pascal(name), kotlin)
}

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

fn active_phase(row: &Toml) -> bool {
    row.get("phase").is_none_or(|phase| {
        phase.as_integer() == Some(1) || phase.as_str().is_some_and(|s| s.trim() == "1")
    })
}

struct FeatureScope<'a> {
    active: Option<BTreeSet<&'a str>>,
    deferred: BTreeSet<&'a str>,
    deferred_backend: BTreeSet<&'a str>,
    rows: Vec<&'a Toml>,
}

impl<'a> FeatureScope<'a> {
    fn new(lock: Option<&'a Toml>, feature: &str) -> Self {
        let list = |key| {
            lock?.get("phases")?.get(key)?.as_array().map(|values| {
                values
                    .iter()
                    .filter_map(Toml::as_str)
                    .collect::<BTreeSet<_>>()
            })
        };
        let mut deferred = list("phase_2").unwrap_or_default();
        let mut rows = vec![];
        for row in lock
            .and_then(|doc| doc.get("features"))
            .into_iter()
            .flat_map(entries)
        {
            let id = field(row, "id");
            if !active_phase(row) {
                deferred.insert(id);
            }
            if !feature.is_empty() && id == feature {
                rows.push(row);
            }
        }
        Self {
            active: list("phase_1"),
            deferred,
            deferred_backend: list("phase_2_backend_modules").unwrap_or_default(),
            rows,
        }
    }

    fn eligible(&self, feature: &str) -> bool {
        !self.deferred.contains(feature)
            && self.active.as_ref().is_none_or(|ids| ids.contains(feature))
    }

    fn module_eligible(&self, m: &ModuleSummary) -> bool {
        matches!(m.phase.trim(), "" | "1")
            && !(m.target == "rust-backend" && self.deferred_backend.contains(m.name.as_str()))
            && (m.features.is_empty() || m.features.iter().any(|f| self.eligible(f)))
    }
}

// Only declarations at the crate or file module's own level can satisfy the
// path. Mask comments and literals before skipping attributes and nested items.
fn module_index(text: &str, component: &str) -> Result<Option<String>> {
    static TOKENS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bmod\s+(?:r#)?(\w+)\s*([;{])|[;{}()\[\]]").unwrap());
    static REDIRECT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"#\s*\[\s*(?:cfg_attr\s*\([^\]]*\b)?path\s*=").unwrap());
    if !identifier(component, false) {
        return Err(invalid("invalid Rust module identifier"));
    }
    let mut depth = 0usize;
    let mut item_start = 0;
    let mut found = false;
    let masked = symbols::mask(text, "rust")?;
    for token in TOKENS.captures_iter(&masked) {
        let span = token.get(0).unwrap();
        if depth == 0 && token.get(1).is_some_and(|name| name.as_str() == component) {
            if found || &token[2] == "{" || REDIRECT.is_match(&masked[item_start..span.start()]) {
                return Ok(None);
            }
            found = true;
        }
        let end = token[0].as_bytes().last();
        match end {
            Some(b'{' | b'(' | b'[') => depth += 1,
            Some(b'}' | b')' | b']') => depth = depth.saturating_sub(1),
            _ => (),
        }
        if depth == 0 && matches!(end, Some(b';' | b'}')) {
            item_start = span.end();
        }
    }
    let mut content = text.to_owned();
    if !found {
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&format!("pub mod {component};\n"));
    }
    Ok(Some(content))
}

fn bindings(module: &str, layer: &str, artifact: &str, feature: &str) -> Args {
    // The app's feature directory is the module. Its public feature
    // name and each requested artifact name are independent of that path.
    let ty = pascal(artifact);
    let file = artifact.replace('-', "_").to_ascii_lowercase();
    let mut slots = Map::from_iter([
        ("module".into(), json!(module)),
        ("feature".into(), json!(module)),
        ("layer".into(), json!(layer)),
        ("Module".into(), json!(pascal(module))),
    ]);
    if !feature.is_empty() {
        slots.insert("Feature".into(), json!(pascal(feature)));
    }
    for (names, value) in [
        (
            "Artifact Name EntityName Resource Service CallbackName Screen Noun Type",
            ty,
        ),
        (
            "name artifact entity_name dto_name request_name adapter_name callback_name",
            file,
        ),
    ] {
        for key in names.split_ascii_whitespace() {
            slots.insert(key.into(), json!(value));
        }
    }
    slots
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

struct Android {
    name: String,
    package: String,
    source: &'static str,
    rules: Toml,
}

impl Android {
    fn load(compiler: &mut Compiler, target: &str) -> Result<Option<Self>> {
        let config = compiler.optional_metadata(PROJECT)?;
        let project = config.as_ref().and_then(|v| v.get("project"));
        let name = project.map_or("", |v| field(v, "name"));
        let package = project.map_or("", |v| field(v, "kotlin_base_package"));
        let valid_name = identifier(name, true);
        let valid_package = package.split('.').all(|part| identifier(part, true));
        if !valid_name {
            compiler.plan.question("project", PROJECT, "project.name");
        }
        if !valid_package {
            compiler
                .plan
                .question("project", PROJECT, "project.kotlin_base_package");
        }
        if !valid_name || !valid_package {
            return Ok(None);
        }
        let (source, rules) = if target == "kotlin-app" {
            (APP_MODULES, compiler.optional_metadata(APP_MODULES)?)
        } else {
            (
                SDK_SETUP,
                compiler
                    .graph
                    .document_at(SDK_SETUP)
                    .is_some()
                    .then(|| compiler.metadata(SDK_SETUP))
                    .transpose()?,
            )
        };
        let Some(rules) = rules else {
            compiler
                .plan
                .question("plugin", source, "Declare the Gradle convention plugins");
            return Ok(None);
        };
        Ok(Some(Self {
            name: name.into(),
            package: package.into(),
            source,
            rules,
        }))
    }

    fn plugins(&self, gradle_path: &str, kind: &str, plan: &mut ChangePlan) -> Option<Vec<String>> {
        let mut plugins = vec![];
        if self.source == APP_MODULES {
            let rows: Vec<_> = self
                .rules
                .get("feature_modules")
                .into_iter()
                .flat_map(entries)
                .filter(|r| field(r, "gradle_path") == gradle_path)
                .collect();
            if let [row] = rows.as_slice() {
                if !active_phase(row)
                    || ["generated", "included_in_settings"]
                        .iter()
                        .any(|key| row.get(*key).and_then(Toml::as_bool) == Some(false))
                {
                    plan.warn("out_of_phase", self.source, gradle_path);
                    return None;
                }
                plugins.push(field(row, "plugin"));
            } else {
                plan.question(
                    "plugin",
                    self.source,
                    &format!("Declare one module for {gradle_path}"),
                );
                return None;
            }
        } else {
            let suffix = match kind {
                "kotlin(\"jvm\")" => ".sdk.jvm",
                "com.android.library" => ".sdk.android",
                _ => {
                    plan.question(
                        "plugin",
                        self.source,
                        &format!("Choose a project kind for {gradle_path}"),
                    );
                    return None;
                }
            };
            let ids = self
                .rules
                .get("convention_plugins")
                .and_then(|table| table.get("ids"))
                .map(entries)
                .unwrap_or_default();
            for ending in [suffix, ".sdk.publishing", ".sdk.firewall"] {
                let id = ids
                    .iter()
                    .filter_map(Toml::as_str)
                    .map(|s| s.split(':').next().unwrap().trim())
                    .find(|id| id.ends_with(ending));
                plugins.push(id.unwrap_or(""));
            }
        }
        let mut ids = Vec::new();
        for pattern in plugins {
            let plugin = pattern.replace("{project}", &self.name);
            if !plugin.split('.').all(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            }) {
                plan.question(
                    "plugin",
                    self.source,
                    &format!("Declare convention plugins for {gradle_path}"),
                );
                return None;
            }
            ids.push(plugin);
        }
        Some(ids)
    }
}

struct LayerFiles {
    dir: String,
    project_kind: String,
    sources: Vec<String>,
    artifacts: Vec<(String, String)>,
}

impl Compiler {
    fn layer_files(
        &mut self,
        target: &str,
        args: &Args,
        module: &str,
        layer: &str,
        android: Option<&Android>,
        has_lock: bool,
    ) -> Result<Option<LayerFiles>> {
        let (kind, name, feature) = (arg(args, "kind"), arg(args, "name"), arg(args, "feature"));
        let kotlin = android.is_some();
        let (folder, code) = self.layout(target, layer)?;
        let layout = self.metadata(&folder)?;
        let template = self.metadata(&code)?;
        let mut sources = vec![folder, code.clone(), REGISTRY.into(), PRODUCT.into()];
        if has_lock {
            sources.push(FEATURES.into());
        }
        let paths = layout
            .get("paths")
            .ok_or_else(|| invalid("missing layout paths"))?;
        let pattern = field(
            paths,
            if target == "kotlin-app" {
                "feature_path"
            } else {
                "app_path"
            },
        );
        let artifact = if matches!(kind, "artifact" | "feature") {
            name
        } else {
            module
        };
        let mut slots = bindings(
            module,
            layer,
            artifact,
            if kind == "feature" { name } else { feature },
        );
        if let Some(app) = android {
            sources.extend([PROJECT.into(), app.source.into()]);
            slots.insert(
                "project_package_path".into(),
                json!(app.package.replace('.', "/")),
            );
            slots.insert("project_package".into(), json!(app.package));
            slots.insert("project".into(), json!(app.name));
        }
        let mut missing = BTreeSet::new();
        let dir = render::substitute(pattern, &slots, &mut missing)?;
        let files = layout
            .get("files")
            .ok_or_else(|| invalid("missing layout files"))?;
        let main = if kotlin && field(files, "name_pattern").ends_with(".kt") {
            field(files, "name_pattern")
        } else {
            field(files, "main_file")
        };
        let companion = field(files, "companion_file");
        let mut artifacts = vec![];
        for (index, file) in [main, companion].into_iter().enumerate() {
            if index > 0 && (!kotlin || file.is_empty()) {
                continue;
            }
            let raw = render::template(&template, "skeleton", index, &slots)?;
            let body = render::substitute(&raw, &slots, &mut missing)?;
            let file = render::substitute(file, &slots, &mut missing)?;
            if !missing.is_empty() {
                for slot in missing {
                    self.plan.question("placeholder", &code, &slot);
                }
                return Ok(None);
            }
            let stem = file
                .strip_suffix(if kotlin { ".kt" } else { ".rs" })
                .ok_or_else(|| invalid("invalid artifact extension in layout"))?;
            if dir::component_problem(&file).is_some() || !identifier(stem, kotlin) {
                return Err(invalid("invalid artifact identifier in layout"));
            }
            artifacts.push((file, body));
        }

        Ok(Some(LayerFiles {
            dir,
            sources,
            artifacts,
            project_kind: field(paths, "project_kind").into(),
        }))
    }

    fn scaffold_modules(
        &mut self,
        target: &str,
        args: &Args,
        feature: &str,
        scope: &FeatureScope<'_>,
    ) -> Vec<(String, Vec<String>)> {
        let (kind, name) = (arg(args, "kind"), arg(args, "name"));
        let mut modules: Vec<_> = self
            .graph
            .scope
            .modules
            .iter()
            .filter(|m| {
                m.target == target
                    && (kind != "module" || m.name == name)
                    && (feature.is_empty() || m.features.iter().any(|f| f == feature))
            })
            .collect();
        let declared = !modules.is_empty();
        modules.retain(|m| scope.module_eligible(m));
        if modules.is_empty() && declared {
            self.plan.warn(
                "out_of_phase",
                PRODUCT,
                "No matching modules are in the active phase",
            );
            return vec![];
        }
        if matches!(kind, "artifact" | "layer") {
            let owners: Vec<_> = scope
                .rows
                .iter()
                .filter_map(|row| row.get("owners")?.as_table())
                .flatten()
                .filter(|(alias, _)| contracts::owner_target(alias) == target)
                .map(|(_, value)| value.as_str().unwrap_or_default())
                .collect();
            if let [owner] = owners.as_slice() {
                modules.retain(|m| m.name == *owner);
            }
            if owners.len() > 1
                || scope.rows.len() > 1
                || modules.len() > 1
                || (modules.is_empty() && (!owners.is_empty() || !feature.is_empty()))
            {
                self.plan.question(
                    "missing_owner",
                    FEATURES,
                    &format!("Choose one active {target} owner for {name}"),
                );
                return vec![];
            }
        }
        if !feature.is_empty() && modules.is_empty() {
            self.plan.question(
                "missing_binding",
                PRODUCT,
                &format!("Identify a {target} module for {feature}"),
            );
            return vec![];
        }
        if modules.is_empty() || (kind == "feature" && feature.is_empty()) {
            if (target == "rust-backend" && scope.deferred_backend.contains(name))
                || self
                    .graph
                    .scope
                    .modules
                    .iter()
                    .any(|m| m.target == target && m.name == name && !scope.module_eligible(m))
            {
                self.plan.warn(
                    "out_of_phase",
                    PRODUCT,
                    "Requested module is outside the active phase",
                );
                return vec![];
            }
            let layer = if target == "kotlin-app" {
                "presentation"
            } else {
                "domain"
            };
            return vec![(name.to_owned(), vec![layer.into()])];
        }
        modules
            .into_iter()
            .map(|m| (m.name.clone(), m.layers.clone()))
            .collect()
    }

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

    fn build_logic(&mut self, prefix: &str, plugins: BTreeMap<String, String>) -> Result<bool> {
        let logic = format!("{prefix}android/build-logic");
        let skeleton = [
            (
                format!("{logic}/settings.gradle.kts"),
                "include(\":convention\")\n",
            ),
            (
                format!("{logic}/convention/build.gradle.kts"),
                "plugins {\n    `kotlin-dsl`\n}\n\nrepositories {\n    gradlePluginPortal()\n    mavenCentral()\n}\n",
            ),
        ];
        let mut shared = Vec::new();
        for (path, text) in skeleton {
            let existing = self.existing(&path)?;
            if existing.as_ref().is_some_and(|s| s != text) {
                self.plan.question(
                    "plugin",
                    &path,
                    &format!(
                        "Include build-logic and register {} in the existing build",
                        plugins.keys().cloned().collect::<Vec<_>>().join(", ")
                    ),
                );
                return Ok(false);
            }
            shared.push((path, text, existing));
        }
        for (path, text, existing) in shared {
            self.propose(
                &path,
                ARBITER,
                existing.as_deref(),
                text.into(),
                [REGISTRY.into()],
            )?;
        }
        // Gradle registers precompiled script plugins by file name. Each
        // target can add its own conventions without rewriting the other.
        for (id, owner) in plugins {
            let (package, source) = if owner == "kotlin-app" {
                ("app", APP_MODULES)
            } else {
                ("sdk", SDK_SETUP)
            };
            self.seed(
                &format!("{logic}/convention/src/main/kotlin/{package}/{id}.gradle.kts"),
                &owner,
                "plugins {\n    base\n}\n".into(),
                &[REGISTRY.into(), PROJECT.into(), source.into()],
            )?;
        }
        Ok(true)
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
        let targets = if kind == "repo" {
            self.graph.active_targets().to_vec()
        } else {
            vec![target.into()]
        };
        let lock = self.optional_metadata(FEATURES)?;
        // A declared ID passed as the name selects the same feature as an
        // explicit argument. Keep free-form names available for new features.
        let by_name = kind == "feature" && feature.is_empty();
        let features = FeatureScope::new(lock.as_ref(), if by_name { name } else { feature });
        let feature = if by_name
            && (!features.rows.is_empty()
                || features.deferred.contains(name)
                || features
                    .active
                    .as_ref()
                    .is_some_and(|ids| ids.contains(name)))
        {
            name
        } else {
            feature
        };
        self.plan.scope = json!({"kind":scope,"target":target,"name":name,"feature":(!feature.is_empty()).then_some(feature)});
        if !feature.is_empty() && !features.eligible(feature) {
            self.plan.warn(
                "out_of_phase",
                FEATURES,
                &format!("{feature} is outside the active phase"),
            );
            return self.plan.finish();
        }
        let mut settings = BTreeSet::new();
        let mut plugins = BTreeMap::new();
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
                let modules = self.scaffold_modules(&t, args, feature, &features);
                if modules.is_empty() {
                    continue;
                }
                let android = if kotlin {
                    let Some(android) = Android::load(&mut self, &t)? else {
                        continue;
                    };
                    Some(android)
                } else {
                    None
                };
                for (module, mut layers) in modules {
                    if dir::component_problem(&module).is_some() || !valid_name(&module, &t) {
                        return Err(invalid("invalid module name"));
                    }
                    if kind == "layer" {
                        layers = vec![name.into()];
                    }
                    if kind == "artifact" {
                        layers.truncate(1);
                    }
                    'layers: for layer in layers {
                        let Some(LayerFiles {
                            dir,
                            sources,
                            artifacts,
                            project_kind,
                        }) = self.layer_files(
                            &t,
                            args,
                            &module,
                            &layer,
                            android.as_ref(),
                            lock.is_some(),
                        )?
                        else {
                            continue;
                        };
                        let (project, tail) = dir
                            .split_once("/src/")
                            .ok_or_else(|| invalid("missing source directory"))?;
                        if let Some(app) = &android {
                            let namespace = tail
                                .split_once("/kotlin/")
                                .ok_or_else(|| invalid("missing Kotlin package"))?
                                .1
                                .replace('/', ".");
                            if !namespace.split('.').all(|part| identifier(part, true)) {
                                return Err(invalid("invalid Kotlin package"));
                            }
                            let gradle_path = project
                                .strip_prefix("android")
                                .filter(|s| s.starts_with('/'))
                                .ok_or_else(|| invalid("invalid Android root"))?
                                .replace('/', ":");
                            let Some(ids) =
                                app.plugins(&gradle_path, &project_kind, &mut self.plan)
                            else {
                                continue;
                            };
                            let mut build = String::from("plugins {\n");
                            for id in ids {
                                build.push_str(&format!("    id(\"{id}\")\n"));
                                plugins.insert(id, t.clone());
                            }
                            build.push_str("}\n");
                            settings.insert(gradle_path);
                            self.seed(
                                &format!("{prefix}{project}/build.gradle.kts"),
                                &t,
                                build,
                                &sources,
                            )?;
                            for (file, body) in artifacts {
                                self.seed(
                                    &format!("{prefix}{dir}/{file}"),
                                    &t,
                                    format!("package {namespace}\n\n{body}"),
                                    &sources,
                                )?;
                            }
                        } else {
                            let [(file, body)] = artifacts.as_slice() else {
                                return Err(invalid("expected a single Rust artifact"));
                            };
                            let project_root = format!("{prefix}{root}/{project}");
                            let mut parent = format!("{project_root}/src");
                            let mut dest = format!("{parent}/lib.rs");
                            let mut indexes = vec![];
                            let mut components =
                                tail.split('/').chain(file.strip_suffix(".rs")).peekable();
                            while let Some(component) = components.next() {
                                let old = self.existing(&dest)?;
                                let Some(content) =
                                    module_index(old.as_deref().unwrap_or_default(), component)?
                                else {
                                    let reason = format!(
                                        "Resolve duplicate, inline or #[path]-redirected declarations for module {component}"
                                    );
                                    self.plan.issue("conflicting_module", &dest, &reason);
                                    continue 'layers;
                                };
                                indexes.push((dest, old, content));
                                parent.push_str(&format!("/{component}"));
                                // Rust permits both models.rs and models/mod.rs, but
                                // declaring a module with both files present is an error.
                                let flat = format!("{parent}.rs");
                                let nested = format!("{parent}/mod.rs");
                                let flat_exists = self.repo.open_file(&flat)?.is_some();
                                let nested_exists = self.repo.open_file(&nested)?.is_some();
                                if flat_exists && nested_exists {
                                    self.plan.issue(
                                        "conflicting_module",
                                        &flat,
                                        &format!("Choose between {flat} and {nested}"),
                                    );
                                    continue 'layers;
                                }
                                dest = if flat_exists
                                    || (!nested_exists && components.peek().is_none())
                                {
                                    flat
                                } else {
                                    nested
                                };
                            }
                            for (dest, old, content) in indexes {
                                self.propose(&dest, &t, old.as_deref(), content, sources.clone())?;
                            }
                            members.insert(project.into());
                            self.seed(
                                &format!("{project_root}/Cargo.toml"),
                                &t,
                                manifest(&format!("{module}-{layer}")),
                                &sources,
                            )?;
                            self.seed(&dest, &t, body.clone(), &sources)?;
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
            let include = self
                .build_logic(&prefix, plugins)?
                .then(|| "includeBuild(\"build-logic\")".to_owned());
            for line in include
                .into_iter()
                .chain(settings.into_iter().map(|id| format!("include(\"{id}\")")))
            {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_declarations_are_scoped_and_visibility_is_preserved() {
        for text in [
            "pub(crate) mod models; // shared within the crate\n",
            "#[doc(hidden)] pub(super) mod models;",
            "#[path = \"legacy.rs\"] mod other; pub mod models;",
            "// #[path = \"legacy.rs\"]\nmod models;",
            "#[cfg(test)]\npub(in crate::domain) mod\n models /* types */;",
            "mod r#models;",
            "mod other; pub mod models;",
        ] {
            assert_eq!(module_index(text, "models").unwrap().as_deref(), Some(text));
        }
        for text in [
            "mod models {}",
            "pub mod models;\npub(crate) mod models;\n",
            "#[path = \"legacy.rs\"] pub(crate) mod models;",
            "#[path=\"legacy.rs\"]\n#[doc(hidden)]\npub mod models;",
            "#[cfg_attr(unix, path = \"legacy.rs\")] mod models;",
        ] {
            assert_eq!(module_index(text, "models").unwrap(), None);
        }
        let text = "mod nested { pub mod models; }\n// pub mod models;\nconst LINE: &str = \"pub mod models;\";\n";
        assert_eq!(
            module_index(text, "models").unwrap().unwrap(),
            format!("{text}pub mod models;\n")
        );
        assert!(module_index("", "type").is_err());
    }

    #[test]
    fn scaffold_slots_follow_their_declared_role() {
        let values = bindings("accession", "infrastructure", "reader", "borrow");
        let mut missing = BTreeSet::new();
        let text = render::substitute(
            "{Module}/{Feature}/{Artifact}/{Name}/{Unknown}",
            &values,
            &mut missing,
        )
        .unwrap();
        assert_eq!(text, "Accession/Borrow/Reader/Reader/{Unknown}");
        assert_eq!(missing, BTreeSet::from(["Unknown".into()]));
    }
}
