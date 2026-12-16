use super::*;
use regex::Regex;
use std::sync::LazyLock;

static SLOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{\s*([A-Za-z_]\w*)\s*\}\}|\{([A-Za-z_]\w*)\}").unwrap());

pub(super) fn substitute(
    input: &str,
    values: &Map<String, Value>,
    missing: &mut BTreeSet<String>,
) -> Result<String> {
    let mut output = String::new();
    let mut pos = 0;
    for capture in SLOT.captures_iter(input) {
        check_cancelled()?;
        let slot = capture.get(0).unwrap();
        output.push_str(&input[pos..slot.start()]);
        let key = capture.get(1).or_else(|| capture.get(2)).unwrap().as_str();
        if let Some(s) = values.get(key).and_then(Value::as_str) {
            output.push_str(s);
        } else {
            missing.insert(key.into());
            output.push_str(slot.as_str());
        }
        if output.len() as u64 > MAX_QUERY_FILE_BYTES || missing.len() > 256 {
            return Err(invalid("template expansion too large"));
        }
        pos = slot.end();
    }
    output.push_str(&input[pos..]);
    Ok(output)
}

fn rust(doc: &Toml, mode: &str, name: &str, kind: &str, visibility: &str) -> String {
    let mut result = String::new();
    if mode != "skeleton"
        && matches!(kind, "struct" | "enum")
        && let Some(derives) = doc
            .get("derives")
            .and_then(|d| d.get("standard"))
            .and_then(Toml::as_array)
    {
        let list: Vec<_> = derives.iter().filter_map(Toml::as_str).collect();
        if !list.is_empty() {
            result.push_str(&format!("#[derive({})]\n", list.join(", ")));
        }
    }
    let keyword = match kind {
        "module" => "mod",
        "impl" => "impl",
        "trait" => "trait",
        "enum" => "enum",
        "const" => "const",
        "fn" | "function" => "fn",
        _ => "struct",
    };
    let vis = if matches!(visibility, "private" | "") || keyword == "impl" {
        String::new()
    } else {
        format!("{visibility} ")
    };
    result.push_str(&format!("{vis}{keyword} {name}"));
    if keyword == "const" {
        result.push_str(": {Type} = {Value};\n");
        return result;
    }
    if keyword == "fn" {
        result.push_str("() {\n    {body}\n}\n");
        return result;
    }
    result.push_str(" {\n");
    if mode != "skeleton" && keyword == "struct" {
        for f in doc
            .get("fields")
            .and_then(|f| f.get("common"))
            .into_iter()
            .flat_map(entries)
        {
            let (key, ty) = (field(f, "name"), field(f, "type"));
            if !key.is_empty() && !ty.is_empty() {
                result.push_str(&format!("    {key}: {ty},\n"));
            }
        }
    }
    let methods: Vec<_> = doc
        .get("methods")
        .and_then(|m| m.get("common"))
        .into_iter()
        .flat_map(entries)
        .filter(|_| mode != "skeleton" && matches!(keyword, "struct" | "enum" | "impl" | "trait"))
        .collect();
    if !methods.is_empty() && matches!(keyword, "struct" | "enum") {
        result.push_str(&format!("}}\n\nimpl {name} {{\n"));
    }
    for m in methods {
        let sig = field(m, "signature").trim_end_matches(';');
        if sig.is_empty() {
            continue;
        }
        if keyword == "trait" {
            result.push_str(&format!("    {};\n", sig.trim_start_matches("pub ")));
            continue;
        }
        let body = if mode == "stub" {
            "todo!()".into()
        } else if !field(m, "body").is_empty() {
            field(m, "body").to_owned()
        } else {
            format!("{{{}_body}}", field(m, "name"))
        };
        result.push_str(&format!("    {sig} {{\n        {body}\n    }}\n"));
    }
    result.push_str("}\n");
    result
}

pub(super) fn template(doc: &Toml, mode: &str) -> Result<String> {
    let meta = doc.get("metadata").unwrap_or(doc);
    let t = doc.get("template").unwrap_or(doc);
    let literal = |k: &str| {
        t.get(k)
            .and_then(|v| v.as_str().or_else(|| v.get("body")?.as_str()))
    };
    if let Some(s) = literal(mode)
        .or_else(|| literal("content"))
        .or_else(|| literal("source"))
    {
        return Ok(s.into());
    }
    let name = match field(t, "name_pattern").split(',').next().unwrap().trim() {
        "" => "{Name}",
        n => n,
    };
    let visibility = field(t, "visibility");
    let body = literal("body").or_else(|| doc.get("template").and_then(Toml::as_str));
    if let Some(body) = body
        && (mode != "skeleton" || field(t, "name_pattern").is_empty())
    {
        return Ok(if mode == "stub" {
            let stub = if !field(meta, "rust_type").is_empty() {
                "{ todo!() }"
            } else {
                "{ TODO() }"
            };
            body.replace("{ ... }", stub)
        } else {
            body.replace("{ ... }", "{ {body} }")
        });
    }
    let kind = field(meta, "rust_type");
    if !kind.is_empty() {
        return Ok(rust(doc, mode, name, kind, visibility));
    }
    let kotlin = field(meta, "kotlin_type");
    if !kotlin.is_empty() {
        let visibility = visibility.split_whitespace().next().unwrap_or_default();
        let decl = if kotlin.contains("composable") || kotlin.contains("function") {
            "fun"
        } else if kotlin.contains("interface") {
            "interface"
        } else if kotlin.contains("object") {
            "object"
        } else if kotlin.contains("enum") {
            "enum class"
        } else {
            "class"
        };
        let params = if decl == "fun" { "()" } else { "" };
        let body = match mode {
            "stub" if decl == "fun" => "TODO()",
            "complete" => "{body}",
            _ => "",
        };
        return Ok(
            format!("{visibility} {decl} {name}{params} {{\n{body}\n}}\n")
                .trim_start()
                .into(),
        );
    }
    if let Some(s) = body {
        return Ok(s.into());
    }
    if !field(t, "signature").is_empty() {
        return Ok(format!("{}\n", field(t, "signature")));
    }
    Err(invalid(
        "template has no supported declaration or literal body",
    ))
}

impl Compiler {
    pub(super) fn render(mut self, args: &Args) -> Result<Value> {
        let target = arg(args, "target");
        let rel = strip_template_root_prefix(target, &path(arg(args, "template_path"))?)?;
        if rel.starts_with("comment-structures/") || !is_toml(&rel) {
            return Err(invalid("expected a code template TOML file"));
        }
        let rel = rel.strip_prefix("code-structures/").unwrap_or(&rel);
        let base = format!("{target}/code-structures/{rel}");
        let over = format!("product/overrides/{base}");
        let source = if self.graph.document_at(&over).is_some() {
            over
        } else {
            base
        };
        if self.graph.document_at(&source).is_none() {
            return Err(HachiError::NotFound(source));
        }
        let doc = self.metadata(&source)?;
        let output = path(arg(args, "output_path"))?;
        if let Some(owner) = self.graph.ownership(&output, true)
            && owner.matched_declared_root
            && !owner.targets.contains_key(target)
        {
            return Err(invalid("output belongs to a different target"));
        }
        let mode = arg(args, "mode");
        let values = args
            .get("substitutions")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut missing = BTreeSet::new();
        let proposed = substitute(&template(&doc, mode)?, &values, &mut missing)?;
        for key in missing {
            self.plan.question("placeholder", &source, &key);
        }
        self.plan.scope = json!({"kind":"artifact","target":target,"path":output});
        let old = self.existing(&output)?;
        self.propose(&output, target, old.as_deref(), proposed, [source])?;
        self.plan.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn substitutions_are_literal_single_pass_and_ordered() {
        let mut blanks = BTreeSet::new();
        let v = json!({"Name":"{other}"});
        assert_eq!(
            substitute(
                "{{ Name }} {B} {A} {B} {}",
                v.as_object().unwrap(),
                &mut blanks
            )
            .unwrap(),
            "{other} {B} {A} {B} {}"
        );
        assert_eq!(blanks, BTreeSet::from(["A".into(), "B".into()]));
    }
}
