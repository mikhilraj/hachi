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
    substitute_in(input, "", values, missing)
}

fn substitute_in(
    input: &str,
    language: &str,
    values: &Map<String, Value>,
    missing: &mut BTreeSet<String>,
) -> Result<String> {
    let mut output = String::new();
    let mut pos = 0;
    for capture in SLOT.captures_iter(input) {
        check_cancelled()?;
        let slot = capture.get(0).unwrap();
        // Keep ${name} intact for source-language interpolation, even if the
        // caller supplied a substitution with the same name.
        if language == "typescript" && input[..slot.start()].ends_with('$') {
            continue;
        }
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

fn rust(
    doc: &Toml,
    mode: &str,
    name: &str,
    kind: &str,
    visibility: &str,
    values: &Map<String, Value>,
) -> Result<String> {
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
        "module" if name == "mod" => {
            return Err(invalid(
                "unsupported Rust template: a module index needs explicit child declarations",
            ));
        }
        "crate" | "crate + proc-macro crate" => {
            return Err(invalid(
                "unsupported Rust template: a crate layout needs an explicit source body",
            ));
        }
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
        return Ok(result);
    }
    if keyword == "fn" {
        result.push_str(match mode {
            "stub" => "() {\n    todo!()\n}\n",
            "skeleton" => "() {}\n",
            _ => "() {\n    {body}\n}\n",
        });
        return Ok(result);
    }
    let fields = doc
        .get("fields")
        .and_then(|f| f.get("common"))
        .filter(|_| keyword == "struct")
        .map(entries)
        .unwrap_or_default();
    let tuple = fields.iter().any(|f| {
        f.get("name").is_some_and(Toml::is_integer)
            || field(f, "name").starts_with(|c: char| c.is_ascii_digit())
    });
    if tuple {
        result.push('(');
        for (i, f) in fields.iter().enumerate() {
            let ty = field(f, "type");
            let positional = field(f, "name") == i.to_string()
                || f.get("name").and_then(Toml::as_integer) == Some(i as i64);
            if !positional || ty.is_empty() {
                return Err(invalid(
                    "tuple fields must be typed and numbered consecutively from zero",
                ));
            }
            if i > 0 {
                result.push_str(", ");
            }
            result.push_str(ty);
        }
        result.push_str(");\n");
    } else {
        result.push_str(" {\n");
        if mode != "skeleton" {
            for f in fields {
                let (key, ty) = (field(f, "name"), field(f, "type"));
                if !key.is_empty() && !ty.is_empty() {
                    result.push_str(&format!("    {key}: {ty},\n"));
                }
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
    if matches!(keyword, "struct" | "enum") {
        if !tuple {
            result.push_str("}\n");
        }
        if methods.is_empty() {
            return Ok(result);
        }
        result.push_str(&format!("\nimpl {name} {{\n"));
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
        result.push_str(&format!("    {sig} {{\n"));
        let body = if mode == "stub" {
            // A slot may supply several parameters. Inspect the expanded
            // signature but leave the source for the single rendering pass.
            let expanded = substitute(sig, values, &mut BTreeSet::new())?;
            for method in symbols::scan(&expanded, "rust")? {
                for param in method.parameters {
                    let id = param.strip_prefix("r#").unwrap_or(&param);
                    if id.chars().all(|c| c == '_' || c.is_alphanumeric()) {
                        result.push_str(&format!("        let _ = {param};\n"));
                    }
                }
            }
            "todo!()".into()
        } else if !field(m, "body").is_empty() {
            field(m, "body").to_owned()
        } else {
            format!("{{{}_body}}", field(m, "name"))
        };
        result.push_str(&format!("        {body}\n    }}\n"));
    }
    result.push_str("}\n");
    Ok(result)
}

pub(super) fn template(
    doc: &Toml,
    mode: &str,
    index: usize,
    values: &Map<String, Value>,
) -> Result<String> {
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
    let pattern = match field(t, "function_name") {
        "" => field(t, "name_pattern"),
        name => name,
    };
    let name = match pattern
        .split(',')
        .nth(index)
        .ok_or_else(|| invalid("missing companion name pattern"))?
        .trim()
    {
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
        return rust(doc, mode, name, kind, visibility, values);
    }
    let kotlin = field(meta, "kotlin_type");
    if !kotlin.is_empty() {
        let visibility = visibility.split_whitespace().next().unwrap_or_default();
        let composable = kotlin.contains("composable")
            || doc
                .get("annotations")
                .and_then(|a| a.get("compose"))
                .into_iter()
                .flat_map(entries)
                .any(|a| a.as_str() == Some("@Composable"));
        let decl = if composable || kotlin.contains("function") {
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
        let annotation = if composable {
            "import androidx.compose.runtime.Composable\n\n@Composable\n"
        } else {
            ""
        };
        let declaration = format!("{visibility} {decl} {name}{params} {{\n{body}\n}}\n");
        return Ok(format!("{annotation}{}", declaration.trim_start()));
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

// Give each omitted expression its own substitution, without treating prose or
// string literals containing ellipses as code.
fn expression_slots(text: &str, language: &str) -> Result<String> {
    let masked = symbols::mask(text, language)?;
    let mut out = String::new();
    let mut pos = 0;
    let elisions = masked.match_indices("...").filter(|&(start, _)| {
        // A spread has a right operand. A Swift range may have either
        // operand, and a variadic parameter ends in an ellipsis.
        let after = text[start + 3..].trim_start();
        let no_rhs = after.is_empty() || after.starts_with([',', ')', ']', '}', ';']);
        match language {
            "typescript" => no_rhs,
            "swift" => {
                let before = text[..start].trim_end();
                no_rhs && (before.is_empty() || before.ends_with(['(', ',', ':', '=', '{']))
            }
            _ => true,
        }
    });
    for (i, (start, _)) in elisions.enumerate() {
        if i >= 256 {
            return Err(invalid("too many template elisions"));
        }
        out.push_str(&text[pos..start]);
        out.push_str(&format!("{{expression_{}}}", i + 1));
        pos = start + 3;
    }
    out.push_str(&text[pos..]);
    Ok(out)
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
        let language =
            symbols::language(&output).unwrap_or_else(|| rel.split('/').next().unwrap_or(target));
        let mut raw = template(&doc, mode, 0, &values)?;
        if mode == "complete" && raw.contains("...") {
            raw = expression_slots(&raw, language)?;
        }
        let proposed = substitute_in(&raw, language, &values, &mut missing)?;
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
    fn tuple_fields_are_positional_and_contiguous() {
        for (second, valid) in [("1", true), ("named", false), ("2", false)] {
            let doc = format!(
                "rust_type='struct'\nname_pattern='Pair'\n[fields]\ncommon=[{{name=0,type='u8'}},{{name='{second}',type='i32'}}]"
            ).parse().unwrap();
            let result = template(&doc, "stub", 0, &Map::new());
            if valid {
                assert_eq!(result.unwrap(), "struct Pair(u8, i32);\n");
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[test]
    fn only_expression_elisions_become_slots() {
        assert_eq!(
            expression_slots("call(..., \"...\") // ...\nnext(...)", "kotlin").unwrap(),
            "call({expression_1}, \"...\") // ...\nnext({expression_2})"
        );
        assert_eq!(
            expression_slots("use(1 ... 5, a[...], a[start...], ...)", "swift").unwrap(),
            "use(1 ... 5, a[...], a[start...], {expression_1})"
        );
        assert_eq!(
            expression_slots("call(...options, ... (a || b), ...)", "typescript").unwrap(),
            "call(...options, ... (a || b), {expression_1})"
        );
    }

    #[test]
    fn stub_uses_parameters_from_expanded_signatures() {
        let doc = "rust_type='struct'\nname_pattern='Pair'\n[[methods.common]]\nsignature='pub fn set(&self, {params})'".parse().unwrap();
        let params = json!({"params":"key: u32, value: (u32, u32)"});
        let raw = template(&doc, "stub", 0, params.as_object().unwrap()).unwrap();
        assert!(raw.contains("let _ = key;\n        let _ = value;\n        todo!()"));
        assert!(!raw.contains("let _ = self;"));
    }

    #[test]
    fn interpolation_keeps_its_identifier_even_when_a_slot_matches() {
        let mut blanks = BTreeSet::new();
        let values = json!({"locale":"en"});
        assert_eq!(
            substitute_in(
                "`${locale}:${timeZone}` {locale}",
                "typescript",
                values.as_object().unwrap(),
                &mut blanks,
            )
            .unwrap(),
            "`${locale}:${timeZone}` en"
        );
        assert!(blanks.is_empty());
    }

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
