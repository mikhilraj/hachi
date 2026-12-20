use super::*;
use shared_serialization_infrastructure::serialized_len;
use shared_text_infrastructure::regex::Regex;
use std::borrow::Cow;
use std::collections::btree_map::Entry;
use std::sync::LazyLock;
use symbols::Symbol;

const STAKEHOLDERS: &str = "_cross_target/comment-structures/_stakeholder_metadata.toml";

#[derive(Default, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct Coverage {
    files: usize,
    symbols: usize,
    documented: usize,
    matched: usize,
    drift: usize,
}

#[derive(Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct Schema {
    path: String,
    kind: String,
    format: String,
    sections: Vec<Section>,
    required: Vec<String>,
    sources: Vec<String>,
    #[serde(skip)]
    blank_line_between_sections: bool,
}

#[derive(Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct Section {
    name: String,
    required: bool,
    #[serde(rename = "type")]
    kind: String,
    validation: String,
    #[serde(skip)]
    rules: Toml,
}

impl Compiler {
    fn schema(&mut self, source: &str, role: &str) -> Result<Schema> {
        let doc = self.metadata(source)?;
        let meta = doc.get("metadata").unwrap_or(&doc);
        let blank_line_between_sections = doc
            .get("format")
            .and_then(|format| format.get("blank_line_between_sections"))
            .or_else(|| doc.get("blank_line_between_sections"))
            .and_then(Toml::as_bool)
            .unwrap_or(false);
        let mut schema = Schema {
            path: source.into(),
            kind: file_stem_string(source),
            format: field(meta, "comment_format").into(),
            sections: vec![],
            required: vec![],
            sources: vec![source.into()],
            blank_line_between_sections,
        };
        let mut sections = doc
            .get("sections")
            .and_then(Toml::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some(index) = sections
            .iter()
            .position(|v| field(v, "type") == "include" && field(v, "path").ends_with(STAKEHOLDERS))
        {
            let shared = self.metadata(STAKEHOLDERS)?;
            schema.sources.push(STAKEHOLDERS.into());
            sections.splice(
                index..=index,
                shared
                    .get("sections")
                    .and_then(Toml::as_array)
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        let required_for_role = doc
            .get("role_requirements")
            .and_then(|rules| rules.get(role))
            .and_then(Toml::as_array);
        let role_specific = !role.is_empty() && required_for_role.is_some();
        let title_only = required_for_role
            .is_some_and(|names| names.len() == 1 && names[0].as_str() == Some("Role Title"));
        for section in sections {
            let name = field(&section, "name");
            if name.is_empty() {
                continue;
            }
            let listed = required_for_role
                .is_some_and(|names| names.iter().any(|v| v.as_str() == Some(name)));
            let stakeholder_metadata = field(&section, "type").contains("stakeholder_metadata");
            let required = if role_specific {
                listed || (!title_only && stakeholder_metadata)
            } else {
                listed
                    || section
                        .get("required")
                        .and_then(Toml::as_bool)
                        .unwrap_or(false)
            };
            if required {
                schema.required.push(name.into());
            }
            schema.sections.push(Section {
                name: name.into(),
                required,
                kind: field(&section, "type").into(),
                validation: field(&section, "validation").into(),
                rules: section,
            });
        }
        for name in doc
            .get("required_sections")
            .or_else(|| meta.get("required_sections"))
            .into_iter()
            .flat_map(entries)
            .filter_map(Toml::as_str)
        {
            schema.required.push(name.into());
        }
        Ok(schema)
    }

    fn files(&mut self, args: &Args) -> Result<BTreeSet<String>> {
        let target = args.target.as_deref().unwrap_or_default();
        let mut paths = args.paths.clone().unwrap_or_default();
        let explicit = !paths.is_empty()
            || !matches!(
                args.scope.as_deref().unwrap_or_default(),
                "" | "repository" | "target"
            );
        if paths.is_empty() {
            if explicit {
                paths.push(args.scope.as_deref().unwrap_or_default().into());
            } else {
                for t in self
                    .graph
                    .active_targets()
                    .iter()
                    .filter(|t| target.is_empty() || *t == target)
                {
                    let before = paths.len();
                    paths.extend(self.graph.declared_roots(t).map(str::to_owned));
                    if paths.len() == before {
                        paths.push(format!("{t}/"));
                    }
                }
            }
        }
        let mut result = BTreeSet::new();
        for raw in paths {
            let path = path(&raw)?;
            if !explicit && !raw.ends_with('/') {
                if symbols::language(&path).is_some() && self.repo.open_file(&path)?.is_some() {
                    result.insert(path);
                }
            } else if self.repo.is_dir(&path)? {
                for file in self.repo.list_files(&path, &mut self.budget)? {
                    if symbols::language(&file).is_some()
                        && !file
                            .split('/')
                            .any(|p| matches!(p, ".git" | "target" | "node_modules" | "build"))
                    {
                        result.insert(file);
                    }
                }
            } else if explicit {
                // TOML headers are opt-in. A repository scan must not propose
                // documentation for every dependency or workspace manifest.
                if symbols::language(&path).is_none() && !path.ends_with(".toml") {
                    return Err(invalid("unsupported source file"));
                }
                result.insert(path);
            }
        }
        if !explicit {
            result.retain(|path| {
                self.graph.ownership(path, true).is_some_and(|owner| {
                    !owner.matched_declared_root
                        || if target.is_empty() {
                            !owner.targets.is_empty()
                        } else {
                            owner.targets.contains_key(target)
                        }
                })
            });
        }
        Ok(result)
    }

    pub(super) fn docs(mut self, args: &Args, audit_sources: bool) -> Result<Value> {
        let action = args.action.as_deref().unwrap_or_default();
        let target = args.target.as_deref().unwrap_or_default();
        let kind = args.symbol_kind.as_deref().unwrap_or_default();
        let include_symbols = args.include_symbols.unwrap_or(true);
        let include_comments = args.include_comments.unwrap_or(true);
        let write = matches!(action, "render" | "repair-preview");
        let mut coverage = Coverage::default();
        let mut files = vec![];
        let mut findings = vec![];
        let mut renderings = vec![];
        let mut schemas = BTreeMap::new();
        let mut candidates: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
        let graph = self.graph.clone();
        for n in graph.graph.node_weights().filter(|n| {
            n.path.contains("/comment-structures/") && (target.is_empty() || n.target == target)
        }) {
            if kind.is_empty() || kind == n.id {
                candidates
                    .entry((&n.target, &n.id))
                    .or_default()
                    .push(&n.path);
            }
        }
        // With no specific artifact, expose the canonical schema per kind,
        // selecting the most specific matching path during inspection.
        if action == "schema" && args.paths.is_none() {
            for paths in candidates.values() {
                let source = closest(paths, "").unwrap();
                schemas.insert((source, ""), self.schema(source, "")?);
            }
        } else {
            let paths = self.files(args)?;
            if paths.len() == 1 {
                self.plan.scope = Scope::Artifact {
                    target: args.target.clone(),
                    path: paths.first().cloned(),
                };
            }
            let mut mod_summaries: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
            let mut pending_mod_bullets: Vec<(String, usize, String, String, String, String)> =
                vec![];
            for path in paths {
                let ownership = graph.ownership(&path, true).unwrap_or_default();
                let owner = if !target.is_empty() {
                    if ownership.matched_declared_root && !ownership.targets.contains_key(target) {
                        return Err(invalid("path outside selected target"));
                    }
                    target
                } else {
                    ownership.targets.keys().next().copied().unwrap_or(ARBITER)
                };
                let lang = symbols::language(&path).unwrap_or("toml");
                let scanned = self.existing(&path).and_then(|text| {
                    let text = text.ok_or_else(|| HachiError::NotFound(path.clone()))?;
                    let declarations = match lang {
                        "wgsl" | "toml" => vec![symbols::script_header(&path, &text)],
                        _ => symbols::scan(&text, lang)?,
                    };
                    Ok((text, declarations))
                });
                let (text, declarations) = match scanned {
                    Ok(file) => file,
                    Err(HachiError::Cancelled) => return Err(HachiError::Cancelled),
                    Err(e) if audit_sources || action == "audit" => {
                        let detail = e.to_string();
                        self.budget.charge(path.len() + detail.len() + 100)?;
                        findings.push(json!({"path":path,"line":1,"symbol":"","code":"source_unavailable","detail":detail}));
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let masked = (lang == "rust")
                    .then(|| symbols::mask(&text, "rust").ok())
                    .flatten();
                let rust_ctx = (lang == "rust").then(|| {
                    RustFileContext::build(&declarations, masked.as_deref().unwrap_or(&text))
                });
                let mut output = String::new();
                let mut edits = vec![];
                let mut offset = 0;
                let mut symbols = vec![];
                let mut comments = vec![];
                let mut sources = BTreeSet::from([path.clone()]);
                let mut local = Coverage {
                    files: 1,
                    ..Coverage::default()
                };
                let header = (path.ends_with(".gradle.kts")
                    && !declarations.iter().any(|s| s.kind == "package"))
                .then(|| symbols::script_header(&path, &text));
                for mut symbol in header.into_iter().chain(declarations) {
                    check_cancelled()?;
                    symbol.kind = element_kind(&symbol, lang).to_owned();
                    if !kind.is_empty() && symbol.kind != kind {
                        continue;
                    }
                    if symbol.kind != "file"
                        && is_exempt_test_symbol(&path, lang, &text, masked.as_deref(), &symbol)
                    {
                        continue;
                    }
                    let raw = &text[symbol.docs..symbol.doc_end];
                    let matched = candidates
                        .get(&(owner, symbol.kind.as_str()))
                        .and_then(|v| closest(v, &path));
                    let schema = if let Some(source) = matched {
                        let role = if symbol.kind == "file" && source.contains("/composition_root/")
                        {
                            file_role(&path)
                        } else {
                            ""
                        };
                        let key = (source, role);
                        if let Entry::Vacant(entry) = schemas.entry(key) {
                            entry.insert(self.schema(source, role)?);
                        }
                        let schema = &schemas[&key];
                        sources.extend(schema.sources.iter().cloned());
                        local.matched += 1;
                        Some(schema)
                    } else {
                        None
                    };
                    let parsed = Comment::read(raw, lang, schema, &symbol);
                    let doc = parsed.body;
                    local.symbols += 1;
                    if !doc.trim().is_empty() {
                        local.documented += 1;
                    }
                    if lang == "rust"
                        && !path.ends_with("/mod.rs")
                        && path != "mod.rs"
                        && let Some(first) = first_summary_sentence(&parsed)
                    {
                        mod_summaries
                            .entry(symbol.name.clone())
                            .or_default()
                            .push((path.clone(), first));
                    }
                    let mut issues = parsed.audit(&symbol, schema);
                    if symbol.kind != "file" && !raw.trim().is_empty() {
                        issues.extend(honesty_issues(
                            &path,
                            lang,
                            &text,
                            masked.as_deref(),
                            &symbol,
                            &parsed,
                            raw,
                            rust_ctx.as_ref(),
                        ));
                        if lang == "rust"
                            && symbol.kind == "module"
                            && (path.ends_with("/mod.rs") || path == "mod.rs")
                        {
                            let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
                            let sibling = if dir.is_empty() {
                                format!("{}.rs", symbol.name)
                            } else {
                                format!("{dir}/{}.rs", symbol.name)
                            };
                            if let Ok(Some(sib_text)) = self.existing(&sibling) {
                                let sib_masked = symbols::mask(&sib_text, "rust")
                                    .unwrap_or_else(|_| sib_text.clone());
                                let sib_decls = extract_rust_decl_names(&sib_masked);
                                for (bullet_name, bullet_desc) in extract_mod_bullets(raw) {
                                    if !sib_decls.contains(&bullet_name) {
                                        issues.push((
                                            "comment_unknown_mod_member",
                                            format!(
                                                "module bullet `{bullet_name}` is not declared in `{sibling}`"
                                            ),
                                        ));
                                    } else {
                                        pending_mod_bullets.push((
                                            path.clone(),
                                            symbol.line,
                                            symbol.name.clone(),
                                            sibling.clone(),
                                            bullet_name,
                                            bullet_desc,
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    local.drift += issues.len();
                    for (code, detail) in &issues {
                        self.budget
                            .charge(path.len() + symbol.name.len() + detail.len() + 100)?;
                        findings.push(json!({"path":path,"line":symbol.line,"symbol":symbol.name,"code":code,"detail":detail}));
                    }
                    if include_symbols {
                        let mut item = json!(symbol);
                        item["schema"] = json!(matched);
                        if include_comments {
                            item["comment"] = json!(doc);
                        }
                        self.budget.charge(serialized_len(&item))?;
                        symbols.push(item);
                    }
                    if include_comments && !doc.is_empty() {
                        comments.push(json!({"line":symbol.line,"text":doc}));
                    }
                    if write {
                        let inline_block =
                            raw.trim_start().starts_with("/*") && !raw.ends_with('\n');
                        let declaration = if inline_block {
                            raw
                        } else {
                            &text[symbol.start..]
                        };
                        let indent = &declaration[..declaration.len()
                            - declaration.trim_start_matches([' ', '\t']).len()];
                        let inline_suite = lang == "python"
                            && raw.trim().is_empty()
                            && text[..symbol.docs].ends_with(':');
                        let rendered = if issues.is_empty()
                            || (lang == "python" && symbol.body_indent.is_none())
                        {
                            raw.to_owned()
                        } else if inline_suite {
                            let comment = parsed.render(&symbol, schema, lang, indent, "")?;
                            format!("\n{comment}{}", symbol.body_indent.as_deref().unwrap())
                        } else {
                            let mut comment = parsed.render(&symbol, schema, lang, indent, raw)?;
                            if inline_block && comment != raw {
                                comment.push_str(indent);
                            }
                            comment
                        };
                        if rendered != raw {
                            issues = Comment::read(&rendered, lang, schema, &symbol)
                                .audit(&symbol, schema);
                        }
                        self.budget.charge(rendered.len() + path.len())?;
                        renderings.push(json!({"path":path,"symbol":symbol.name,"line":symbol.line,"comment":rendered}));
                        output.push_str(&text[offset..symbol.docs]);
                        if rendered != raw {
                            edits.push((
                                symbol.docs..symbol.doc_end,
                                output.len()..output.len() + rendered.len(),
                            ));
                        }
                        output.push_str(&rendered);
                        offset = symbol.doc_end;
                    }
                    if write || action == "audit" {
                        for (code, detail) in issues {
                            self.budget
                                .charge(path.len() + symbol.name.len() + detail.len() + 100)?;
                            self.plan.question(
                                code,
                                &path,
                                &format!("{} (line {}) — {detail}", symbol.name, symbol.line),
                            );
                        }
                    }
                }
                if write {
                    output.push_str(&text[offset..]);
                    verify_edits(&text, &output, lang, edits)?;
                    self.propose(&path, owner, Some(&text), output, sources)?;
                }
                coverage.files += 1;
                coverage.symbols += local.symbols;
                coverage.documented += local.documented;
                coverage.matched += local.matched;
                coverage.drift += local.drift;
                files.push(json!({"path":path,"owner_target":owner,"language":lang,"symbols":symbols,"comments":comments,"coverage":local}));
            }
            for (mod_path, line, mod_name, sibling, bullet_name, bullet_desc) in pending_mod_bullets
            {
                if let Some(entries) = mod_summaries.get(&bullet_name) {
                    let sib_matches = entries
                        .iter()
                        .any(|(p, s)| p == &sibling && s == &bullet_desc);
                    let sib_has_own = entries.iter().any(|(p, _)| p == &sibling);
                    let copied_from = entries
                        .iter()
                        .find(|(p, s)| p != &sibling && s == &bullet_desc)
                        .map(|(p, _)| p.as_str());
                    if sib_has_own
                        && !sib_matches
                        && let Some(other_file) = copied_from
                    {
                        let detail = format!(
                            "module bullet `{bullet_name}` copies the summary from `{other_file}` instead of `{sibling}`"
                        );
                        self.budget
                            .charge(mod_path.len() + mod_name.len() + detail.len() + 100)?;
                        coverage.drift += 1;
                        findings.push(json!({
                            "path": mod_path,
                            "line": line,
                            "symbol": mod_name,
                            "code": "comment_mod_summary_drift",
                            "detail": detail,
                        }));
                        if write || action == "audit" {
                            self.plan.question(
                                "comment_mod_summary_drift",
                                &mod_path,
                                &format!("{mod_name} (line {line}) — {detail}"),
                            );
                        }
                    }
                }
            }
        }
        let mut result = if action.is_empty() {
            json!({"snapshot_id":graph.snapshot_id,"warnings":plan::warnings(&self.plan)})
        } else {
            plan::finish(&mut self.plan)?
        };
        result["files"] = Value::Array(files);
        result["coverage"] = json!(coverage);
        result["findings"] = Value::Array(findings);
        result["renderings"] = Value::Array(renderings);
        result["schemas"] = Value::Array(
            schemas
                .values()
                .map(|schema| {
                    let mut value = json!(schema);
                    if action == "schema" {
                        let minimums: BTreeMap<_, _> = schema
                            .sections
                            .iter()
                            .filter_map(|s| s.min_words().map(|n| (&s.name, n)))
                            .collect();
                        value["section_min_words"] = json!(minimums);
                        let date = schema
                            .sections
                            .iter()
                            .any(|s| field(&s.rules, "format") == "DD-MMM-YYYY");
                        value["date_format"] = json!(date.then_some("DD-MMM-YYYY"));
                        if date {
                            value["date_example"] = json!("22nd-Oct-2026");
                        }
                    }
                    value
                })
                .collect(),
        );
        Ok(result)
    }
}

// Both spans must be entirely comments, docstring literals or whitespace.
// Compare the rest byte for byte after masking to catch changes to where a
// comment ends, even for a docstring inserted in a one-line Python suite.
fn verify_edits(
    text: &str,
    output: &str,
    lang: &str,
    edits: Vec<(std::ops::Range<usize>, std::ops::Range<usize>)>,
) -> Result<()> {
    let tokens = |text: &str| -> Result<String> {
        if lang == "toml" {
            // Only the leading block of full-line comments can be edited.
            let end = symbols::toml_header_len(text);
            return Ok(" ".repeat(end) + &text[end..]);
        }
        if lang == "python" {
            symbols::mask(text, lang)
        } else {
            Ok(symbols::without_comments(text, lang)?.into_owned())
        }
    };
    let original = tokens(text)?;
    let proposed = tokens(output)?;
    let (mut a, mut b) = (0, 0);
    for (before, after) in edits.into_iter().chain(std::iter::once((
        text.len()..text.len(),
        output.len()..output.len(),
    ))) {
        if original[a..before.start] != proposed[b..after.start]
            || !original[before.clone()].trim().is_empty()
            || !proposed[after.clone()].trim().is_empty()
        {
            return Err(invalid("documentation repair would alter source tokens"));
        }
        (a, b) = (before.end, after.end);
    }
    Ok(())
}

fn file_role(path: &str) -> &'static str {
    let file = path.rsplit('/').next().unwrap_or(path);
    match file {
        "build.gradle.kts" => "gradle_build_file",
        "settings.gradle.kts" => "settings_includes",
        _ if path.split('/').any(|dir| dir == "baselineprofile") => "test_code",
        _ if path.contains("build-logic/convention/src/main/kotlin/") => "convention_plugin",
        "NotificationExtras.kt" => "public_constants",
        "Bootstrap.kt" | "BootstrapError.kt" => "bootstrap",
        "SdkGraph.kt" => "graph",
        "EventsWiring.kt" => "concern_wiring",
        "LogcatSink.kt" => "sink",
        "MainActivity.kt" => "activity",
        "IntentRouting.kt" => "intent_routing",
        "AppModule.kt" | "SdkModule.kt" => "di_module",
        "JvmClock.kt" | "LogcatLogger.kt" | "SdkForwardingLogger.kt" => "technical_adapter",
        _ if file.ends_with("Phase.kt") => "phase",
        _ if file.ends_with("Wiring.kt") => "module_wiring",
        _ if file.ends_with("Sdk.kt") => "entry_object",
        _ if file.ends_with("Application.kt") => "application",
        _ if file.ends_with("App.kt") => "root_composable",
        _ if file.ends_with("AppState.kt") => "app_state",
        _ if file.ends_with("NavDisplay.kt") => "nav_host",
        _ => "",
    }
}

fn closest<'a>(paths: &[&'a str], file: &str) -> Option<&'a str> {
    // TOML headers are opt-in and have no shared language-level file schema.
    if file.ends_with(".toml") {
        return None;
    }
    let swift = file.ends_with(".swift");
    // A SwiftPM target encodes the layer in its name. Several layers share
    // category directories such as Errors and Constants.
    let swift_layer = if swift && let Some((_, path)) = file.split_once("/Sources/") {
        let target = path.split('/').next().unwrap_or_default();
        if target.ends_with("WatchUI") {
            Some("Presentation")
        } else {
            ["Domain", "Application", "Infrastructure", "Api"]
                .into_iter()
                .find(|layer| target.ends_with(layer))
        }
    } else {
        None
    };
    let composition = file.contains("build-logic/convention/src/main/kotlin/")
        || file.ends_with(".gradle.kts")
        || file.contains("android/sdk/runtime/")
        || file.contains("android/app/src/") && !file_role(file).is_empty();
    paths.iter().copied().max_by_key(|p| {
        let overlap = p
            .split('/')
            .filter(|s| {
                // Swift emits category directories in PascalCase (UiModels
                // for ui_models, Specifications for specifications).
                let category = swift.then(|| scaffold::pascal(s));
                file.split('/')
                    .chain(swift_layer)
                    .any(|v| v == *s || Some(v) == category.as_deref())
            })
            .count();
        (
            composition && p.contains("/comment-structures/composition_root/"),
            overlap,
            p.starts_with("product/overrides/"),
            p.contains("/modules/"),
            std::cmp::Reverse(*p),
        )
    })
}

// Map lexical declarations to the element names in _element_map.toml before
// either the symbol filter or the schema lookup sees them.
fn element_kind<'a>(s: &'a Symbol, lang: &str) -> &'a str {
    match (lang, s.kind.as_str()) {
        ("kotlin", "function" | "method") if s.annotations.iter().any(|a| a == "Composable") => {
            "composable"
        }
        ("kotlin", "package") => "file",
        ("kotlin", "object" | "typealias") => "class",
        ("rust", "type") | ("swift", "typealias") => "struct",
        ("typescript", "class" | "interface") => "type",
        ("typescript", "enum") => "union",
        (_, kind) => kind,
    }
}

fn callable(s: &Symbol) -> bool {
    matches!(s.kind.as_str(), "function" | "method" | "composable")
}

// Callback typedefs have named arguments, but their status codes and void
// return descriptions are governed by the Doxygen schema.
fn accepts_parameters(s: &Symbol) -> bool {
    callable(s) || s.kind == "typedef"
}

fn section_key(label: &str) -> String {
    let label = label.trim().to_ascii_lowercase();
    match label.as_str() {
        "params" | "arguments" | "args" | "parameter" | "param" | "input parameters" => {
            "parameters".into()
        }
        "return value" | "return" | "return type" | "result" => "returns".into(),
        "throws" | "exceptions" | "error" | "domain errors" => "errors".into(),
        _ => label,
    }
}

fn signature(s: &Symbol) -> (Option<&str>, bool) {
    let ret = s
        .return_type
        .as_deref()
        .filter(|s| !matches!(*s, "()" | "void" | "Unit" | "None" | "Void" | "never"));
    (ret, s.throws || ret.is_some_and(|r| r.contains("Result<")))
}

// Return the original suffix so replacing a stale absence marker preserves prose.
fn absence_suffix(value: &str) -> Option<&str> {
    let value = value.trim();
    if value.is_empty() || value == "()" {
        return Some("");
    }
    ["none", "unit", "n/a", "void"]
        .into_iter()
        .find_map(|prefix| {
            let (start, rest) = value.split_at_checked(prefix.len())?;
            (start.eq_ignore_ascii_case(prefix)
                && (rest.is_empty()
                    || rest
                        .trim_start()
                        .starts_with([':', ';', '.', ',', '(', '-'])))
            .then_some(rest)
        })
}

fn absent(value: &str) -> bool {
    absence_suffix(value).is_some()
}

fn placeholder(value: &str) -> bool {
    static BLANK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?im)(?:^|:\s*|-\s*|^\w+\s+)\[[^\[\]\n]*\][.!]?\s*$|\[\s*(?:description|error conditions|fill)\s*\]|\{[\w.-]+(?: [\w.-]+)*\}").unwrap()
    });
    static ROUTE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)`(?:[a-z]+[ \t]+)?(?:https?://|/)[^\s`]*`|\b(?:GET|HEAD|POST|PUT|PATCH|DELETE|CONNECT|OPTIONS|TRACE)[ \t]+/[^\s`),]*").unwrap()
    });
    ROUTE.split(value.trim()).any(|text| BLANK.is_match(text))
}

impl Section {
    fn min_words(&self) -> Option<usize> {
        let explicit = self
            .rules
            .get("min_words")
            .and_then(Toml::as_integer)
            .and_then(|n| usize::try_from(n).ok());
        // min_length in validation counts words (per item for lists), while
        // the numeric min_length key counts characters.
        let validation = self
            .validation
            .strip_prefix("min_length:")
            .and_then(|v| v.trim().parse().ok());
        explicit.max(validation)
    }

    fn violation(&self, value: &str) -> Option<String> {
        if value.is_empty() {
            return Some("empty section".into());
        }
        if absent(value) {
            if matches!(self.name.as_str(), "Created_on" | "Created_by") {
                return Some("requires a value".into());
            }
            let allow_none = self.rules.get("allow_none").and_then(Toml::as_bool);
            let allow_na = self.rules.get("allow_na").and_then(Toml::as_bool);
            let allowed = allow_none == Some(true)
                || allow_na == Some(true)
                || (allow_none.is_none()
                    && allow_na.is_none()
                    && (self.kind.contains("metadata")
                        || matches!(
                            section_key(&self.name).as_str(),
                            "parameters" | "errors" | "raises" | "returns"
                        )));
            return (!allowed).then(|| "requires a value".into());
        }
        if field(&self.rules, "format") == "DD-MMM-YYYY" {
            static DATE: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"^(?:[23]?1st|2?2nd|2?3rd|(?:[12]?[4-9]|1[0-3]|20|30)th)-(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)-[0-9]{4}$").unwrap()
            });
            if !DATE.is_match(value) {
                return Some("expected a date such as 22nd-Oct-2026".into());
            }
        }
        let limit = |key| {
            self.rules
                .get(key)
                .and_then(Toml::as_integer)
                .and_then(|n| usize::try_from(n).ok())
        };
        let words = value.split_whitespace().count();
        if let Some(min) = limit("min_words").filter(|n| words < *n) {
            return Some(format!("requires at least {min} words"));
        }
        if let Some(max) = limit("max_words").filter(|n| words > *n) {
            return Some(format!("requires at most {max} words"));
        }
        if let Some(min) = limit("min_length").filter(|n| value.chars().count() < *n) {
            return Some(format!("requires at least {min} characters"));
        }
        let (rule, count) = self.validation.split_once(':')?;
        let min: usize = count.trim().parse().ok()?;
        let lines = value.lines().filter(|l| !l.trim().is_empty());
        let invalid = match rule {
            "min_length" if self.kind.contains("list") => {
                let params = matches!(
                    section_key(&self.name).as_str(),
                    "parameters" | "output parameters"
                );
                lines.clone().any(|line| {
                    let description = if params {
                        parameter_entry(line, true).map_or(line, |(_, description)| description)
                    } else {
                        list_item(line).unwrap_or(line)
                    };
                    description.split_whitespace().count() < min
                })
            }
            "min_length" => words < min,
            "min_length_per_line" => lines.clone().any(|line| line.chars().count() < min),
            "min_items" => lines.count() < min,
            _ => false,
        };
        invalid.then(|| self.validation.clone())
    }
}

#[derive(Clone, Copy, Default)]
struct LineFlag {
    start: bool,
    stakeholder: bool,
}

fn is_stakeholder_section(schema: Option<&Schema>, key: &str) -> bool {
    schema.is_some_and(|schema| {
        schema.sections.iter().any(|section| {
            section_key(&section.name) == key && section.kind.contains("stakeholder_metadata")
        })
    })
}

#[derive(Default)]
struct Part {
    label: String,
    value_start: Option<(usize, usize)>,
    text: String,
    first: usize,
    last: usize,
}

impl Part {
    // Backticks in a sentence usually name a value. Only a standalone
    // type annotation can be compared mechanically with the signature.
    fn documented_type(&self) -> Option<&str> {
        self.text
            .strip_prefix('`')?
            .strip_suffix('`')
            .filter(|ty| !ty.contains('`'))
    }
}

#[derive(Default)]
struct Comment<'a> {
    body: &'a str,
    python_literal: Option<(&'a str, &'static str)>,
    lines: Vec<&'a str>,
    parts: BTreeMap<String, Part>,
    params: BTreeMap<String, Vec<usize>>,
}

fn list_item(value: &str) -> Option<&str> {
    value
        .strip_prefix(['-', '*', '+'])?
        .strip_prefix(char::is_whitespace)
        .map(str::trim_start)
}

fn single_colon(signature: &str) -> Option<usize> {
    let bytes = signature.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b':' {
            let prev = i > 0 && bytes[i - 1] == b':';
            let next = i + 1 < bytes.len() && bytes[i + 1] == b':';
            if !prev && !next {
                return Some(i);
            }
            if next {
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    None
}

// Keep the name separate from its description, including when a backticked
// parameter contains a type or a Google-style argument has a type in parentheses.
fn parameter_entry(value: &str, tagged: bool) -> Option<(&str, &str)> {
    if absent(value) {
        return None;
    }
    let bare = list_item(value).unwrap_or(value);
    let (name, rest) = if tagged && let Some(bracketed) = bare.strip_prefix('[') {
        bracketed.split_once(']')?
    } else if let Some(quoted) = bare.strip_prefix('`') {
        let (signature, rest) = quoted.split_once('`')?;
        let annotated = single_colon(signature).map_or(signature, |i| &signature[..i]);
        let name = annotated.trim();
        if name.contains(':') || name.contains("::") {
            return None;
        }
        (name, rest.trim_start())
    } else {
        let name = bare.split([':', ' ', '\t']).next()?;
        (name, bare[name.len()..].trim_start())
    };
    if rest.starts_with("::") {
        return None;
    }
    let description = if let Some(text) = rest.strip_prefix(':') {
        text
    } else if rest.starts_with('(')
        && let Some((_, text)) = rest.split_once("):")
    {
        text
    } else if tagged || bare != value {
        rest
    } else {
        return None;
    };
    (!name.is_empty()).then_some((name, description.trim_start()))
}

// Doxygen allows a space between @param and its direction. Other tags
// can include a heading, e.g. "@note Thread-safety:".
fn tagged_section<'a>(line: &'a str, schema: Option<&'a Schema>, lang: &str) -> (&'a str, &'a str) {
    if let Some(rest) = line.strip_prefix("@param")
        && rest.starts_with(['[', ' ', '\t'])
    {
        let rest = rest.trim_start();
        if lang != "kotlin"
            && let Some((direction, text)) = rest.strip_prefix('[').and_then(|s| s.split_once(']'))
            && matches!(direction, "in" | "out" | "in,out" | "in, out")
        {
            if direction == "out"
                && let Some(section) = schema.and_then(|s| {
                    s.sections
                        .iter()
                        .find(|s| field(&s.rules, "tag") == "@param[out]")
                })
            {
                return (&section.name, text);
            }
            return ("param", text);
        }
        return ("param", rest);
    }
    if let Some((section, _, text)) = schema
        .into_iter()
        .flat_map(|s| &s.sections)
        .filter_map(|section| {
            let tag = field(&section.rules, "tag");
            let text = line.strip_prefix(tag)?;
            (!tag.is_empty() && (text.is_empty() || text.starts_with(char::is_whitespace)))
                .then_some((section, tag, text))
        })
        .max_by_key(|(_, tag, _)| tag.len())
    {
        return (&section.name, text);
    }
    let tag = &line[1..];
    tag.split_once(char::is_whitespace).unwrap_or((tag, ""))
}

fn section_heading(label: &str, schema: Option<&Schema>, top_level: bool) -> bool {
    if label.starts_with(['-', '`', '*', '+']) || label.len() >= 100 {
        return false;
    }
    // Repair can add these headings even when a symbol has no schema.
    matches!(
        section_key(label).as_str(),
        "parameters" | "returns" | "errors" | "error handling" | "raises" | "purpose"
    ) || schema.map_or(top_level, |schema| {
        schema
            .sections
            .iter()
            .any(|s| s.name.eq_ignore_ascii_case(label))
            || schema
                .required
                .iter()
                .any(|s| s.eq_ignore_ascii_case(label))
    })
}

impl<'a> Comment<'a> {
    // Keep the Python delimiters for repair, but expose only the contents to
    // the schema and the caller. A repaired single-line literal may grow.
    fn from_raw(raw: &'a str, lang: &str) -> Self {
        if lang != "python" {
            return Self {
                body: raw,
                ..Self::default()
            };
        }
        let raw = raw.trim();
        let literal = raw.strip_prefix(['r', 'R', 'u', 'U']).unwrap_or(raw);
        let prefix = &raw[..raw.len() - literal.len()];
        let quote = if literal.starts_with('\'') {
            "'''"
        } else {
            "\"\"\""
        };
        let body = [quote, &quote[..1]]
            .into_iter()
            .find_map(|q| literal.strip_prefix(q)?.strip_suffix(q))
            .unwrap_or(literal);
        Self {
            body,
            python_literal: Some((prefix, quote)),
            ..Self::default()
        }
    }

    fn read(raw: &'a str, lang: &str, schema: Option<&Schema>, symbol: &Symbol) -> Self {
        let mut result = Self::from_raw(raw, lang);
        let doc = result.body;
        let mut current = String::new();
        let mut section_indent = 0;
        let mut entry_indent = None;
        let mut bare_parameters = false;
        let mut bare_candidates = BTreeMap::<String, Vec<usize>>::new();
        let mut active_param = None;
        let mut tentative = false;
        let markdown_title = schema.is_some_and(|s| {
            s.kind == "file"
                && s.required
                    .iter()
                    .any(|key| key.eq_ignore_ascii_case("Role Title"))
        });
        let mut fenced = false;
        let block = lang != "python" && doc.trim_start().starts_with("/*");
        let decorated = lang != "python" && doc.trim_start().starts_with("/**");
        let content = if block {
            let body = doc.trim().strip_suffix("*/").unwrap_or(doc.trim());
            body.strip_prefix("/**")
                .or_else(|| body.strip_prefix("/*"))
                .unwrap_or(body)
                .trim()
        } else {
            doc
        };
        let mut lines = content.lines().peekable();
        while let Some(raw) = lines.next() {
            let trimmed = raw.trim_start();
            if block && trimmed.is_empty() && lines.peek().is_none() {
                break;
            }
            let body = if lang == "python" {
                raw
            } else if lang == "toml" {
                trimmed.strip_prefix('#').unwrap_or(trimmed).trim_start()
            } else if block {
                if decorated {
                    trimmed
                        .strip_prefix('*')
                        .map_or(raw, |s| s.strip_prefix(' ').unwrap_or(s))
                } else {
                    raw
                }
            } else {
                trimmed
                    .strip_prefix("///")
                    .or_else(|| trimmed.strip_prefix("//"))
                    .map_or(raw, |s| s.strip_prefix(' ').unwrap_or(s))
            };
            let index = result.lines.len();
            result.lines.push(body);
            let line = body.trim();
            if line.is_empty() {
                if (active_param.is_none() || tentative) && !fenced {
                    entry_indent = None;
                }
                continue;
            }
            if line.starts_with("```") {
                fenced = !fenced;
            }
            let indent = body.len() - body.trim_start().len();
            // A link definition is independent prose even when indented
            // directly beneath the last (possibly obsolete) parameter.
            let reference = line.starts_with('[') && line.contains("]:");
            let continuation = !reference && entry_indent.is_some_and(|col| indent > col);
            let tagged = line.starts_with('@');
            let heading = if fenced || continuation {
                None
            } else if tagged {
                if lang == "kotlin" && line.starts_with("@receiver ") {
                    let name = if symbol.parameters.iter().any(|p| p == "@receiver") {
                        line
                    } else {
                        &line[1..]
                    };
                    Some(("param", name))
                } else {
                    Some(tagged_section(line, schema, lang))
                }
            } else if markdown_title && current.is_empty() && line.starts_with("# ") {
                Some(("Role Title", line[2..].trim()))
            } else if current == "role title"
                && markdown_title
                && !line.starts_with('#')
                && !line.starts_with("Purpose:")
            {
                Some(("Purpose", line))
            } else if let Some(label) = line.strip_prefix('#') {
                let label = label.trim_start_matches('#').trim();
                Some(label.split_once(':').unwrap_or((label, "")))
            } else {
                let top_level =
                    current.is_empty() || current == "summary" || indent <= section_indent;
                line.split_once(':').filter(|(label, _)| {
                    !(current == "parameters" && label.starts_with(char::is_lowercase))
                        && section_heading(label, schema, top_level)
                })
            };
            let value = if let Some((label, value)) = heading {
                section_indent = indent;
                entry_indent = None;
                current = section_key(label);
                result.parts.entry(current.clone()).or_insert_with(|| Part {
                    label: label.into(),
                    first: index,
                    ..Part::default()
                });
                value.trim()
            } else {
                if current.is_empty() {
                    current = "summary".into();
                    result.parts.insert(
                        current.clone(),
                        Part {
                            label: "Summary".into(),
                            first: index,
                            ..Part::default()
                        },
                    );
                }
                line
            };
            let part = result.parts.get_mut(&current).unwrap();
            part.last = index;
            if !continuation {
                // A bare key can also introduce prose. Infer a bare list from
                // declared parameters, never from a line becoming first after
                // the previous repair removed a bulleted entry.
                let marked = list_item(value).is_some();
                active_param = None;
                tentative = false;
                if !fenced
                    && !reference
                    && matches!(current.as_str(), "parameters" | "output parameters")
                    && let Some((name, _)) = parameter_entry(value, tagged)
                {
                    // Even a prose label owns its indented continuation.
                    // Remember its column independently of any earlier bullet.
                    entry_indent = Some(indent);
                    let bare =
                        !tagged && !marked && !value.starts_with('`') && indent <= section_indent;
                    let declared = symbol.parameters.iter().any(|p| p == name);
                    // Only delete a stale bullet with an explicit parameter
                    // signature. Labels and code spans also occur in prose.
                    let prose = list_item(value).is_some_and(|item| {
                        !item
                            .strip_prefix('`')
                            .and_then(|s| s.split_once('`'))
                            .is_some_and(|(signature, rest)| {
                                single_colon(signature).is_some()
                                    || rest.trim_start().starts_with(':')
                            })
                    });
                    if declared || !bare && !prose {
                        active_param = Some(result.params.entry(name.into()).or_default());
                        bare_parameters |= bare;
                    } else if bare
                        && value[name.len()..]
                            .strip_prefix(':')
                            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
                        && !matches!(
                            name.to_ascii_lowercase().as_str(),
                            "note"
                                | "notes"
                                | "warning"
                                | "example"
                                | "tip"
                                | "caution"
                                | "important"
                        )
                    {
                        tentative = true;
                        active_param = Some(bare_candidates.entry(name.into()).or_default());
                    }
                } else if !fenced && marked {
                    entry_indent = Some(indent);
                }
            }
            if let Some(indices) = &mut active_param {
                indices.push(index);
            }
            if !value.is_empty() {
                if part.value_start.is_none() {
                    part.value_start = body.rfind(value).map(|column| (index, column));
                }
                if !part.text.is_empty() {
                    // Validate a wrapped list item as one entry. The original
                    // physical lines remain untouched for repair.
                    part.text.push(if continuation { ' ' } else { '\n' });
                }
                part.text.push_str(value);
            }
        }
        if bare_parameters {
            for (name, indices) in bare_candidates {
                result.params.entry(name).or_default().extend(indices);
            }
        }
        result
    }

    fn value(&self, key: &str) -> &str {
        self.parts.get(key).map_or("", |p| p.text.as_str())
    }

    // Compare and insert the same source spelling. Python will decode these
    // escapes when it reads the docstring, leaving the annotation intact.
    fn type_text<'t>(&self, ty: &'t str) -> Cow<'t, str> {
        let mut value = Cow::Borrowed(ty);
        if let Some((prefix, quote)) = self.python_literal {
            if !prefix.eq_ignore_ascii_case("r") && ty.contains('\\') {
                value = Cow::Owned(ty.replace('\\', "\\\\"));
            }
            if !prefix.eq_ignore_ascii_case("r") && ty.contains(quote) {
                let delimiter = &quote[..1];
                value = Cow::Owned(value.replace(delimiter, &format!("\\{delimiter}")));
            }
        }
        value
    }

    fn audit(&self, s: &Symbol, schema: Option<&Schema>) -> Vec<(&'static str, String)> {
        let mut issues = vec![];
        if self.parts.is_empty() {
            issues.push(("missing_comment", s.kind.clone()));
        }
        for (key, part) in &self.parts {
            if placeholder(&part.text) {
                let label = schema
                    .and_then(|schema| {
                        schema
                            .sections
                            .iter()
                            .find(|s| section_key(&s.name) == *key)
                    })
                    .map_or(&part.label, |s| &s.name);
                issues.push(("placeholder", label.clone()));
            }
        }
        if !s.short_kdoc
            && let Some(schema) = schema
        {
            if schema.blank_line_between_sections && schema.format == "kdoc_block" {
                let mut ordered: Vec<_> = self.parts.iter().collect();
                ordered.sort_by_key(|(_, part)| part.first);
                for pair in ordered.windows(2) {
                    let (key, part) = pair[1];
                    if !self.lines[part.first - 1].trim().is_empty()
                        && !(is_stakeholder_section(Some(schema), key)
                            && is_stakeholder_section(Some(schema), pair[0].0))
                    {
                        issues.push(("missing_blank_line", part.label.clone()));
                    }
                }
            }
            for name in &schema.required {
                if !self.parts.contains_key(&section_key(name)) {
                    issues.push(("missing_section", name.clone()));
                }
            }
            for section in &schema.sections {
                if let Some(part) = self.parts.get(&section_key(&section.name))
                    && !placeholder(&part.text)
                    && let Some(problem) = section.violation(&part.text)
                {
                    issues.push(("invalid_section", format!("{} — {problem}", section.name)));
                }
            }
        }
        if accepts_parameters(s) {
            for p in &s.parameters {
                if !s.short_kdoc && !self.params.contains_key(p) {
                    issues.push(("missing_parameter", p.clone()));
                }
            }
            for p in self.params.keys() {
                if !s.destructured && !s.parameters.contains(p) {
                    issues.push(("unknown_parameter", p.clone()));
                }
            }
        }
        if callable(s) {
            let (ret, errors) = signature(s);
            let returns = self.value("returns");
            let void_description = self.parts.get("returns").is_some_and(|part| {
                self.lines[part.first].trim_start().starts_with("@return")
                    && returns.starts_with("None (void)")
            });
            if !s.inferred_return
                && ((!s.short_kdoc || self.parts.contains_key("returns"))
                    && ret.is_some() == (absent(returns) || void_description)
                    || self
                        .parts
                        .get("returns")
                        .and_then(Part::documented_type)
                        .is_some_and(|ty| ret.map(|t| self.type_text(t)).as_deref() != Some(ty)))
            {
                issues.push(("return_drift", ret.unwrap_or("None").into()));
            }
            // Doxygen @retval describes status codes returned by a non-void
            // function, independent of exception or Result-based failures.
            let status_codes = ret.is_some()
                && self
                    .parts
                    .get("errors")
                    .is_some_and(|part| self.lines[part.first].trim_start().starts_with("@retval"));
            if (!s.short_kdoc
                && errors
                && absent(self.value("errors"))
                && absent(self.value("error handling")))
                || (!errors && !status_codes && !absent(self.value("errors")))
            {
                issues.push(("error_drift", "error conditions".into()));
            }
        }
        issues
    }

    fn render(
        &self,
        s: &Symbol,
        schema: Option<&Schema>,
        lang: &str,
        indent: &str,
        raw: &str,
    ) -> Result<String> {
        if s.short_kdoc && raw.trim().is_empty() {
            return Ok(format!("{indent}/** [description] */\n"));
        }
        let schema = schema.filter(|_| !s.short_kdoc);
        let mut labels = schema.map(|v| v.required.clone()).unwrap_or_default();
        if labels.is_empty() && self.parts.is_empty() {
            labels.push("Purpose".into());
        }
        let (ret, errors) = signature(s);
        if accepts_parameters(s) {
            for (name, needed) in [
                (
                    "Parameters",
                    !s.parameters.is_empty() || !self.params.is_empty(),
                ),
                (
                    "Returns",
                    callable(s) && (ret.is_some() || self.parts.contains_key("returns")),
                ),
                (
                    "Errors",
                    callable(s)
                        && errors
                        && !self.parts.contains_key("error handling")
                        && !labels.iter().any(|n| section_key(n) == "error handling"),
                ),
            ] {
                if needed
                    && (!s.short_kdoc || self.parts.contains_key(&section_key(name)))
                    && !labels.iter().any(|n| section_key(n) == section_key(name))
                {
                    labels.push(name.into());
                }
            }
        }
        let indent = s.body_indent.as_deref().unwrap_or(indent);
        if labels.len() > 256
            || s.name.len() > 1024
            || s.parameters.len() > 512
            || indent.len() > 1024
        {
            return Err(invalid("documentation template expansion too large"));
        }

        // Keep the original lines in place. Remove only obsolete parameter
        // entries and insert new entries within their existing section.
        let spaced = schema.is_some_and(|schema| schema.blank_line_between_sections);
        let mut lines: Vec<_> = self.lines.iter().map(|l| Some(l.to_string())).collect();
        let mut flags: Vec<LineFlag> = vec![LineFlag::default(); self.lines.len()];
        for (key, part) in &self.parts {
            if part.first < flags.len() {
                flags[part.first] = LineFlag {
                    start: true,
                    stakeholder: is_stakeholder_section(schema, key),
                };
            }
        }
        let flag_for = |key: &str| LineFlag {
            start: true,
            stakeholder: is_stakeholder_section(schema, key),
        };
        let mut append: Vec<(String, LineFlag)> = vec![];
        let mut insert = vec![];
        for label in labels {
            let key = section_key(&label);
            let existing = self.parts.get(&key);
            match key.as_str() {
                "parameters" if accepts_parameters(s) => {
                    let tagged = existing.is_some_and(|part| {
                        self.lines[part.first].trim_start().starts_with("@param")
                    });
                    for (name, indices) in &self.params {
                        if !s.destructured && !s.parameters.contains(name) {
                            for &i in indices {
                                lines[i] = existing
                                    .filter(|part| !tagged && part.first == i)
                                    .map(|part| format!("{}:", part.label));
                            }
                        }
                    }
                    let mut missing = s
                        .parameters
                        .iter()
                        .filter(|n| !self.params.contains_key(*n))
                        .map(|n| {
                            if lang == "python" {
                                format!("{indent}    {n}: [description]")
                            } else if n == "@receiver" {
                                "@receiver [description]".to_string()
                            } else if tagged && n.contains(' ') {
                                format!("@param [{n}] [description]")
                            } else if tagged {
                                format!("@param {n} [description]")
                            } else {
                                format!("- `{n}`: [description]")
                            }
                        })
                        .peekable();
                    if tagged {
                        insert.extend(missing);
                    } else if let Some(part) = existing
                        && lines[part.first].is_some()
                    {
                        if s.parameters.is_empty()
                            && !self.params.is_empty()
                            && lines[part.first]
                                .as_deref()
                                .unwrap()
                                .split_once(':')
                                .is_none_or(|(_, value)| value.trim().is_empty())
                            && lines[part.first + 1..=part.last]
                                .iter()
                                .flatten()
                                .all(|l| l.trim().is_empty())
                        {
                            lines[part.first] = schema
                                .filter(|schema| {
                                    schema.required.iter().any(|name| section_key(name) == key)
                                })
                                .map(|_| format!("{}: None", part.label));
                        } else if absent(&part.text) && !s.parameters.is_empty() {
                            lines[part.first] = Some(format!("{}:", part.label));
                        }
                        insert.extend(missing);
                    } else if s.parameters.is_empty() && !s.destructured {
                        append.push((format!("{label}: None"), flag_for(&key)));
                    } else if missing.peek().is_some() {
                        append.push((format!("{label}:"), flag_for(&key)));
                        append.extend(missing.map(|line| (line, LineFlag::default())));
                    }
                }
                "returns" if s.inferred_return => {
                    if existing.is_none() {
                        append.push((format!("{label}: [description]"), flag_for(&key)));
                    }
                }
                "returns" | "errors" if callable(s) => {
                    let value = if key == "returns" {
                        ret.map_or_else(|| "None".into(), |ty| format!("`{}`", self.type_text(ty)))
                    } else if errors {
                        "[error conditions]".into()
                    } else {
                        "None".into()
                    };
                    if let Some(part) = existing {
                        if part.text.is_empty() && !absent(&value) {
                            let heading = self.lines[part.first].trim_end();
                            lines[part.first] = Some(if heading.trim_start().starts_with('@') {
                                format!("{heading} {value}")
                            } else {
                                format!("{}: {value}", part.label)
                            });
                        } else if let Some((first, column)) = part.value_start
                            && ((absent(&part.text) && !absent(&value))
                                || (key == "returns"
                                    && part.documented_type().is_some()
                                    && part.text != value))
                        {
                            // The logical value can span several physical lines.
                            // Keep explanatory prose following an absence marker.
                            let line = self.lines[first];
                            let suffix = absence_suffix(&line[column..])
                                .filter(|s| s.chars().any(char::is_alphanumeric))
                                .unwrap_or_default();
                            lines[first] = Some(format!("{}{value}{suffix}", &line[..column]));
                            if part.documented_type().is_some() {
                                lines[first + 1..=part.last].fill(None);
                            }
                        }
                    } else {
                        append.push((format!("{label}: {value}"), flag_for(&key)));
                    }
                }
                _ if existing.is_none() => {
                    let heading = schema.is_some_and(|schema| {
                        schema.kind == "file"
                            && schema.required.iter().any(|label| label == "Role Title")
                    });
                    if heading && label == "Role Title" {
                        lines.insert(0, Some("# [description]".into()));
                        flags.insert(0, LineFlag::default());
                    } else if heading && !is_stakeholder_section(schema, &key) {
                        append.push((format!("## {label}: [description]"), flag_for(&key)));
                    } else {
                        append.push((format!("{label}: [description]"), flag_for(&key)));
                    }
                }
                _ => {}
            }
        }
        if !insert.is_empty() {
            let i = self.parts["parameters"].last + 1;
            let count = insert.len();
            lines.splice(i..i, insert.into_iter().map(Some));
            flags.splice(i..i, vec![LineFlag::default(); count]);
        }
        let mut combined: Vec<(String, LineFlag)> = lines
            .into_iter()
            .zip(flags)
            .filter_map(|(line, flag)| line.map(|line| (line, flag)))
            .collect();
        combined.extend(append);
        if combined.iter().all(|(line, _)| line.trim().is_empty()) {
            combined.push((
                "Purpose: [description]".into(),
                LineFlag {
                    start: true,
                    stakeholder: false,
                },
            ));
        }
        let lines: Vec<String> = if spaced {
            let mut out: Vec<String> = Vec::with_capacity(combined.len());
            let mut stakeholder = false;
            for (line, flag) in combined {
                if flag.start {
                    if !out.is_empty()
                        && !out.last().is_some_and(|line| line.trim().is_empty())
                        && !(flag.stakeholder && stakeholder)
                    {
                        out.push(String::new());
                    }
                    stakeholder = flag.stakeholder;
                }
                out.push(line);
            }
            out
        } else {
            combined.into_iter().map(|(line, _)| line).collect()
        };
        if lines.len() == self.lines.len()
            && lines.iter().zip(self.lines.iter()).all(|(a, b)| a == b)
        {
            return Ok(raw.into());
        }
        if let Some((prefix, quote)) = self.python_literal {
            // Raw strings retain backslashes. Switch delimiters instead of
            // escaping a triple quote that belongs to the annotation.
            let quote =
                if prefix.eq_ignore_ascii_case("r") && lines.iter().any(|l| l.contains(quote)) {
                    if quote.starts_with('"') {
                        "'''"
                    } else {
                        "\"\"\""
                    }
                } else {
                    quote
                };
            let mut out = if raw.is_empty() {
                indent.to_owned()
            } else {
                String::new()
            };
            out.push_str(prefix);
            out.push_str(quote);
            for (i, line) in lines.iter().enumerate() {
                if line.contains(quote) || line.contains(['\r', '\n']) {
                    return Err(invalid("unsafe docstring content"));
                }
                if i != 0 {
                    out.push('\n');
                    if !line.trim().is_empty() && !line.starts_with(indent) {
                        out.push_str(indent);
                    }
                }
                out.push_str(if i + 1 == lines.len() {
                    line
                } else {
                    line.trim_end()
                });
                if out.len() as u64 > MAX_QUERY_FILE_BYTES {
                    return Err(invalid("docstring exceeds file limit"));
                }
            }
            out.push_str(quote);
            if raw.is_empty() {
                out.push('\n');
            }
            return Ok(out);
        }
        let (open, prefix, close) = match raw.trim_start() {
            _ if lang == "wgsl" => ("", "// ", ""),
            _ if lang == "toml" => ("", "# ", ""),
            _ if s.kind == "file" && s.name.ends_with(".gradle.kts") => ("", "// ", ""),
            text if text.starts_with("///") => ("", "/// ", ""),
            text if text.starts_with("/**") => ("/**", " * ", " */"),
            text if text.starts_with("/*") => ("/*", "", "*/"),
            _ if lang == "goose" && s.kind != "file" => ("", "// ", ""),
            _ if lang == "swift" => ("", "/// ", ""),
            _ if lang == "rust" && schema.is_none_or(|s| s.format != "multi_line_block") => {
                ("", "/// ", "")
            }
            _ if lang == "rust" || s.kind == "file" => ("/*", "", "*/"),
            _ => ("/**", " * ", " */"),
        };
        let block_comment = !close.is_empty();
        let mut out = String::new();
        if !open.is_empty() {
            out.push_str(&format!("{indent}{open}\n"));
        }
        for line in lines {
            if line.contains(['\n', '\r'])
                || block_comment && (line.contains("*/") || line.contains("/*"))
            {
                return Err(invalid("unsafe comment content"));
            }
            if (out.len() + indent.len() + prefix.len() + line.len() + 1) as u64
                > MAX_QUERY_FILE_BYTES
            {
                return Err(invalid("rendered documentation exceeds file limit"));
            }
            out.push_str(format!("{indent}{prefix}{line}").trim_end());
            out.push('\n');
        }
        if !close.is_empty() {
            out.push_str(&format!("{indent}{close}\n"));
        }
        Ok(out)
    }
}

struct RustFileContext {
    types: BTreeSet<String>,
    members: BTreeSet<String>,
    infallible_new: bool,
}

impl RustFileContext {
    fn build(declarations: &[Symbol], masked: &str) -> Self {
        let mut types = BTreeSet::new();
        let mut infallible_new = false;
        for decl in declarations {
            if matches!(decl.kind.as_str(), "struct" | "enum" | "trait") {
                types.insert(decl.name.clone());
            }
            if matches!(decl.kind.as_str(), "function" | "method") && decl.name == "new" {
                let (_, has_error) = signature(decl);
                if !has_error {
                    infallible_new = true;
                }
            }
        }
        let members = extract_rust_member_names(masked);
        Self {
            types,
            members,
            infallible_new,
        }
    }
}

fn extract_rust_decl_names(masked: &str) -> BTreeSet<String> {
    static DECL_NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:fn|struct|enum|trait|type|const|static|mod)\s+([A-Za-z_][A-Za-z0-9_]*)")
            .unwrap()
    });
    DECL_NAME
        .captures_iter(masked)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_owned()))
        .collect()
}

fn extract_rust_member_names(masked: &str) -> BTreeSet<String> {
    static MEMBER_NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:fn|const|type|static)\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()
    });
    MEMBER_NAME
        .captures_iter(masked)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_owned()))
        .collect()
}

fn extract_mod_bullets(raw: &str) -> Vec<(String, String)> {
    static BULLET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*-\s+`([A-Za-z_][A-Za-z0-9_]*)`:\s*(.+)$").unwrap());
    let mut out = Vec::new();
    for line in raw.lines() {
        let cleaned = line.trim().trim_start_matches('*').trim_start_matches('/');
        if let Some(c) = BULLET.captures(cleaned) {
            out.push((c[1].to_owned(), c[2].trim().to_owned()));
        }
    }
    out
}

fn first_summary_sentence(parsed: &Comment<'_>) -> Option<String> {
    let raw = ["purpose", "description"]
        .into_iter()
        .map(|k| parsed.value(k))
        .find(|v| !v.trim().is_empty())?;
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let bytes = collapsed.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'.' && (i + 1 == bytes.len() || bytes[i + 1].is_ascii_whitespace()) {
            return Some(collapsed[..=i].to_owned());
        }
    }
    Some(collapsed)
}

fn rust_item_body(masked: &str, start: usize) -> &str {
    let tail = &masked[start.min(masked.len())..];
    let mut depth = 0usize;
    let mut opened = false;
    for (idx, b) in tail.bytes().enumerate() {
        match b {
            b';' if !opened => return &tail[..=idx],
            b'{' => {
                depth += 1;
                opened = true;
            }
            b'}' if opened => {
                depth -= 1;
                if depth == 0 {
                    return &tail[..=idx];
                }
            }
            _ => {}
        }
    }
    tail
}

fn has_rust_test_attr(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("#[test]")
        || t.starts_with("#[test(")
        || t.starts_with("#[cfg(test)]")
        || t.contains("cfg(all(test,")
        || t.contains("cfg(any(test,")
        || (t.starts_with("#[") && (t.contains("::test]") || t.contains("::test(")))
}

fn is_exempt_test_symbol(
    path: &str,
    lang: &str,
    text: &str,
    masked: Option<&str>,
    symbol: &Symbol,
) -> bool {
    if lang == "rust" {
        if path.starts_with("tests/") || path.contains("/tests/") {
            return true;
        }
        let src = masked.unwrap_or(text);
        let start = symbol.start.min(src.len());
        // `symbols::scan` sets `symbol.start` at the first leading attribute
        // (`#[cfg(test)]`, `#[test]`, etc.), so inspect both the leading
        // attribute lines starting at `symbol.start` and any attributes right
        // before `symbol.start` (e.g., when a doc comment sits between an
        // attribute and the declaration).
        let leading_attrs = src[start..].lines().take_while(|l| {
            let t = l.trim();
            t.is_empty() || t.starts_with('#')
        });
        if leading_attrs.into_iter().any(has_rust_test_attr) {
            return true;
        }
        let before = &src[..start];
        let preceding_attrs = before.lines().rev().take_while(|l| {
            let t = l.trim();
            t.is_empty() || t.starts_with('#')
        });
        if preceding_attrs.into_iter().any(has_rust_test_attr) {
            return true;
        }
        // Check every enclosing `#[cfg(test)]` block in `before` using the
        // literal-and-comment-masked source so braces inside strings/comments
        // cannot break nesting, and stop on `;` before `{` so `#[cfg(test)]
        // use ...;` or `mod tests;` never leaks into following production code.
        for (cfg_pos, _) in before.match_indices("#[cfg(test)]") {
            let tail = &before[cfg_pos..];
            let mut depth = 0i32;
            let mut opened = false;
            let mut closed = false;
            for b in tail.bytes() {
                match b {
                    b';' if !opened => {
                        closed = true;
                        break;
                    }
                    b'{' => {
                        depth += 1;
                        opened = true;
                    }
                    b'}' if opened => {
                        depth -= 1;
                        if depth == 0 {
                            closed = true;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if opened && !closed && depth > 0 {
                return true;
            }
        }
    }
    if lang == "kotlin"
        && (path.contains("/src/test/")
            || path.contains("/src/androidTest/")
            || path.starts_with("src/test/"))
    {
        return true;
    }
    false
}

fn section_text(parsed: &Comment<'_>, raw: &str, key: &str) -> String {
    let val = parsed.value(key);
    if !val.trim().is_empty() {
        return val.to_owned();
    }
    let needle = format!("{key}:");
    let mut collecting = false;
    let mut buf = Vec::new();
    for line in raw.lines() {
        let cleaned = line
            .trim()
            .trim_start_matches("/**")
            .trim_start_matches("/*")
            .trim_end_matches("*/")
            .trim_start_matches('*')
            .trim_start_matches('/')
            .trim();
        if cleaned.is_empty() {
            if collecting {
                break;
            }
            continue;
        }
        let lower = cleaned.to_ascii_lowercase();
        if !collecting {
            if let Some(rest) = lower.strip_prefix(&needle) {
                collecting = true;
                let orig_rest = cleaned[needle.len()..].trim();
                if !orig_rest.is_empty() {
                    buf.push(orig_rest);
                }
                let _ = rest;
            }
        } else if let Some((head, _)) = cleaned.split_once(':')
            && !head.is_empty()
            && head.len() < 40
            && head.chars().next().is_some_and(char::is_uppercase)
            && head
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '/' | '-' | '&'))
        {
            break;
        } else {
            buf.push(cleaned);
        }
    }
    buf.join(" ")
}

fn contains_positive_error_claim(section_lower: &str) -> bool {
    for needle in ["returns an error", "returns err("] {
        let mut search_from = 0;
        while let Some(rel) = section_lower[search_from..].find(needle) {
            let pos = search_from + rel;
            let clause_start = section_lower[..pos]
                .rfind(['.', ';'])
                .map_or(0, |i| i + 1)
                .max(pos.saturating_sub(48));
            let prefix = &section_lower[clause_start..pos];
            let negated = prefix.contains("not ")
                || prefix.contains("never ")
                || prefix.contains("no ")
                || prefix.contains("cannot ")
                || prefix.contains("can't ")
                || prefix.contains("doesn't ")
                || prefix.contains("none")
                || prefix.contains("infallible");
            if !negated {
                return true;
            }
            search_from = pos + needle.len();
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn honesty_issues(
    path: &str,
    lang: &str,
    text: &str,
    masked: Option<&str>,
    symbol: &Symbol,
    parsed: &Comment<'_>,
    raw: &str,
    rust_ctx: Option<&RustFileContext>,
) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let lower = raw.to_ascii_lowercase();
    if lower.contains(" the the ") {
        out.push((
            "comment_doubled_word",
            "comment contains a doubled word ('the the')".into(),
        ));
    }
    if lower.contains("not applicable is returned") {
        out.push((
            "comment_not_applicable_none",
            "comment says 'Not applicable is returned' where 'None is returned' is intended".into(),
        ));
    }
    if raw
        .lines()
        .any(|l| l.trim_start().starts_with("- `") && l.contains(") -> "))
    {
        out.push((
            "comment_broken_param",
            "parameter description swallowed a return type ('->')".into(),
        ));
    }
    let body = if lang == "rust" {
        let src = masked.unwrap_or(text);
        rust_item_body(src, symbol.start)
    } else {
        let end = (symbol.start + 1200).min(text.len());
        let mut snippet_end = end;
        while !text.is_char_boundary(snippet_end) && snippet_end > symbol.start {
            snippet_end -= 1;
        }
        &text[symbol.start.min(text.len())..snippet_end]
    };
    let claims_pure = lower.contains("no observable side effect")
        || lower.contains("performs no i/o")
        || lower.contains("is pure.");
    if claims_pure {
        let does_io = path.contains("/infrastructure/")
            && [
                "std::fs::",
                "File::",
                "OpenOptions",
                "UnixStream",
                "UnixListener",
                "Command::new",
                "Connection::open",
                "std::env::",
                "SystemTime::now",
                "std::process::exit",
            ]
            .iter()
            .any(|needle| body.contains(needle))
            || [
                "std::process::exit",
                "SystemTime::now",
                "UnixListener::bind",
                "Command::new",
            ]
            .iter()
            .any(|needle| body.contains(needle));
        if does_io {
            out.push((
                "comment_false_purity",
                "comment claims pure / no I/O, but function performs I/O, process, env, or clock access".into(),
            ));
        }
    }
    if lang == "rust" && callable(symbol) {
        let tx = section_text(parsed, raw, "transaction management").to_ascii_lowercase();
        let tx_handling = section_text(parsed, raw, "transaction handling").to_ascii_lowercase();
        let claims_readonly_tx = [tx.as_str(), tx_handling.as_str()].iter().any(|v| {
            v.contains("only reads the log and changes nothing")
                || v.contains("only reads") && v.contains("changes nothing")
        });
        if claims_readonly_tx
            && [
                ".append(",
                ".rewrite(",
                ".write_all(",
                ".truncate(",
                "fs::write(",
                "fs::rename(",
                "fs::remove_",
            ]
            .iter()
            .any(|needle| body.contains(needle))
        {
            out.push((
                "comment_false_purity",
                "comment claims read-only / changes nothing, but method performs writes or mutations"
                    .into(),
            ));
        }

        if let Some(ret) = symbol.return_type.as_deref() {
            let returns_borrow = ret.contains('&') || ret.contains("<'");
            if returns_borrow {
                let lifetimes = section_text(parsed, raw, "lifetimes").to_ascii_lowercase();
                if lifetimes.contains("nothing borrowed is returned") {
                    out.push((
                        "comment_false_lifetime",
                        format!(
                            "Lifetimes claims nothing borrowed is returned, but return type `{ret}` borrows data"
                        ),
                    ));
                }
            }
        }

        let (_, has_error) = signature(symbol);
        let returns_result_alias = symbol
            .return_type
            .as_deref()
            .is_some_and(|r| r.contains("Result<") || r.ends_with("Result"));
        if !has_error && !returns_result_alias {
            for key in ["input validation", "error handling", "errors"] {
                let section_lower = section_text(parsed, raw, key).to_ascii_lowercase();
                if !section_lower.is_empty() && contains_positive_error_claim(&section_lower) {
                    out.push((
                        "comment_false_infallible_error",
                        format!(
                            "function `{}` is infallible, but `{key}` claims it returns an error",
                            symbol.name
                        ),
                    ));
                    break;
                }
            }
        }
    }
    if lang == "rust"
        && let Some(ctx) = rust_ctx
    {
        if matches!(symbol.kind.as_str(), "struct" | "enum" | "trait") && ctx.infallible_new {
            let iv = section_text(parsed, raw, "input validation").to_ascii_lowercase();
            let target_ref = format!("`{}::new`", symbol.name.to_ascii_lowercase());
            if iv.contains(&target_ref) && contains_positive_error_claim(&iv) {
                out.push((
                    "comment_false_infallible_error",
                    format!(
                        "Input Validation claims `{}::new` returns an error, but `new` is infallible",
                        symbol.name
                    ),
                ));
            }
        }
        static MEMBER_REF: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"`([A-Z][A-Za-z0-9_]*)::([a-z_][a-z0-9_]*)`").unwrap());
        const STANDARD_TRAIT_METHODS: &[&str] = &[
            "default", "clone", "fmt", "eq", "cmp", "from", "into", "try_from", "as_ref", "drop",
        ];
        for cap in MEMBER_REF.captures_iter(raw) {
            let ty = &cap[1];
            let meth = &cap[2];
            if ctx.types.contains(ty)
                && !ctx.members.contains(meth)
                && !STANDARD_TRAIT_METHODS.contains(&meth)
            {
                out.push((
                    "comment_unknown_member_ref",
                    format!(
                        "comment references `{ty}::{meth}`, which is not declared in this file"
                    ),
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_preserves_empty_tag_spelling_and_inline_explanations() {
        for (lang, src, raw, expected) in [
            (
                "rust",
                "pub fn check() -> Result<(), ()> { Ok(()) }",
                "/// Returns: None. Never returns early.\n/// Errors: None. The caller checks the input.\n",
                [
                    "Returns: `Result<(), ()>`. Never returns early.",
                    "Errors: [error conditions]. The caller checks the input.",
                ],
            ),
            (
                "kotlin",
                "public fun f(x: Int): Int { error(\"boom\") }",
                "/**\n * @param\n * @return\n * @throws\n */\n",
                ["@return `Int`", "@throws [error conditions]"],
            ),
        ] {
            let s = symbols::scan(src, lang).unwrap().remove(0);
            let repair = |raw: &str| {
                Comment::read(raw, lang, None, &s)
                    .render(&s, None, lang, "", raw)
                    .unwrap()
            };
            let fixed = repair(raw);
            for fragment in expected {
                assert!(fixed.contains(fragment), "{fixed}");
            }
            assert_eq!(repair(&fixed), fixed);
        }
    }

    #[test]
    fn repair_preserves_prose_with_labels_and_code_spans() {
        let raw = "/// Parameters:\n/// - Warning: Never cache payment tokens.\n/// - `None` means the account is closed.\n/// - `old`: Gone.\n";
        let s = symbols::scan("fn reset() {}", "rust").unwrap().remove(0);
        let parsed = Comment::read(raw, "rust", None, &s);
        assert_eq!(
            parsed.render(&s, None, "rust", "", raw).unwrap(),
            raw.replace("/// - `old`: Gone.\n", "")
        );
    }

    #[test]
    fn inferred_results_and_bracketed_parameters_survive_kdoc_repair() {
        for src in [
            "private fun check(item: Int) = 1",
            "private fun check(item: Int): Int = item",
        ] {
            let s = symbols::scan(src, "kotlin").unwrap().remove(0);
            let raw = "/**\n * @param [item] Loan ID\n * @return `Int`\n */\n";
            let parsed = Comment::read(raw, "kotlin", None, &s);
            assert!(parsed.audit(&s, None).is_empty());
            assert_eq!(parsed.render(&s, None, "kotlin", "", raw).unwrap(), raw);
        }
        let s = symbols::scan("private fun check() = 1", "kotlin")
            .unwrap()
            .remove(0);
        let raw = "/** @return `Int` */";
        assert!(
            Comment::read(raw, "kotlin", None, &s)
                .audit(&s, None)
                .is_empty()
        );
    }

    #[test]
    fn extension_receiver_is_independent_of_a_parameter_named_receiver() {
        let s = symbols::scan("fun String.toLabel(receiver: Int) {}", "kotlin")
            .unwrap()
            .remove(0);
        assert_eq!(s.parameters, ["@receiver", "receiver"]);
        let raw = "/**\n * @param [receiver] Loan ID\n */\n";
        let doc = Comment::read(raw, "kotlin", None, &s);
        assert_eq!(
            doc.audit(&s, None),
            [("missing_parameter", "@receiver".into())]
        );
        let both = raw.replace(" */", " * @receiver Current label\n */");
        assert!(
            Comment::read(&both, "kotlin", None, &s)
                .audit(&s, None)
                .is_empty()
        );
    }

    #[test]
    fn audit_checks_declared_limits_and_missing_metadata() {
        let mut section = Section {
            name: "Purpose".into(),
            required: true,
            kind: "text".into(),
            validation: "min_length:4".into(),
            rules: "max_words = 5".parse().unwrap(),
        };
        assert!(section.violation("Too short.").is_some());
        assert!(
            section
                .violation("Returns the outstanding loan count.")
                .is_none()
        );
        assert!(
            section
                .violation("Returns the number of outstanding loans.")
                .is_some()
        );
        section.validation = "min_items:2".into();
        assert!(section.violation("- First").is_some());
        assert!(section.violation("- First\n- Second").is_none());
        section.name = "Created_on".into();
        section.kind = "stakeholder_metadata".into();
        section.validation.clear();
        section.rules = "format='DD-MMM-YYYY'".parse().unwrap();
        for date in ["N/A", "11st-Jul-2026", "2026-07-11"] {
            assert!(section.violation(date).is_some());
        }
        for date in [
            "1st-Jul-2026",
            "11th-Jul-2026",
            "22nd-Jul-2026",
            "23rd-Jul-2026",
        ] {
            assert!(section.violation(date).is_none());
        }
    }

    #[test]
    fn repair_preserves_human_prose_and_updates_standalone_types() {
        let text = "pub fn size(id: u8) -> u32 { 0 }";
        let s = symbols::scan(text, "rust").unwrap().remove(0);
        for (before, after) in [
            ("`None` when unavailable.", "`None` when unavailable."),
            ("`u64`", "`u32`"),
        ] {
            let raw = format!("/// Returns:\n///     {before}\n");
            let comment = Comment::read(&raw, "rust", None, &s);
            let output = comment.render(&s, None, "rust", "", &raw).unwrap();
            assert!(output.starts_with(&format!("/// Returns:\n///     {after}\n")));
            assert!(output.contains("`id`: [description]"));
        }
    }

    #[test]
    fn removing_the_last_obsolete_parameter_removes_optional_heading() {
        let s = symbols::scan("fn reset() {}", "rust").unwrap().remove(0);
        let raw = "/// Clear all loans.\n/// Parameters:\n/// - `old`: unused\n";
        let comment = Comment::read(raw, "rust", None, &s);
        assert_eq!(
            comment.render(&s, None, "rust", "", raw).unwrap(),
            "/// Clear all loans.\n"
        );
    }

    #[test]
    fn doxygen_void_explanations_match_void_signatures() {
        for text in [
            "None (void): the helper reports nothing.",
            "None (void); prints the diagnostic.",
        ] {
            let raw = format!("/** @return {text} */\n");
            for (ty, drift) in [("void", false), ("int", true)] {
                let s = symbols::scan(&format!("{ty} release(void);"), "c")
                    .unwrap()
                    .remove(0);
                let issues = Comment::read(&raw, "c", None, &s).audit(&s, None);
                assert_eq!(
                    issues.iter().any(|(code, _)| *code == "return_drift"),
                    drift
                );
            }
        }
    }

    #[test]
    fn repaired_lines_do_not_end_with_spaces() {
        let s = symbols::scan("fn reset(id: u8) {}", "rust")
            .unwrap()
            .remove(0);
        for raw in [
            "/// Reset.  \n///\n",
            "/**\n * Reset.   \n *\n */\n",
            "/*\nReset. \n\n*/\n",
        ] {
            let out = Comment::read(raw, "rust", None, &s)
                .render(&s, None, "rust", "    ", raw)
                .unwrap();
            assert!(out.lines().all(|l| l == l.trim_end()), "{out}");
        }
    }

    #[test]
    fn sdk_conventions_prefer_composition_root_schemas() {
        for kind in ["file", "class", "method", "function"] {
            let expected = format!("kotlin-sdk/comment-structures/composition_root/{kind}.toml");
            let api =
                format!("kotlin-sdk/comment-structures/modules/_template/api/errors/{kind}.toml");
            let path =
                "android/build-logic/convention/src/main/kotlin/sdk/SamplelibSdkFirewallPlugin.kt";
            assert_eq!(closest(&[&api, &expected], path), Some(expected.as_str()));
        }
    }

    #[test]
    fn inline_parameter_policy_survives_removal_of_the_last_entry() {
        let s = symbols::scan("pub fn reset() {}", "rust")
            .unwrap()
            .remove(0);
        let raw = "/// Parameters: Keep the seven-year retention policy.\n/// - `old`: Loan ID.\n";
        let parsed = Comment::read(raw, "rust", None, &s);
        let repaired = parsed.render(&s, None, "rust", "", raw).unwrap();
        assert_eq!(
            repaired,
            "/// Parameters: Keep the seven-year retention policy.\n"
        );
    }

    #[test]
    fn indented_bullets_after_a_note_belong_to_parameters() {
        let s = symbols::scan("pub fn reset(item: u8) {}", "rust")
            .unwrap()
            .remove(0);
        let raw = "/// Parameters:\n/// note: keep this.\n///\n///   - `old`: Obsolete.\n///   - `item`: Valid.\n";
        let parsed = Comment::read(raw, "rust", None, &s);
        let repaired = parsed.render(&s, None, "rust", "", raw).unwrap();
        assert_eq!(repaired, raw.replace("///   - `old`: Obsolete.\n", ""));
        assert!(
            Comment::read(&repaired, "rust", None, &s)
                .audit(&s, None)
                .is_empty()
        );
    }

    #[test]
    fn kotlin_helpers_and_overrides_keep_short_kdoc() {
        let raw = "/** Returns whether the configuration is a test. */\n";
        for modifier in ["private", "public override", "override\n    suspend"] {
            let text = format!(
                "class Checker : Predicate {{\n{raw}{modifier} fun isTest(name: String): Boolean = false\n}}"
            );
            let s = symbols::scan(&text, "kotlin").unwrap().pop().unwrap();
            let parsed = Comment::read(raw, "kotlin", None, &s);
            assert!(parsed.audit(&s, None).is_empty());
            assert_eq!(parsed.render(&s, None, "kotlin", "", raw).unwrap(), raw);
        }
        for modifier in ["public", "protected", "internal"] {
            let text = format!("{modifier} fun isTest(name: String): Boolean = false");
            let s = symbols::scan(&text, "kotlin").unwrap().remove(0);
            assert!(
                !Comment::read(raw, "kotlin", None, &s)
                    .audit(&s, None)
                    .is_empty()
            );
        }
    }

    #[test]
    fn prose_and_parameter_lists_after_blank_lines_are_distinct() {
        let s = symbols::scan("pub fn purge(item: u8) {}", "rust")
            .unwrap()
            .remove(0);
        for prefix in ["note", "warning", "caution", "tip", "important", "policy"] {
            let raw = format!(
                "/// Parameters:\n/// {prefix}: Keep these rules.\n///\n///   - Never log identifiers.\n///   - Verify permission.\n///   - `old`: Obsolete.\n///   - `item`: Valid.\n"
            );
            let parsed = Comment::read(&raw, "rust", None, &s);
            assert_eq!(
                parsed.render(&s, None, "rust", "", &raw).unwrap(),
                raw.replace("///   - `old`: Obsolete.\n", "")
            );
        }
    }

    #[test]
    fn inline_obsolete_argument_keeps_the_heading_on_repeat() {
        let s = symbols::scan("pub fn purge(item: u8) {}", "rust")
            .unwrap()
            .remove(0);
        let raw = "/// Parameters: `old`: Obsolete.\n/// - `item`: Returned item.\n";
        let repair = |raw| {
            Comment::read(raw, "rust", None, &s)
                .render(&s, None, "rust", "", raw)
                .unwrap()
        };
        let once = repair(raw);
        assert_eq!(once, "/// Parameters:\n/// - `item`: Returned item.\n");
        assert_eq!(repair(&once), once);
    }

    #[test]
    fn short_kdoc_still_checks_explicit_signature_claims() {
        let raw = "/**\n * Parameters:\n * - `old`: Gone.\n * Returns: `Int`\n */\n";
        for header in [
            "class Parent : Predicate",
            "class Parent : Concrete()",
            "class Parent",
        ] {
            let modifier = if header.contains(':') {
                "override"
            } else {
                "private"
            };
            let src =
                format!("{header} {{\n{raw}{modifier} fun check(item: Int): Boolean = true\n}}");
            let s = symbols::scan(&src, "kotlin").unwrap().pop().unwrap();
            assert_eq!(s.short_kdoc, !header.contains("Concrete"));
            let doc = Comment::read(raw, "kotlin", None, &s);
            let issues = doc.audit(&s, None);
            assert!(issues.contains(&("unknown_parameter", "old".into())));
            assert!(issues.contains(&("return_drift", "Boolean".into())));
            let output = doc.render(&s, None, "kotlin", "", raw).unwrap();
            assert!(!output.contains("old") && output.contains("`Boolean`"));
        }
    }

    #[test]
    fn extension_receiver_and_catalog_exceptions_match_kdoc() {
        let raw = "/**\n * Parameters:\n * - receiver `BootstrapError`: a sealed variant\n * Returns: SdkError\n */\n";
        let s = symbols::scan(
            "internal fun BootstrapError.toSdkError(): SdkError",
            "kotlin",
        )
        .unwrap()
        .remove(0);
        let doc = Comment::read(raw, "kotlin", None, &s);
        assert!(doc.audit(&s, None).is_empty());
        assert_eq!(doc.render(&s, None, "kotlin", "", raw).unwrap(), raw);
        for expr in [
            "findVersion(alias)\n    .orElseThrow { GradleException() }",
            "findLibrary(alias).orElseThrow { GradleException() }",
        ] {
            let code =
                format!("internal fun VersionCatalog.required(alias: String): String = {expr}");
            let s = symbols::scan(&code, "kotlin").unwrap().remove(0);
            let doc = Comment::read(
                "/** Exceptions: GradleException if absent. */",
                "kotlin",
                None,
                &s,
            );
            assert!(
                !doc.audit(&s, None)
                    .iter()
                    .any(|(code, _)| *code == "error_drift")
            );
        }
    }

    #[test]
    fn markdown_metadata_headers_keep_their_inline_values() {
        let s = symbols::scan("package sdk", "kotlin").unwrap().remove(0);
        let fields = [
            ("Architecture Layer", "Composition Root"),
            ("Bounded Context", "sdk (convention)"),
            ("Gradle Project", ":build-logic:convention"),
            ("Team", "Sample Library Team"),
        ];
        let schema = Schema {
            path: String::new(),
            kind: "file".into(),
            format: String::new(),
            sections: vec![],
            required: fields
                .iter()
                .map(|(key, _)| key.to_string())
                .chain(["Role Title".into(), "Purpose".into()])
                .collect(),
            sources: vec![],
            blank_line_between_sections: false,
        };
        let mut raw = String::from(
            "/**\n * # Wiring: CirculationWiring\n * Builds the lending surfaces.\n *\n",
        );
        for (k, v) in fields {
            raw.push_str(&format!(" * ## {k}: {v}\n"));
        }
        raw.push_str(" */\n");
        let parsed = Comment::read(&raw, "kotlin", Some(&schema), &s);
        assert_eq!(parsed.value("role title"), "Wiring: CirculationWiring");
        assert_eq!(parsed.value("purpose"), "Builds the lending surfaces.");
        for (k, v) in fields {
            assert_eq!(parsed.value(&section_key(k)), v);
        }
        assert_eq!(
            parsed
                .render(&s, Some(&schema), "kotlin", "", &raw)
                .unwrap(),
            raw
        );
    }

    #[test]
    fn absent_accepts_explanatory_none_and_unit_prefixes() {
        for value in [
            "None",
            "None: string comparisons cannot fail.",
            "Unit; nothing is collected.",
            "None (void): no return value.",
            "N/A: not applicable",
        ] {
            assert!(absent(value), "{value}");
        }
        for value in ["None of the loans remain.", "Unit tests pass.", "Nonempty"] {
            assert!(!absent(value), "{value}");
        }
    }

    #[test]
    fn violation_respects_allow_na_on_non_metadata_sections() {
        let rules: Toml = "allow_na = true".parse().unwrap();
        let section = Section {
            name: "Field Mapping".into(),
            required: false,
            kind: "list".into(),
            validation: "min_items:1".into(),
            rules,
        };
        assert!(section.violation("N/A").is_none());
        assert!(section.violation("none").is_none());
        let mut strict = section;
        strict.rules = "allow_none = false".parse().unwrap();
        assert!(strict.violation("N/A").is_some());
    }

    #[test]
    fn line_comments_allow_comment_delimiters_and_bare_blocks_keep_bullets() {
        let s = symbols::scan("fn glob(id: u32) {}", "rust")
            .unwrap()
            .remove(0);
        let raw = "/// Matches paths under `src/**/*.rs` cleanly.\n";
        let parsed = Comment::read(raw, "rust", None, &s);
        let output = parsed.render(&s, None, "rust", "", raw).unwrap();
        assert!(output.contains("`src/**/*.rs`"), "{output}");

        let raw = "/*\n# Title\n* Implements KernelClock.\n*/\n";
        let file = symbols::scan("package demo", "kotlin").unwrap().remove(0);
        let schema = Schema {
            path: String::new(),
            kind: "file".into(),
            format: "file_header".into(),
            sections: vec![],
            required: vec!["Purpose".into()],
            sources: vec![],
            blank_line_between_sections: false,
        };
        let parsed = Comment::read(raw, "kotlin", Some(&schema), &file);
        let output = parsed
            .render(&file, Some(&schema), "kotlin", "", raw)
            .unwrap();
        assert!(output.contains("\n* Implements KernelClock.\n"), "{output}");
        assert!(output.contains("Purpose: [description]"), "{output}");
    }

    #[test]
    fn kdoc_single_line_spacing_and_blank_lines_between_sections() {
        let s = symbols::scan("class Sample", "kotlin").unwrap().remove(0);
        let schema = Schema {
            path: String::new(),
            kind: "class".into(),
            format: "kdoc_block".into(),
            sections: vec![],
            required: vec!["Purpose".into(), "Responsibilities".into()],
            sources: vec![],
            blank_line_between_sections: true,
        };
        let complete =
            "/**\n * Purpose: Handle loans.\n * Responsibilities: Close the loan.\n */\n";
        let parsed = Comment::read(complete, "kotlin", Some(&schema), &s);
        assert_eq!(
            parsed.audit(&s, Some(&schema)),
            [("missing_blank_line", "Responsibilities".into())]
        );
        let spaced = parsed
            .render(&s, Some(&schema), "kotlin", "", complete)
            .unwrap();
        assert!(
            Comment::read(&spaced, "kotlin", Some(&schema), &s)
                .audit(&s, Some(&schema))
                .is_empty()
        );
        let raw = "/** A quoted string whose delimiter is explicit. */\n";
        let parsed = Comment::read(raw, "kotlin", Some(&schema), &s);
        let output = parsed.render(&s, Some(&schema), "kotlin", "", raw).unwrap();
        assert!(output.starts_with("/**\n * A quoted string whose delimiter is explicit.\n"));
        assert!(!output.contains(" *  "), "{output}");
        assert!(
            output.contains(
                "\n *\n * Purpose: [description]\n *\n * Responsibilities: [description]\n"
            ),
            "{output}"
        );
        let parsed = Comment::read(&output, "kotlin", Some(&schema), &s);
        assert_eq!(
            parsed
                .render(&s, Some(&schema), "kotlin", "", &output)
                .unwrap(),
            output
        );
    }

    #[test]
    fn rust_path_prose_in_parameters_is_not_deleted() {
        let s = symbols::scan("pub fn renew(id: u32) {}", "rust")
            .unwrap()
            .remove(0);
        let raw = "/// Parameters:\n/// - `id`: ID of the loan.\n/// - `Loan::Closed` is rejected for renewals.\n";
        let parsed = Comment::read(raw, "rust", None, &s);
        assert!(
            parsed.audit(&s, None).is_empty(),
            "{:?}",
            parsed.audit(&s, None)
        );
        assert_eq!(parsed.render(&s, None, "rust", "", raw).unwrap(), raw);
    }

    #[test]
    fn kotlin_require_helpers_require_error_documentation() {
        let raw = "/**\n * Returns: Unit; nothing is collected.\n * Exceptions: None: string comparisons cannot fail.\n */\n";
        let throwing = symbols::scan("fun validate(n: Int) { require(n > 0) }", "kotlin")
            .unwrap()
            .remove(0);
        assert!(throwing.throws);
        let issues = Comment::read(raw, "kotlin", None, &throwing).audit(&throwing, None);
        assert!(
            issues.iter().any(|(code, _)| *code == "error_drift"),
            "{issues:?}"
        );
        assert!(
            !issues.iter().any(|(code, _)| *code == "return_drift"),
            "{issues:?}"
        );
        let pure_fn = symbols::scan("fun compare(): Boolean = true", "kotlin")
            .unwrap()
            .remove(0);
        assert!(!pure_fn.throws);
        let pure_doc = "/**\n * Returns: True when equal.\n * Exceptions: None: string comparisons cannot fail.\n */\n";
        let issues = Comment::read(pure_doc, "kotlin", None, &pure_fn).audit(&pure_fn, None);
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[test]
    fn calling_conventions_do_not_change_doxygen_void_returns() {
        let raw = "/** @return None (void): no return value. */\n";
        for convention in ["LOANS_CALL", "API_CALL", "__stdcall", "__cdecl"] {
            let s = symbols::scan(&format!("static void {convention} on_event(void);"), "c")
                .unwrap()
                .remove(0);
            assert_eq!(s.return_type.as_deref(), Some("void"));
            assert!(Comment::read(raw, "c", None, &s).audit(&s, None).is_empty());
        }
    }

    #[test]
    fn cfg_test_module_and_braces_in_strings_are_exempted_accurately() {
        let src = r##"#[cfg(test)]
use std::io;

pub fn prod_before() {}

#[cfg(test)]
mod tests {
    fn first_test() {
        let brace = "}";
        let raw_brace = r#"}"#;
        let _ = (brace, raw_brace);
    }

    #[test]
    fn second_test() {}
}

pub fn prod_after() {}
"##;
        let masked = symbols::mask(src, "rust").unwrap();
        let syms = symbols::scan(src, "rust").unwrap();
        let by_name = |name: &str| syms.iter().find(|s| s.name == name).unwrap();
        assert!(!is_exempt_test_symbol(
            "src/lib.rs",
            "rust",
            src,
            Some(&masked),
            by_name("prod_before")
        ));
        assert!(is_exempt_test_symbol(
            "src/lib.rs",
            "rust",
            src,
            Some(&masked),
            by_name("tests")
        ));
        assert!(is_exempt_test_symbol(
            "src/lib.rs",
            "rust",
            src,
            Some(&masked),
            by_name("first_test")
        ));
        assert!(is_exempt_test_symbol(
            "src/lib.rs",
            "rust",
            src,
            Some(&masked),
            by_name("second_test")
        ));
        assert!(!is_exempt_test_symbol(
            "src/lib.rs",
            "rust",
            src,
            Some(&masked),
            by_name("prod_after")
        ));
    }

    #[test]
    fn honesty_checks_catch_lifetime_infallible_member_and_readonly_drift() {
        let src = r#"/*
Purpose: Policy service.
Input Validation: Values are checked when built: `PolicyService::new` returns an error for invalid input.
Domain Coordination: Delegates to `PolicyService::evaluate` and `PolicyService::admit`.
*/
pub struct PolicyService;

impl PolicyService {
    /*
    Purpose: Builds the service.
    Input Validation: Returns an error when invalid.
    */
    pub fn new() -> Self { Self }

    /*
    Purpose: Locks state.
    Lifetimes: The anonymous lifetime '_ only marks a parameter; nothing borrowed is returned.
    */
    fn lock(&self) -> MutexGuard<'_, u32> { todo!() }

    /*
    Purpose: Reads state.
    Transaction Management: Not applicable: read_only only reads the log and changes nothing.
    Error Handling: Not applicable is returned when read_only finds nothing.
    */
    pub fn read_only(&self) -> Option<u32> { None }

    /*
    Purpose: Appends state.
    Transaction Management: Not applicable: write_log only reads the log and changes nothing.
    */
    pub fn write_log(&self) { self.repo.append(1); }

    /*
    Purpose: Formats the service.
    Error Handling: Returns an error if writing to the formatter fails.
    Lifetimes: The anonymous lifetime '_ only marks a parameter; nothing borrowed is returned.
    */
    pub fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { let _ = f; Ok(()) }

    /*
    Purpose: Safe helper.
    Error Handling: `PolicyService::admit` has no failure path that returns an error.
    */
    pub fn admit(&self) {}
}
"#;
        let masked = symbols::mask(src, "rust").unwrap();
        let syms = symbols::scan(src, "rust").unwrap();
        let ctx = RustFileContext::build(&syms, &masked);
        let run = |name: &str| {
            let s = syms.iter().find(|s| s.name == name).unwrap();
            let raw = &src[s.docs..s.doc_end];
            let parsed = Comment::read(raw, "rust", None, s);
            honesty_issues(
                "src/policy.rs",
                "rust",
                src,
                Some(&masked),
                s,
                &parsed,
                raw,
                Some(&ctx),
            )
        };

        let struct_codes: Vec<_> = run("PolicyService").into_iter().map(|(c, _)| c).collect();
        assert!(
            struct_codes.contains(&"comment_false_infallible_error"),
            "{struct_codes:?}"
        );
        assert!(
            struct_codes.contains(&"comment_unknown_member_ref"),
            "{struct_codes:?}"
        );

        let new_codes: Vec<_> = run("new").into_iter().map(|(c, _)| c).collect();
        assert!(
            new_codes.contains(&"comment_false_infallible_error"),
            "{new_codes:?}"
        );

        let lock_codes: Vec<_> = run("lock").into_iter().map(|(c, _)| c).collect();
        assert!(
            lock_codes.contains(&"comment_false_lifetime"),
            "{lock_codes:?}"
        );

        // read_only must NOT be flagged as mutating even though write_log right below calls .append(),
        // but MUST be flagged for "Not applicable is returned".
        let read_codes: Vec<_> = run("read_only").into_iter().map(|(c, _)| c).collect();
        assert!(
            read_codes.contains(&"comment_not_applicable_none"),
            "{read_codes:?}"
        );
        assert!(
            !read_codes.contains(&"comment_false_purity"),
            "{read_codes:?}"
        );

        let write_codes: Vec<_> = run("write_log").into_iter().map(|(c, _)| c).collect();
        assert!(
            write_codes.contains(&"comment_false_purity"),
            "{write_codes:?}"
        );

        assert!(run("fmt").is_empty(), "{:?}", run("fmt"));
        assert!(run("admit").is_empty(), "{:?}", run("admit"));
    }
}
