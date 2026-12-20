//! A nested configuration invocation cannot inherit a test-only or private
//! outer configuration. Follow value-producing Kotlin expressions only. Ordinary
//! factory arguments, discarded statements and shadowed parameters are not results.
use super::lexer::{Kind, Tokens};
use boundaries_domain::android::config;

fn configuration(t: &Tokens<'_>, i: usize) -> bool {
    !matches!(t.text(i), "testFixtures" | "platform" | "enforcedPlatform")
        && (t.literal(i).is_some() || config::configuration(t.word(i)))
}

fn grouping(t: &Tokens<'_>, start: usize, i: usize) -> bool {
    if i <= start {
        return true;
    }
    let prev = t.word(i - 1);
    if prev == ")" {
        return t
            .pair(i - 1)
            .is_some_and(|p| p > 0 && matches!(t.word(p - 1), "if" | "when" | "while" | "for"));
    }
    if i >= 3 && t.word(i - 2) == "@" && t.word(i - 3) == "return" {
        return true;
    }
    match prev {
        "else" | "return" | "throw" | "in" | "is" | "as" | "do" => true,
        "to" | "and" | "or" | "xor" | "shl" | "shr" | "ushr" | "until" | "downTo" | "step" => {
            i > start + 1
        }
        "]" | "!!" | "}" => false,
        _ => t.items[i - 1].kind == Kind::Symbol,
    }
}

pub(super) fn invokes(t: &Tokens<'_>, start: usize, mut end: usize) -> bool {
    if end >= start + 2 && t.word(end - 1) == "invoke" && matches!(t.word(end - 2), "." | "?.") {
        end -= 2
    }
    while end > start && t.word(end - 1) == "!!" {
        end -= 1;
    }
    if end <= start {
        return false;
    }
    if configuration(t, end - 1) {
        return true;
    }
    if !matches!(t.word(end - 1), ")" | "}") {
        return false;
    }
    if let Some(open) = t.pair(end - 1)
        && t.word(open) == "("
        && grouping(t, start, open)
    {
        return value(t, open + 1, end - 1, &[], 0);
    }
    value(t, start, end, &[], 0)
}

// Skip an expression annotation, including use-site targets and argument lists.
fn annotation(t: &Tokens<'_>, mut i: usize, end: usize) -> usize {
    i += 1;
    if t.word(i + 1) == ":" {
        i += 2
    }
    if t.word(i) == "[" {
        return t.next(i);
    }
    i += 1;
    while i < end && t.word(i) == "." {
        i += 2
    }
    if t.word(i) == "<" {
        i = types(t, i, end);
    }
    if t.word(i) == "(" {
        i = t.next(i);
    }
    i
}

fn types(t: &Tokens<'_>, start: usize, end: usize) -> usize {
    let mut depth = 0;
    for i in start..end {
        match t.word(i) {
            "<" => depth += 1,
            ">" => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    start + 1
}

type Bindings<'a> = &'a [(&'a str, bool)];

fn bound(env: Bindings<'_>, name: &str) -> bool {
    env.iter()
        .rev()
        .find(|(n, _)| *n == name)
        .is_some_and(|(_, v)| *v)
}

// Recursion is bounded on deliberately nested or malformed scripts. On budget
// exhaustion a dynamic receiver never grants a configuration exemption.
fn value(t: &Tokens<'_>, mut start: usize, mut end: usize, env: Bindings<'_>, depth: u8) -> bool {
    if depth >= 64 {
        return true;
    }
    while start < end {
        if t.word(start) == "@" {
            start = annotation(t, start, end);
        } else if t.word(end - 1) == "!!" || t.word(end - 1) == ";" {
            end -= 1;
        } else if t.word(start) == "(" && t.pair(start) == Some(end - 1) {
            start += 1;
            end -= 1;
        } else {
            break;
        }
    }
    if start >= end {
        return false;
    }
    if end == start + 1 {
        return configuration(t, start) || bound(env, t.word(start));
    }
    if t.word(start) == "this" && t.word(start + 1) == "@" && end == start + 3 {
        return bound(env, t.word(start + 2));
    }
    let sub = |a, b| value(t, a, b, env, depth + 1);
    if t.word(start) == "{" && t.next(start) == end {
        return block(t, start, "", env, depth + 1);
    }
    if t.word(start) == "if" && t.word(start + 1) == "(" {
        let first = t.next(start + 1);
        let mut nested = 0;
        for i in t.top(first, end) {
            match t.word(i) {
                "if" => nested += 1,
                "else" if nested == 0 => return sub(first, i) || sub(i + 1, end),
                "else" => nested -= 1,
                _ => {}
            }
        }
        return sub(first, end);
    }
    if t.word(start) == "try" {
        return t
            .top(start + 1, end)
            .any(|i| t.word(i) == "{" && t.word(i - 1) != "finally" && sub(i, t.next(i)));
    }
    if t.word(start) == "when" {
        let body = if t.word(start + 1) == "(" {
            t.next(start + 1)
        } else {
            start + 1
        };
        return t.word(body) == "{" && when_results(t, body, env, depth + 1);
    }
    for i in t.top(start, end) {
        match t.word(i) {
            "as" => return sub(start, i),
            "&&" | "||" | "==" | "!=" | "===" | "!==" | "<=" | ">=" | "in" | "is" | "=" => {
                return false;
            }
            "?:" => return sub(start, i) || sub(i + 1, end),
            "if" if i > start => {
                // An if embedded in an arithmetic/infix expression is an operand.
                if let Some(last) = t
                    .top(i, end)
                    .find(|&j| t.word(j) == "else" && t.word(j + 1) == "{")
                {
                    let after = t.next(last + 1);
                    return t.word(after) == "?:" && sub(after + 1, end);
                }
                return false;
            }
            "<" if i > start
                && t.items[i - 1].kind == Kind::Word
                && !t.top(i + 1, end).any(|k| t.word(k) == ">") =>
            {
                return false;
            }
            ">" if i > start && !t.top(start, i).any(|k| t.word(k) == "<") => return false,
            _ => {}
        }
    }
    if !matches!(t.word(end - 1), ")" | "}") {
        return false;
    }
    for i in t.top(start, end) {
        let name = t.word(i);
        if !matches!(
            name,
            "let" | "run" | "with" | "also" | "apply" | "takeIf" | "takeUnless"
        ) {
            continue;
        }
        let dotted = i > start && matches!(t.word(i - 1), "." | "?.");
        if !dotted && i != start {
            continue;
        }
        let Some(call) = scope(t, i, end) else {
            continue;
        };
        let receiver = if let Some((a, b)) = call.receiver {
            sub(a, b)
        } else {
            dotted && sub(start, i - 1)
        };
        if matches!(name, "also" | "apply" | "takeIf" | "takeUnless") {
            return receiver;
        }
        let Some(body) = call.body else { return false };
        let mut bindings = env.to_vec();
        if name == "let" {
            let (params, _) = parameters(t, body);
            if params.is_empty() {
                bindings.push(("it", receiver));
            } else {
                let direct = params.len() == 1;
                for param in params {
                    bindings.push((param, direct && receiver));
                }
            }
        } else if name == "with" || dotted && t.word(start) != "kotlin" {
            bindings.push(("this", receiver));
            bindings.push((call.label, receiver));
        }
        return block(t, body, call.label, &bindings, depth + 1);
    }
    false
}

struct Call<'a> {
    label: &'a str,
    receiver: Option<(usize, usize)>,
    body: Option<usize>,
}

fn scope<'a>(t: &Tokens<'a>, i: usize, end: usize) -> Option<Call<'a>> {
    let mut call = Call {
        label: t.word(i),
        receiver: None,
        body: None,
    };
    let mut j = i + 1;
    if t.word(j) == "<" {
        j = types(t, j, end);
    }
    if t.word(j) == "(" {
        for (mut a, b) in t.args(j) {
            let named = t.word(a + 1) == "=";
            let receiver = named && t.word(a) == "receiver";
            if named {
                a += 2
            }
            let (a, b) = t.strip(a, b);
            if t.word(a) == "{" && t.next(a) == b {
                call.body = Some(a);
            } else if receiver || !named && t.word(i) == "with" {
                call.receiver = Some((a, b));
            }
        }
        j = t.next(j);
    }
    while j < end && t.word(j) == "@" {
        j = annotation(t, j, end);
    }
    if j + 1 < end && t.items[j].kind == Kind::Word && t.word(j + 1) == "@" {
        call.label = t.word(j);
        j += 2;
    }
    if j < end && t.word(j) == "{" {
        call.body = Some(j);
        j = t.next(j);
    }
    (j == end).then_some(call)
}

// The lambda parameter list can include destructuring, annotations, and
// function types whose own arrows do not end the parameter list.
fn parameters<'a>(t: &Tokens<'a>, open: usize) -> (Vec<&'a str>, usize) {
    let end = t.pair(open).unwrap_or(open);
    let start = open + 1;
    let mut args = Vec::new();
    let mut i = start;
    let mut name = true;
    while i < end {
        match t.word(i) {
            "@" => {
                i = annotation(t, i, end);
                continue;
            }
            "->" => {
                if t.word(i - 1) == ")"
                    && t.top(i + 1, end)
                        .take_while(|&j| !matches!(t.word(j), "{" | ";"))
                        .any(|j| t.word(j) == "->")
                {
                    i += 1;
                    continue;
                }
                return (args, i + 1);
            }
            ";" | "=" | "{" | "return" | "if" | "when" | "try" => break,
            "," => name = true,
            "(" if name => {
                args.extend(
                    t.top(i + 1, t.next(i) - 1)
                        .filter(|&j| t.items[j].kind == Kind::Word)
                        .map(|j| t.word(j)),
                );
                name = false;
            }
            _ if name => {
                args.push(t.word(i));
                name = false;
            }
            _ => {}
        }
        i = t.next(i);
    }
    (vec![], start)
}

fn block(t: &Tokens<'_>, open: usize, label: &str, env: Bindings<'_>, depth: u8) -> bool {
    let Some(end) = t.pair(open) else {
        return false;
    };
    let (_, mut start) = parameters(t, open);
    if !label.is_empty() {
        'returns: for i in start..end {
            if t.word(i) != "return" || t.word(i + 1) != "@" || t.word(i + 2) != label {
                continue;
            }
            let mut at = t.parent(i);
            let mut bindings = env.to_vec();
            while let Some(parent) = at {
                if parent == open {
                    break;
                }
                if t.word(parent) == "{" {
                    let mut head = parent;
                    while let Some(p) = t.parent(head) {
                        if t.word(p) != "(" {
                            break;
                        }
                        head = p;
                    }
                    if head > 0 && t.word(head - 1) == label {
                        continue 'returns;
                    }
                    for arg in parameters(t, parent).0 {
                        bindings.push((arg, false));
                    }
                }
                at = t.parent(parent);
            }
            let stop = t.parent(i).and_then(|p| t.pair(p)).unwrap_or(end);
            let last = t
                .top(i + 3, stop)
                .find(|&j| {
                    matches!(t.word(j), ";" | ",") || (t.word(j) == "else" && t.word(i + 3) != "if")
                })
                .unwrap_or(stop);
            if value(t, i + 3, last, &bindings, depth + 1) {
                return true;
            }
        }
    }
    for i in t.top(start, end) {
        if t.word(i) == ";" && i + 1 < end {
            start = i + 1;
        } else if t.newline(i)
            && i > start
            && !matches!(
                t.word(i - 1),
                "+" | "-" | "to" | "." | "?." | "=" | "->" | "?:"
            )
            && !matches!(t.word(i), "." | "?." | "else" | "catch" | "finally")
        {
            start = i;
        }
    }
    value(t, start, end, env, depth + 1)
}

fn when_results(t: &Tokens<'_>, open: usize, env: Bindings<'_>, depth: u8) -> bool {
    let Some(end) = t.pair(open) else {
        return false;
    };
    let mut start = open + 1;
    for i in t.top(start, end).chain([end]) {
        if i == end
            || t.word(i) == ";"
            || (i > start
                && (t.newline(i) || t.word(i) == "else" && t.word(i - 1) == "}")
                && t.word(i - 1) != "->")
        {
            let mut arrow = None;
            for j in t.top(start, i).filter(|&j| t.word(j) == "->") {
                if arrow.is_none() || t.word(j - 1) != ")" {
                    arrow = Some(j);
                }
            }
            if let Some(j) = arrow
                && value(t, j + 1, i, env, depth + 1)
            {
                return true;
            }
            start = if t.word(i) == ";" { i + 1 } else { i };
        }
    }
    false
}
