//! Annotation and expression sites in the two scripting languages.
use super::{Analysis, Declaration, Tokens, dotted, identifier, skip_call, upper};

fn type_boundary(t: &Tokens<'_>, i: usize) -> bool {
    let parent = t.parent(i);
    if &t[parent] == "{" {
        if t.lang == "python" {
            return false;
        }
        if t.prev(parent, 1) == ":"
            && (matches!(&t[i - 1], "?" | ")" | "]")
                || matches!(t.prev(i, 2), "readonly" | "const" | "let" | "var")
                || matches!(t.prev(parent, 2), ")" | "}" | "]"))
        {
            return true;
        }
        if !matches!(&t[i - 1], ")" | "]")
            && !matches!(t.prev(i, 2), "let" | "const" | "var")
            && (matches!(t.prev(parent, 1), "?" | "return" | "(" | "," | ":")
                || t.prev(parent, 1) == "="
                    && t.prev(parent, 3) != "type"
                    && t.prev(parent, 2) != ">")
        {
            return false;
        }
    }
    if t.lang == "typescript" {
        if &t[i - 1] == ")" && t.prev(t.pair(i - 1), 1) == "?" && t.pair(i - 1) + 1 < i - 1 {
            return false;
        }
        if &t[i - 1] == "?" || matches!(&t[i - 1], ")" | "]") {
            return true;
        }
        for j in (1..i).rev().take_while(|&j| {
            t.line(j) == t.line(i) && !matches!(&t[j], ";" | "{" | "}" | ":" | ",")
        }) {
            if &t[j] == "?" {
                return false;
            }
        }
    }
    if t.lang == "python" {
        if matches!(&t[i - 1], ")" | "]") || !identifier(&t[i - 1]) {
            return false;
        }
        if matches!(&t[parent], "[" | "{") {
            return false;
        }
        if (1..i)
            .rev()
            .take_while(|&j| t.line(j) == t.line(i))
            .any(|j| {
                matches!(
                    &t[j],
                    "if" | "for" | "while" | "elif" | "except" | "with" | "class" | "case"
                )
            })
        {
            return false;
        }
    }
    true
}

fn argument(t: &Tokens<'_>, i: usize) -> bool {
    let parent = t.parent(i);
    if &t[parent] != "(" {
        return false;
    }
    let mut j = parent - 1;
    if &t[j] == ">" && t.pair(j) > 0 {
        j = t.pair(j) - 1
    }
    t.prev(j, 1) == "function" || t.prev(j, 1) == "def" || &t[t.after(parent)] == "=>"
}

// Grouping and optional chaining can wrap either end of a member call.
// Follow only the receiver expression. A neighbouring call in a sequence
// or in an argument list is not a call through this name.
fn receiver(t: &Tokens<'_>, i: usize) -> bool {
    let mut open = t.parent(i);
    let mut start = i;
    let mut next = i + 1;
    let mut member = false;
    loop {
        if &t[open] == "("
            && open + 1 == start
            && t.pair(open) > open
            && (&t[next] == ")" && next == t.pair(open) || &t[next] == "as" && next < t.pair(open))
        {
            if identifier(&t[open - 1])
                && !matches!(&t[open - 1], "return" | "throw" | "yield" | "await")
            {
                return false;
            }
            next = t.after(open);
            start = open;
            open = t.parent(open);
            continue;
        }
        let optional = &t[next] == "?" && &t[next + 1] == ".";
        if optional {
            next += 2;
        }
        if member {
            if &t[next] == "<" {
                next = t.after(next);
            }
            return &t[next] == "(";
        }
        if &t[next] == "[" && t.pair(next) > next {
            next = t.after(next);
        } else if optional && t.identifier(next) {
            next += 1;
        } else if &t[next] == "." && t.identifier(next + 1) {
            next += 2;
        } else {
            return false;
        }
        member = true;
    }
}

impl Analysis {
    fn annotation(&mut self, t: &Tokens<'_>, i: usize, ctx: &'static str) {
        let python = t.lang == "python";
        let mut j = i + 1;
        let mut end = 0;
        while j < t.len() {
            let word = &t[j];
            if j > end {
                if matches!(
                    word,
                    "/" | "=" | ";" | "}" | ")" | "]" | "," | ":" | "+" | "-"
                ) {
                    break;
                }
                if word == "{" && t.pair(j) > j {
                    j = t.after(j);
                    while &t[j] == "[" && &t[j + 1] == "]" {
                        j += 2;
                    }
                    if !matches!(&t[j], "?" | "|" | "&") {
                        break;
                    }
                    continue;
                }
                if word == "=>" && &t[j - 1] != ")" {
                    break;
                }
                if word == "?" && !python {
                    let limit = (j + 1..t.len()).find(|&k| matches!(&t[k], ":" | ";" | "="));
                    if let Some(right) = limit
                        && &t[right] == ":"
                    {
                        if upper(&t[j + 1]) && !self.used.contains(&(j + 1)) {
                            self.add(t, j + 1, "type")
                        }
                        if upper(&t[right + 1]) && !self.used.contains(&(right + 1)) {
                            self.add(t, right + 1, "type")
                        }
                    }
                }
                if j > i + 1
                    && t.line(j) > t.line(j - 1)
                    && !matches!(word, "|" | "&")
                    && !matches!(&t[j - 1], "|" | "&")
                {
                    break;
                }
                if j > i + 1
                    && identifier(word)
                    && !matches!(word, "extends" | "is")
                    && identifier(&t[j - 1])
                    && !matches!(
                        &t[j - 1],
                        "readonly"
                            | "typeof"
                            | "keyof"
                            | "infer"
                            | "extends"
                            | "is"
                            | "new"
                            | "abstract"
                    )
                {
                    break;
                }
            }
            if matches!(word, "[" | "(" | "<") {
                end = end.max(t.pair(j))
            }
            if upper(word)
                && &t[j - 1] != "."
                && (!python || &t[j + 1] != ":" || ctx == "return")
                && !self.used.contains(&j)
            {
                self.add(
                    t,
                    j,
                    match &t[j - 1] {
                        "typeof" => "typeof",
                        "extends" => "heritage",
                        "is" => "cast",
                        _ if !python
                            && end > j
                            && &t[end] == ">"
                            && t.pair(end) > 1
                            && identifier(&t[t.pair(end) - 1]) =>
                        {
                            "generic"
                        }
                        _ => ctx,
                    },
                );
            }
            if python
                && (j == i + 1 || matches!(&t[j - 1], "[" | "," | "|"))
                && !word.starts_with("\"\"\"")
                && !word.starts_with("'''")
                && word.starts_with(['\'', '"'])
                && !matches!(t.prev(t.parent(j), 1), "Literal" | "Annotated")
            {
                for name in word
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .filter(|name| upper(name))
                {
                    self.name(t, j, name, ctx);
                }
            }
            j += 1;
        }
    }

    pub(super) fn script(&mut self, t: &Tokens<'_>, decls: &[Declaration]) {
        let python = t.lang == "python";
        if python {
            self.local.extend(decls.iter().map(|d| d.name.clone()));
        }
        for i in 1..t.len() {
            if !upper(&t[i]) {
                continue;
            }
            if python
                && argument(t, i)
                && matches!(&t[i - 1], "(" | ",")
                && matches!(&t[i + 1], ":" | "=" | ")" | ",")
            {
                let p = t.parent(i);
                let end = if python {
                    let start = t.pos(p);
                    let offset = t.source.text[..start].rsplit('\n').next().unwrap_or("");
                    let indent = offset.len() - offset.trim_start().len();
                    (t.after(p)..t.len())
                        .find(|&j| {
                            t.line(j) > t.line(t.pair(p))
                                && t.line(j - 1) < t.line(j)
                                && t.source.text[..t.pos(j)]
                                    .rsplit('\n')
                                    .next()
                                    .unwrap_or("")
                                    .len()
                                    <= indent
                        })
                        .unwrap_or(t.len())
                } else {
                    parameter_end(t, p)
                };
                self.parameters.push((t[i].to_owned(), i, end));
            }
            if python && (&t[i - 1] == "def" || &t[i + 1] == "=" && t.parent(i) == 0) {
                self.local.insert(t[i].into());
            }
        }
        for i in 1..t.len() {
            let word = &t[i];
            let prev = &t[i - 1];
            if word == ":" && type_boundary(t, i) {
                self.annotation(t, i, "type")
            }
            if python {
                if word == "->" {
                    self.annotation(t, i, "return")
                }
                if word == "class" && &t[i + 2] == "(" {
                    for j in i + 3..t.pair(i + 2) {
                        if upper(&t[j]) && &t[j - 1] != "." {
                            self.add(t, j, "base")
                        }
                    }
                }
                if matches!(word, "isinstance" | "issubclass")
                    && &t[i + 1] == "("
                    && let Some(arg) = t.args(i + 1).get(1)
                {
                    for j in arg.clone() {
                        if upper(&t[j]) && &t[j - 1] != "." {
                            self.add(t, j, "isinstance")
                        }
                    }
                }
                if word == "=" && matches!(prev, "TypeAlias") {
                    self.annotation(t, i, "type")
                }
            } else {
                if matches!(word, "as" | "satisfies" | "is") && !self.aliases.contains(&(i + 1)) {
                    self.annotation(t, i, "cast")
                }
                if matches!(word, "extends" | "implements")
                    && upper(&t[i + 1])
                    && !self.used.contains(&(i + 1))
                {
                    self.add(t, i + 1, "heritage")
                }
                if word == "="
                    && (t.prev(i, 2) == "type" || prev == ">" && t.prev(t.pair(i - 1), 2) == "type")
                {
                    self.annotation(t, i, "type")
                }
            }
            if !upper(word) || self.used.contains(&i) || prev == "." {
                continue;
            }
            let next = &t[i + 1];
            let member = dotted(t, i);
            if !python {
                let mut lead = i - 1;
                while &t[lead] == "(" {
                    lead -= 1;
                }
                if &t[lead] == "new" {
                    self.add(t, i, "ctor");
                    continue;
                }
                if prev == "=" && matches!(next, ";" | "") && t.prev(i, 3) != "type" {
                    self.add(t, i, "alias");
                    continue;
                }
                if prev == "/" && t.prev(i, 2) == "<" && next == "." {
                    self.add(t, i, "generic");
                    continue;
                }
                if prev == "<"
                    && (matches!(next, "." | ">" | "/" | "{") || identifier(next))
                    && (!identifier(t.prev(i, 2)) || t.prev(i, 2) == "return")
                    || prev == "/" && t.prev(i, 2) == "<"
                {
                    self.add(t, i, "jsx");
                    continue;
                }
            }
            if !python && receiver(t, i) {
                self.add(t, i, "receiver");
                continue;
            }
            if t.call(i) != 0 && !skip_call(t, i) && prev != "function" {
                self.add(t, i, if python { "ctor" } else { "call" });
            } else if member != 0 && t.call(member) != 0 {
                self.add(t, i, "receiver")
            }
        }
    }
}

fn parameter_end(t: &Tokens<'_>, p: usize) -> usize {
    let after = t.after(p);
    for j in t.top(after, t.len()) {
        if &t[j] == "{" {
            return t.pair(j);
        }
        if &t[j] == ";" {
            return j;
        }
    }
    t.len()
}
