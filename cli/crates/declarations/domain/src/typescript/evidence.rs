use super::*;

fn continuation(word: &str) -> bool {
    matches!(
        word,
        "+" | "-"
            | "*"
            | "/"
            | "%"
            | "|"
            | "&"
            | "^"
            | "~"
            | "?"
            | ":"
            | "="
            | "=>"
            | "."
            | "as"
            | "satisfies"
            | "!"
            | "=="
            | "!="
            | "<"
            | "in"
            | "instanceof"
            | "typeof"
            | "void"
            | "delete"
            | "new"
            | "await"
            | "yield"
            | "extends"
            | "implements"
    )
}

pub(super) fn statement_end(t: &Tokens<'_>, start: usize, end: usize, comma: bool) -> usize {
    for j in t.top(start, end) {
        let word = &t[j];
        if matches!(word, ";" | "}" | ")" | "]") || comma && word == "," {
            return j;
        }
        if j > start
            && t.line(j) > t.line(j - 1)
            && !continuation(&t[j - 1])
            && !(&t[j - 1] == ">" && t.pair(j - 1) == 0)
            && !matches!(
                word,
                "." | "?" | "|" | "&" | "as" | "satisfies" | "=>" | "(" | "[" | "{"
            )
        {
            return j;
        }
    }
    end
}

pub(super) fn property(t: &Tokens<'_>, j: usize) -> Option<String> {
    if &t[j] == "[" {
        let mut start = j + 1;
        let mut sign = None;
        while matches!(&t[start], "(" | "-" | "+") {
            if &t[start] != "(" {
                sign = Some(&t[start]);
            }
            start += 1;
        }
        let mut k = start + 1;
        if &t[k] == "as" && &t[k + 1] == "const" {
            k += 2;
        }
        while &t[k] == ")" {
            k += 1
        }
        if k != t.pair(j) {
            return None;
        }
        let key = literal(&t[start])?;
        if let Some(sign) = sign {
            if t[start].starts_with(['\'', '"', '`']) {
                return None;
            }
            if sign == "-" && key != "0" {
                return Some(format!("-{key}"));
            }
        }
        return Some(key);
    }
    if identifier(&t[j]) {
        Some(t[j].to_owned())
    } else {
        literal(&t[j])
    }
}

fn object(t: &Tokens<'_>, open: usize, depth: usize) -> Value {
    let mut values = BTreeMap::new();
    let mut j = open + 1;
    while j < t.pair(open) {
        let end = statement_end(t, j, t.pair(open), true);
        let accessor = matches!(&t[j], "get" | "set") && identifier(&t[j + 1]);
        if accessor || matches!(&t[j], "async" | "*") {
            j += 1
        }
        if let Some(key) = property(t, j) {
            let mut next = t.after(j);
            if &t[next] == "<" {
                next = t.after(next)
            }
            let value = match &t[next] {
                "(" if !accessor => Value::Callable,
                ":" => expression(t, next + 1, end, false, depth + 1),
                _ if j + 1 == end => Value::Ref(vec![key.clone()], false),
                _ => Value::Data,
            };
            values.insert(key, value);
        }
        j = (end + 1).max(j + 1);
    }
    Value::Object(values)
}

pub(super) fn expression(
    t: &Tokens<'_>,
    mut i: usize,
    mut end: usize,
    typed: bool,
    depth: usize,
) -> Value {
    if depth > 48 || i >= end {
        return Value::Data;
    }
    while i < end && &t[i] == "(" && t.pair(i) == end - 1 {
        i += 1;
        end -= 1
    }
    if i >= end {
        return Value::Data;
    }
    if &t[i] == "<" && t.pair(i) > i {
        i = t.after(i)
    }
    if &t[i] == "async" {
        i += 1
    }
    if &t[end - 1] == "!" {
        return expression(t, i, end - 1, typed, depth + 1);
    }
    if let Some(at) = t
        .top(i, end)
        .filter(|&j| matches!(&t[j], "as" | "satisfies"))
        .last()
    {
        let conditional = t.top(at + 1, end).filter(|&j| &t[j] == "extends").count()
            >= t.top(at + 1, end).filter(|&j| &t[j] == "?").count();
        let invalid = t.top(at + 1, end).any(|j| {
            !conditional && &t[j] == "?"
                || matches!(
                    &t[j],
                    "+" | "-" | "*" | "/" | "==" | "!=" | "%" | "in" | "instanceof"
                )
                || matches!(&t[j], "&" | "|") && t[j + 1] == t[j]
        });
        if invalid {
            return Value::Data;
        }
        if &t[at] == "satisfies" || &t[at + 1] == "const" {
            return expression(t, i, at, false, depth + 1);
        }
        let asserted = expression(t, at + 1, end, true, depth + 1);
        if &t[i] == "{" {
            return expression(t, i, at, false, depth + 1);
        }
        return Value::Annotated(
            Box::new(asserted),
            Box::new(expression(t, i, at, false, depth + 1)),
        );
    }
    if t.top(i, end).any(|j| &t[j] == "=>") {
        return Value::Callable;
    }
    if &t[i] == "function" {
        let body = t.top(i + 1, end).filter(|&j| &t[j] == "{");
        if let Some(last) = body.last()
            && t.after(last) == end
        {
            return Value::Callable;
        }
    }
    if &t[i] == "class" {
        return Value::Class(i);
    }
    if &t[i] == "[" && t.after(i) == end {
        return Value::Object(
            t.args(i)
                .into_iter()
                .enumerate()
                .map(|(k, p)| {
                    (
                        k.to_string(),
                        expression(t, p.start, p.end, typed, depth + 1),
                    )
                })
                .collect(),
        );
    }
    if &t[i] == "{" && t.after(i) == end {
        if typed
            && t.top(i + 1, end - 1).any(|j| {
                &t[j] == "(" && (matches!(&t[j - 1], "{" | ";" | ",") || t.line(j) > t.line(j - 1))
            })
        {
            return Value::Callable;
        }
        return object(t, i, depth);
    }
    if end >= 4 && &t[end - 1] == ")" {
        let open = t.pair(end - 1);
        if open >= i + 2 && &t[open - 1] == "bind" && &t[open - 2] == "." {
            return expression(t, i, open - 2, false, depth + 1);
        }
        return Value::Data;
    }
    let query = typed && &t[i] == "typeof";
    if query {
        i += 1
    }
    let (mut key, mut j) = if &t[i] == "(" && t.pair(i) > i {
        match expression(t, i + 1, t.pair(i), typed, depth + 1) {
            Value::Ref(key, _) => (key, t.after(i)),
            _ => return Value::Data,
        }
    } else if identifier(&t[i]) {
        (vec![t[i].to_owned()], i + 1)
    } else {
        return Value::Data;
    };
    while j < end {
        match &t[j] {
            "!" => j += 1,
            "?" if &t[j + 1] == "." => j += 2,
            "." => j += 1,
            "<" if t.pair(j) > j => {
                j = t.after(j);
                continue;
            }
            "[" => {}
            _ => return Value::Data,
        }
        if j >= end {
            break;
        }
        if let Some(name) = property(t, j) {
            key.push(name);
            j = t.after(j)
        } else {
            return Value::Data;
        }
    }
    if key.len() == 1
        && matches!(
            key[0].as_str(),
            "true"
                | "false"
                | "null"
                | "this"
                | "super"
                | "unknown"
                | "any"
                | "number"
                | "string"
                | "boolean"
                | "object"
                | "never"
                | "void"
        )
    {
        return Value::Data;
    }
    Value::Ref(key, typed && !query)
}

pub(super) fn fields(t: &Tokens<'_>, sym: &mut Symbol, module: &mut Module, depth: usize) {
    let end = sym.body.end;
    let mut j = sym.body.start + 1;
    while j < end {
        if matches!(&t[j], ";" | ",") {
            j += 1;
            continue;
        }
        let mut static_member = sym.kind == "enum";
        let mut accessor = false;
        let mut hidden = false;
        while j < end {
            let next = &t[j + 1];
            if next == "(" && &t[j] != "@" || next == "=" || next == ":" {
                break;
            }
            match &t[j] {
                "static" => static_member = true,
                "get" | "set" => accessor = true,
                "private" | "protected" | "#" => hidden = true,
                "accessor" | "public" | "readonly" | "abstract" | "async" | "override"
                | "declare" | "*" => {}
                "@" => {
                    j += 1;
                    if &t[j] == "(" {
                        j = t.after(j);
                        continue;
                    }
                    if &t[j + 1] == "(" {
                        j = t.after(j + 1);
                        continue;
                    }
                }
                _ => break,
            }
            j += 1;
        }
        let at = j;
        if &t[j] == "<" {
            j = t.after(j)
        }
        if &t[j] == "(" {
            sym.value = Value::Callable;
            j = statement_end(t, j, end, true).max(j + 1);
            continue;
        }
        let Some(name) = property(t, j) else {
            j = t.after(j);
            continue;
        };
        sym.has_members = true;
        j = t.after(j);
        if &t[j] == "?" {
            sym.optional.insert(name.clone());
            j += 1
        }
        if &t[j] == "!" {
            j += 1
        }
        if &t[j] == "<" {
            module.method_params.insert(j);
            j = t.after(j)
        }
        let mut value;
        if &t[j] == "(" {
            module.method_names.insert(at);
            if name == "constructor" {
                for part in t.args(j) {
                    if matches!(&t[part.start], "public" | "readonly") {
                        let key = part.start + 1 + usize::from(&t[part.start + 1] == "readonly");
                        let val = expression(t, key + 2, part.end, true, depth + 1);
                        sym.members.insert(t[key].into(), val);
                    }
                }
            }
            value = if accessor {
                Value::Data
            } else {
                Value::Callable
            };
            j = t.after(j);
            if &t[j] == ":" {
                j += 1;
                if &t[j] == "{" {
                    j = t.after(j)
                }
                while j < end && !matches!(&t[j], ";" | "," | "{") && t.line(j) == t.line(j - 1) {
                    j = t.after(j)
                }
            }
            if &t[j] == "{" {
                j = t.after(j)
            }
        } else {
            if static_member {
                sym.enumerable.insert(name.clone());
            }
            let mut limit = statement_end(t, j, end, sym.kind != "class");
            if sym.kind == "class" && t.prev(limit, 1) == "," {
                limit = statement_end(t, limit, end, false)
            }
            let assign = t.top(j, limit).find(|&k| &t[k] == "=").unwrap_or(limit);
            value = if &t[j] == ":" {
                expression(t, j + 1, assign, true, depth + 1)
            } else {
                Value::Data
            };
            if assign < limit {
                let init = expression(t, assign + 1, limit, false, depth + 1);
                value = if matches!(init, Value::Ref(_, _)) && !matches!(value, Value::Data) {
                    Value::Annotated(Box::new(init), Box::new(value))
                } else {
                    init
                };
            }
            j = limit;
        }
        if !hidden {
            let items = if static_member {
                &mut sym.statics
            } else {
                &mut sym.members
            };
            items.insert(name, value);
        }
    }
}
