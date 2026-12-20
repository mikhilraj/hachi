//! Literal product identities in reusable text. Build the search matcher
//! once and derive table exemptions from parsed header positions.
use super::{Context, Data, Report, data, doc, provider_words};
use configuration_application::targets::count;
use shared_architecture_domain::identity::host;
use shared_serialization_infrastructure::toml_edit::{Item, Table};
use shared_text_infrastructure::regex::{Regex, escape};
use std::collections::BTreeMap;

const PROJECT: &str = "config/project.toml";
const PROVIDERS: &str = "product/contracts/providers.toml";
type Labels = BTreeMap<String, String>;

fn usable(item: &Item) -> Option<&str> {
    item.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.to_ascii_lowercase().contains("[fill]"))
}

fn identity(project: &Item, labels: &mut Labels, report: &mut Report) {
    if !project.is_table_like() {
        report.failures.push(format!(
            "{PROJECT}: no [project] table to read the identity from"
        ));
        return;
    }
    let mut add = |word: &str, field: &str| {
        labels
            .entry(word.to_lowercase())
            .or_insert_with(|| format!("{PROJECT} {field}"));
    };
    for key in ["name", "display_name", "env_prefix", "c_prefix"] {
        if let Some(word) = usable(project.field(key)) {
            add(word, key)
        }
    }
    if let Some(name) = usable(project.field("kotlin_base_package")) {
        let parts = name.split('.').collect::<Vec<_>>();
        if parts.len() >= 3
            && project
                .field("name")
                .as_str()
                .is_some_and(|n| parts.last().unwrap().eq_ignore_ascii_case(n))
        {
            let org = parts[1];
            if !matches!(
                org.to_ascii_lowercase().as_str(),
                "" | "example" | "company" | "app" | "apps" | "android" | "mobile"
            ) {
                add(org, "kotlin_base_package (organisation)");
            }
        }
        add(name, "kotlin_base_package");
    }
    for key in ["base_url_production", "base_url_staging"] {
        if let Some(value) = usable(project.field(key)) {
            let address = value
                .split_once("://")
                .map_or(value, |(_, rest)| rest)
                .split(['/', '?', '#'])
                .next()
                .unwrap_or_default();
            let name = host(value);
            if address.contains(['[', ']']) && name.parse::<std::net::Ipv6Addr>().is_err() {
                report
                    .failures
                    .push(format!("{PROJECT}: [project] {key} is not a valid URL"));
            } else if !name.is_empty() {
                add(name, &format!("{key} host"))
            }
        }
    }
}

fn forbidden(naming: &Item, labels: &mut Labels, report: &mut Report) {
    if naming.is_none() {
        return;
    }
    if !naming.is_table_like() {
        report
            .failures
            .push(format!("{PROJECT}: [naming] is not a table"));
        return;
    }
    let Some(list) = naming.get("forbidden_names") else {
        return;
    };
    let Some(values) = list.list() else {
        report.failures.push(format!(
            "{PROJECT}: [naming] forbidden_names is not a list of names"
        ));
        return;
    };
    for (index, value) in values.iter().enumerate() {
        if value.as_str().is_none_or(|s| s.trim().is_empty()) {
            report.failures.push(format!(
                "{PROJECT}: [naming] forbidden_names entry {} is not a non-empty string",
                index + 1
            ));
        } else if let Some(s) = usable(value) {
            labels
                .entry(s.to_lowercase())
                .or_insert_with(|| "forbidden name".into());
        }
    }
}

fn headers(table: &Table, exempt: bool, map: &mut BTreeMap<usize, bool>) {
    if !table.is_implicit()
        && !table.is_dotted()
        && let Some(span) = table.span()
    {
        map.insert(span.start, exempt);
    }
    for (_, child) in table.iter() {
        if let Some(table) = child.as_table() {
            headers(table, exempt, map)
        }
        if let Some(array) = child.as_array_of_tables() {
            for row in array {
                headers(row, exempt, map);
            }
        }
    }
}

fn exemptions(ctx: &Context<'_>, path: &str) -> BTreeMap<usize, bool> {
    let mut map = BTreeMap::new();
    let exempt = match path {
        "_cross_target/design-rules/contracts/model-opacity.toml" => "grep_patterns",
        "_cross_target/design-rules/naming/project-identity.toml" => "enforcement",
        _ => return map,
    };
    if let Some(doc) = ctx.toml.get(path) {
        for (key, child) in doc.iter() {
            if let Some(table) = child.as_table() {
                headers(table, key == exempt, &mut map)
            }
            if let Some(array) = child.as_array_of_tables() {
                for row in array {
                    headers(row, key == exempt, &mut map);
                }
            }
        }
    }
    map
}

pub fn literal_names(ctx: &Context<'_>) -> Report {
    let mut report = Report::new("literal-names");
    let mut labels = Labels::new();
    let project = doc(ctx, PROJECT);
    identity(project.field("project"), &mut labels, &mut report);
    forbidden(project.field("naming"), &mut labels, &mut report);
    let (providers, source, filled) = provider_words(ctx, &mut report);
    if providers.is_empty() {
        if filled {
            report.notes.push(format!("{PROVIDERS}: provider word list is still a [fill] placeholder; --todo lists the line"));
        } else {
            report.failures.push(format!(
                "cannot read the provider word list from {PROVIDERS} [grep_patterns] provider_words"
            ));
        }
    }
    for word in &providers {
        labels
            .entry(word.to_lowercase())
            .or_insert_with(|| "provider word".into());
    }
    if labels.is_empty() {
        report.summary = "nothing to look for".into();
        return report;
    }
    let mut words = labels.keys().collect::<Vec<_>>();
    words.sort_by_key(|name| std::cmp::Reverse(name.len()));
    let alternatives = words
        .into_iter()
        .map(|word| escape(word))
        .collect::<Vec<_>>()
        .join("|");
    // Consume the left delimiter, but restart at the end of the word so
    // a shared delimiter can also introduce the next match.
    let Ok(pattern) = Regex::new(&format!(
        r"(?:^|[^a-zA-Z0-9])((?i:{alternatives}))(?:$|[^a-z0-9])"
    )) else {
        report
            .failures
            .push("literal word list exceeds the matcher limit".into());
        report.summary = "the word lists could not be read in full".into();
        return report;
    };
    // A delimiter-free search can skip files without any candidate. Keep
    // the original delimiter and capture rules for all matching lines.
    let candidates = Regex::new(&format!(r"(?i:{alternatives})")).ok();
    let mut hits = Vec::new();
    let mut scanned = 0;
    for (path, text) in data::walk(ctx) {
        if ctx.cached_pin && !ctx.app_files.contains(path) && !ctx.extra_app_files.contains(path) {
            continue;
        }
        if matches!(
            path.split('/').next().unwrap_or(""),
            "config"
                | "product"
                | "_blueprints"
                | "scripts"
                | "cli"
                | "skills"
                | "hachi.toml"
                | "contracts.toml"
        ) {
            continue;
        }
        if ctx.lossy.contains(path) {
            report.failures.push(format!(
                "{path}: cannot read as UTF-8 text for literal-name checking"
            ));
            continue;
        }
        scanned += 1;
        if !candidates.as_ref().unwrap_or(&pattern).is_match(text) {
            continue;
        }
        let exempt = exemptions(ctx, path);
        let mut offset = 0;
        for (index, line) in text.split('\n').enumerate() {
            let end = offset + line.len();
            offset = end + 1;
            if exempt
                .range(..=end)
                .next_back()
                .is_some_and(|(_, skip)| *skip)
            {
                continue;
            }
            let mut start = 0;
            while let Some(capture) = pattern.captures_at(line, start) {
                let word = capture.get(1).unwrap();
                start = word.end();
                let label = labels
                    .get(&word.as_str().to_lowercase())
                    .map_or("name", String::as_str);
                let excerpt = line.trim().chars().take(120).collect::<String>();
                hits.push(format!(
                    "{path}:{}: \"{}\" ({label}) in: {excerpt}",
                    index + 1,
                    word.as_str()
                ));
            }
        }
    }
    let counters = [
        (
            "identity word",
            labels.values().filter(|l| l.starts_with("config/")).count(),
        ),
        (
            "forbidden name",
            labels.values().filter(|l| *l == "forbidden name").count(),
        ),
        (
            "provider word",
            labels.values().filter(|l| *l == "provider word").count(),
        ),
    ]
    .map(|(label, n)| count(n, label));
    let scope = format!(
        "{} scanned for {}, {} and {}",
        count(scanned, "file"),
        counters[0],
        counters[1],
        counters[2]
    );
    if ctx.cached_pin {
        report
            .notes
            .push("external cached stack skipped (validated at stack release)".into());
    }
    report.notes.push(format!(
        "provider words from {source}: {}",
        providers.join(", ")
    ));
    report.summary = if !hits.is_empty() {
        format!("{} found ({scope})", count(hits.len(), "literal name"))
    } else if !report.passed() {
        format!("the word lists could not be read in full ({scope})")
    } else {
        scope
    };
    report.failures.extend(hits);
    report
}
