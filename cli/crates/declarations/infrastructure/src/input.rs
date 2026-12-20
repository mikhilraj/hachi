use std::collections::BTreeMap;
use std::sync::LazyLock;

use shared_serialization_infrastructure::toml_edit::{ImDocument, Item, TableLike};
use shared_text_infrastructure::regex::Regex;

use declarations_domain::model::{Corpus, Finding, Language, Report, Sources};
use declarations_domain::rules::{LANGS, pascal};

use crate::{data, snippets};

use declarations_domain::lexer::IdentifierRules;
use shared_syntax_infrastructure::unicode_ident;
pub(super) const IDENTIFIERS: IdentifierRules = IdentifierRules {
    start: unicode_ident::is_xid_start,
    continuation: unicode_ident::is_xid_continue,
};

const REGISTRY: &str = "_cross_target/folder-structures/repo.toml";
const ALLOW: &str = "scripts/declarations_allow.toml";
const RULES: &str = "_cross_target/design-rules/";
const CONTRACTS: &str = "_cross_target/folder-structures/contracts/";
const EXPORTS: &str = "rust-sdk/design-rules/presentation/exports.toml";
const INVENTORY: &str = "examples/library/product/contracts/contract-inventory.toml";

/// Source and parsed documents from the same stack snapshot. Paths use forward slashes.
pub struct Input<'a> {
    pub files: BTreeMap<&'a str, &'a str>,
    pub toml: BTreeMap<&'a str, &'a ImDocument<String>>,
    pub targets: &'a [String],
}

pub(super) fn strings(item: Option<&Item>) -> Option<Vec<&str>> {
    item?.as_array()?.iter().map(|v| v.as_str()).collect()
}

pub(super) fn dig<'a>(root: &'a Item, path: &str) -> Option<&'a Item> {
    path.split('.').try_fold(root, |value, key| value.get(key))
}

pub(super) fn rows(item: &Item) -> Vec<&dyn TableLike> {
    if let Some(rows) = item.as_array_of_tables() {
        rows.iter().map(|row| row as &dyn TableLike).collect()
    } else if let Some(rows) = item.as_array() {
        rows.iter()
            .filter_map(|row| row.as_inline_table().map(|value| value as &dyn TableLike))
            .collect()
    } else {
        Vec::new()
    }
}

fn registry(input: &Input<'_>, corpus: &mut Corpus) {
    if let Some(targets) = input
        .toml
        .get(REGISTRY)
        .and_then(|doc| doc.get("targets"))
        .and_then(Item::as_table_like)
    {
        for (name, row) in targets.iter() {
            if row.get("status").and_then(Item::as_str) != Some("active") {
                continue;
            }
            let languages = strings(row.get("languages"))
                .unwrap_or_default()
                .into_iter()
                .filter_map(|value| LANGS.iter().find(|&&lang| lang == value).copied())
                .collect();
            corpus.languages.insert(name.to_owned(), languages);
        }
    } else {
        for name in input.targets {
            corpus.languages.insert(name.to_owned(), Vec::new());
        }
    }
    for (path, doc) in &input.toml {
        if !path.starts_with(RULES) {
            continue;
        }
        if let Some(table) =
            dig(doc.as_item(), "dependency_flow.edges").and_then(Item::as_table_like)
        {
            for (target, values) in table.iter() {
                if let Some(list) = values.as_array() {
                    corpus.edges.insert(
                        target.to_owned(),
                        list.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect(),
                    );
                }
            }
        }
        if let Some(bound) = strings(dig(doc.as_item(), "metadata.binds")) {
            corpus.binds.insert(
                (*path).into(),
                bound
                    .into_iter()
                    .filter(|t| *t != "_cross_target")
                    .map(String::from)
                    .collect(),
            );
        }
    }
}

fn allow_list(input: &Input<'_>, corpus: &mut Corpus) {
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)?$").unwrap()
    });
    let mut invalid = |reason: String| {
        corpus.errors.push(Finding::input(
            "",
            ALLOW,
            "allow-list",
            format!("{ALLOW}: {reason}"),
        ))
    };
    let Some(doc) = input.toml.get(ALLOW) else {
        invalid(
            if input.files.contains_key(ALLOW) {
                "does not parse as TOML"
            } else {
                "missing; every platform name a target may use must be listed in one of its groups"
            }
            .to_owned(),
        );
        return;
    };
    let mut raw = BTreeMap::<(&str, &str), Sources>::new();
    for section in ["language", "target"] {
        let Some(owners) = doc.get(section) else {
            continue;
        };
        let Some(owners) = owners.as_table_like() else {
            invalid(format!("[{section}] must be a table of source groups"));
            continue;
        };
        for (owner, sources) in owners.iter() {
            if (section == "language" && !LANGS.contains(&owner))
                || (section == "target" && !input.targets.iter().any(|t| t == owner))
            {
                invalid(format!("unknown {section} {owner}"));
                continue;
            }
            let Some(sources) = sources.as_table_like() else {
                invalid(format!(
                    "[{section}.{owner}] must be a table of source groups"
                ));
                continue;
            };
            for (source, group) in sources.iter() {
                let label = format!("{section}.{owner}.{source}");
                let Some(group) = group.as_table_like() else {
                    invalid(format!("[{label}] must be a table with reason and names"));
                    continue;
                };
                if group
                    .get("reason")
                    .and_then(Item::as_str)
                    .is_none_or(|s| s.trim().is_empty())
                {
                    invalid(format!("[{label}] needs a one-line reason"));
                }
                let Some(names) = strings(group.get("names")) else {
                    invalid(format!("[{label}] names must be an array of strings"));
                    continue;
                };
                if section == "language" {
                    corpus.stats.language_groups += 1;
                } else {
                    corpus.stats.target_groups += 1;
                }
                corpus.stats.group_names += names.len();
                let sources = raw.entry((section, owner)).or_default();
                for name in names {
                    if !NAME.is_match(name) {
                        invalid(format!("[{label}] '{name}' is not a platform type name"));
                    }
                    sources.entry(name.into()).or_insert_with(|| label.clone());
                }
            }
        }
    }
    for target in input.targets {
        let group = corpus.allow.entry(target.clone()).or_default();
        for name in ["Swift", "Self"] {
            group.insert(name.to_owned(), "always".into());
        }
        for lang in corpus.languages.get(target).into_iter().flatten() {
            if let Some(names) = raw.get(&("language", *lang)) {
                group.extend(names.clone());
            }
        }
        if let Some(names) = raw.get(&("target", target.as_str())) {
            group.extend(names.clone());
        }
    }
}

fn structured(path: &str, doc: &Item, corpus: &mut Corpus) {
    let members = corpus.structured.entry(path.into()).or_default();
    if let Some(properties) = doc.get("properties").and_then(Item::as_table_like) {
        members.extend(
            properties
                .iter()
                .filter(|(k, _)| !k.starts_with('_') && !k.starts_with("notes"))
                .map(|(name, _)| (name.to_owned(), "property")),
        );
    }
    if let Some(methods) = dig(doc, "methods.common") {
        for row in rows(methods) {
            if let Some(name) = row.get("name").and_then(Item::as_str)
                && name.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
                && name.chars().all(|c| c.is_alphanumeric() || c == '_')
            {
                members.insert((name.into(), "method"));
            }
        }
    }
}

fn extract(
    path: &str,
    source: &str,
    target: &str,
    languages: &[Language],
    doc: Option<&ImDocument<String>>,
    corpus: &mut Corpus,
) {
    let parsed;
    let doc = if let Some(doc) = doc {
        doc
    } else {
        match ImDocument::parse(source.to_owned()) {
            Ok(value) => {
                parsed = value;
                &parsed
            }
            Err(err) => {
                corpus.errors.push(Finding::input(
                    target,
                    path,
                    "scan-error",
                    format!("{path}: cannot read or decode: {}", err.message()),
                ));
                return;
            }
        }
    };
    structured(path, doc.as_item(), corpus);
    snippets::extract(path, source, target, languages, doc.as_item(), corpus);
}

/// Resolve declarations in the stack and its worked example, independent of the consumer.
pub fn scan(input: &Input<'_>, show_accepted: bool) -> Report {
    prepare(input).check(show_accepted)
}

/// The extracted snippets and declaration sources own all their data. Callers
/// can release the stack inventory and TOML trees before semantic analysis.
pub struct Prepared(Corpus);

impl Prepared {
    pub fn check(self, show_accepted: bool) -> Report {
        let Self(mut corpus) = self;
        crate::python::parse(&mut corpus);
        declarations_application::check(corpus, show_accepted, IDENTIFIERS)
    }
}

pub fn prepare(input: &Input<'_>) -> Prepared {
    static CONTRACT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b[A-Z][A-Za-z0-9]{2,}\b").unwrap());
    let mut corpus = Corpus {
        targets: input.targets.to_owned(),
        ..Corpus::default()
    };
    registry(input, &mut corpus);
    allow_list(input, &mut corpus);
    data::sources(input, &mut corpus);
    if let Some(exports) = input.toml.get(EXPORTS)
        && let Some(returns) = exports.get("returns").and_then(Item::as_table_like)
    {
        for (method, _) in returns.iter() {
            let mut name = pascal(method);
            if let Some(initial) = name.get_mut(0..1) {
                initial.make_ascii_lowercase();
            }
            corpus.operations.insert(name);
        }
    }
    for (&path, &source) in &input.files {
        if !path.ends_with(".toml") {
            continue;
        }
        if path.starts_with(CONTRACTS) {
            for name in CONTRACT.find_iter(source) {
                corpus
                    .contract
                    .entry(name.as_str().into())
                    .or_insert_with(|| path.to_owned());
            }
        }
        if path == INVENTORY {
            extract(
                path,
                source,
                "",
                &["rust"],
                input.toml.get(path).copied(),
                &mut corpus,
            );
            continue;
        }
        let Some((target, rel)) = path.split_once('/') else {
            continue;
        };
        if !rel.starts_with("code-structures/") && !rel.starts_with("design-rules/") {
            continue;
        }
        let Some(mut languages) = corpus.languages.get(target).cloned() else {
            continue;
        };
        if languages.is_empty() {
            languages.push("rust");
        }
        extract(
            path,
            source,
            target,
            &languages,
            input.toml.get(path).copied(),
            &mut corpus,
        );
    }
    Prepared(corpus)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn structured_properties_and_metadata_are_not_methods() {
        let doc=ImDocument::parse("[metadata]\nname='unrelated'\n[properties.size]\nname='size'\n[[methods.common]]\nname='read'".to_owned()).unwrap();
        let mut corpus = Corpus::default();
        structured("reader.toml", doc.as_item(), &mut corpus);
        assert_eq!(
            corpus.structured["reader.toml"],
            [("size".into(), "property"), ("read".into(), "method")].into()
        );
    }
}
