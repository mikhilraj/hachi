//! Expand the names produced by the stack's worked example generation rules.
use crate::input::{Input, dig, rows, strings};
use declarations_domain::{
    model::{Corpus, Names},
    rules::{MAPPINGS, Mapping, pascal, primitive, type_name},
};
use shared_serialization_infrastructure::toml_edit::{ImDocument, Item};
use shared_text_infrastructure::regex::Regex;
use std::sync::LazyLock;

fn maybe_pascal(value: &str) -> String {
    if value.contains('_') || !value.contains(char::is_uppercase) {
        pascal(value)
    } else {
        value.into()
    }
}

fn names(value: &Item, rule: &Mapping) -> Names {
    static CAMEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z][A-Za-z0-9]*\b").unwrap());
    static SCREEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z][A-Za-z0-9]*").unwrap());
    static AGGREGATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)\b([A-Z][A-Za-z0-9]*)\s*(?:\(|,|$|\band\b)").unwrap());
    let mut result = Names::new();
    if rule.pattern == "screen_types" {
        for row in rows(value) {
            if row.get("generated").and_then(Item::as_bool) == Some(false)
                || row.get("phase").and_then(Item::as_integer) == Some(2)
            {
                continue;
            }
            let suffixes = if rule.suffixes.is_empty() {
                &["Screen", "Route"]
            } else {
                rule.suffixes
            };
            for screen in strings(row.get("screens")).unwrap_or_default() {
                if let Some(name) = SCREEN.find(screen) {
                    result.extend(
                        suffixes
                            .iter()
                            .map(|suffix| format!("{}{suffix}", name.as_str())),
                    );
                }
            }
        }
    } else if let Some(table) = value.as_table_like()
        && rule.pattern != "names_or_files"
    {
        for (key, row) in table.iter() {
            match rule.pattern {
                "keys_and_values" => {
                    result.insert(maybe_pascal(key));
                    if let Some(s) = row.as_str() {
                        result.insert(maybe_pascal(s));
                    }
                }
                "keys" | "keys_and_facades" => {
                    result.insert(key.into());
                    if rule.pattern == "keys_and_facades"
                        && let Some(s) = row.get("facade").and_then(Item::as_str)
                    {
                        result.insert(s.into());
                    }
                }
                "row_fields" => {
                    for &field in rule.fields {
                        if let Some(s) = row.get(field).and_then(Item::as_str) {
                            result.extend(CAMEL.find_iter(s).map(|m| m.as_str().to_owned()));
                        }
                    }
                }
                _ => {}
            }
        }
    } else {
        let value = if rule.pattern == "names_or_files" {
            value.get("files").unwrap_or(value)
        } else {
            value
        };
        for mut text in strings(Some(value)).unwrap_or_else(|| value.as_str().into_iter().collect())
        {
            match rule.pattern {
                "names" => {
                    result.insert(text.into());
                }
                "names_or_camel" if value.is_array() => {
                    result.insert(text.into());
                }
                "names_or_files" | "file_stems" => {
                    if rule.pattern == "file_stems"
                        || [".swift", ".rs", ".ts", ".kt"]
                            .iter()
                            .any(|s| text.ends_with(s))
                    {
                        let stem = text.rsplit('/').next().unwrap_or(text);
                        result.insert(pascal(stem.rsplit_once('.').map_or(stem, |(base, _)| base)));
                    } else {
                        result.insert(text.into());
                    }
                }
                "aggregate_tokens" => {
                    result.extend(AGGREGATE.captures_iter(text).map(|c| c[1].to_owned()))
                }
                key => {
                    if key == "category_lines" {
                        if text.contains('{') {
                            continue;
                        }
                        text = text.split_once(':').map_or(text, |(_, names)| names);
                    }
                    result.extend(
                        CAMEL
                            .find_iter(text)
                            .map(|m| m.as_str())
                            .filter(|&name| match key {
                                "record_tokens" => {
                                    name != "Record"
                                        && (name.ends_with("Record")
                                            || rule.extra_names.contains(&name))
                                }
                                "event_tokens" => name != "Event" && name.ends_with("Event"),
                                "names_or_camel" | "category_lines" | "camel" => true,
                                _ => false,
                            })
                            .map(String::from),
                    );
                }
            }
        }
    }
    result
}

pub(super) fn sources(input: &Input<'_>, corpus: &mut Corpus) {
    for rule in MAPPINGS {
        let file = format!("examples/library/{}", rule.file);
        let parsed;
        let doc = if let Some(doc) = input.toml.get(file.as_str()) {
            *doc
        } else if let Some(data) = input
            .files
            .get(file.as_str())
            .and_then(|s| ImDocument::parse((*s).to_owned()).ok())
        {
            parsed = data;
            &parsed
        } else {
            continue;
        };
        for &table in rule.tables {
            let Some(value) = dig(doc.as_item(), table) else {
                continue;
            };
            let detail = format!("stack/{file}#{table} (rule {})", rule.rule);
            let generated = names(value, rule);
            for (target, langs) in &corpus.languages {
                if !rule.targets.is_empty() && !rule.targets.contains(&target.as_str()) {
                    continue;
                }
                for &lang in langs.iter().filter(|lang| rule.languages.contains(lang)) {
                    let sources = corpus
                        .data
                        .entry(target.clone())
                        .or_default()
                        .entry(lang)
                        .or_default();
                    for name in &generated {
                        if type_name(name, lang) && !primitive(lang, name) {
                            sources
                                .entry(name.clone())
                                .or_insert_with(|| detail.clone());
                        }
                    }
                }
            }
        }
    }
}
