//! Identify use sites by syntax. A capitalized identifier by itself is not
//! evidence that a reference names a type.
use crate::{
    declaration::Declaration,
    lexer::{Tokens, identifier, upper},
    model::{Names, Sources},
    rules::{primitive, type_name},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub struct Site {
    pub name: String,
    pub at: usize,
    pub context: &'static str,
    pub module: Option<String>,
    pub offset: Option<usize>,
    pub unbound: bool,
}

#[derive(Default)]
pub struct Uses {
    pub sites: Vec<Site>,
    pub imports: BTreeMap<String, String>,
}

// Keep per-snippet lookup state only until all use sites have been found.
#[derive(Default)]
struct Analysis {
    result: Uses,
    used: BTreeSet<usize>,
    parameters: Vec<(String, usize, usize)>,
    aliases: BTreeSet<usize>,
    local: Names,
}

pub fn skip_call(t: &Tokens<'_>, i: usize) -> bool {
    matches!(
        &t[i - 1],
        "." | "::"
            | "@"
            | "#"
            | "fn"
            | "func"
            | "fun"
            | "def"
            | "class"
            | "struct"
            | "enum"
            | "protocol"
            | "interface"
            | "object"
            | "type"
    )
}

pub fn dotted(t: &Tokens<'_>, i: usize) -> usize {
    let j = i + 1 + usize::from(&t[i + 1] == "?");
    if &t[j] == "." && t.identifier(j + 1) {
        j + 1
    } else {
        0
    }
}

fn parameter_extent(t: &Tokens<'_>, i: usize) -> usize {
    for j in t.top(t.after(i), t.len()) {
        match &t[j] {
            "{" if t.lang == "typescript" && &t[j - 1] == ":" && &t[t.after(j)] == "{" => continue,
            "{" => return t.pair(j).max(j),
            ";" | "}" => return j,
            _ if t.lang != "cpp"
                && t.line(j) > t.line(j - 1)
                && matches!(
                    &t[j],
                    "fn" | "func"
                        | "fun"
                        | "class"
                        | "let"
                        | "val"
                        | "var"
                        | "const"
                        | "struct"
                        | "interface"
                        | "type"
                ) =>
            {
                return j;
            }
            _ => {}
        }
    }
    t.len()
}

fn generics(t: &Tokens<'_>, uses: &mut Analysis) -> Vec<usize> {
    if !matches!(t.lang, "rust" | "swift" | "kotlin" | "typescript" | "cpp") {
        return Vec::new();
    }
    let mut sites = Vec::new();
    let mut last = 0;
    for i in 2..t.len() {
        if &t[i] != "<" || t.pair(i) == 0 {
            continue;
        }
        let end = t.pair(i);
        let prefix = &t[i - 1];
        let named = matches!(
            (t.lang, t.prev(i, 2)),
            (
                "rust",
                "struct" | "enum" | "trait" | "union" | "fn" | "type"
            ) | (
                "swift",
                "class" | "struct" | "enum" | "protocol" | "actor" | "func" | "typealias"
            ) | ("kotlin", "class" | "interface" | "object" | "typealias")
                | ("typescript", "class" | "interface" | "function" | "type")
        );
        let ts = t.lang == "typescript";
        let call = &t[end + 1] == "(";
        let tail = t.after(end + 1);
        let method = ts
            && call
            && matches!(&t[tail], ":" | "{")
            && (identifier(prefix) || prefix == "]")
            && !matches!(t.prev(i, 2), "." | "=" | "return" | "?");
        let declaration = (!(ts && matches!(t.prev(i, 2), "." | "#"))
            && (named
                || matches!(
                    (t.lang, prefix),
                    ("kotlin", "fun")
                        | ("swift", "init")
                        | ("rust", "impl")
                        | ("cpp", "template")
                        | ("typescript", "function" | "class")
                )))
            || method
            || ts
                && call
                && matches!(&t[tail], "=>" | ":")
                && matches!(prefix, "=" | "(" | "," | ":" | "{" | "<" | "?" | "extends");
        if declaration {
            let mut limit = parameter_extent(t, i);
            if ts && named && t.prev(i, 2) == "type" {
                limit = t
                    .top(end + 1, t.len())
                    .find(|&j| {
                        &t[j] == ";"
                            || t.line(j) > t.line(j - 1)
                                && matches!(
                                    &t[j],
                                    "const" | "var" | "let" | "type" | "function" | "class"
                                )
                    })
                    .unwrap_or(t.len());
            }
            if ts
                && call
                && &t[tail] == "=>"
                && (&t[tail + 1] != "{" || t.prev(i, 3) == "type" || prefix == "extends")
            {
                limit = t
                    .top(tail + 1, t.len())
                    .find(|&j| {
                        matches!(&t[j], ";" | ")" | "]" | ",")
                            || t.line(j) > t.line(j - 1)
                                && matches!(
                                    &t[j],
                                    "let" | "const" | "class" | "var" | "!" | "++" | "--"
                                )
                            || prefix == "extends" && &t[j] == "?"
                    })
                    .unwrap_or(t.len());
            }
            if ts && call && &t[tail] == "=>" {
                limit = t
                    .top(tail + 1, limit)
                    .find(|&j| {
                        matches!(&t[j], ")" | "]" | "," | ";")
                            || &t[j] == ">" && t.pair(j) > 0 && t.pair(j) < i
                            || t.line(j) > t.line(j - 1)
                                && matches!(
                                    &t[j],
                                    "let" | "const" | "class" | "var" | "!" | "++" | "--"
                                )
                    })
                    .unwrap_or(limit);
            }
            for part in t.args(i) {
                if let Some(j) = part.into_iter().find(|&j| {
                    identifier(&t[j])
                        && !matches!(
                            &t[j],
                            "in" | "out"
                                | "class"
                                | "typename"
                                | "const"
                                | "reified"
                                | "each"
                                | "extends"
                        )
                }) {
                    uses.parameters.push((t[j].to_owned(), i, limit));
                    if t.lang == "swift" && named {
                        for k in 1..t.len() {
                            if &t[k] == "extension" && t[k + 1] == t[i - 1] {
                                let bound = parameter_extent(t, k + 1);
                                uses.parameters.push((t[j].to_owned(), k, bound));
                            }
                        }
                    }
                }
            }
        }
        if i < last
            || !declaration
                && (!identifier(prefix) && prefix != "::"
                    || prefix.starts_with(char::is_lowercase)
                        && t.pos(i) > t.pos(i - 1) + prefix.len()
                        && &t[end + 1] != "(")
        {
            continue;
        }
        last = end;
        for k in i + 1..end {
            if t.lang == "cpp" && matches!(prefix, "array" | "span") && &t[k] == "," {
                break;
            }
            if &t[k - 1] == "."
                || matches!(t.lang, "rust" | "kotlin") && &t[k - 1] == "::"
                || t.lang == "rust" && &t[k + 1] == "="
                || t.lang == "cpp" && &t[k + 1] == "::"
            {
                continue;
            }
            if upper(&t[k]) {
                sites.push(k);
            }
        }
    }
    sites
}

impl Analysis {
    fn name(&mut self, t: &Tokens<'_>, i: usize, name: &str, context: &'static str) {
        if (!type_name(name, t.lang) || primitive(t.lang, name))
            && !(context == "import" && name == "default")
            && !(t.lang == "kotlin" && context == "receiver" && name.starts_with("Placeholder"))
        {
            return;
        }
        if t.lang == "python"
            && matches!(context, "base" | "type")
            && matches!(
                name,
                "BaseException"
                    | "Exception"
                    | "OSError"
                    | "RuntimeError"
                    | "ValueError"
                    | "TypeError"
                    | "LookupError"
                    | "KeyError"
                    | "AttributeError"
                    | "TimeoutError"
                    | "AssertionError"
                    | "IndexError"
                    | "ImportError"
                    | "UnicodeError"
                    | "StopIteration"
                    | "NotImplementedError"
                    | "PermissionError"
                    | "FileNotFoundError"
            )
        {
            return;
        }
        if self
            .parameters
            .iter()
            .any(|(param, start, end)| param == name && *start <= i && i < *end)
        {
            return;
        }
        if t.lang == "python" && context != "import" && self.local.contains(name) {
            return;
        }
        self.result.sites.push(Site {
            name: name.into(),
            at: i,
            context,
            module: None,
            offset: None,
            unbound: false,
        });
        self.used.insert(i);
    }
    fn add(&mut self, t: &Tokens<'_>, i: usize, context: &'static str) {
        self.name(t, i, &t[i], context);
    }
    fn alias(
        &mut self,
        t: &Tokens<'_>,
        decls: &mut Vec<Declaration>,
        i: usize,
        alias: usize,
        exported: bool,
    ) {
        self.aliases.insert(alias);
        if (upper(&t[i]) || t.lang == "kotlin" && t.source.text[t.pos(i)..].starts_with('`'))
            && (upper(&t[alias])
                || t.lang == "kotlin" && t.source.text[t.pos(alias)..].starts_with('`'))
        {
            decls.push(Declaration {
                name: t[alias].into(),
                kind: "typealias",
                line: t.source.line,
                exported,
                bases: [t[i].to_owned()].into(),
                complete: true,
                concrete: true,
                ..Declaration::default()
            });
        }
    }
    fn imports(&mut self, t: &Tokens<'_>, decls: &mut Vec<Declaration>, allow: &Sources) {
        for i in 1..t.len() {
            match (t.lang, &t[i]) {
                ("swift" | "kotlin", "import") => {
                    let mut j = i + 1;
                    if t.lang == "swift" {
                        if !matches!(
                            &t[j],
                            "class"
                                | "struct"
                                | "enum"
                                | "protocol"
                                | "typealias"
                                | "func"
                                | "var"
                                | "let"
                        ) {
                            continue;
                        }
                        j += 1;
                    }
                    let start = j;
                    while &t[j + 1] == "." {
                        j += 2
                    }
                    if t.lang == "kotlin" {
                        if &t[j + 1] == "as" {
                            self.alias(t, decls, j, j + 2, false);
                        } else {
                            self.result
                                .imports
                                .insert(t[j].into(), (start..=j).map(|k| &t[k]).collect());
                        }
                        if let Some(k) = (start..=j).rev().find(|&k| type_name(&t[k], t.lang)) {
                            self.add(t, k, "import");
                        }
                    } else if j > start {
                        self.add(t, j, "import");
                    }
                }
                ("rust", "use") => {
                    let mut j = i + 1;
                    while j < t.len() && &t[j] != ";" {
                        if &t[j + 1] == "as" {
                            let alias =
                                j + 2 + 2 * usize::from(&t[j + 2] == "r" && &t[j + 3] == "#");
                            self.alias(t, decls, j, alias, &t[i - 1] == "pub");
                            self.add(t, j, "import");
                            j = alias;
                        } else if matches!(&t[j + 1], "," | "}" | ";" | "") {
                            self.add(t, j, "import")
                        }
                        j += 1;
                    }
                }
                ("typescript", "import" | "export") => {
                    let mut j = i + 1;
                    if &t[j] == "type" {
                        j += 1;
                    }
                    if &t[i] == "import" && identifier(&t[j]) {
                        self.add(t, j, "import");
                        self.local.insert(t[j].into());
                        j += 1;
                        if &t[j] == "," {
                            j += 1
                        }
                    }
                    if &t[j] == "*" && &t[j + 1] == "as" {
                        self.aliases.insert(j + 2);
                        self.local.insert(t[j + 2].into());
                        continue;
                    }
                    if &t[j] != "{" {
                        continue;
                    }
                    let end = t.after(j);
                    let module = (&t[end] == "from")
                        .then(|| t[end + 1].trim_matches(['\'', '"']).to_owned());
                    for part in t.args(j) {
                        let original =
                            part.start + usize::from(&t[part.start] == "type" && part.len() > 1);
                        let alias = if &t[original + 1] == "as" {
                            original + 2
                        } else {
                            original
                        };
                        if alias != original {
                            self.aliases.insert(alias);
                        }
                        let before = self.result.sites.len();
                        self.add(
                            t,
                            if &t[original] == "default" && alias != original {
                                alias
                            } else {
                                original
                            },
                            if module.is_some() || &t[i] == "import" {
                                "import"
                            } else {
                                "export"
                            },
                        );
                        if before < self.result.sites.len() {
                            self.result.sites[before].module = module.clone();
                        }
                        if &t[i] == "import" {
                            self.local.insert(t[alias].into());
                            self.result
                                .imports
                                .insert(t[alias].into(), t[original].into());
                        } else if alias != original {
                            decls.push(Declaration {
                                name: t[alias].into(),
                                kind: "typealias",
                                line: t.source.line,
                                exported: true,
                                complete: true,
                                ..Declaration::default()
                            });
                        }
                    }
                }
                ("python", "import") => {
                    let from = (1..i)
                        .rev()
                        .take_while(|&k| t.line(k) == t.line(i) && &t[k] != ";")
                        .find(|&k| &t[k] == "from");
                    let module = from
                        .map_or_else(String::new, |start| (start + 1..i).map(|k| &t[k]).collect());
                    let mut j = i + 1;
                    let grouped = &t[j] == "(";
                    if grouped {
                        j += 1;
                    }
                    while j < t.len() && (grouped || t.line(j) == t.line(i) || &t[j - 1] == "\\") {
                        if !identifier(&t[j]) {
                            break;
                        }
                        let known = match module.as_str() {
                            "types" => &t[j] == "SimpleNamespace",
                            "typing" => matches!(
                                &t[j],
                                "BinaryIO"
                                    | "ParamSpec"
                                    | "SupportsIndex"
                                    | "TextIO"
                                    | "TypeVarTuple"
                            ),
                            "typing_extensions" => {
                                allow.contains_key("typing_extensions")
                                    && matches!(&t[j], "ParamSpec" | "TypeVarTuple")
                            }
                            "httpcore._backends.anyio" => {
                                allow.contains_key("httpcore")
                                    && matches!(&t[j], "AnyIOBackend" | "AnyIOStream")
                            }
                            _ => false,
                        };
                        if from.is_some() && !known {
                            self.add(t, j, "import")
                        }
                        let mut alias = j;
                        while &t[j + 1] == "." {
                            j += 2
                        }
                        if &t[j + 1] == "as" {
                            j += 2;
                            alias = j;
                        }
                        self.local.insert(t[alias].into());
                        j += 1;
                        if &t[j] != "," {
                            break;
                        }
                        j += 1;
                        if &t[j] == "\\" {
                            j += 1;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    fn host(&mut self, t: &Tokens<'_>, i: usize, allow: &Sources) {
        let swift = t.lang == "swift";
        let prev = &t[i - 1];
        let mut ctx = i - 1;
        if matches!(prev, "?" | "!") {
            ctx = ctx.saturating_sub(1)
        }
        if matches!(&t[ctx], "is" | "as") && !self.aliases.contains(&i) {
            self.add(t, i, "cast")
        }
        if prev == "=" && t.prev(i, 3) == "typealias" {
            self.add(t, i, "typealias")
        }
        if swift && prev == "extension" {
            self.add(t, i, "extension")
        }
        if !skip_call(t, i) && !(swift && prev == "`") && t.call(i) != 0 {
            self.add(t, i, "ctor")
        }
        let member = dotted(t, i);
        if swift && matches!(&t[member], "init" | "self")
            || !swift && &t[i + 1] == "::" && identifier(&t[i + 2])
        {
            self.add(t, i, "metatype")
        }
        if member != 0 && t.call(member) != 0 && !matches!(prev, "." | "::") {
            let qualified = format!("{}.{}", &t[i], &t[member]);
            if swift && allow.contains_key(&qualified) {
                self.name(t, i, &qualified, "ctor")
            } else {
                self.add(t, i, "receiver")
            }
        }
    }
    fn rust(&mut self, t: &Tokens<'_>, i: usize, in_enum: bool) {
        let prev = &t[i - 1];
        let next = &t[i + 1];
        let mut ctx = i - 1;
        while matches!(&t[ctx], "mut" | "impl" | "dyn" | "&") || t.prev(ctx, 1) == "'" {
            ctx = ctx.saturating_sub(if t.prev(ctx, 1) == "'" { 2 } else { 1 });
        }
        if t.line(i) == t.line(ctx) {
            if &t[ctx] == ":" {
                self.add(t, i, "type")
            }
            if &t[ctx] == "->" && !(matches!(prev, "dyn" | "impl") && t.prev(i, 2) != "->") {
                self.add(t, i, "return")
            }
        }
        if !in_enum
            && !skip_call(t, i)
            && t.call(i) != 0
            && !(prev == ":" && t.pos(i - 1) + 1 == t.pos(i))
        {
            self.add(t, i, "ctor")
        }
        if !in_enum
            && next == "{"
            && !matches!(
                prev,
                "enum" | "struct" | "trait" | "union" | "impl" | "fn" | "mod"
            )
            && !(prev == "::" && upper(t.prev(i, 2)))
        {
            self.add(t, i, "struct-lit")
        }
        if next == "::" {
            self.add(t, i, "path")
        }
        if prev == "impl" && (next != "for" || !upper(&t[i + 2]))
            || prev == ">" && t.prev(t.pair(i - 1), 1) == "impl" && next != "for"
        {
            self.add(t, i, "impl")
        }
        if prev == "for" {
            let mut j = i - 2;
            while j > 0 && (identifier(&t[j]) || &t[j] == "::") && &t[j] != "impl" {
                j -= 1
            }
            if &t[j] == "impl" || &t[j] == ">" && t.prev(t.pair(j), 1) == "impl" {
                self.add(t, i, "impl");
                self.add(t, i, "impl-for")
            }
        }
        if matches!(prev, "dyn" | "impl") {
            self.add(t, i, "bound")
        }
        if prev == "as" && !self.aliases.contains(&i) {
            self.add(t, i, "cast")
        }
        if prev == "=" && t.prev(i, 3) == "type" {
            self.add(t, i, "type")
        }
    }
    fn native(&mut self, t: &Tokens<'_>, i: usize, in_enum: bool) {
        let prev = &t[i - 1];
        let next = &t[i + 1];
        if t.lang == "goose" {
            if prev == ":" || prev == "const" && t.prev(i, 2) == ":" {
                self.add(t, i, "type")
            }
            if next == "{" && !matches!(prev, "enum" | "struct" | "type" | "fn" | ".") && !in_enum {
                self.add(t, i, "struct-lit")
            }
            if next == "." && upper(&t[i + 2]) && prev != "." {
                self.add(t, i, "enum-qual")
            }
        } else {
            if matches!(prev, "class" | "struct" | "enum" | "union") {
                self.add(t, i, "tag")
            }
            if next == "(" && (!skip_call(t, i) || prev == "::") {
                self.add(t, i, "call")
            }
            let mut j = i + 1;
            if next == "const" {
                j += 1
            }
            while matches!(&t[j], "*" | "&") {
                j += 1
            }
            if t.pos(i) + t[i].len() < t.pos(i + 1)
                && identifier(&t[j])
                && matches!(&t[j + 1], ";" | "=" | "," | ")" | "[")
            {
                self.add(t, i, "decl")
            }
            if t.lang == "cpp" && identifier(&t[j]) && &t[j + 1] == "(" {
                self.add(t, i, "return")
            }
        }
        if t.lang != "c" && next != "::" {
            let mut j = i - 1;
            while j > 1 && &t[j] == "::" {
                j -= 2
            }
            while matches!(&t[j], "const" | "volatile" | "typename") {
                j -= 1
            }
            if &t[j] == "=" && matches!(t.prev(j, 2), "using" | "type") {
                self.add(t, i, "alias")
            }
            if t.lang == "cpp" && &t[j] == "->" {
                self.add(t, i, "return")
            }
        }
    }
}

pub fn analyze(t: &Tokens<'_>, decls: &mut Vec<Declaration>, allow: &Sources) -> Uses {
    let mut uses = Analysis::default();
    let generic = generics(t, &mut uses);
    uses.imports(t, decls, allow);
    let enumerations = decls
        .iter()
        .filter(|d| d.kind == "enum")
        .map(|d| d.start..d.end)
        .collect::<Vec<_>>();
    if matches!(t.lang, "typescript" | "python") {
        uses.script(t, decls);
    }
    for i in 1..t.len() {
        let word = &t[i];
        if matches!(t.lang, "swift" | "kotlin")
            && (word == ":" && (t.lang == "swift" || &t[i - 1] != "?")
                || word == "->" && t.lang == "swift")
        {
            let mut j = i + 1;
            if t.lang == "swift" && matches!(&t[j], "some" | "any") {
                j += 1
            }
            while &t[j] == "@" {
                j += 2;
            }
            let mut wrapped = false;
            if &t[j] == "[" && t.lang == "swift" {
                j += 1;
                wrapped = true;
            }
            if &t[j] == "(" && (!wrapped || t.line(j) == t.line(j - 1)) {
                j += 1;
                wrapped = true;
            }
            if (!wrapped || t.line(j) == t.line(j - 1))
                && !(wrapped
                    && t.source
                        .text
                        .get(t.pos(j - 1).saturating_sub(1)..t.pos(j - 1))
                        == Some("\\"))
            {
                uses.add(t, j, "type");
            }
        }
        if t.lang == "swift" && word == "case" && &t[i + 2] == "(" {
            for j in (i + 3..t.pair(i + 2)).take_while(|&j| &t[j] != ")") {
                uses.add(t, j, "payload")
            }
        }
        if t.lang == "goose" && word == "->" {
            for j in (i + 1..t.len()).take_while(|&j| !matches!(&t[j], "{" | ";" | "=" | "}")) {
                uses.add(t, j, "return")
            }
        }
        if !upper(word) && !(t.lang == "kotlin" && word.starts_with("Placeholder")) {
            continue;
        }
        let in_enum = enumerations.iter().any(|range| range.contains(&i));
        match t.lang {
            "swift" | "kotlin" => uses.host(t, i, allow),
            "rust" => uses.rust(t, i, in_enum),
            "c" | "cpp" | "goose" => uses.native(t, i, in_enum),
            _ => {}
        }
    }
    if matches!(t.lang, "swift" | "kotlin" | "typescript" | "cpp") {
        for d in decls {
            for &j in &d.base_sites {
                if !uses.used.contains(&j) {
                    uses.add(
                        t,
                        j,
                        match t.lang {
                            "typescript" => "heritage",
                            "cpp" => "base",
                            _ => "type",
                        },
                    )
                }
            }
        }
    }
    for j in generic {
        if !uses.used.contains(&j) {
            uses.add(t, j, "generic")
        }
    }
    uses.result
}
mod script;
