use crate::{
    context::Context,
    product::{DECISIONS_FILES, ledger_rows},
};
use configuration_domain::targets::{ARBITER, BLUEPRINT, BUILTIN};
use shared_text_infrastructure::regex::{Regex, escape};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

static DECISIONS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\| D(\d+) \|").unwrap());
static SECTIONS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^#{2,6}\s+(\d+(?:\.\d+)*)\.?\s").unwrap());
static LEDGER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[LSP]-\d+").unwrap());
static DECISION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"D(\d+)").unwrap());
static SECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x{A7}\s?(\d+(?:\.\d+)*)").unwrap());

fn word(c: char) -> bool {
    c == '-' || c == '_' || c.is_alphanumeric()
}

fn named(text: &str, name: &str, scope: bool) -> bool {
    text.match_indices(name).any(|(start, _)| {
        let prev = text[..start].chars().next_back();
        let tail = &text[start + name.len()..];
        !prev.is_some_and(|c| word(c) || scope && c == '.')
            && !tail.starts_with(word)
            && !(scope
                && tail
                    .strip_prefix('.')
                    .is_some_and(|s| s.starts_with(|c: char| c == '_' || c.is_alphanumeric())))
    })
}

pub(super) struct Known<'a> {
    rows: BTreeMap<String, &'a str>,
    decisions: BTreeSet<String>,
    sections: BTreeSet<String>,
    sibling: Option<Regex>,
}

impl<'a> Known<'a> {
    pub fn new(ctx: &Context<'a>, ids: &[&str], fail: &mut Vec<String>) -> Self {
        let mut rows = BTreeMap::new();
        for ledger in DECISIONS_FILES {
            for (id, entries) in ledger_rows(ctx, ledger).unwrap_or_default() {
                if let Some(&(_, line)) = entries.last() {
                    rows.insert(id, line);
                }
            }
        }
        let text = ctx.files.get(BLUEPRINT).copied().unwrap_or("");
        let keys = |re: &Regex| re.captures_iter(text).map(|c| c[1].to_owned()).collect();
        let mut siblings: Vec<_> = ids.iter().copied().filter(|&id| id != ARBITER).collect();
        if siblings.is_empty() {
            siblings.extend_from_slice(&BUILTIN[1..]);
        }
        let names = siblings
            .iter()
            .map(|s| escape(s))
            .collect::<Vec<_>>()
            .join("|");
        let sibling = Regex::new(&format!(
            r"(?:{names})(?:\.md)?\s+(?:\x{{A7}}\s?[\w.]*\w|D\d+)"
        ))
        .map_err(|error| fail.push(format!("cannot compile sibling target citations: {error}")))
        .ok();
        Self {
            rows,
            decisions: keys(&DECISIONS),
            sections: keys(&SECTIONS),
            sibling,
        }
    }

    pub fn validate(
        &self,
        fail: &mut Vec<String>,
        label: &str,
        target: &str,
        reason: &str,
        critical: Option<&str>,
    ) {
        let prefix = format!("{label}: the reason for excluding {target}");
        let mut text = String::new();
        let mut at = 0;
        if let Some(sibling) = &self.sibling {
            for m in sibling.find_iter(reason) {
                if !reason[..m.start()].chars().next_back().is_some_and(word) {
                    text.push_str(&reason[at..m.start()]);
                    at = m.end();
                }
            }
        }
        text.push_str(&reason[at..]);
        let starts = |i| {
            !text.as_bytes()[..i]
                .last()
                .is_some_and(u8::is_ascii_alphanumeric)
        };
        let mut cited = false;
        let mut suitable = false;
        for m in LEDGER.find_iter(&text).filter(|m| starts(m.start())) {
            cited = true;
            let id = m.as_str();
            if let Some(&row) = self.rows.get(id) {
                suitable |= critical
                    .is_some_and(|scope| named(row, target, false) && named(row, scope, true));
            } else {
                fail.push(format!(
                    "{prefix} cites {id}, which {} does not hold",
                    DECISIONS_FILES.join(", ")
                ));
            }
        }
        for m in DECISION
            .captures_iter(&text)
            .filter(|m| starts(m.get(0).unwrap().start()))
        {
            cited = true;
            if !self.decisions.contains(&m[1]) {
                fail.push(format!(
                    "{prefix} cites D{}, which {BLUEPRINT} does not hold",
                    &m[1]
                ));
            }
        }
        for m in SECTION.captures_iter(&text) {
            cited = true;
            if !self.sections.contains(&m[1]) {
                fail.push(format!(
                    "{prefix} cites section {}, which {BLUEPRINT} does not have",
                    &m[1]
                ));
            }
        }
        if !cited {
            fail.push(format!("{prefix} cites no D#, L-n, S-n, P-n or section"));
        }
        if let Some(scope) = critical
            && !suitable
        {
            fail.push(format!("{label}: excluding {target} from a safety-critical scope needs a ledger row that names {target} and the scope ({scope}; _cross_target.md section 7.2.1)"));
        }
    }
}
