//! Stack-owned, worked-example and local error codes have separate provenance.
use crate::context::{Context, Document};
use crate::data::{Data, doc, find};
use configuration_application::targets::count;
use configuration_domain::report::Report;
use shared_serialization_infrastructure::{
    serde_json::{self, Value},
    toml_edit::Item,
};
use shared_text_infrastructure::regex::{Regex, RegexSet, escape};
use std::{collections::BTreeSet, sync::LazyLock};

const APP: &str = "product/contracts/error-codes.toml";
const STACK: &str = "_cross_target/design-rules/contracts/error-code-registry.toml";

fn codes(doc: &Item) -> Vec<String> {
    doc.field("registry")
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| row.field("code").as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn token(ch: u8) -> bool {
    ch.is_ascii_alphanumeric() || ch == b'_'
}
fn before(text: &str, i: usize) -> bool {
    text[..i].bytes().next_back().is_some_and(token)
}
fn after(text: &str, i: usize) -> bool {
    text[i..].bytes().next().is_some_and(token)
}

fn forbidden(
    ctx: &Context<'_>,
    fail: &mut Vec<String>,
    files: &[(&str, &str)],
    values: &BTreeSet<&String>,
) -> (usize, usize) {
    if values.is_empty() {
        return (0, 0);
    }
    let mut names: Vec<_> = values.iter().map(|s| escape(s)).collect();
    names.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let name = names.join("|");
    let raw = doc(ctx, "config/project.toml")
        .dig("project.c_prefix")
        .as_str()
        .unwrap_or("")
        .trim();
    let prefix = if raw.is_empty() || raw.contains("[fill]") {
        String::new()
    } else {
        format!("|{}_(?:NATIVE_STATUS_)?", escape(&raw.to_uppercase()))
    };
    let pattern = format!(r"(?:ERR_|\{{C_PREFIX\}}_(?:NATIVE_STATUS_)?{prefix})?(?:{name})");
    let Ok(regex) = Regex::new(&pattern) else {
        fail.push(format!("{APP}: registry patterns exceed scanner limits"));
        return (1, 0);
    };
    let (mut hits, mut touched) = (0, 0);
    for &(path, text) in files {
        if ctx.lossy.contains(path) {
            continue;
        }
        let initial = hits;
        for (index, line) in text.lines().enumerate() {
            for m in regex.find_iter(line) {
                if (before(line, m.start()) && !m.as_str().starts_with("{C_PREFIX}_"))
                    || after(line, m.end())
                {
                    continue;
                }
                hits += 1;
                fail.push(format!("{path}:{}: \"{}\" is an app registry code the stack rule does not own; name the code by role (S-59)",index+1,m.as_str()));
            }
        }
        touched += usize::from(initial != hits);
    }
    (hits, touched)
}

struct Form {
    label: &'static str,
    regex: Regex,
    left: bool,
    right: bool,
}

static FORMS: LazyLock<Vec<Form>> = LazyLock::new(|| {
    [
        (
            r#""code": "<CODE>""#,
            r#""code"\s*:\s*"([A-Z][A-Z0-9_]*)""#,
            false,
            false,
        ),
        (
            r#"code = "<CODE>""#,
            r#"(?:code|"code"|'code')\s*=\s*"([A-Z][A-Z0-9_]*)""#,
            true,
            false,
        ),
        (
            "code = '<CODE>'",
            r#"(?:code|"code"|'code')\s*=\s*'([A-Z][A-Z0-9_]*)'"#,
            true,
            false,
        ),
        ("ERR_<CODE>", r"ERR_([A-Z][A-Z0-9_]*[A-Z0-9])", true, true),
        (
            "ErrorCodes.<CODE>",
            r"ErrorCodes\.([A-Z][A-Z0-9_]*)",
            true,
            true,
        ),
        (
            r#"ErrorCode::new("<CODE>")"#,
            r#"ErrorCode::new\("([A-Z][A-Z0-9_]*)"\)"#,
            false,
            false,
        ),
        (
            r#"ErrorCode("<CODE>")"#,
            r#"ErrorCode\("([A-Z][A-Z0-9_]*)"\)"#,
            true,
            false,
        ),
        (
            "error.<CODE>",
            r#""error\.([A-Z][A-Z0-9_]*)""#,
            false,
            false,
        ),
        (
            "{C_PREFIX}_NATIVE_STATUS_<CODE>",
            r"\{C_PREFIX\}_NATIVE_STATUS_([A-Z][A-Z0-9_]*)",
            false,
            true,
        ),
        (
            "declaration",
            r#"code\s*:\s*"([A-Z][A-Z0-9_]*)""#,
            true,
            false,
        ),
    ]
    .map(|(label, re, left, right)| Form {
        label,
        regex: Regex::new(re).unwrap(),
        left,
        right,
    })
    .into()
});
// Most stack files contain none of these spellings. Search for all forms
// together, then extract captures in the original declaration order.
static PRESENT: LazyLock<RegexSet> =
    LazyLock::new(|| RegexSet::new(FORMS.iter().map(|form| form.regex.as_str())).unwrap());
static UPPER: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Z][A-Z0-9_]*$").unwrap());

fn json_codes<'a>(value: &'a Value, prefix: &str, result: &mut Vec<(String, &'a str)>) {
    if let Some(object) = value.as_object() {
        for (key, v) in object {
            let path = format!("{prefix}{key}");
            if key == "code"
                && let Some(s) = v.as_str()
            {
                result.push((path.clone(), s));
            }
            json_codes(v, &format!("{path}."), result);
        }
    }
    if let Some(list) = value.as_array() {
        for (i, v) in list.iter().enumerate() {
            json_codes(v, &format!("{prefix}[{i}]."), result);
        }
    }
}

fn literals(
    ctx: &Context<'_>,
    path: &str,
    text: &str,
    known: &BTreeSet<String>,
    fixture: &str,
    fail: &mut Vec<String>,
) -> usize {
    let mut declared = BTreeSet::new();
    let mut checked = 0;
    let mut emit = |code: &str, label: &str, site: Option<(usize, &str)>| {
        checked += 1;
        if known.contains(code) || code == fixture {
            return;
        }
        let (location, spelling) = if let Some((start, raw)) = site {
            (
                format!("{path}:{}", text[..start].matches('\n').count() + 1),
                raw.lines().collect::<Vec<_>>().join(" "),
            )
        } else {
            (path.to_owned(), code.into())
        };
        fail.push(format!("{location}: \"{spelling}\" ({label}) is not a stack rule, worked-example or stack-local error code; name the code by role (S-59)"));
    };
    let present = PRESENT.is_match(text);
    for index in [0, 1, 2, 9, 3, 4, 5, 6, 7, 8] {
        // Decoded keys and values can contain escapes absent from the raw
        // spelling. Always visit the structured data at its normal position.
        if index == 9 {
            let json;
            let mut values = Vec::new();
            if path.ends_with(".json")
                && let Ok(data) = serde_json::from_str::<Value>(text)
            {
                json = data;
                json_codes(&json, "", &mut values);
            } else if let Some(tree) = ctx.toml.get(path) {
                values.extend(
                    find(tree.as_item(), "code")
                        .into_iter()
                        .filter_map(|(loc, v)| Some((loc, v.as_str()?))),
                );
            }
            for (location, code) in values {
                if UPPER.is_match(code) && declared.insert(code.to_owned()) {
                    emit(code, &location, None);
                }
            }
        }
        if !present {
            continue;
        }
        let form = &FORMS[index];
        for cap in form.regex.captures_iter(text) {
            let m = cap.get(0).unwrap();
            if form.left && before(text, m.start())
                || form.right && after(text, m.end())
                || matches!(index, 1 | 2) && text[..m.start()].ends_with('-')
            {
                continue;
            }
            let code = &cap[1];
            if matches!(index, 0..=4 | 9) {
                declared.insert(code.to_owned());
            }
            if index == 9
                || index == 3 && code.starts_with("CODE_")
                || index == 7 && declared.contains(code)
                || index == 8
                    && matches!(
                        code,
                        "OK" | "INVALID_ARGUMENT"
                            | "BUFFER_TOO_SMALL"
                            | "UNSUPPORTED"
                            | "OVERFLOW"
                            | "H"
                    )
            {
                continue;
            }
            emit(
                code,
                form.label,
                Some((cap.get(1).unwrap().start(), m.as_str())),
            );
        }
    }
    checked
}

pub(super) fn check(
    ctx: &Context<'_>,
    result: &mut Report,
    inventory: &[(&str, &str)],
) -> (usize, String) {
    let files: Vec<_> = inventory
        .iter()
        .copied()
        .filter(|(path, _)| {
            !ctx.app_files.contains(path)
                && !matches!(
                    path.split('/').next(),
                    Some("examples" | "cli" | "skills" | "contracts.toml" | "hachi.toml")
                )
        })
        .collect();
    let product = codes(doc(ctx, APP));
    let stack = codes(doc(ctx, STACK));
    let mut examples = BTreeSet::new();
    for (name, raw) in &ctx.example_codes {
        if !name.starts_with('.')
            && let Ok(parsed) = Document::parse((*raw).to_owned())
        {
            examples.extend(codes(parsed.as_item()));
        }
    }
    let mut known = examples.clone();
    known.extend(stack.iter().cloned());
    let rejected: BTreeSet<_> = product.iter().filter(|s| !known.contains(*s)).collect();
    let (registry_hits, touched) = forbidden(ctx, &mut result.failures, &files, &rejected);
    result.notes.push(format!(
        "registry codes: {}, {}, {}; {} forbidden in stack files, {} in {}",
        count(product.len(), "app code"),
        count(stack.len(), "stack rule code"),
        count(examples.len(), "example code"),
        count(rejected.len(), "app code"),
        count(registry_hits, "hit"),
        count(files.len(), "stack file")
    ));
    if touched > 0 {
        result.notes.push(format!(
            "registry code: {}",
            count(touched, "file with a hit")
        ));
    }
    let global = known.len();
    for &(path, _) in &files {
        if let Some(values) = doc(ctx, path).dig("local_codes.codes").strings() {
            known.extend(values.into_iter().map(str::to_owned));
        }
    }
    let fixture = doc(ctx, STACK)
        .dig("unknown_code_fixture.code")
        .as_str()
        .unwrap_or("")
        .trim();
    let (mut scanned, mut checked, mut touched) = (0, 0, 0);
    let baseline = result.failures.len();
    for &(path, text) in &files {
        if ctx.lossy.contains(path) {
            continue;
        }
        scanned += 1;
        let before = result.failures.len();
        checked += literals(ctx, path, text, &known, fixture, &mut result.failures);
        touched += usize::from(result.failures.len() > before);
    }
    let hits = result.failures.len() - baseline;
    let fixture_note = if fixture.is_empty() {
        "no unknown-code fixture"
    } else {
        "the [unknown_code_fixture] code"
    };
    result.notes.push(format!(
        "code literals: {} checked in {}, {} known ({} stack local, {fixture_note}), {}",
        count(checked, "code-shaped literal"),
        count(scanned, "stack file"),
        count(known.len(), "stack, example or local code"),
        count(known.len() - global, "code"),
        count(hits, "hit")
    ));
    if touched > 0 {
        result.notes.push(format!(
            "code literal: {}",
            count(touched, "file with a hit")
        ));
    }
    (
        registry_hits + hits,
        format!(
            "{} in {} and {} in {}",
            count(registry_hits, "app registry-code hit"),
            count(files.len(), "stack file"),
            count(hits, "code-literal hit"),
            count(scanned, "stack file")
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoded_codes_and_declaration_order_survive_the_text_filter() {
        let toml = r#""c\u006fde" = "\u0042OOK""#;
        let tree = Document::parse(toml.to_owned()).unwrap();
        let mut ctx = Context::default();
        ctx.toml.insert("rule.toml", &tree);
        for (path, text) in [
            ("rule.toml", toml),
            ("rule.json", r#"{"c\u006fde":"\u0042OOK"}"#),
        ] {
            let mut failures = Vec::new();
            assert_eq!(
                literals(&ctx, path, text, &BTreeSet::new(), "", &mut failures),
                1
            );
            assert!(failures[0].contains("\"BOOK\" (code)"));
        }
        let text = r#""error.SEEN" "error.UNKNOWN" ERR_BAD code: "SEEN""#;
        let mut failures = Vec::new();
        assert_eq!(
            literals(&ctx, "demo.rs", text, &BTreeSet::new(), "", &mut failures),
            2
        );
        assert!(failures[0].contains("ERR_BAD"));
        assert!(failures[1].contains("error.UNKNOWN"));
    }
}
