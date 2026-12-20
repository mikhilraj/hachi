//! Parse balanced Rust tokens without expanding macros. Scan tokens nested
//! inside a macro or attribute too. Identifiers in comments and literals
//! cannot be mistaken for imports, feature gates or export attributes.
use boundaries_domain::{
    Finding,
    abi::{self, Inspection, Prefix, Site, Visibility},
};
use shared_syntax_infrastructure::{
    proc_macro2::{Delimiter, TokenStream, TokenTree as T},
    syn::{self, LitStr},
};

pub fn is_input(path: &str) -> bool {
    path.ends_with(".rs") && matches!(path.split('/').next(), Some("sdk" | "graphics" | "desktop"))
}

fn word(token: Option<&T>, name: &str) -> bool {
    matches!(token, Some(T::Ident(s)) if s==name || s.to_string().strip_prefix("r#")==Some(name))
}

fn mark(token: Option<&T>, mark: char) -> bool {
    matches!(token,Some(T::Punct(p)) if p.as_char()==mark)
}

fn literal(t: &T) -> Option<String> {
    if !matches!(t, T::Literal(_)) {
        return None;
    }
    syn::parse2::<LitStr>(TokenStream::from(t.clone()))
        .ok()
        .map(|s| s.value())
}

fn arguments(attr: &[T], key: &str) -> Option<Vec<T>> {
    if !word(attr.first(), key) {
        return None;
    }
    match attr.get(1)? {
        T::Group(g) if g.delimiter() == Delimiter::Parenthesis => {
            Some(g.stream().into_iter().collect())
        }
        _ => None,
    }
}

fn debug(attr: &[T]) -> bool {
    arguments(attr, "cfg").is_some_and(|v| {
        (v.len() == 3 || v.len() == 4 && mark(v.last(), ','))
            && word(v.first(), "feature")
            && mark(v.get(1), '=')
            && literal(&v[2]).as_deref() == Some("debug-validation")
    })
}

fn exported(attr: &[T], depth: usize) -> bool {
    if depth > 64 || word(attr.first(), "no_mangle") || word(attr.first(), "export_name") {
        return true;
    }
    if let Some(body) = arguments(attr, "unsafe") {
        return exported(&body, depth + 1);
    }
    arguments(attr, "cfg_attr").is_some_and(|body| {
        body.split(|t| mark(Some(t), ','))
            .skip(1)
            .any(|child| exported(child, depth + 1))
    })
}

struct Reader<'a> {
    path: &'a str,
    policy: Inspection,
    findings: Vec<Finding>,
}

impl Reader<'_> {
    fn report(&mut self, line: usize, message: &str) {
        self.findings.push(Finding {
            line,
            message: message.into(),
        });
    }
    fn finish(&mut self, prefix: &mut Prefix) {
        if self.path.starts_with("graphics/")
            && let Some(line) = prefix.export_line
        {
            self.report(line, abi::EXPORT);
        }
        *prefix = Prefix::default();
    }
    fn scan(&mut self, tokens: &[T], depth: usize, inside_attribute: bool) {
        if depth > 128 {
            self.report(
                tokens.first().map_or(1, |t| t.span().start().line),
                "Rust ABI tokens exceed the nesting limit",
            );
            return;
        }
        let mut prefix = Prefix::default();
        let mut i = 0;
        while let Some(t) = tokens.get(i) {
            let line = t.span().start().line;
            i += 1;
            if mark(Some(t), '#') {
                let inner = mark(tokens.get(i), '!');
                if inner {
                    i += 1;
                }
                if let Some(T::Group(g)) = tokens.get(i)
                    && g.delimiter() == Delimiter::Bracket
                {
                    let attr: Vec<_> = g.stream().into_iter().collect();
                    self.scan(&attr, depth + 1, true);
                    if exported(&attr, 0) {
                        prefix.unsafe_no_mangle = !inner
                            && prefix.export_line.is_none()
                            && arguments(&attr, "unsafe")
                                .is_some_and(|v| v.len() == 1 && word(v.first(), "no_mangle"));
                        prefix.export_line = Some(line);
                    }
                    prefix.debug_validation |= !inner && debug(&attr);
                    i += 1;
                    continue;
                }
            }
            if word(Some(t), "pub") {
                prefix.visibility = if matches!(tokens.get(i),Some(T::Group(g)) if g.delimiter()==Delimiter::Parenthesis)
                {
                    i += 1;
                    Visibility::Restricted
                } else {
                    Visibility::Public
                };
            } else if word(Some(t), "unsafe") {
                prefix.unsafe_fn = true;
            } else if word(Some(t), "extern") && !word(tokens.get(i), "crate") {
                let abi = tokens.get(i).and_then(literal);
                if abi.is_some() {
                    i += 1;
                }
                let name = match tokens.get(i + 1) {
                    Some(T::Ident(id)) if word(tokens.get(i), "fn") => Some(id.to_string()),
                    _ => None,
                };
                let site = match tokens.get(i) {
                    Some(T::Group(g)) if g.delimiter() == Delimiter::Brace => Site::Import,
                    _ => name
                        .as_deref()
                        .map_or(Site::Type, |s| Site::Function(s.trim_start_matches("r#"))),
                };
                if let Some(message) = self.policy.check(
                    self.path,
                    abi.as_deref().unwrap_or("C"),
                    site,
                    &prefix,
                    inside_attribute,
                ) {
                    self.report(line, message);
                }
                prefix = Prefix::default();
            } else if !["async", "const", "safe"].iter().any(|w| word(Some(t), w)) {
                self.finish(&mut prefix);
                if let T::Group(g) = t {
                    self.scan(
                        &g.stream().into_iter().collect::<Vec<_>>(),
                        depth + 1,
                        inside_attribute,
                    );
                }
            }
        }
        self.finish(&mut prefix);
    }
}

pub fn check(path: &str, source: &str) -> Vec<Finding> {
    if !is_input(path)
        || !source.contains("extern")
            && !source.contains("no_mangle")
            && !source.contains("export_name")
    {
        return Vec::new();
    }
    let mut reader = Reader {
        path,
        policy: Inspection::default(),
        findings: Vec::new(),
    };
    match source.trim_start_matches('\u{feff}').parse::<TokenStream>() {
        Ok(tokens) => reader.scan(&tokens.into_iter().collect::<Vec<_>>(), 0, false),
        Err(e) => reader.report(e.span().start().line, "cannot parse Rust ABI tokens"),
    }
    reader.findings
}
#[cfg(test)]
mod tests;
