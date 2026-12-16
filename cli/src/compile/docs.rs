use super::*;
use std::collections::btree_map::Entry;
use symbols::Symbol;

const STAKEHOLDERS: &str = "_cross_target/comment-structures/_stakeholder_metadata.toml";

#[derive(Default, Serialize)]
struct Coverage {
    files: usize,
    symbols: usize,
    documented: usize,
    matched: usize,
    drift: usize,
}

#[derive(Serialize)]
struct Schema {
    path: String,
    kind: String,
    format: String,
    sections: Vec<Value>,
    required: Vec<String>,
    sources: Vec<String>,
}

impl Compiler {
    fn schema(&mut self, source: &str) -> Result<Schema> {
        let doc = self.metadata(source)?;
        let meta = doc.get("metadata").unwrap_or(&doc);
        let mut schema = Schema {
            path: source.into(),
            kind: file_stem_string(source),
            format: field(meta, "comment_format").into(),
            sections: vec![],
            required: vec![],
            sources: vec![source.into()],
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
        for section in sections {
            let name = field(&section, "name");
            if name.is_empty() {
                continue;
            }
            let required = section
                .get("required")
                .and_then(Toml::as_bool)
                .unwrap_or(false);
            if required {
                schema.required.push(name.into());
            }
            schema.sections.push(json!({"name":name,"required":required,"type":field(&section,"type"),"validation":field(&section,"validation")}));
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
        let target = arg(args, "target");
        let mut paths: Vec<_> = args
            .get("paths")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let explicit =
            !paths.is_empty() || !matches!(arg(args, "scope"), "" | "repository" | "target");
        if paths.is_empty() {
            if explicit {
                paths.push(arg(args, "scope").into());
            } else {
                for t in self
                    .graph
                    .active_targets()
                    .iter()
                    .filter(|t| target.is_empty() || *t == target)
                {
                    paths.extend(self.roots(t));
                }
            }
        }
        let mut result = BTreeSet::new();
        for raw in paths {
            let path = path(&raw)?;
            if self.repo.is_dir(&path)? {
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
                if symbols::language(&path).is_none() {
                    return Err(invalid("unsupported source file"));
                }
                result.insert(path);
            }
        }
        Ok(result)
    }

    pub(super) fn docs(mut self, args: &Args) -> Result<Value> {
        let action = arg(args, "action");
        let target = arg(args, "target");
        let kind = arg(args, "symbol_kind");
        let include_symbols = args.get("include_symbols") != Some(&Value::Bool(false));
        let include_comments = args.get("include_comments") != Some(&Value::Bool(false));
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
        if action == "schema" && !args.contains_key("paths") {
            for paths in candidates.values() {
                let source = closest(paths, "").unwrap();
                schemas.insert(source, self.schema(source)?);
            }
        } else {
            let paths = self.files(args)?;
            if paths.len() == 1 {
                self.plan.scope =
                    json!({"kind":"artifact","path":paths.first(),"target":args.get("target")});
            }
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
                let lang = symbols::language(&path).unwrap();
                let text = self
                    .existing(&path)?
                    .ok_or_else(|| HachiError::NotFound(path.clone()))?;
                let mut output = String::new();
                let mut offset = 0;
                let mut symbols = vec![];
                let mut comments = vec![];
                let mut sources = BTreeSet::from([path.clone()]);
                let mut local = Coverage {
                    files: 1,
                    ..Coverage::default()
                };
                for symbol in symbols::scan(&text, lang)? {
                    check_cancelled()?;
                    if !kind.is_empty() && symbol.kind != kind {
                        continue;
                    }
                    let doc = &text[symbol.docs..symbol.doc_end];
                    let matched = candidates
                        .get(&(owner, symbol.kind.as_str()))
                        .and_then(|v| closest(v, &path));
                    let schema = if let Some(source) = matched {
                        if let Entry::Vacant(entry) = schemas.entry(source) {
                            entry.insert(self.schema(source)?);
                        }
                        let schema = &schemas[source];
                        sources.extend(schema.sources.iter().cloned());
                        local.matched += 1;
                        Some(schema)
                    } else {
                        None
                    };
                    local.symbols += 1;
                    if !doc.is_empty() {
                        local.documented += 1;
                    }
                    let parsed = Comment::read(doc);
                    let issues = parsed.audit(&symbol, schema);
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
                        self.budget.charge(item.to_string().len())?;
                        symbols.push(item);
                    }
                    if include_comments && !doc.is_empty() {
                        comments.push(json!({"line":symbol.line,"text":doc}));
                    }
                    if write {
                        let indent = &text[symbol.start..][..text[symbol.start..].len()
                            - text[symbol.start..].trim_start().len()];
                        let rendered = if issues.is_empty() {
                            doc.to_owned()
                        } else {
                            let rendered = parsed.render(&symbol, schema, lang, indent)?;
                            if Comment::read(&rendered)
                                .audit(&symbol, schema)
                                .iter()
                                .any(|(code, _)| *code != "missing_comment")
                            {
                                self.plan.idempotent = false;
                                self.plan.warn(
                                    "unresolved_documentation",
                                    &path,
                                    "Some sections require manual completion",
                                );
                            }
                            rendered
                        };
                        self.budget.charge(rendered.len() + path.len())?;
                        renderings.push(json!({"path":path,"symbol":symbol.name,"line":symbol.line,"comment":rendered}));
                        output.push_str(&text[offset..symbol.docs]);
                        output.push_str(&rendered);
                        offset = symbol.doc_end;
                    }
                }
                if write {
                    output.push_str(&text[offset..]);
                    // Reject a repair if it changed any non-comment line. This also
                    // catches accidental comment termination in generated metadata.
                    let original = symbols::mask(&text, lang)?;
                    let proposed = symbols::mask(&output, lang)?;
                    if original
                        .lines()
                        .filter(|l| !l.trim().is_empty())
                        .ne(proposed.lines().filter(|l| !l.trim().is_empty()))
                    {
                        return Err(invalid("documentation repair would alter source tokens"));
                    }
                    self.propose(&path, owner, Some(&text), output, sources)?;
                }
                coverage.files += 1;
                coverage.symbols += local.symbols;
                coverage.documented += local.documented;
                coverage.matched += local.matched;
                coverage.drift += local.drift;
                files.push(json!({"path":path,"owner_target":owner,"language":lang,"symbols":symbols,"comments":comments,"coverage":local}));
            }
        }
        let mut result = if action.is_empty() {
            json!({"snapshot_id":graph.snapshot_id,"warnings":self.plan.warnings})
        } else {
            self.plan.finish()?
        };
        result["files"] = Value::Array(files);
        result["coverage"] = json!(coverage);
        result["findings"] = Value::Array(findings);
        result["renderings"] = Value::Array(renderings);
        result["schemas"] = json!(schemas.values().collect::<Vec<_>>());
        Ok(result)
    }
}

fn closest<'a>(paths: &[&'a str], file: &str) -> Option<&'a str> {
    paths.iter().copied().max_by_key(|p| {
        let overlap = p
            .split('/')
            .filter(|s| file.split('/').any(|v| v == *s))
            .count();
        (
            overlap,
            p.starts_with("product/overrides/"),
            p.contains("/modules/"),
            std::cmp::Reverse(*p),
        )
    })
}

fn field_kind(label: &str) -> &str {
    match label.trim().to_ascii_lowercase().as_str() {
        "params" | "parameters" | "arguments" | "args" | "parameter" | "param" => "parameters",
        "return value" | "returns" | "return" | "return type" | "result" => "returns",
        "error handling" | "errors" | "throws" | "exceptions" | "raises" | "error"
        | "domain errors" => "errors",
        _ => "other",
    }
}

#[derive(Default)]
struct Comment {
    headings: BTreeSet<String>,
    params: BTreeSet<String>,
    descriptions: BTreeMap<String, String>,
    returns: Option<String>,
    errors: Option<String>,
    prose: Vec<String>,
}

fn meaningful(value: Option<&String>) -> bool {
    value.is_some_and(|s| {
        !matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "" | "none" | "n/a" | "void" | "()" | "unit"
        )
    })
}

fn signature(s: &Symbol) -> (Option<&str>, bool) {
    let ret = s
        .return_type
        .as_deref()
        .filter(|s| !matches!(*s, "()" | "void" | "Unit" | "None" | "Void" | "never"));
    (ret, s.throws || ret.is_some_and(|r| r.contains("Result<")))
}

impl Comment {
    fn read(doc: &str) -> Self {
        let mut result = Self::default();
        let mut current = "other";
        for raw in doc.lines() {
            let line = raw
                .trim()
                .trim_start_matches('/')
                .trim_start_matches('*')
                .trim_start_matches('!')
                .trim_end_matches("*/")
                .trim()
                .trim_start_matches('#')
                .trim();
            if line.is_empty() || line == "/" {
                continue;
            }
            let tag = line.strip_prefix('@');
            let heading = if let Some(tag) = tag {
                Some(tag.split_once(' ').unwrap_or((tag, "")))
            } else if current == "parameters"
                && line
                    .split_once(':')
                    .is_some_and(|(key, _)| key.starts_with(char::is_lowercase))
            {
                None
            } else if let Some((name, value)) = line
                .split_once(':')
                .filter(|(n, _)| !n.starts_with(['-', '`']) && n.len() < 100)
            {
                Some((name, value))
            } else if raw.contains('#') && !line.starts_with('-') {
                Some((line, ""))
            } else {
                None
            };
            let value = if let Some((label, value)) = heading {
                result.headings.insert(label.to_ascii_lowercase());
                current = field_kind(label.split('[').next().unwrap());
                value.trim()
            } else {
                line
            };
            match current {
                "parameters" => {
                    let param = value
                        .trim_start_matches(['-', '*', ' '])
                        .trim_start_matches('`')
                        .split([':', ' ', '`'])
                        .next()
                        .unwrap();
                    if !matches!(param, "" | "None" | "N/A") {
                        result.params.insert(param.into());
                        if let Some((_, description)) = value.split_once(param) {
                            let description = description.trim_start_matches([' ', ':', '-', '`']);
                            if !description.is_empty() {
                                result.descriptions.insert(param.into(), description.into());
                            }
                        }
                    }
                }
                "returns" => {
                    if !value.is_empty() {
                        result.returns = Some(value.into());
                    }
                }
                "errors" => {
                    if !value.is_empty() {
                        result.errors = Some(value.into());
                    }
                }
                _ => result.prose.push(line.into()),
            }
        }
        result
    }

    fn audit(&self, s: &Symbol, schema: Option<&Schema>) -> Vec<(&'static str, String)> {
        let mut issues = vec![];
        if s.doc_end == s.docs {
            issues.push(("missing_comment", s.kind.clone()));
        }
        for name in schema.into_iter().flat_map(|schema| &schema.required) {
            if !self.headings.contains(&name.to_ascii_lowercase()) {
                issues.push(("missing_section", name.clone()));
            }
        }
        if matches!(s.kind.as_str(), "function" | "method") {
            let actual: BTreeSet<_> = s.parameters.iter().cloned().collect();
            for p in actual.difference(&self.params) {
                issues.push(("missing_parameter", p.clone()));
            }
            for p in self.params.difference(&actual) {
                issues.push(("unknown_parameter", p.clone()));
            }
            let (ret, errors) = signature(s);
            if ret.is_some() != meaningful(self.returns.as_ref())
                || ret.zip(self.returns.as_deref()).is_some_and(|(ty, doc)| {
                    doc.starts_with('`') && doc.split('`').nth(1) != Some(ty)
                })
            {
                issues.push(("return_drift", ret.unwrap_or("None").into()));
            }
            if errors != meaningful(self.errors.as_ref()) {
                issues.push(("error_drift", errors.to_string()));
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
    ) -> Result<String> {
        let mut lines = self.prose.clone();
        let (ret, errors) = signature(s);
        let mut labels = schema
            .map(|v| v.required.clone())
            .unwrap_or_else(|| vec!["Purpose".into()]);
        if matches!(s.kind.as_str(), "function" | "method") {
            for name in ["Parameters", "Returns", "Errors"] {
                if !labels.iter().any(|n| field_kind(n) == field_kind(name)) {
                    labels.push(name.into());
                }
            }
        }
        if labels.len() > 256
            || s.name.len() > 1024
            || s.parameters.len() > 512
            || indent.len() > 1024
        {
            return Err(invalid("documentation template expansion too large"));
        }
        for label in labels {
            match field_kind(&label) {
                "parameters" if !s.parameters.is_empty() => {
                    lines.push(format!("{label}:"));
                    for name in &s.parameters {
                        let description = self
                            .descriptions
                            .get(name)
                            .map(String::as_str)
                            .unwrap_or("[description]");
                        lines.push(format!("- `{name}`: {description}"));
                    }
                }
                "parameters" => lines.push(format!("{label}: None")),
                "returns" => lines.push(format!(
                    "{label}: {}",
                    ret.map_or_else(|| "None".into(), |ty| format!("`{ty}`"))
                )),
                "errors" => lines.push(format!(
                    "{label}: {}",
                    if errors { "[error conditions]" } else { "None" }
                )),
                _ if !self.headings.contains(&label.to_ascii_lowercase()) => {
                    lines.push(format!("{label}: [{}]", s.name))
                }
                _ => {}
            }
        }
        if lang == "python" && s.doc_end > s.start {
            if lines
                .iter()
                .any(|l| l.contains("\"\"\"") || l.contains("\'\'\'") || l.contains(['\r', '\n']))
            {
                return Err(invalid("unsafe docstring content"));
            }
            let size = lines
                .iter()
                .map(|line| line.len() + indent.len() + 5)
                .sum::<usize>();
            if size as u64 > MAX_QUERY_FILE_BYTES {
                return Err(invalid("docstring exceeds file limit"));
            }
            return Ok(lines.join(&format!("\n{indent}    ")));
        }
        let (open, prefix, close) = match lang {
            "python" => ("", "# ", ""),
            "swift" => ("", "/// ", ""),
            "rust" if schema.is_none_or(|s| s.format != "multi_line_block") => ("", "/// ", ""),
            "rust" => ("/*", "", "*/"),
            _ => ("/**", " * ", " */"),
        };
        let mut out = String::new();
        if !open.is_empty() {
            out.push_str(&format!("{indent}{open}\n"));
        }
        for line in lines {
            if line.contains(['\n', '\r']) || line.contains("*/") || line.contains("/*") {
                return Err(invalid("unsafe comment content"));
            }
            if (out.len() + indent.len() + prefix.len() + line.len() + 1) as u64
                > MAX_QUERY_FILE_BYTES
            {
                return Err(invalid("rendered documentation exceeds file limit"));
            }
            out.push_str(&format!("{indent}{prefix}{line}\n"));
        }
        if !close.is_empty() {
            out.push_str(&format!("{indent}{close}\n"));
        }
        Ok(out)
    }
}
