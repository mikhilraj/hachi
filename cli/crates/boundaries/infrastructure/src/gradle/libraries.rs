//! Static Gradle library evidence. Resolve literal Maven coordinates and
//! catalog accessors without evaluating the repository's build logic.
use super::{
    CATALOG, declarations,
    lexer::{Kind, Tokens},
};
use boundaries_domain::{
    Finding,
    android::{config, libraries::Library},
};
use shared_serialization_infrastructure::toml_edit::{ImDocument, Item};
use std::collections::BTreeMap;

type Catalog<'a> = BTreeMap<String, Vec<Library<'a>>>;

fn line(source: &str, offset: usize) -> usize {
    source.as_bytes()[..offset]
        .iter()
        .filter(|&&c| c == b'\n')
        .count()
        + 1
}

pub(super) fn parse<'a>(
    source: &'a str,
    out: &mut Vec<(&str, Finding)>,
) -> Option<ImDocument<&'a str>> {
    match ImDocument::parse(source) {
        Ok(doc) => Some(doc),
        Err(error) => {
            out.push((
                CATALOG,
                Finding {
                    line: error.span().map_or(1, |s| line(source, s.start)),
                    message: format!("cannot parse Gradle version catalog: {}", error.message()),
                },
            ));
            None
        }
    }
}

fn coordinate(text: &str) -> Option<Library<'_>> {
    let mut parts = text.split(':');
    let group = parts.next()?;
    let artifact = parts.next()?.split('@').next()?;
    if [group, artifact]
        .iter()
        .any(|s| s.is_empty() || s.contains(['$', '\\', '/']) || s.contains(char::is_whitespace))
    {
        return None;
    }
    Some(Library { group, artifact })
}

fn library(row: &Item) -> Option<Library<'_>> {
    if let Some(text) = row.as_str().or_else(|| row.get("module")?.as_str()) {
        return coordinate(text);
    }
    Some(Library {
        group: row.get("group")?.as_str()?,
        artifact: row.get("name")?.as_str()?,
    })
}

fn accessor(key: &str) -> String {
    key.replace(['-', '_'], ".")
}

pub(super) fn catalog<'a>(
    doc: &'a ImDocument<&str>,
    out: &mut Vec<(&str, Finding)>,
) -> Catalog<'a> {
    let mut result = Catalog::new();
    let Some(libs) = doc.get("libraries").and_then(Item::as_table_like) else {
        return result;
    };
    for (key, row) in libs.iter() {
        let Some(lib) = library(row) else { continue };
        if lib.network_client() {
            // The shared catalog itself is bound by L-07, including unused
            // entries. Report the declaration once, regardless of aliases.
            out.push((
                CATALOG,
                Finding {
                    line: row.span().map_or(1, |s| line(doc.raw(), s.start)),
                    message: format!(
                        "Android clients must use the SDK transport, not {}:{} (L-07)",
                        lib.group, lib.artifact
                    ),
                },
            ));
        } else {
            result.insert(accessor(key), vec![lib]);
        }
    }
    if let Some(bundles) = doc.get("bundles").and_then(Item::as_table_like) {
        for (key, value) in bundles.iter() {
            let Some(keys) = value.as_array() else {
                continue;
            };
            let members = keys
                .iter()
                .filter_map(|v| result.get(&accessor(v.as_str()?))?.first().copied())
                .collect();
            result.insert(format!("bundles.{}", accessor(key)), members);
        }
    }
    result
}

/// A complete argument of the configuration or add(...) call. Do not
/// attribute the arguments of an arbitrary nested function to its caller.
fn declaration<'a>(t: &Tokens<'a>, mut start: usize, mut end: usize) -> Option<&'a str> {
    let (cfg, constraint) = declarations::scope(t, start);
    if constraint || !config::configuration(cfg) {
        return None;
    }
    while let Some(open) = t.parent(start).filter(|&p| t.word(p) == "(") {
        let head = t.text(open.checked_sub(1)?);
        if head == cfg || head == "add" {
            let first = if head == "add" { open + 3 } else { open + 1 };
            return (start == first && matches!(t.word(end), ")" | ",")).then_some(cfg);
        }
        if open + 1 != start || t.pair(open) != Some(end) || !matches!(head, "(" | ",") {
            return None;
        }
        start = open;
        end += 1;
    }
    // Groovy permits parenthesis-free dependency declarations.
    (!t.kotlin
        && t.text(start.checked_sub(1)?) == cfg
        && (matches!(t.word(end), "" | ";" | "}" | "{") || t.newline(end)))
    .then_some(cfg)
}

pub(super) fn check(
    t: &Tokens<'_>,
    project: &str,
    catalog: &Catalog<'_>,
    report: &mut impl FnMut(usize, String),
) {
    for (i, token) in t.items.iter().enumerate() {
        let mut end = i + 1;
        let literal;
        let libraries: &[Library<'_>] = if let Some(lib) = t.literal(i).and_then(coordinate) {
            literal = lib;
            std::slice::from_ref(&literal)
        } else if !catalog.is_empty() && t.word(i) == "libs" {
            let mut alias = String::new();
            while t.word(end) == "." && t.items.get(end + 1).is_some_and(|x| x.kind == Kind::Word) {
                if !alias.is_empty() {
                    alias.push('.');
                }
                alias.push_str(t.text(end + 1));
                end += 2;
            }
            let Some(libs) = catalog.get(&alias) else {
                continue;
            };
            libs
        } else {
            continue;
        };
        let Some(cfg) = declaration(t, i, end) else {
            continue;
        };
        for lib in libraries {
            if let Some(reason) = lib.problem(project, cfg) {
                report(
                    token.line,
                    format!(
                        "{project} declares {}:{} via {cfg}: {reason}",
                        lib.group, lib.artifact
                    ),
                );
            }
        }
    }
}
