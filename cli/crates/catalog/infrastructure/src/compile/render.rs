use super::*;
use shared_syntax_infrastructure::syn;
use shared_text_infrastructure::regex::Regex;
use std::sync::LazyLock;
use syn::visit::{self, Visit};

static SLOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{\s*([A-Za-z_][\w-]*)\s*\}\}|\{([A-Za-z_][\w-]*)\}").unwrap());
static TS_BINDING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:\b(?:const|let|var|import|export)\s*|\(\s*)\{([A-Za-z_]\w*)\}\s*(?:[=:;]|from\b|\)\s*=>)").unwrap()
});
static TS_REPLACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\.\s*replace(?:All)?\s*(?:\?\.\s*)?\(\s*(?:\(\s*)*("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`)\s*(?:\)\s*|as\s+const\s*)*,"#).unwrap()
});

pub(super) fn substitute(
    input: &str,
    values: &Map<String, Value>,
    missing: &mut BTreeSet<String>,
) -> Result<String> {
    substitute_in(input, "", values, missing)
}

// Only opening brackets need storage. Even a very sparse array pattern
// with thousands of elisions needs no entries for its commas or defaults.
#[derive(Clone, Copy, Default)]
struct TsGroup {
    at: usize,
    close: usize,
    skip: usize,
    selected: bool,
}

// 64 groups use 2 KiB on a 64-bit target. Zero forces heap storage. Retest
// the small-stack cases before raising the supported 4 KiB scratch ceiling.
const TS_INLINE_GROUPS: usize = 64;
const _: () = assert!(TS_INLINE_GROUPS * size_of::<TsGroup>() <= 4096);

fn typescript_is_opener(byte: u8) -> bool {
    matches!(byte, b'(' | b'[' | b'{' | b'<')
}

fn typescript_groups(code: &str, first: usize, last: usize, groups: &mut [TsGroup]) {
    // Preserve both rules on incomplete templates. A group ends at its own
    // kind of closer, but scanning past nested commas and defaults counts
    // all bracket kinds together, including angle brackets.
    let mut count = 0;
    let end = code.len();
    let mut mixed = end;
    let mut paren = end;
    let mut bracket = end;
    let mut brace = end;
    for at in first..=last {
        let byte = code.as_bytes()[at];
        let same = match byte {
            b'(' | b')' => Some(&mut paren),
            b'[' | b']' => Some(&mut bracket),
            b'{' | b'}' => Some(&mut brace),
            b'<' | b'>' => None,
            _ => continue,
        };
        // Each unresolved offset doubles as a link to the previous open
        // group, so deep nesting needs no separate stack of indices.
        if typescript_is_opener(byte) {
            let index = count;
            count += 1;
            groups[index] = TsGroup {
                selected: false,
                at,
                close: same.map_or(end, |head| std::mem::replace(head, index)),
                skip: std::mem::replace(&mut mixed, index),
            };
        } else {
            if mixed != end {
                mixed = std::mem::replace(&mut groups[mixed].skip, at);
            }
            if let Some(head) = same
                && *head != end
            {
                *head = std::mem::replace(&mut groups[*head].close, at);
            }
        }
    }
    // A previous group index is always before the opener's byte position.
    // An unmatched opener hides the remaining input from the comma scan.
    for group in groups {
        if group.close < group.at {
            group.close = end;
        }
        if group.skip < group.at {
            group.skip = end;
        }
    }
}

fn typescript_is_ident(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || matches!(first, '_' | '$'))
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
}

fn typescript_is_parameter_list(code: &str, group: TsGroup) -> bool {
    let after = code[group.close + 1..].trim_start();
    let is_arrow = after.starts_with("=>");
    let is_decl = if after.starts_with('{') {
        true
    } else if let Some(rest) = after.strip_prefix(':') {
        let tail = rest.trim_start();
        let tb = tail.as_bytes();
        let mut j = 0usize;
        let mut found = false;
        while j < tb.len() && j <= 256 {
            if tb[j..].starts_with(b"=>") {
                found = true;
                break;
            }
            match tb[j] {
                b'{' => {
                    found = true;
                    break;
                }
                b';' | b'\n' | b'\r' => break,
                b'(' | b'[' | b'<' => {
                    if let Some(l) = symbols::group_len(&tail[j..]) {
                        j += l;
                        continue;
                    }
                    break;
                }
                _ => j += 1,
            }
        }
        found
    } else {
        false
    };
    if !(is_arrow || is_decl) {
        return false;
    }
    let before = code[..group.at].trim_end();
    let last_word = before
        .rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .next()
        .unwrap_or("");
    !matches!(
        last_word,
        "if" | "while" | "for" | "switch" | "catch" | "with"
    )
}

fn typescript_parameter_bindings<'a>(code: &'a str, names: &mut BTreeSet<&'a str>) {
    // Index one outermost parenthesized span at a time. This bounds scratch
    // space by the largest relevant span, even with many separate functions.
    let mut first = 0;
    let mut depth = 0usize;
    let mut last = 0;
    for (at, token) in code.match_indices(['(', ')']) {
        if token == "(" {
            if depth == 0 {
                first = at;
            }
            depth += 1;
        } else if depth != 0 {
            depth -= 1;
            last = at;
            if depth == 0 {
                typescript_parameter_span(code, first, at, names);
            }
        }
    }
    // Incomplete outer parentheses may still contain complete inner lists.
    if depth != 0 && first < last {
        typescript_parameter_span(code, first, last, names);
    }
}

fn typescript_parameter_span<'a>(
    code: &'a str,
    first: usize,
    last: usize,
    names: &mut BTreeSet<&'a str>,
) {
    // Ordinary parameter lists need no index.
    if !code[first..last].match_indices(['(', ',']).any(|(at, _)| {
        code[first + at + 1..last]
            .trim_start()
            .starts_with(['{', '['])
    }) {
        return;
    }
    let count = code[first..=last]
        .bytes()
        .filter(|&b| typescript_is_opener(b))
        .count();
    let mut inline;
    let mut spill;
    let groups = if count <= TS_INLINE_GROUPS {
        inline = [TsGroup::default(); TS_INLINE_GROUPS];
        &mut inline[..count]
    } else {
        spill = vec![TsGroup::default(); count];
        &mut spill[..]
    };
    typescript_groups(code, first, last, groups);

    // Children always follow parents. Mark each nested binding for this
    // forward pass instead of enqueuing siblings or recursing.
    for index in 0..groups.len() {
        let group = groups[index];
        if group.close == code.len() {
            continue;
        }
        let parameters = code.as_bytes()[group.at] == b'(';
        if parameters {
            if !typescript_is_parameter_list(code, group) {
                continue;
            }
        } else if !group.selected {
            continue;
        }
        let mut start = group.at + 1;
        loop {
            let mut end = start;
            let mut default = group.close;
            while end < group.close {
                match code.as_bytes()[end] {
                    b',' => break,
                    b'(' | b'[' | b'{' | b'<' => {
                        let nested = groups.partition_point(|g| g.at < end);
                        end = (groups[nested].skip + 1).min(group.close);
                        continue;
                    }
                    b'=' => default = default.min(end),
                    _ => {}
                }
                end += 1;
            }
            let limit = if parameters { end } else { end.min(default) };
            let mut binding = code[start..limit].trim_start();
            if !parameters && let Some(rest) = binding.strip_prefix("...") {
                // A rest binding must be a bare identifier without a default.
                let rest = rest.trim();
                if limit == end && typescript_is_ident(rest) {
                    names.insert(rest);
                }
            } else {
                if !parameters
                    && !binding.starts_with(['{', '['])
                    && let Some((_, alias)) = binding.split_once(':')
                {
                    binding = alias.trim_start();
                }
                if binding.starts_with(['{', '[']) {
                    let at = limit - binding.len();
                    let nested = groups.partition_point(|g| g.at < at);
                    if groups[nested].close < limit {
                        groups[nested].selected = true;
                    }
                } else if !parameters {
                    let name = binding.trim_end();
                    if typescript_is_ident(name) {
                        names.insert(name);
                    }
                }
            }
            if end == group.close {
                break;
            }
            start = end + 1;
        }
    }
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
    let mut operands = BTreeSet::new();
    let mut children = BTreeSet::new();
    let mut attributes = BTreeSet::new();
    if let Some(code) = &code {
        // Only paired JSX tags establish a child region. Type arguments
        // such as Array<string> have no closing tag. Scan the original text
        // because apostrophes and entities are ordinary prose in children.
        let mut open: Vec<Option<&str>> = Vec::new();
        let mut text_start = 0;
        let mut pending = Vec::new();
        for tag in symbols::jsx_tags(input) {
            if !tag.closing && code.as_bytes()[tag.start] == b'<' {
                let opening = &input[tag.start..tag.end];
                attributes.extend(
                    SLOT.find_iter(opening)
                        .filter(|slot| opening[..slot.start()].trim_end().ends_with('='))
                        .map(|slot| tag.start + slot.start()),
                );
            }
            if !open.is_empty() {
                pending.extend(
                    SLOT.find_iter(&input[text_start..tag.start])
                        .map(|slot| text_start + slot.start()),
                );
            }
            if tag.closing {
                // Type arguments inside a child expression have no closing
                // tag. Match the nearest enclosing element with this name.
                if let Some(index) = open.iter().rposition(|candidate| *candidate == tag.name) {
                    open.truncate(index);
                    if open.is_empty() {
                        children.extend(pending.drain(..));
                    }
                }
            } else if !tag.self_closing
                && (!open.is_empty()
                    || code.as_bytes().get(tag.start) == Some(&b'<')
                        && symbols::ts_expression_start(&code[..tag.start]))
            {
                open.push(tag.name);
            }
            text_start = tag.end;
        }
        // A single destructured binding can itself look exactly like a slot.
        for capture in TS_BINDING.captures_iter(code) {
            names.insert(capture.get(1).unwrap().as_str());
        }
        typescript_parameter_bindings(code, &mut names);
        // The search operand is literal data, e.g. PATH.replace("{id}", ":id").
        // Only recognize calls outside strings and comments.
        let literals = symbols::without_comments(input, language)?;
        for capture in TS_REPLACE.captures_iter(&literals) {
            if code.as_bytes()[capture.get(0).unwrap().start()] == b'.' {
                let literal = capture.get(1).unwrap();
                operands.extend(
                    SLOT.find_iter(literal.as_str())
                        .map(|slot| literal.start() + slot.start()),
                );
            }
        }
    }
    let mut output = String::new();
    let mut pos = 0;
    for capture in SLOT.captures_iter(input) {
        check_cancelled()?;
        let slot = capture.get(0).unwrap();
        let key = capture.get(1).or_else(|| capture.get(2)).unwrap().as_str();
        output.push_str(&input[pos..slot.start()]);
        pos = slot.end();
        // C and C++ share the C scanner. A braced Boolean is an initializer.
        // Double braces still opt in to explicit substitution.
        if (language == "kotlin" && input[..slot.start()].ends_with('$'))
            || (language == "c" && capture.get(2).is_some() && matches!(key, "true" | "false"))
        {
            output.push_str(slot.as_str());
            continue;
        }
        if let Some(code) = &code {
            let before = &input[..slot.start()];
            let after = &input[slot.end()..];
            let left = before.trim_end();
            let jsx = attributes.contains(&slot.start())
                || left.ends_with('>') && !left.ends_with("=>")
                || after.trim_start().starts_with("</");
            // Text can touch both braces in JSX children, e.g. <b>{days}d</b>.
            let standalone = !before.ends_with(ident) && !after.starts_with(ident);
            let body_slot = (key == "body"
                || key
                    .strip_prefix("body_")
                    .is_some_and(|suffix| suffix.parse::<usize>().is_ok()))
                && left.ends_with('{')
                && after.trim_start().starts_with('}');
            if operands.contains(&slot.start())
                || capture.get(2).is_some() && children.contains(&slot.start())
                || before.ends_with('$')
                || capture.get(2).is_some()
                    && code.as_bytes()[slot.start()] == b'{'
                    && standalone
                    && (jsx || names.contains(key) && !body_slot)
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

// Even a small template could ask the recursive Rust parser to descend
// thousands of levels through type, expression or block nesting.
fn oversized_fragment(text: &str) -> bool {
    text.len() > 4096
        || text.split_whitespace().count() > 64
        || text
            .matches(|c: char| c.is_ascii_punctuation() && c != '_')
            .count()
            > 64
}

fn rust_syntax<T: syn::parse::Parse>(text: &str, part: &str) -> Result<T> {
    let unsupported = || {
        invalid(&format!(
            "unsupported Rust template: invalid or oversized {part}"
        ))
    };
    if oversized_fragment(text) {
        return Err(unsupported());
    }
    syn::parse_str(text).map_err(|_| unsupported())
}

// Only check relationships visible within the artifact. In particular,
// external types are allowed, but bare generic names need a declaration.
#[derive(Default)]
struct RustTypes<'a> {
    scopes: Vec<&'a syn::Generics>,
    unbound: BTreeSet<String>,
    declared: BTreeSet<String>,
    concrete: BTreeSet<String>,
    applied: BTreeSet<String>,
    objects: BTreeSet<String>,
    crate_root: bool,
}

impl<'a> Visit<'a> for RustTypes<'a> {
    fn visit_item(&mut self, item: &'a syn::Item) {
        let depth = self.scopes.len();
        let declaration = match item {
            syn::Item::Struct(t) => Some((&t.ident, &t.generics)),
            syn::Item::Enum(t) => Some((&t.ident, &t.generics)),
            syn::Item::Type(t) => Some((&t.ident, &t.generics)),
            syn::Item::Union(t) => Some((&t.ident, &t.generics)),
            syn::Item::Trait(t) => Some((&t.ident, &t.generics)),
            _ => None,
        };
        if let Some((name, generics)) = declaration {
            self.declared.insert(name.to_string());
            if generics.params.is_empty() {
                self.concrete.insert(name.to_string());
            }
            self.scopes.push(generics);
        } else {
            match item {
                syn::Item::Impl(block) => self.scopes.push(&block.generics),
                syn::Item::Fn(f) => self.scopes.push(&f.sig.generics),
                _ => (),
            }
        }
        visit::visit_item(self, item);
        self.scopes.truncate(depth);
    }

    // Inline modules have independent imports, types and inherent methods.
    fn visit_item_mod(&mut self, _: &'a syn::ItemMod) {}

    fn visit_use_name(&mut self, name: &'a syn::UseName) {
        self.declared.insert(name.ident.to_string());
    }

    fn visit_use_rename(&mut self, name: &'a syn::UseRename) {
        self.declared.insert(name.rename.to_string());
    }

    fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
        self.scopes.push(&f.sig.generics);
        visit::visit_impl_item_fn(self, f);
        self.scopes.pop();
    }

    fn visit_trait_item_fn(&mut self, f: &'a syn::TraitItemFn) {
        self.scopes.push(&f.sig.generics);
        visit::visit_trait_item_fn(self, f);
        self.scopes.pop();
    }

    fn visit_type_path(&mut self, ty: &'a syn::TypePath) {
        if ty.qself.is_none() && ty.path.segments.len() == 1 {
            let segment = &ty.path.segments[0];
            let name = segment.ident.to_string();
            if let syn::PathArguments::AngleBracketed(args) = &segment.arguments
                && !args.args.is_empty()
            {
                self.applied.insert(name);
            } else if name.len() == 1
                && name.as_bytes()[0].is_ascii_uppercase()
                && !self.scopes.iter().any(|g| {
                    g.type_params().any(|p| p.ident == segment.ident)
                        || g.const_params().any(|p| p.ident == segment.ident)
                })
            {
                self.unbound.insert(name);
            }
        }
        visit::visit_type_path(self, ty);
    }

    fn visit_type_trait_object(&mut self, ty: &'a syn::TypeTraitObject) {
        for bound in &ty.bounds {
            if let syn::TypeParamBound::Trait(bound) = bound
                && (bound.path.segments.len() == 1
                    || bound.path.segments.len() == 2
                        && (bound.path.segments[0].ident == "self"
                            || self.crate_root && bound.path.segments[0].ident == "crate"))
                && let Some(name) = bound.path.segments.last()
            {
                self.objects.insert(name.ident.to_string());
            }
        }
        visit::visit_type_trait_object(self, ty);
    }
}

fn sized_bound(bound: &syn::TypeParamBound) -> bool {
    matches!(bound, syn::TypeParamBound::Trait(t) if t.path.is_ident("Sized"))
}

fn requires_sized_self(generics: &syn::Generics) -> bool {
    generics.where_clause.as_ref().is_some_and(|clause| {
        clause.predicates.iter().any(|predicate| {
            matches!(predicate, syn::WherePredicate::Type(ty)
                if matches!(&ty.bounded_ty, syn::Type::Path(p) if p.path.is_ident("Self"))
                && ty.bounds.iter().any(sized_bound))
        })
    })
}

fn dyn_method(sig: &syn::Signature) -> bool {
    // Static constructors and other non-dispatchable methods may opt out.
    if requires_sized_self(&sig.generics) {
        return true;
    }
    // Only the receiver can name Self directly. Associated types such as
    // Self::Item are still permitted in the other arguments and result.
    #[derive(Default)]
    struct UsesSelf(bool);
    impl Visit<'_> for UsesSelf {
        fn visit_type_path(&mut self, ty: &syn::TypePath) {
            self.0 |= ty.path.is_ident("Self");
            visit::visit_type_path(self, ty);
        }
    }
    let mut uses_self = UsesSelf::default();
    for param in &sig.inputs {
        if let syn::FnArg::Typed(arg) = param {
            uses_self.visit_type(&arg.ty);
        }
    }
    uses_self.visit_return_type(&sig.output);
    !uses_self.0
        && sig.receiver().is_some()
        && sig.asyncness.is_none()
        && sig.generics.type_params().next().is_none()
        && sig.generics.const_params().next().is_none()
        && !matches!(&sig.output, syn::ReturnType::Type(_, ty) if matches!(&**ty, syn::Type::ImplTrait(_)))
}

fn rust_file(source: &str) -> Result<()> {
    let code = symbols::mask(source, "rust")?;
    let mut depth = 0_usize;
    for b in code.bytes() {
        match b {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => depth = depth.saturating_sub(1),
            _ => (),
        }
        if depth > 32 {
            return Err(invalid("unsupported Rust template: excessive nesting"));
        }
    }
    if code.split(['{', '}', ';']).any(oversized_fragment) {
        return Err(invalid(
            "unsupported Rust template: oversized declaration or expression",
        ));
    }
    let file = syn::parse_file(source).map_err(|e| {
        invalid(&format!(
            "unsupported Rust template: invalid assembled file ({e})"
        ))
    })?;
    rust_items(&file.items, &[])
}

// cfg_attr(P, cfg(Q)) permits an item whenever !P || Q. Keep these
// conditions on the declaration, separate from its method identity.
#[derive(Clone)]
enum Cfg {
    Atom(String),
    Not(Box<Cfg>),
    All(Vec<Cfg>),
    Any(Vec<Cfg>),
}

impl Cfg {
    fn parse(meta: &syn::Meta) -> Option<Self> {
        let key = meta.path().get_ident()?.to_string();
        match meta {
            // These families cannot coexist, but a target can be neither.
            syn::Meta::Path(_) if key == "windows" => Some(Self::All(vec![
                Self::Atom(key),
                Self::Not(Box::new(Self::Atom("unix".into()))),
            ])),
            syn::Meta::Path(_) => Some(Self::Atom(key)),
            syn::Meta::NameValue(pair) => {
                let syn::Expr::Lit(value) = &pair.value else {
                    return None;
                };
                let syn::Lit::Str(value) = &value.lit else {
                    return None;
                };
                Some(Self::Atom(format!("{key}={}", value.value())))
            }
            syn::Meta::List(list) => {
                let parts = list
                    .parse_args_with(
                        syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                    )
                    .ok()?;
                let mut args = parts.iter();
                Some(match key.as_str() {
                    "cfg" => Self::parse(args.next()?)?,
                    "not" => Self::Not(Box::new(Self::parse(args.next()?)?)),
                    "any" => Self::Any(args.map(Self::parse).collect::<Option<_>>()?),
                    "all" => Self::All(args.map(Self::parse).collect::<Option<_>>()?),
                    "cfg_attr" => Self::Any(vec![
                        Self::Not(Box::new(Self::parse(args.next()?)?)),
                        Self::All(args.filter_map(Self::gate).collect()),
                    ]),
                    _ => return None,
                })
            }
        }
    }

    fn gate(meta: &syn::Meta) -> Option<Self> {
        if meta.path().is_ident("cfg") || meta.path().is_ident("cfg_attr") {
            Self::parse(meta)
        } else {
            None
        }
    }

    fn enabled<'a>(
        &'a self,
        values: &BTreeMap<&'a str, bool>,
    ) -> std::result::Result<bool, &'a str> {
        match self {
            Self::Atom(name) => values.get(name.as_str()).copied().ok_or(name),
            Self::Not(inner) => Ok(!inner.enabled(values)?),
            Self::All(args) => args
                .iter()
                .try_fold(true, |ok, arg| Ok(ok && arg.enabled(values)?)),
            Self::Any(args) => args
                .iter()
                .try_fold(false, |ok, arg| Ok(ok || arg.enabled(values)?)),
        }
    }
}

fn overlap<'a>(left: &'a [Cfg], right: &'a [Cfg], values: &mut BTreeMap<&'a str, bool>) -> bool {
    for gate in left.iter().chain(right) {
        match gate.enabled(values) {
            Ok(false) => return false,
            Ok(true) => (),
            Err(name) => {
                // Bound work for adversarial templates. Beyond the limit we
                // cannot establish that the two declarations are exclusive.
                if values.len() >= 12 {
                    return true;
                }
                let found = [true, false].into_iter().any(|value| {
                    if value
                        && let Some((
                            key @ ("target_os"
                            | "target_arch"
                            | "target_pointer_width"
                            | "target_endian"
                            | "target_env"
                            | "target_vendor"
                            | "target_abi"),
                            _,
                        )) = name.split_once('=')
                        && values.iter().any(|(other, enabled)| {
                            *enabled && other.split_once('=').is_some_and(|(k, _)| k == key)
                        })
                    {
                        return false;
                    }
                    values.insert(name, value);
                    overlap(left, right, values)
                });
                values.remove(name);
                return found;
            }
        }
    }
    true
}

fn gates(attrs: &[syn::Attribute]) -> Vec<Cfg> {
    attrs
        .iter()
        .filter_map(|attr| Cfg::gate(&attr.meta))
        .collect()
}

// Preserve repeated variables and nested arguments. Each impl has its
// own variable namespace, even when both authors chose the same spelling.
#[derive(Clone)]
enum Argument {
    Variable(String),
    Concrete(String, Vec<Argument>),
}

impl Argument {
    fn path(path: &syn::Path, generics: &syn::Generics) -> Option<Self> {
        if let Some(id) = path.get_ident()
            && (generics.type_params().any(|p| p.ident == *id)
                || generics.const_params().any(|p| p.ident == *id))
        {
            return Some(Self::Variable(id.to_string()));
        }
        let mut name = String::new();
        let mut args = vec![];
        for segment in &path.segments {
            if !name.is_empty() {
                name.push_str("::");
            }
            name.push_str(segment.ident.to_string().trim_start_matches("r#"));
            if let syn::PathArguments::AngleBracketed(list) = &segment.arguments {
                for arg in &list.args {
                    args.push(match arg {
                        syn::GenericArgument::Lifetime(_) => Self::Concrete("'".into(), vec![]),
                        syn::GenericArgument::Type(ty) => Self::ty(ty, generics)?,
                        syn::GenericArgument::Const(expr) => Self::constant(expr, generics)?,
                        _ => return None,
                    });
                }
            }
        }
        Some(Self::Concrete(name, args))
    }

    fn ty(ty: &syn::Type, generics: &syn::Generics) -> Option<Self> {
        match ty {
            syn::Type::Path(t) if t.qself.is_none() => Self::path(&t.path, generics),
            syn::Type::Paren(t) => Self::ty(&t.elem, generics),
            syn::Type::Tuple(t) => Some(Self::Concrete(
                "()".into(),
                t.elems
                    .iter()
                    .map(|v| Self::ty(v, generics))
                    .collect::<Option<_>>()?,
            )),
            syn::Type::Reference(t) => Some(Self::Concrete(
                if t.mutability.is_some() { "&mut" } else { "&" }.into(),
                vec![Self::ty(&t.elem, generics)?],
            )),
            syn::Type::Array(t) => Some(Self::Concrete(
                "[]".into(),
                vec![
                    Self::ty(&t.elem, generics)?,
                    Self::constant(&t.len, generics)?,
                ],
            )),
            syn::Type::Slice(t) => Some(Self::Concrete(
                "[slice]".into(),
                vec![Self::ty(&t.elem, generics)?],
            )),
            _ => None,
        }
    }

    fn constant(expr: &syn::Expr, generics: &syn::Generics) -> Option<Self> {
        let value = match expr {
            syn::Expr::Path(p) => return Self::path(&p.path, generics),
            syn::Expr::Lit(lit) => match &lit.lit {
                syn::Lit::Int(n) => n.base10_digits().to_owned(),
                syn::Lit::Bool(b) => b.value.to_string(),
                syn::Lit::Char(c) => format!("{:?}", c.value()),
                _ => return None,
            },
            syn::Expr::Block(b) => {
                let [syn::Stmt::Expr(value, None)] = b.block.stmts.as_slice() else {
                    return None;
                };
                return Self::constant(value, generics);
            }
            _ => return None,
        };
        Some(Self::Concrete(value, vec![]))
    }
}

fn inherent_type(block: &syn::ItemImpl) -> Option<(String, Vec<Argument>)> {
    let syn::Type::Path(ty) = &*block.self_ty else {
        return None;
    };
    if block.trait_.is_some()
        || ty.qself.is_some()
        || !(ty.path.segments.len() == 1
            || ty.path.segments.len() == 2 && ty.path.segments[0].ident == "self")
    {
        return None;
    }
    match Argument::path(&ty.path, &block.generics)? {
        Argument::Concrete(name, args) => Some((name.trim_start_matches("self::").into(), args)),
        _ => None,
    }
}

fn compatible(left: &[Argument], right: &[Argument]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    // The side distinguishes unrelated variables with the same name.
    let mut bindings = BTreeMap::<(bool, &str), (bool, &Argument)>::new();
    let mut pairs: Vec<_> = left
        .iter()
        .zip(right)
        .map(|(a, b)| ((false, a), (true, b)))
        .collect();
    while let Some((a, b)) = pairs.pop() {
        match (a.1, b.1) {
            (Argument::Concrete(x, xs), Argument::Concrete(y, ys)) => {
                if x != y || xs.len() != ys.len() {
                    return false;
                }
                pairs.extend(xs.iter().zip(ys).map(|(x, y)| ((a.0, x), (b.0, y))));
            }
            (Argument::Variable(x), Argument::Variable(y)) if a.0 == b.0 && x == y => {}
            (Argument::Variable(x), _) if bindings.contains_key(&(a.0, x)) => {
                pairs.push((bindings[&(a.0, x.as_str())], b));
            }
            (_, Argument::Variable(y)) if bindings.contains_key(&(b.0, y)) => {
                pairs.push((a, bindings[&(b.0, y.as_str())]));
            }
            (Argument::Variable(x), _) => {
                // T = Vec<T> has no finite solution. Follow earlier bindings
                // too, so an indirect cycle cannot grow the work list forever.
                let mut pending = vec![b];
                let mut visited = BTreeSet::new();
                while let Some((side, term)) = pending.pop() {
                    match term {
                        Argument::Concrete(_, args) => {
                            pending.extend(args.iter().map(|arg| (side, arg)))
                        }
                        Argument::Variable(n) if side == a.0 && n == x => return false,
                        Argument::Variable(n) if visited.insert((side, n)) => {
                            pending.extend(bindings.get(&(side, n)).copied());
                        }
                        _ => {}
                    }
                }
                bindings.insert((a.0, x), b);
            }
            (_, Argument::Variable(_)) => pairs.push((b, a)),
        }
    }
    true
}

fn check_associated_types(t: &syn::ItemTrait) -> Result<()> {
    // External traits may supply associated types. Standard marker and
    // comparison traits cannot, even when written with a qualified path.
    fn supplies_type(bound: &syn::TypeParamBound) -> bool {
        matches!(bound, syn::TypeParamBound::Trait(b)
        if (b.path.segments.len() > 1 && !matches!(b.path.segments[0].ident.to_string().as_str(), "std" | "core"))
        || b.path.segments.last().is_some_and(|seg| !matches!(
            seg.ident.to_string().as_str(),
            "Send" | "Sync" | "Sized" | "Unpin" | "Copy" | "Clone" | "Default" |
            "Eq" | "PartialEq" | "Ord" | "PartialOrd" | "Debug" | "Display" | "Hash"
        )))
    }
    fn self_bound(generics: &syn::Generics) -> bool {
        generics.where_clause.as_ref().is_some_and(|clause| {
            clause.predicates.iter().any(|predicate| {
                matches!(predicate,
                syn::WherePredicate::Type(ty)
                if matches!(&ty.bounded_ty, syn::Type::Path(p) if p.path.is_ident("Self"))
                    && ty.bounds.iter().any(supplies_type))
            })
        })
    }
    if t.supertraits.iter().any(supplies_type) || self_bound(&t.generics) {
        return Ok(());
    }
    #[derive(Default)]
    struct Associated(BTreeSet<String>);
    impl Visit<'_> for Associated {
        fn visit_trait_item_fn(&mut self, f: &syn::TraitItemFn) {
            if !self_bound(&f.sig.generics) {
                visit::visit_trait_item_fn(self, f);
            }
        }

        fn visit_type_path(&mut self, ty: &syn::TypePath) {
            if ty.qself.is_none()
                && ty.path.segments.len() == 2
                && ty.path.segments[0].ident == "Self"
            {
                self.0.insert(ty.path.segments[1].ident.to_string());
            }
            visit::visit_type_path(self, ty);
        }
    }
    let mut used = Associated::default();
    used.visit_item_trait(t);
    for item in &t.items {
        if let syn::TraitItem::Type(a) = item {
            used.0.remove(&a.ident.to_string());
        }
    }
    if let Some(name) = used.0.first() {
        return Err(invalid(&format!(
            "unsupported Rust template: {} references Self::{name} without declaring associated type {name}",
            t.ident
        )));
    }
    Ok(())
}

fn rust_items(items: &[syn::Item], ancestors: &[(&RustTypes<'_>, &[syn::Item])]) -> Result<()> {
    let mut types = RustTypes {
        crate_root: ancestors.is_empty(),
        ..Default::default()
    };
    for item in items {
        types.visit_item(item);
    }
    fn type_names(items: &[syn::Item], out: &mut BTreeSet<String>) {
        for item in items {
            match item {
                syn::Item::Struct(t) => {
                    out.insert(t.ident.to_string());
                }
                syn::Item::Enum(t) => {
                    out.insert(t.ident.to_string());
                }
                syn::Item::Union(t) => {
                    out.insert(t.ident.to_string());
                }
                syn::Item::Type(t) => {
                    out.insert(t.ident.to_string());
                }
                syn::Item::Trait(t) => {
                    out.insert(t.ident.to_string());
                }
                syn::Item::Mod(module) => {
                    out.insert(module.ident.to_string());
                }
                _ => {}
            }
        }
    }
    fn glob_paths(tree: &syn::UseTree, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        match tree {
            syn::UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                glob_paths(&path.tree, prefix, out);
                prefix.pop();
            }
            syn::UseTree::Glob(_) => out.push(prefix.clone()),
            syn::UseTree::Group(group) => {
                for item in &group.items {
                    glob_paths(item, prefix, out);
                }
            }
            syn::UseTree::Name(_) | syn::UseTree::Rename(_) => {}
        }
    }
    for item in items {
        if let syn::Item::Use(import) = item {
            let mut globs = vec![];
            glob_paths(&import.tree, &mut Vec::new(), &mut globs);
            for path in globs {
                let (scope, segments) = match path.first().map(String::as_str) {
                    Some("self") => (items, &path[1..]),
                    Some("crate") => (ancestors.first().map_or(items, |a| a.1), &path[1..]),
                    Some("super") => {
                        let levels = path.iter().take_while(|s| *s == "super").count();
                        let Some(&(parent, scope)) = ancestors.iter().rev().nth(levels - 1) else {
                            continue;
                        };
                        if levels == path.len() {
                            // A direct ancestor glob also imports its local aliases.
                            types
                                .declared
                                .extend(parent.declared.iter().filter(|s| s.len() == 1).cloned());
                        }
                        (scope, &path[levels..])
                    }
                    _ => (items, path.as_slice()),
                };
                // A glob exposes only immediate members of the named module.
                let contents = segments.iter().try_fold(scope, |scope, name| {
                    scope.iter().find_map(|item| match item {
                        syn::Item::Mod(module) if module.ident == name => {
                            module.content.as_ref().map(|(_, body)| body.as_slice())
                        }
                        _ => None,
                    })
                });
                if let Some(contents) = contents {
                    type_names(contents, &mut types.declared);
                }
            }
        }
    }
    if let Some(name) = types.unbound.difference(&types.declared).next() {
        return Err(invalid(&format!(
            "unsupported Rust template: undeclared generic parameter {name}"
        )));
    }
    if let Some(name) = types.applied.intersection(&types.concrete).next() {
        return Err(invalid(&format!(
            "unsupported Rust template: {name} takes no generic arguments"
        )));
    }
    struct Method {
        arguments: Vec<Argument>,
        conditions: Vec<Cfg>,
    }
    let mut inherent = BTreeMap::new();
    for item in items {
        let mut local = BTreeMap::<String, Vec<Method>>::new();
        let mut arguments = vec![];
        let mut impl_gates = vec![];
        let names = if let syn::Item::Impl(block) = item
            && let Some((key, params)) = inherent_type(block)
        {
            arguments = params;
            impl_gates = gates(&block.attrs);
            inherent.entry(key).or_default()
        } else {
            &mut local
        };
        let mut method = |sig: &syn::Signature, attrs: &[syn::Attribute]| {
            let mut conditions = impl_gates.clone();
            conditions.extend(gates(attrs));
            let prior = names
                .entry(sig.ident.to_string().trim_start_matches("r#").to_owned())
                .or_default();
            if prior.iter().any(|other| {
                compatible(&other.arguments, &arguments)
                    && overlap(&other.conditions, &conditions, &mut BTreeMap::new())
            }) {
                return Err(invalid(&format!(
                    "unsupported Rust template: duplicate method {}",
                    sig.ident
                )));
            }
            prior.push(Method {
                arguments: arguments.clone(),
                conditions,
            });
            Ok(())
        };
        match item {
            syn::Item::Impl(block) => {
                for member in &block.items {
                    if let syn::ImplItem::Fn(f) = member {
                        method(&f.sig, &f.attrs)?;
                    }
                }
            }
            syn::Item::Mod(module) => {
                if let Some((_, contents)) = &module.content {
                    let mut parents = ancestors.to_vec();
                    parents.push((&types, items));
                    rust_items(contents, &parents)?;
                }
            }
            syn::Item::Trait(t) => {
                check_associated_types(t)?;
                let dynamic = types.objects.contains(&t.ident.to_string());
                if dynamic
                    && (t.supertraits.iter().any(sized_bound) || requires_sized_self(&t.generics) || t.items.iter().any(|m| {
                        matches!(m, syn::TraitItem::Const(_))
                            || matches!(m, syn::TraitItem::Type(a) if !a.generics.params.is_empty())
                    }))
                {
                    return Err(invalid(&format!(
                        "unsupported Rust template: {} is not dyn compatible",
                        t.ident
                    )));
                }
                for member in &t.items {
                    if let syn::TraitItem::Fn(f) = member {
                        method(&f.sig, &f.attrs)?;
                        if dynamic && !dyn_method(&f.sig) {
                            return Err(invalid(&format!(
                                "unsupported Rust template: {} prevents use of dyn {}",
                                f.sig.ident, t.ident
                            )));
                        }
                    }
                }
            }
            _ => (),
        }
    }
    Ok(())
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

#[derive(Default)]
struct FloatTypes(bool);

impl Visit<'_> for FloatTypes {
    fn visit_type_path(&mut self, ty: &syn::TypePath) {
        self.0 |= ty
            .path
            .segments
            .last()
            .is_some_and(|s| s.ident == "f32" || s.ident == "f64");
        visit::visit_type_path(self, ty);
    }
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
        // Only promise Copy for primitive wrappers whose payload is known
        // to support it. An owned String or collection cannot implement Copy.
        let wrapper = doc
            .get("fields")
            .and_then(|f| f.get("common"))
            .is_some_and(|fields| {
                entries(fields)
                    .iter()
                    .any(|f| field(f, "type") == "{PrimitiveType}")
            });
        let float = if wrapper && let Some(ty) = values.get("PrimitiveType").and_then(Value::as_str)
        {
            let mut floats = FloatTypes::default();
            floats.visit_type(&rust_syntax::<syn::Type>(ty, "primitive type")?);
            floats.0
        } else {
            false
        };
        let copy = !wrapper
            || values
                .get("PrimitiveType")
                .and_then(Value::as_str)
                .is_none_or(|ty| {
                    matches!(
                        ty.trim(),
                        "bool"
                            | "char"
                            | "u8"
                            | "u16"
                            | "u32"
                            | "u64"
                            | "u128"
                            | "usize"
                            | "i8"
                            | "i16"
                            | "i32"
                            | "i64"
                            | "i128"
                            | "isize"
                            | "f32"
                            | "f64"
                    )
                });
        let list: Vec<_> = derives
            .iter()
            .filter_map(Toml::as_str)
            .filter(|name| *name != "Copy" || copy)
            .filter(|name| !float || !matches!(*name, "Eq" | "Ord" | "Hash"))
            .collect();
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

// A when body requires a branch even if the entire expression is a stub.
fn kotlin_stubs(body: &str) -> Result<String> {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\s*(\.\.\.)\s*\}").unwrap());
    static WHEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bwhen\b").unwrap());
    let code = symbols::mask(body, "kotlin")?;
    let mut branches = BTreeSet::new();
    for keyword in WHEN.find_iter(&code) {
        let mut rest = code[keyword.end()..].trim_start();
        if rest.starts_with('(') {
            let Some(len) = symbols::group_len(rest) else {
                continue;
            };
            rest = rest[len..].trim_start();
        }
        branches.insert(code.len() - rest.len());
    }
    let mut out = String::new();
    let mut pos = 0;
    for block in BLOCK.captures_iter(&code) {
        let ellipsis = block.get(1).unwrap();
        out.push_str(&body[pos..ellipsis.start()]);
        if branches.contains(&block.get(0).unwrap().start()) {
            out.push_str("else -> ");
        }
        out.push_str("TODO()");
        pos = ellipsis.end();
    }
    out.push_str(&body[pos..]);
    Ok(out)
}

// Each enum entry is an independent choice. Keep the original key for the
// first entry and ask for numbered keys for additional entries.
fn kotlin_enum(body: &str, values: &Map<String, Value>) -> Result<String> {
    static ENTRY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:\{ENTRY\}|[A-Za-z_]\w*)").unwrap());
    let code = symbols::mask(body, "kotlin")?;
    static ENUM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\benum\s+class\s+(?:\{\w+\}|\w+)").unwrap());
    let mut index = 0;
    let mut pos = 0;
    let mut out = String::new();
    for declaration in ENUM.find_iter(&code) {
        let mut cursor = declaration.end();
        let body_open = loop {
            while cursor < code.len()
                && !matches!(code.as_bytes()[cursor], b'{' | b'(' | b'[' | b'<' | b';')
            {
                cursor += 1;
            }
            match code.as_bytes().get(cursor) {
                Some(b'{') => {
                    if let Some(len) = symbols::group_len(&code[cursor..]) {
                        let inner = code[cursor + 1..cursor + len - 1].trim();
                        let rest = code[cursor + len..].trim_start();
                        let slot = !inner.is_empty()
                            && inner
                                .chars()
                                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
                            && rest.starts_with(['{', ',', '<', '(']);
                        if slot {
                            cursor += len;
                            continue;
                        }
                    }
                    break Some(cursor + 1);
                }
                Some(b';') | None => break None,
                Some(_) => {
                    let Some(len) = symbols::group_len(&code[cursor..]) else {
                        break None;
                    };
                    cursor += len;
                }
            }
        };
        let Some(start) = body_open else {
            continue;
        };
        let Some(len) = symbols::group_len(&code[start - 1..]) else {
            continue;
        };
        let mut rest = &code[start..start + len - 2];
        let mut names = BTreeSet::new();
        while !rest.is_empty() {
            rest = rest.trim_start();
            while let Some((_, size)) = symbols::attribute(rest) {
                rest = rest[size..].trim_start();
            }
            let offset = start + len - 2 - rest.len();
            let Some(entry) = ENTRY.find(rest) else { break };
            rest = rest[entry.end()..].trim_start();
            // Constructor arguments and class bodies may contain further
            // commas and identifiers that are not entries of this enum.
            for open in ['(', '{'] {
                if rest.starts_with(open)
                    && let Some(len) = symbols::group_len(rest)
                {
                    rest = rest[len..].trim_start();
                }
            }
            rest = rest.strip_prefix(',').unwrap_or_default();
            let name = if entry.as_str() == "{ENTRY}" {
                index += 1;
                let key = if index == 1 {
                    "ENTRY".to_owned()
                } else {
                    format!("ENTRY_{index}")
                };
                out.push_str(&body[pos..offset]);
                out.push_str(&format!("{{{key}}}"));
                pos = offset + entry.end();
                let Some(name) = values.get(&key).and_then(Value::as_str) else {
                    continue;
                };
                let name = name.trim();
                if !scaffold::identifier(name, true) {
                    return Err(invalid("expected a Kotlin enum entry name"));
                }
                name
            } else {
                entry.as_str()
            };
            if !names.insert(name) {
                return Err(invalid(&format!("duplicate Kotlin enum entry: {name}")));
            }
        }
    }
    out.push_str(&body[pos..]);
    Ok(out)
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
        .or_else(|| literal("code"))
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
        && (mode != "skeleton"
            || field(t, "name_pattern").is_empty()
            || visibility == "n/a"
            || std::path::Path::new(name).extension().is_some())
    {
        return Ok(body.to_owned());
    }
    if mode == "skeleton" && !pattern.is_empty() && !field(meta, "swift_type").is_empty() {
        // SDK templates declare their type. App templates can contain multiple
        // declarations, so use only the one matching the primary filename.
        let access = if visibility.is_empty() {
            field(t, "access")
                .split_whitespace()
                .next()
                .unwrap_or_default()
        } else {
            visibility
        };
        const ACCESS: [&str; 6] = [
            "public",
            "internal",
            "package",
            "private",
            "fileprivate",
            "open",
        ];
        for kind in [
            "struct",
            "enum",
            "final class",
            "class",
            "protocol",
            "actor",
        ] {
            let declaration = field(t, "declaration");
            let matches_body = declaration.is_empty()
                && body.is_some_and(|source| {
                    let prefix = format!("{kind} {name}");
                    source.lines().any(|line| {
                        let mut line = line.trim_start();
                        while let Some((modifier, rest)) = line.split_once(char::is_whitespace)
                            && (modifier == "nonisolated" || ACCESS.contains(&modifier))
                        {
                            line = rest.trim_start();
                        }
                        line.strip_prefix(&prefix)
                            .is_some_and(|tail| tail.starts_with([':', ' ', '{', '<']))
                    })
                });
            if (declaration == kind || matches_body) && ACCESS.contains(&access) {
                return Ok(format!("{access} {kind} {name} {{}}\n"));
            }
        }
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

// Reserve explicit answers even in strings and comments, where substitution
// still applies. Only the automatic elisions are restricted to code.
fn automatic_slots<'a>(
    text: &'a str,
    language: &str,
    prefix: &'static str,
) -> impl FnMut() -> String + 'a {
    let interpolation = matches!(language, "kotlin" | "typescript");
    let reserved: BTreeSet<_> = SLOT
        .captures_iter(text)
        .filter(|slot| !interpolation || !text[..slot.get(0).unwrap().start()].ends_with('$'))
        .filter_map(|slot| slot.get(1).or_else(|| slot.get(2)).map(|key| key.as_str()))
        .collect();
    let mut index = 0usize;
    move || loop {
        index += 1;
        let key = if prefix == "body" && index == 1 {
            prefix.to_owned()
        } else {
            format!("{prefix}_{index}")
        };
        if !reserved.contains(key.as_str()) {
            return key;
        }
    }
}

fn body_slots(text: &str, language: &str, mode: &str) -> Result<String> {
    if mode == "stub" && language == "kotlin" {
        return kotlin_stubs(text);
    }
    let code = symbols::mask(text, language)?;
    let mut result = String::new();
    let mut pos = 0;
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\s*\.\.\.\s*\}").unwrap());
    let mut next_body = automatic_slots(text, language, "body");
    for matched in BLOCK.find_iter(&code) {
        let i = matched.start();
        result.push_str(&text[pos..i]);
        let slot = match (mode, language) {
            ("stub", "rust") => "{ todo!() }".to_string(),
            ("stub", _) => "{ TODO() }".to_string(),
            _ => format!("{{ {{{}}} }}", next_body()),
        };
        result.push_str(&slot);
        pos = matched.end();
    }
    result.push_str(&text[pos..]);
    Ok(result)
}

// The C scanner also handles C++. An ellipsis can declare a catch-all
// handler or a parameter pack, or expand a pack after its pattern.
fn cpp_ellipsis(code: &str, start: usize) -> bool {
    let before = code[..start].trim_end();
    let after = code[start + 3..].trim_start();
    fn ident(c: char) -> bool {
        c == '_' || c.is_alphanumeric()
    }
    fn word(s: &str) -> &str {
        s.rsplit(|c| !ident(c)).next().unwrap_or_default()
    }
    if let Some(prefix) = before.strip_suffix('(') {
        return after.starts_with(')') && word(prefix.trim_end()) == "catch";
    }
    match word(before) {
        "sizeof" => after.starts_with('('),
        "return" | "co_return" | "throw" | "co_yield" | "case" => false,
        _ => {
            let declaration = after.starts_with(ident)
                && (before.ends_with(ident) || before.ends_with(['&', '*', '>']));
            let expansion = after.starts_with([',', ')', ']', '}', '>'])
                && (before.ends_with(ident) || before.ends_with([')', ']', '}']));
            declaration || expansion
        }
    }
}

// Give each omitted expression its own substitution, without treating prose or
// string literals containing ellipses as code.
fn expression_slots(text: &str, language: &str) -> Result<String> {
    let masked = symbols::mask(text, language)?;
    let mut out = String::new();
    let mut pos = 0;
    let mut next_expression = automatic_slots(text, language, "expression");
    let elisions = masked.match_indices("...").filter(|&(start, _)| {
        // A spread has a right operand. A Swift range may have either
        // operand, and a variadic parameter ends in an ellipsis.
        let after = text[start + 3..].trim_start();
        let no_rhs = after.is_empty() || after.starts_with([',', ')', ']', '}', ';']);
        match language {
            "c" => !symbols::c_variadic(&masked, start) && !cpp_ellipsis(&masked, start),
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
        out.push_str(&format!("{{{}}}", next_expression()));
        pos = start + 3;
    }
    out.push_str(&text[pos..]);
    Ok(out)
}

impl Compiler {
    pub(super) fn render(mut self, args: &Args) -> Result<Value> {
        let target = args.target.as_deref().unwrap_or_default();
        let rel = strip_template_root_prefix(
            target,
            &path(args.template_path.as_deref().unwrap_or_default())?,
        )?;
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
        let output = path(args.output_path.as_deref().unwrap_or_default())?;
        if let Some(owner) = self.graph.ownership(&output, true)
            && owner.matched_declared_root
            && !owner.targets.contains_key(target)
        {
            return Err(invalid("output belongs to a different target"));
        }
        let mode = args.mode.as_deref().unwrap_or_default();
        let values = Map::from_iter(
            args.substitutions
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone()))),
        );
        let mut missing = BTreeSet::new();
        let language =
            symbols::language(&output).unwrap_or_else(|| rel.split('/').next().unwrap_or(target));
        // A native companion needs its own reviewed plan. A request for a
        // .build file must never put Goose source into the linker sidecar.
        let mut raw = if language == "goose" && output.ends_with(".build") {
            let name = output.rsplit('/').next().unwrap_or_default();
            doc.get("build_sidecar")
                .filter(|sidecar| field(sidecar, "filename") == name)
                .and_then(|sidecar| sidecar.get("content")?.as_str())
                .filter(|content| !content.trim().is_empty())
                .ok_or_else(|| invalid("template has no matching Goose build sidecar"))?
                .to_owned()
        } else {
            template(&doc, mode, 0, &values)?
        };
        if raw.contains("...") {
            raw = body_slots(&raw, language, mode)?;
        }
        if language == "kotlin" && raw.contains("{ENTRY}") {
            raw = kotlin_enum(&raw, &values)?;
        }
        if (mode == "complete" || mode == "stub" && language == "kotlin") && raw.contains("...") {
            raw = expression_slots(&raw, language)?;
        }
        let proposed = substitute_in(&raw, language, &values, &mut missing)?;
        // Unanswered placeholders can stand for whole parameter lists or
        // bodies. Validate once the assembled source is a complete file.
        if language == "rust" && missing.is_empty() {
            rust_file(&proposed)?;
        }
        for key in missing {
            self.plan.question("placeholder", &source, &key);
        }
        self.plan.scope = Scope::Artifact {
            target: Some(target.to_owned()),
            path: Some(output.clone()),
        };
        let old = self.existing(&output)?;
        self.propose(&output, target, old.as_deref(), proposed, [source])?;
        plan::finish(&mut self.plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_boolean_initializers_are_not_template_questions() {
        let values = json!({"project": "books", "false": "explicit"});
        for path in ["item.hpp", "item.cpp", "item.h", "item.c"] {
            let mut missing = BTreeSet::new();
            let rendered = substitute_in(
                "{project} bool enabled{true}, archived{false}; {{false}} {module}",
                symbols::language(path).unwrap(),
                values.as_object().unwrap(),
                &mut missing,
            )
            .unwrap();
            assert_eq!(
                rendered,
                "books bool enabled{true}, archived{false}; explicit {module}"
            );
            assert_eq!(missing, BTreeSet::from(["module".into()]));
        }
    }

    #[test]
    fn rust_checks_respect_declarations_and_trait_dispatch_exemptions() {
        let valid = "
            use model::K;
            pub struct Entry<T> { key: K, data: T }
            impl<T> Entry<T> {
                pub fn convert<U>(&self, value: U) -> (&T, U) { (&self.data, value) }
            }
            trait Store {
                fn borrow(&self) -> &dyn Store;
                fn new() -> Self where Self: Sized;
            }
        ";
        rust_file(valid).unwrap();
        for invalid in [
            valid.replace("convert<U>", "convert"),
            "struct Item; fn loan() -> Item<u8> { todo!() }".to_owned(),
            valid.replace("where Self: Sized", ""),
            valid.replace("trait Store", "trait Store: Sized"),
            valid.replace("fn borrow(", "fn borrow<U>("),
            valid.replace("fn borrow", "async fn borrow"),
            valid.replace("fn borrow(&self)", "fn borrow(&self, other: &Self)"),
            valid.replace("&dyn Store", "(Option<Self>, &dyn Store)"),
            "struct Loan; impl Loan { fn build() {} } impl Loan { fn build() {} }".into(),
            format!("fn deep() {{ {}x{} }}", "(".repeat(256), ")".repeat(256)),
        ] {
            assert!(rust_file(&invalid).is_err(), "{invalid}");
        }
    }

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
    fn explicit_slots_reserve_their_answers_across_literals_and_code() {
        let source = r#"const LABEL: &str = "{{body}}"; pub fn f() -> i32 { ... }"#;
        let mapped = body_slots(source, "rust", "complete").unwrap();
        let values = json!({"body":"label","body_2":"42","expression_1":"1","expression_2":"2"});
        let mut missing = BTreeSet::new();
        let values = values.as_object().unwrap();
        let output = substitute_in(&mapped, "rust", values, &mut missing).unwrap();
        assert_eq!(
            output,
            r#"const LABEL: &str = "label"; pub fn f() -> i32 { 42 }"#
        );
        rust_file(&output).unwrap();
        let mapped = expression_slots("({expression_1}, ...)", "rust").unwrap();
        assert_eq!(substitute(&mapped, values, &mut missing).unwrap(), "(1, 2)");
        assert!(missing.is_empty());
    }

    #[test]
    fn cpp_ellipses_keep_native_syntax_and_reserve_explicit_answers() {
        let source = r#"template <typename... Args>
void send(Args&&... args) {
    try { log(sizeof...(Args), std::forward<Args>(args)...); }
    catch /* any */ ( ... ) { record({{expression_1}}, ...); }
    catch_all(...);
    return ...;
}"#;
        for path in ["gateway.hpp", "gateway.cpp"] {
            let lang = symbols::language(path).unwrap();
            let mapped = expression_slots(source, lang).unwrap();
            assert_eq!(
                mapped,
                source
                    .replace(", ...);", ", {expression_2});")
                    .replace("catch_all(...)", "catch_all({expression_3})")
                    .replace("return ...;", "return {expression_4};")
            );
        }
        assert_eq!(
            expression_slots("try { run(); } catch (...) { recover(); }", "c").unwrap(),
            "try { run(); } catch (...) { recover(); }"
        );
        assert_eq!(
            expression_slots("catch(...)", "kotlin").unwrap(),
            "catch({expression_1})"
        );
    }

    #[test]
    fn only_expression_elisions_become_slots() {
        assert_eq!(
            expression_slots(
                "void log_event(const char *format, ...);\nlog_event(format, ...);",
                "c"
            )
            .unwrap(),
            "void log_event(const char *format, ...);\nlog_event(format, {expression_1});"
        );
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
    fn declared_jsx_expressions_survive_adjacent_text() {
        let input =
            "const days = 3; export const Remaining = () => <span>{days}d due{days}d</span>;";
        for values in [json!({}), json!({"days":"7"})] {
            let mut missing = BTreeSet::new();
            let output = substitute_in(
                input,
                "typescript",
                values.as_object().unwrap(),
                &mut missing,
            )
            .unwrap();
            assert_eq!(output, input);
            assert!(missing.is_empty());
        }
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

    #[test]
    fn associated_types_must_be_declared_in_a_standalone_trait() {
        let missing = "trait Factory: Send + Sync { fn build() -> Self::Cache; }";
        assert!(
            rust_file(missing)
                .unwrap_err()
                .to_string()
                .contains("Self::Cache")
        );
        rust_file("trait Factory { type Cache; fn build() -> Self::Cache; }").unwrap();
        rust_file("trait Factory: Parent { fn build() -> Self::Cache; }").unwrap();
    }

    #[test]
    fn specialization_checks_unify_variables_and_const_arguments() {
        for src in [
            "struct Store<T>(T); impl<T> Store<T> { fn get() {} } impl Store<Vec<u8>> { fn get() {} }",
            "struct Store<T>(T); impl<T> Store<Vec<T>> { fn get() {} } impl Store<Vec<Vec<u8>>> { fn get() {} }",
            "struct Store<const N: usize>; impl<const N: usize> Store<N> { fn get() {} } impl Store<4> { fn get() {} }",
            "struct Store; impl Store { fn r#get() {} fn get() {} }",
            "struct Pair<A,B>(A,B); impl<T> Pair<T,T> { fn get() {} } impl Pair<u8,u8> { fn get() {} }",
        ] {
            assert!(
                rust_file(src)
                    .unwrap_err()
                    .to_string()
                    .contains("duplicate method"),
                "{src}"
            );
        }
        for src in [
            "struct Store<const N: usize>; impl Store<3> { fn get() {} } impl Store<4> { fn get() {} }",
            "struct Store<T>(T); impl Store<Vec<u8>> { fn get() {} } impl Store<Vec<u16>> { fn get() {} }",
            "struct Pair<A,B>(A,B); impl<T> Pair<T,T> { fn get() {} } impl Pair<u8,u16> { fn get() {} }",
            "struct Pair<A,B>(A,B); impl<T> Pair<T,T> { fn get() {} } impl<T> Pair<Vec<T>,T> { fn get() {} }",
        ] {
            rust_file(src).unwrap();
        }
    }

    #[test]
    fn qualified_traits_and_grouped_globs_resolve_local_types() {
        rust_file("mod model { pub trait Display { type Cache; } } trait Cacheable: model::Display { fn cache(&self) -> Self::Cache; }").unwrap();
        rust_file("struct T; mod child { use {super::*}; fn get() -> T { T } }").unwrap();
        assert!(rust_file("struct T; mod child { use {other::*}; fn get() -> T { T } }").is_err());
    }

    #[test]
    fn annotated_entries_are_distinct_and_cannot_be_keywords() {
        let src = r#"enum class Direction { @Deprecated("legacy") NORTH, @Mark {ENTRY}, {ENTRY} }"#;
        let values = json!({"ENTRY":"EAST","ENTRY_2":"WEST"});
        let mapped = kotlin_enum(src, values.as_object().unwrap()).unwrap();
        assert!(mapped.ends_with("NORTH, @Mark {ENTRY}, {ENTRY_2} }"));
        for name in ["class", "when", "_", "NORTH", "WEST"] {
            let invalid = json!({"ENTRY":name,"ENTRY_2":"WEST"});
            assert!(
                kotlin_enum(src, invalid.as_object().unwrap()).is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn only_code_bodies_expand_ellipsis_slots() {
        for (language, src) in [
            (
                "kotlin",
                r#"val caption = "A { ... } B"; fun demo() { ... }"#,
            ),
            (
                "rust",
                r##"const S: &str = r#"A { ... } B"#; fn demo() { ... }"##,
            ),
            ("typescript", r#"/* A { ... } B */ function demo() { ... }"#),
        ] {
            for mode in ["complete", "stub"] {
                let mapped = body_slots(src, language, mode).unwrap();
                assert!(mapped.contains("A { ... } B"));
                assert_eq!(mapped.matches("...").count(), 1);
                if mode == "complete" {
                    assert!(mapped.ends_with("{ {body} }"));
                }
            }
        }
    }

    #[test]
    fn generic_impl_blocks_share_method_names() {
        let src = "struct Cache<T>(T); impl<T> Cache<T> { fn build() {} } impl<U> Cache<U> { fn build() {} }";
        assert!(
            rust_file(src)
                .unwrap_err()
                .to_string()
                .contains("duplicate method build")
        );
        rust_file("struct Cache<T>(T); impl Cache<u8> { fn build() {} } impl Cache<u16> { fn build() {} }").unwrap();
    }

    #[test]
    fn cfg_gated_alternatives_can_share_method_names() {
        rust_file("struct Cache; impl Cache { #[cfg(test)] fn build() {} #[cfg(not(test))] fn build() {} }").unwrap();
        rust_file("struct Cache; #[cfg(unix)] impl Cache { fn build() {} } #[cfg(windows)] impl Cache { fn build() {} }").unwrap();
    }

    #[test]
    fn generic_arity_is_local_to_the_declaring_module() {
        rust_file("mod a { struct Entry; } mod b { struct Entry<T>(T); fn f(_: Entry<u8>) {} }")
            .unwrap();
        assert!(rust_file("mod a { struct Entry; fn f(_: Entry<u8>) {} }").is_err());
    }

    #[test]
    fn kotlin_when_balances_slots_and_lambda_subjects() {
        for subject in [
            "{condition}",
            "ids.count { it > 2 }",
            "ids.count { check(it) }",
        ] {
            assert_eq!(
                kotlin_stubs(&format!("when ({subject}) {{ ... }}")).unwrap(),
                format!("when ({subject}) {{ else -> TODO() }}")
            );
        }
    }

    #[test]
    fn kotlin_enum_choices_are_scoped_to_the_body() {
        let input = "package sdk;\npublic enum class {Type} { {ENTRY}, {ENTRY}, UNKNOWN, ; fun other() {} }";
        let values = json!({"ENTRY":"ACTIVE", "ENTRY_2":"CLOSED"});
        let result = kotlin_enum(input, values.as_object().unwrap()).unwrap();
        assert!(result.contains("{ENTRY}, {ENTRY_2}, UNKNOWN,"));
        let duplicates = json!({"ENTRY":"ACTIVE","ENTRY_2":"ACTIVE"});
        assert!(kotlin_enum(input, duplicates.as_object().unwrap()).is_err());
    }

    #[test]
    fn jsx_entities_and_apostrophes_preserve_declared_expressions() {
        for text in ["Due&nbsp;", "It's due in "] {
            let input = format!(
                "const days = 3; export const Remaining = () => <span>{text}{{days}}d</span>;"
            );
            for values in [json!({}), json!({"days":"7"})] {
                let mut missing = BTreeSet::new();
                assert_eq!(
                    substitute_in(
                        &input,
                        "typescript",
                        values.as_object().unwrap(),
                        &mut missing
                    )
                    .unwrap(),
                    input
                );
                assert!(missing.is_empty());
            }
        }
    }

    #[test]
    fn literal_search_operands_allow_comments_and_path_separators() {
        for input in [
            r#"PATH.replace(/* segment */ "{loan_id}", ":loan_id")"#,
            r#"PATH.replace("/{loan_id}", "/:loan_id")"#,
        ] {
            let values = json!({"loan_id":"42"});
            assert_eq!(
                substitute_in(
                    input,
                    "typescript",
                    values.as_object().unwrap(),
                    &mut BTreeSet::new()
                )
                .unwrap(),
                input
            );
        }
    }

    #[test]
    fn standard_bounds_cannot_supply_associated_types() {
        for bound in [
            "std::marker::Send",
            "core::marker::Sync",
            "Clone",
            "::core::clone::Clone",
            "Copy",
        ] {
            let src = format!("trait Factory where Self: {bound} {{ fn build() -> Self::Cache; }}");
            assert!(rust_file(&src).is_err(), "{bound}");
        }
    }

    #[test]
    fn associated_type_sources_are_local_to_the_bounded_method() {
        let src = "trait Parent { type Cache; } trait Factory { fn build() -> Self::Cache where Self: Parent; }";
        rust_file(src).unwrap();
        assert!(
            rust_file(&src.replace("Parent; }", "Parent; fn other() -> Self::Cache; }")).is_err()
        );
    }

    #[test]
    fn generic_implementations_overlap_concrete_specializations() {
        let src =
            "struct Store<T>(T); impl<T> Store<T> { fn get() {} } impl Store<u8> { fn get() {} }";
        assert!(rust_file(src).is_err());
        rust_file(
            &src.replace("impl<T>", "#[cfg(test)] impl<T>")
                .replace("impl Store", "#[cfg(not(test))] impl Store"),
        )
        .unwrap();
    }

    #[test]
    fn single_valued_target_properties_exclude_other_values() {
        for (key, first, second) in [
            ("target_os", "linux", "macos"),
            ("target_endian", "little", "big"),
            ("target_pointer_width", "32", "64"),
            ("target_arch", "x86_64", "aarch64"),
        ] {
            let src = format!(
                "struct Store; impl Store {{ #[cfg({key}=\"{first}\")] fn get() {{}} #[cfg({key}=\"{second}\")] fn get() {{}} }}"
            );
            rust_file(&src).unwrap();
            assert!(rust_file(&src.replace(key, "feature")).is_err());
        }
    }

    #[test]
    fn kotlin_interpolation_is_not_a_substitution() {
        let src = "val label = \"Lender: ${name}\"; val {name} = 1";
        let values = json!({"name":"other"});
        let output = substitute_in(
            src,
            "kotlin",
            values.as_object().unwrap(),
            &mut BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(output, src.replace("val {name}", "val other"));
    }

    #[test]
    fn generic_arguments_do_not_start_jsx() {
        let jsx = "<span><b>{days}d</b>&nbsp;{hours}h</span>";
        let values = json!({"days":"4", "hours":"7"});
        assert_eq!(
            substitute_in(
                jsx,
                "typescript",
                values.as_object().unwrap(),
                &mut BTreeSet::new()
            )
            .unwrap(),
            jsx
        );
        let src = "const Project = 'Loans'; const names: Array<string> = ['{Name}']; class {Project}Client {}";
        let values = json!({"Project":"Library","Name":"Item"});
        let output = substitute_in(
            src,
            "typescript",
            values.as_object().unwrap(),
            &mut BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(
            output,
            "const Project = 'Loans'; const names: Array<string> = ['Item']; class LibraryClient {}"
        );
    }

    #[test]
    fn unrelated_where_bounds_cannot_supply_associated_types() {
        assert!(
            rust_file("trait Factory<T> where T: Clone { fn build(t: T) -> Self::Cache; }")
                .is_err()
        );
        rust_file("trait Factory<T> where Self: Parent<T> { fn build(t: T) -> Self::Cache; }")
            .unwrap();
    }

    #[test]
    fn overlapping_method_conditions_are_duplicates() {
        for attr in ["", "#[cfg(unix)]", "#[cfg(any(test, unix))]"] {
            let src = format!(
                "struct Cache; impl Cache {{ {attr} fn build() {{}} #[cfg(not(test))] fn build() {{}} }}"
            );
            assert!(
                rust_file(&src)
                    .unwrap_err()
                    .to_string()
                    .contains("duplicate method build")
            );
        }
    }

    #[test]
    fn lifetimes_do_not_create_distinct_inherent_namespaces() {
        let src = "struct Slice<'a>(&'a str); impl<'a> Slice<'a> { fn get() {} } impl<'b> Slice<'b> { fn get() {} }";
        assert!(
            rust_file(src)
                .unwrap_err()
                .to_string()
                .contains("duplicate method get")
        );
    }

    #[test]
    fn complementary_conditional_attributes_can_share_methods() {
        rust_file("struct Cache; impl Cache { #[cfg_attr(test, cfg(any()))] fn build() {} #[cfg_attr(not(test), cfg(any()))] fn build() {} }").unwrap();
        rust_file("struct Cache; impl Cache { #[cfg_attr(all(), cfg(test))] fn build() {} #[cfg_attr(all(), cfg(not(test)))] fn build() {} }").unwrap();
    }

    #[test]
    fn super_globs_provide_parent_type_names_only_in_importing_modules() {
        let src = "pub struct K; pub mod nested { use super::*; pub fn use_k(_: K) {} }";
        rust_file(&src.replace("super::*", "super::{*}")).unwrap();
        rust_file(src).unwrap();
        assert!(rust_file(&src.replace("use super::*;", "")).is_err());
    }

    #[test]
    fn kotlin_when_inside_interpolation_has_a_branch() {
        for text in [
            r#""Answer: ${when (name) { ... }}""#,
            r#""""${when (name) { ... }}""""#,
        ] {
            assert_eq!(
                kotlin_stubs(text).unwrap(),
                text.replace("...", "else -> TODO()")
            );
        }
    }

    #[test]
    fn kotlin_when_ignores_parentheses_in_nested_strings() {
        let src = r#"when ("${name.substringBefore(")")}") { ... }"#;
        assert_eq!(
            kotlin_stubs(src).unwrap(),
            src.replace("...", "else -> TODO()")
        );
        let literal = r#""when (value) { ... }""#;
        assert_eq!(kotlin_stubs(literal).unwrap(), literal);
    }

    #[test]
    fn enum_supertype_slots_are_not_bodies() {
        let src = "enum class {Type} : {Interface} { {ENTRY}, {ENTRY}, UNKNOWN }";
        let values = json!({"ENTRY":"ACTIVE"});
        let text = kotlin_enum(src, values.as_object().unwrap()).unwrap();
        assert_eq!(
            text,
            "enum class {Type} : {Interface} { {ENTRY}, {ENTRY_2}, UNKNOWN }"
        );
        let duplicate = json!({"ENTRY":"ACTIVE","ENTRY_2":"UNKNOWN"});
        assert!(kotlin_enum(src, duplicate.as_object().unwrap()).is_err());
    }

    #[test]
    fn jsx_sibling_expressions_survive_prose_and_fragments() {
        for body in [
            "<span>{days}d&nbsp;{hours}h</span>",
            "<span>{Array.of<number>(days)} {days}d</span>",
            "<span><b>{days}d</b>&nbsp;{hours}h</span>",
            "<>It's {days}d and {hours}h</>",
            "<b>{days}d, that's {hours}h</b>",
        ] {
            let src = format!("const days = 3; const hours = 1; const Remaining = () => {body};");
            let values = json!({"days":"4","hours":"7"});
            assert_eq!(
                substitute_in(
                    &src,
                    "typescript",
                    values.as_object().unwrap(),
                    &mut BTreeSet::new()
                )
                .unwrap(),
                src
            );
        }
    }

    #[test]
    fn body_slots_number_independent_method_bodies() {
        for (src, expected) in [
            ("{ {body_2} } { ... }", "{ {body_2} } { {body} }"),
            ("{ ... } { {body} }", "{ {body_2} } { {body} }"),
            (
                "{ ... } { {body_2} } { ... }",
                "{ {body} } { {body_2} } { {body_3} }",
            ),
        ] {
            assert_eq!(body_slots(src, "kotlin", "complete").unwrap(), expected);
        }
        let src = "public fun start() { ... }\npublic fun shutdown() { ... }\n";
        assert_eq!(
            body_slots(src, "kotlin", "complete").unwrap(),
            "public fun start() { {body} }\npublic fun shutdown() { {body_2} }\n"
        );
        let values = json!({"body":"return startSdk(context, config)","body_2":"clearGraph()"});
        let mut missing = BTreeSet::new();
        let mapped = body_slots(src, "kotlin", "complete").unwrap();
        assert_eq!(
            substitute(&mapped, values.as_object().unwrap(), &mut missing).unwrap(),
            "public fun start() { return startSdk(context, config) }\npublic fun shutdown() { clearGraph() }\n"
        );
        assert!(missing.is_empty());
    }

    #[test]
    fn kotlin_enum_headers_skip_constructor_lambdas() {
        let src = "enum class Status(val action: () -> Unit = {}) { {ENTRY}, {ENTRY}, UNKNOWN }";
        let values = json!({"ENTRY":"A","ENTRY_2":"B"});
        let mapped = kotlin_enum(src, values.as_object().unwrap()).unwrap();
        assert_eq!(
            mapped,
            "enum class Status(val action: () -> Unit = {}) { {ENTRY}, {ENTRY_2}, UNKNOWN }"
        );
        assert_eq!(
            substitute(&mapped, values.as_object().unwrap(), &mut BTreeSet::new()).unwrap(),
            "enum class Status(val action: () -> Unit = {}) { A, B, UNKNOWN }"
        );
    }

    #[test]
    fn typescript_destructured_parameters_are_not_slots() {
        let input =
            "const heading = \"{{label}}\";\nfunction show({label}) { return `Hello, ${label}`; }";
        let values = json!({"label":"Loan"});
        let mut missing = BTreeSet::new();
        assert_eq!(
            substitute_in(
                input,
                "typescript",
                values.as_object().unwrap(),
                &mut missing
            )
            .unwrap(),
            "const heading = \"Loan\";\nfunction show({label}) { return `Hello, ${label}`; }"
        );
        assert!(missing.is_empty());
    }

    #[test]
    fn typescript_nested_bindings_skip_defaults_and_keep_explicit_slots() {
        let input = "import {source as alias} from 'pkg'; export {alias as publicName};\n\
            import {single} from 'one'; export {kept};\n\
            function show({item: [{título}], value: {deep} = make<T, U>(a, b)}, {other}: Props) {\n\
            return [{alias}, {publicName}, {título}, {deep}, {other}, {slot}, {{ deep }}]; }";
        let values = json!({
            "alias": "wrong", "publicName": "wrong", "single": "wrong", "kept": "wrong",
            "título": "wrong", "deep": "explicit", "other": "wrong", "slot": "42"
        });
        let mut missing = BTreeSet::new();
        assert_eq!(
            substitute_in(
                input,
                "typescript",
                values.as_object().unwrap(),
                &mut missing
            )
            .unwrap(),
            input
                .replace("{slot}", "42")
                .replace("{{ deep }}", "explicit")
        );
        assert!(missing.is_empty());
    }

    #[test]
    fn typescript_patterns_preserve_mixed_delimiters_and_binding_rules() {
        let cases: &[(&str, &[&str])] = &[
            (
                "function f({a: {名前}, b: [one,,two], ...rest}, [x = pick(a,b), ...$tail]) {}",
                &["名前", "one", "two", "rest", "x", "$tail"],
            ),
            (
                "const f = ({key: {value} = make<T,U>(arg), ignored = {fallback}}, {δ}) => {}",
                &["value", "ignored", "δ"],
            ),
            (
                "const f = ({x::invalid, ...bad = no, ...{nested}, arr: [left, ...尾]}, {é}) => {}",
                &["left", "尾", "é"],
            ),
            // A group ends at its own closer. Mixed delimiters still affect
            // the enclosing comma scan, even in an incomplete template.
            (
                "const f = ({a, [bad}, {skip}], {last}) => {}",
                &["a", "last"],
            ),
            (
                "const f = ({name: {broken], sibling}, {later}) => {}",
                &["later"],
            ),
            ("const f = ({a: [b >, skip], c}, {valid}) => {}", &["valid"]),
            (
                "if ({ignored}) {} function f(unused,  {name}: Props): Result<T> {}",
                &["name"],
            ),
            ("function f(plain, other: T) { return {slot}; }", &[]),
            ("before) ( {oops}", &[]),
        ];
        for &(input, expected) in cases {
            let mut names = BTreeSet::new();
            typescript_parameter_bindings(input, &mut names);
            assert_eq!(
                names,
                expected.iter().copied().collect::<BTreeSet<_>>(),
                "{input}"
            );
        }
    }

    #[test]
    fn typescript_sparse_patterns_index_only_groups() {
        let input = format!(
            "function read([{}left, {}right = fallback, ...tail]) {{}}",
            ",".repeat(16_000),
            ", ".repeat(16_000)
        );
        let first = input.find('(').unwrap();
        let last = input.rfind(')').unwrap();
        typescript_groups(&input, first, last, &mut [TsGroup::default(); 2]);
        let mut names = BTreeSet::new();
        typescript_parameter_bindings(&input, &mut names);
        assert_eq!(names, BTreeSet::from(["left", "right", "tail"]));
    }

    #[test]
    fn typescript_inline_and_spilled_patterns_match_on_a_small_stack() {
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                for count in [
                    TS_INLINE_GROUPS.saturating_sub(1),
                    TS_INLINE_GROUPS,
                    TS_INLINE_GROUPS + 1,
                ] {
                    let count = count.max(2);
                    // A parenthesis and count - 1 nested array bindings.
                    let input = format!(
                        "function f({}leaf{}) {{}} const next = ({{sibling}}) => {{}};",
                        "[".repeat(count - 1),
                        "]".repeat(count - 1),
                    );
                    let mut names = BTreeSet::new();
                    typescript_parameter_bindings(&input, &mut names);
                    assert_eq!(names, BTreeSet::from(["leaf", "sibling"]), "count {count}");
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn typescript_deep_destructuring_uses_bounded_call_stack() {
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                let depth = 16_384;
                let input = format!(
                    "function read({}{{leaf}}{}, {{sibling}}) {{}}",
                    "[{key: ".repeat(depth),
                    "}]".repeat(depth)
                );
                let mut names = BTreeSet::new();
                typescript_parameter_bindings(&input, &mut names);
                assert_eq!(names, BTreeSet::from(["leaf", "sibling"]));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn optional_replace_calls_keep_search_operands_literal() {
        for input in [
            r#"path.replace?.("/loans/{id}", ":id")"#,
            r#"path.replaceAll?.("/loans/{id}", ":id")"#,
        ] {
            let values = json!({"id":"42"});
            let mut missing = BTreeSet::new();
            let output = substitute_in(
                input,
                "typescript",
                values.as_object().unwrap(),
                &mut missing,
            )
            .unwrap();
            assert!(output.contains("/loans/{id}"), "{input} -> {output}");
        }
    }

    #[test]
    fn embedded_and_generic_jsx_components_keep_bindings_and_replace_tags() {
        let mut missing = BTreeSet::new();
        let values = json!({"Project":"Loan"});
        assert_eq!(
            substitute_in(
                "<span><{Project}Card /></span>",
                "typescript",
                values.as_object().unwrap(),
                &mut missing
            )
            .unwrap(),
            "<span><LoanCard /></span>"
        );
        for input in [
            "const days = 3; export const Remaining = () => <Card<number>>In {days}d</Card>;",
            "export const Remaining = () => <Card<number>>In {days}d</Card>;",
        ] {
            let values = json!({"days":"7"});
            let mut missing = BTreeSet::new();
            assert_eq!(
                substitute_in(
                    input,
                    "typescript",
                    values.as_object().unwrap(),
                    &mut missing
                )
                .unwrap(),
                input
            );
            assert!(missing.is_empty());
        }
    }

    #[test]
    fn rust_duplicate_methods_cover_slice_and_qualified_traits_and_local_globs() {
        let slice = "pub struct Store<T>(T); impl<T> Store<T> { pub fn get() {} } impl Store<&'static [u8]> { pub fn get() {} }";
        assert!(
            rust_file(slice)
                .unwrap_err()
                .to_string()
                .contains("duplicate method")
        );
        rust_file(
            "pub mod models { pub trait Store {} } pub trait Store { fn get(); } pub fn f(_: &dyn models::Store) {}",
        )
        .unwrap();
        rust_file("pub mod models { pub struct K; } use models::*; pub fn f(_: K) {}").unwrap();
        assert!(
            rust_file("pub mod models { pub struct K; } use other::*; pub fn f(_: K) {}").is_err()
        );
    }

    #[test]
    fn route_search_literals_keep_every_segment() {
        let values = json!({"loan_id":"42","other":"7"});
        for search in [
            r#""/{loan_id}/""#,
            r#"("/{loan_id}/")"#,
            r#""/{loan_id}/" as const"#,
            "'/loans/{loan_id}'",
            "`/{loan_id}/{other}`",
        ] {
            let input = format!("PATH.replace({search}, '/:loan_id/').replaceAll({search}, 'x')");
            assert_eq!(
                substitute_in(
                    &input,
                    "typescript",
                    values.as_object().unwrap(),
                    &mut BTreeSet::new()
                )
                .unwrap(),
                input
            );
        }
    }

    #[test]
    fn nested_bindings_and_jsx_expressions_are_never_substitution_keys() {
        let values = json!({"title":"Title","unknownExpr":"changed","id":"42"});
        for text in [
            "function f(): Résumé { return {}; }",
            "const C = memo(function Item({title}) { return <b>{title}</b>; });",
            "export const C = ({items}: Props) => <Card ok={items.length > 0} label={unknownExpr} />;",
            r#"const view = <span>It's ready</span>; path.replace?.("/{id}", ":id");"#,
        ] {
            let mut missing = BTreeSet::new();
            assert_eq!(
                substitute_in(
                    text,
                    "typescript",
                    values.as_object().unwrap(),
                    &mut missing
                )
                .unwrap(),
                text
            );
            assert!(missing.is_empty());
        }
    }

    #[test]
    fn explicit_bodies_and_generic_enum_supertypes_keep_independent_answers() {
        let values =
            json!({"body":"return 1","body_2":"return 2","ENTRY":"A","ENTRY_2":"B","Iface":"Kind"});
        let values = values.as_object().unwrap();
        for (lang, source, expected) in [
            (
                "kotlin",
                "fun first(): Int { {body} }\nfun second(): Int { ... }",
                "fun first(): Int { return 1 }\nfun second(): Int { return 2 }",
            ),
            (
                "typescript",
                "function size(body: string): number { ... }",
                "function size(body: string): number { return 1 }",
            ),
        ] {
            let mapped = body_slots(source, lang, "complete").unwrap();
            assert_eq!(
                substitute_in(&mapped, lang, values, &mut BTreeSet::new()).unwrap(),
                expected
            );
        }
        let mapped = kotlin_enum(
            "enum class E : {Iface}<String> { {ENTRY}, {ENTRY}, UNKNOWN }",
            values,
        )
        .unwrap();
        assert_eq!(
            substitute(&mapped, values, &mut BTreeSet::new()).unwrap(),
            "enum class E : Kind<String> { A, B, UNKNOWN }"
        );
    }

    #[test]
    fn rust_globs_resolve_only_the_selected_module_and_self_qualifies_local_traits() {
        let nested = "mod a { pub struct K; } mod b { pub mod c { use super::super::a::*; pub fn take(_: K) {} } }";
        rust_file(nested).unwrap();
        assert!(rust_file(&nested.replace("super::super::", "super::")).is_err());
        rust_file(
            "mod data { pub struct K; } mod sibling { use super::data::*; pub fn f(_: K) {} }",
        )
        .unwrap();
        for src in [
            "pub trait Loader { fn load(); } pub fn f(_: &dyn crate::Loader) {}",
            "pub trait Loader where Self: Sized { fn load(&self); } pub fn f(_: &dyn Loader) {}",
            "pub struct Record; impl Record { pub fn load() {} } impl self::Record { pub fn load() {} }",
        ] {
            assert!(rust_file(src).is_err(), "{src}");
        }
        let text = "mod data { pub mod child { pub struct K; } } use data::*; fn f(_: K) {}";
        assert!(rust_file(text).is_err());
        rust_file(&text.replace("data::*", "data::child::*")).unwrap();
        rust_file(
            "mod data { pub struct K; } mod sibling { use crate::data::*; pub fn f(_: K) {} }",
        )
        .unwrap();
        assert!(
            rust_file("pub trait Loader { fn load(); } pub fn f(_: &dyn self::Loader) {}").is_err()
        );
    }

    #[test]
    fn jsx_prose_and_regex_quotes_do_not_expose_later_expressions() {
        for prefix in [
            r#"s.replace(/'/g, "")"#,
            r#"s.replace(/"/, "")"#,
            "<p>Back in the '90s</p>",
            "<span>The students' grades</span>",
            "<span>Rock 'n roll</span>",
        ] {
            let input = format!(
                r#"const sample = {prefix};
const View = ({{name, title}}: Props) => <>
  <span>{{name}} isn't available</span>
  <Card title={{title}} />
</>;
path.replace?.("/{{id}}", ":id")"#
            );
            let values = json!({"name":"bad","title":"Broken","id":"42"});
            let mut missing = BTreeSet::new();
            assert_eq!(
                substitute_in(
                    &input,
                    "typescript",
                    values.as_object().unwrap(),
                    &mut missing
                )
                .unwrap(),
                input
            );
            assert!(missing.is_empty());
        }
    }
}
