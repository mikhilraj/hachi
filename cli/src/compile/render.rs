use super::*;
use regex::Regex;
use std::sync::LazyLock;

static SLOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{\s*([A-Za-z_]\w*)\s*\}\}|\{([A-Za-z_]\w*)\}").unwrap());
static TS_BINDING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:\b(?:const|let|var|import|export)\s*|\(\s*)\{([A-Za-z_]\w*)\}\s*(?:[=:;]|from\b|\)\s*=>)").unwrap()
});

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
    // A single-braced expression can refer to a local binding. Collect the
    // names used outside slots, excluding strings and comments. Double braces
    // and slots embedded in a larger name remain explicit substitutions.
    let code = (language == "typescript")
        .then(|| symbols::mask(input, language))
        .transpose()?;
    let ident = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let mut names: BTreeSet<_> = code
        .iter()
        .flat_map(|s| SLOT.split(s))
        .flat_map(|s| s.split(|c| !ident(c)))
        .filter(|s| !s.is_empty())
        .collect();
    // A single destructured binding can itself look exactly like a slot.
    if let Some(code) = &code {
        for capture in TS_BINDING.captures_iter(code) {
            names.insert(capture.get(1).unwrap().as_str());
        }
    }
    let mut output = String::new();
    let mut pos = 0;
    let mut in_tag = false;
    for capture in SLOT.captures_iter(input) {
        check_cancelled()?;
        let slot = capture.get(0).unwrap();
        let key = capture.get(1).or_else(|| capture.get(2)).unwrap().as_str();
        output.push_str(&input[pos..slot.start()]);
        let preceding = pos..slot.start();
        pos = slot.end();
        if let Some(code) = &code {
            if let Some(delimiter) = code[preceding].matches(['<', '>', ';']).next_back() {
                in_tag = delimiter == "<";
            }
            let before = &input[..slot.start()];
            let after = &input[slot.end()..];
            let left = before.trim_end();
            let jsx = in_tag && left.ends_with('=')
                || left.ends_with('>') && !left.ends_with("=>")
                || after.trim_start().starts_with("</");
            if before.ends_with('$')
                || capture.get(2).is_some()
                    && code.as_bytes()[slot.start()] == b'{'
                    && !before.ends_with(ident)
                    && !after.starts_with(ident)
                    && (names.contains(key) || jsx)
            {
                output.push_str(slot.as_str());
                continue;
            }
        }
        if let Some(s) = values.get(key).and_then(Value::as_str) {
            output.push_str(s);
        } else {
            missing.insert(key.into());
            output.push_str(slot.as_str());
        }
        if output.len() as u64 > MAX_QUERY_FILE_BYTES || missing.len() > 256 {
            return Err(invalid("template expansion too large"));
        }
    }
    output.push_str(&input[pos..]);
    Ok(output)
}

// Parse only short declaration fragments. Even a small source file could
// otherwise ask the recursive Rust parser to descend thousands of levels.
fn rust_syntax<T: syn::parse::Parse>(text: &str, part: &str) -> Result<T> {
    let unsupported = || {
        invalid(&format!(
            "unsupported Rust template: invalid or oversized {part}"
        ))
    };
    if text.len() > 4096
        || text.split_whitespace().count() > 64
        || text
            .matches(|c: char| c.is_ascii_punctuation() && c != '_')
            .count()
            > 64
    {
        return Err(unsupported());
    }
    syn::parse_str(text).map_err(|_| unsupported())
}

// Validate the declaration's shape even before the caller supplies every
// slot. The original spelling stays in the preview for the question pass.
fn rust_slot(text: &str, values: &Map<String, Value>) -> Result<String> {
    let mut missing = BTreeSet::new();
    let expanded = substitute(text, values, &mut missing)?;
    if missing.is_empty() {
        Ok(expanded)
    } else {
        Ok(SLOT.replace_all(&expanded, "Slot").into_owned())
    }
}

fn rust_ident(name: &str, values: &Map<String, Value>) -> Result<()> {
    let expanded = rust_slot(name, values)?;
    let id: syn::Ident = rust_syntax(&expanded, "identifier")?;
    if id == "gen" || id != expanded {
        return Err(invalid("unsupported Rust template: invalid identifier"));
    }
    Ok(())
}

fn stub_body(sig: &syn::Signature) -> String {
    if let syn::ReturnType::Type(_, ty) = &sig.output
        && let syn::Type::ImplTrait(opaque) = &**ty
    {
        if opaque.bounds.len() == 1
            && let Some(syn::TypeParamBound::Trait(bound)) = opaque.bounds.first()
            && let Some(segment) = bound.path.segments.last()
            && segment.ident == "Iterator"
            && let syn::PathArguments::AngleBracketed(args) = &segment.arguments
            && args
                .args
                .iter()
                .any(|arg| matches!(arg, syn::GenericArgument::AssocType(a) if a.ident == "Item"))
        {
            return "std::iter::empty()".into();
        }
        // A diverging expression need not implement the promised trait.
        return format!(
            "{{{}_body}}",
            sig.ident.to_string().trim_start_matches("r#")
        );
    }
    "todo!()".into()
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
        for item in &list {
            rust_syntax::<syn::Path>(&rust_slot(item, values)?, "derive path")?;
        }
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
        "struct" => "struct",
        _ => {
            return Err(invalid(
                "unsupported Rust template: expected a declaration or literal body",
            ));
        }
    };
    rust_ident(name, values)?;
    let vis = if matches!(visibility, "private" | "") || keyword == "impl" {
        String::new()
    } else {
        rust_syntax::<syn::Visibility>(&rust_slot(visibility, values)?, "visibility")?;
        format!("{visibility} ")
    };
    result.push_str(&format!("{vis}{keyword} {name}"));
    if keyword == "const" {
        rust_syntax::<syn::Type>(&rust_slot("{Type}", values)?, "constant type")?;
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
    if tuple || mode != "skeleton" {
        for f in fields {
            if !tuple {
                rust_ident(field(f, "name"), values)?;
            }
            let ty: syn::Type = rust_syntax(&rust_slot(field(f, "type"), values)?, "field type")?;
            if matches!(ty, syn::Type::ImplTrait(_) | syn::Type::Infer(_)) {
                return Err(invalid(
                    "unsupported Rust template: expected a concrete field type",
                ));
            }
        }
    }
    if tuple {
        result.push('(');
        for (i, f) in fields.iter().enumerate() {
            let ty = field(f, "type");
            let positional = field(f, "name") == i.to_string()
                || f.get("name").and_then(Toml::as_integer) == Some(i as i64);
            if !positional {
                return Err(invalid(
                    "unsupported Rust template: tuple fields must be numbered consecutively from zero",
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
        let mut missing = BTreeSet::new();
        let expanded = substitute(sig, values, &mut missing)?;
        let method = if missing.is_empty() {
            Some(rust_syntax::<syn::ImplItemFn>(
                &format!("{expanded} {{}}"),
                "method signature",
            )?)
        } else {
            None
        };
        if keyword == "trait" {
            result.push_str(&format!("    {};\n", sig.trim_start_matches("pub ")));
            continue;
        }
        result.push_str(&format!("    {sig} {{\n"));
        let body = if mode == "stub" {
            // A slot may supply several parameters. Inspect the expanded
            // signature but leave the source for the single rendering pass.
            if let Some(method) = method {
                for arg in &method.sig.inputs {
                    if let syn::FnArg::Typed(arg) = arg
                        && let syn::Pat::Ident(id) = &*arg.pat
                    {
                        let param = &id.ident;
                        result.push_str(&format!("        let _ = {param};\n"));
                    }
                }
                stub_body(&method.sig)
            } else {
                "todo!()".into()
            }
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
        if (mode == "complete" || mode == "stub" && language == "kotlin") && raw.contains("...") {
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
    fn rust_fields_validate_supplied_values_and_leave_open_slots() {
        let doc = "rust_type='struct'\nname_pattern='{Name}'\n[[fields.common]]\nname='{key}'\ntype='Vec<{Item}>'".parse().unwrap();
        let raw = template(&doc, "stub", 0, &Map::new()).unwrap();
        assert!(raw.contains("{key}: Vec<{Item}>"));
        for bad in [
            json!({"Name":"Record | Entity"}),
            json!({"key":"type"}),
            json!({"Item":"Loan (borrowed or due)"}),
            json!({"Item":"&".repeat(4096)}),
        ] {
            assert!(template(&doc, "stub", 0, bad.as_object().unwrap()).is_err());
        }
    }

    #[test]
    fn opaque_return_without_a_known_stub_requests_a_body() {
        let doc = "rust_type='struct'\nname_pattern='Loan'\n[[methods.common]]\nsignature='pub fn status(&self) -> impl std::fmt::Display'".parse().unwrap();
        let raw = template(&doc, "stub", 0, &Map::new()).unwrap();
        let mut missing = BTreeSet::new();
        substitute(&raw, &Map::new(), &mut missing).unwrap();
        assert_eq!(missing, BTreeSet::from(["status_body".into()]));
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
    fn typescript_bindings_and_jsx_coexist_with_explicit_slots() {
        let input = "const {label} = props; const local = 1; const obj = {local}; const n = {count};\n<{Project}Card hidden={false}>{label}</{Project}Card> {{ label }}";
        let values = json!({"local":"x","label":"Loans","count":"2","Project":"Library"});
        let mut missing = BTreeSet::new();
        assert_eq!(
            substitute_in(
                input,
                "typescript",
                values.as_object().unwrap(),
                &mut missing
            )
            .unwrap(),
            "const {label} = props; const local = 1; const obj = {local}; const n = 2;\n<LibraryCard hidden={false}>{label}</LibraryCard> Loans"
        );
        assert!(missing.is_empty());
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
