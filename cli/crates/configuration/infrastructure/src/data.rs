//! Read both ordinary tables and inline tables without losing source order.
use crate::context::Context;
use configuration_domain::targets::{MANIFEST, REGISTRY};
use shared_serialization_infrastructure::toml_edit::Item;
use std::collections::BTreeSet;

pub(crate) trait Data {
    fn field(&self, name: &str) -> &Item;
    fn dig(&self, path: &str) -> &Item;
    fn entries(&self) -> Vec<(&str, &Item)>;
    fn list(&self) -> Option<Vec<&Item>>;
    fn strings(&self) -> Option<Vec<&str>>;
    fn repr(&self) -> String;
}

impl Data for Item {
    fn field(&self, name: &str) -> &Item {
        self.get(name).unwrap_or(&Item::None)
    }
    fn dig(&self, path: &str) -> &Item {
        path.split('.').fold(self, |v, n| v.field(n))
    }
    fn entries(&self) -> Vec<(&str, &Item)> {
        self.as_table_like()
            .map(|table| table.iter().collect())
            .unwrap_or_default()
    }
    fn list(&self) -> Option<Vec<&Item>> {
        if !self.is_array() && !self.is_array_of_tables() {
            return None;
        }
        Some((0..).map_while(|i: usize| self.get(i)).collect())
    }
    fn strings(&self) -> Option<Vec<&str>> {
        self.list()?
            .into_iter()
            .map(|item| item.as_str().filter(|s| !s.trim().is_empty()))
            .collect()
    }
    fn repr(&self) -> String {
        if let Some(s) = self.as_str() {
            return quote(s);
        }
        if let Some(b) = self.as_bool() {
            return if b { "True" } else { "False" }.into();
        }
        if let Some(list) = self.list() {
            return format!(
                "[{}]",
                list.iter().map(|v| v.repr()).collect::<Vec<_>>().join(", ")
            );
        }
        if self.is_table_like() {
            return format!(
                "{{{}}}",
                self.entries()
                    .iter()
                    .map(|(k, v)| format!("{}: {}", quote(k), v.repr()))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if self.is_none() {
            return "None".into();
        }
        self.to_string().trim().into()
    }
}

pub(crate) fn quote(s: &str) -> String {
    let delimiter = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(delimiter);
    for ch in s.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c == '\\' || c == delimiter => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(delimiter);
    out
}

pub(crate) fn doc<'a>(ctx: &Context<'a>, path: &str) -> &'a Item {
    ctx.toml.get(path).map_or(&Item::None, |d| d.as_item())
}
pub(crate) fn registry<'a>(ctx: &Context<'a>) -> &'a Item {
    doc(ctx, REGISTRY).field("targets")
}
pub(crate) fn active<'a>(ctx: &Context<'a>) -> Option<BTreeSet<&'a str>> {
    Some(
        doc(ctx, MANIFEST)
            .dig("targets.active")
            .strings()?
            .into_iter()
            .collect(),
    )
}

pub(crate) fn children<'a>(ctx: &Context<'a>, path: &str) -> BTreeSet<&'a str> {
    let prefix = format!("{path}/");
    ctx.dirs
        .iter()
        .filter_map(|s| s.strip_prefix(&prefix))
        .filter(|s| !s.contains('/') && !s.is_empty())
        .collect()
}

/// Array elements retain the enclosing key. A repeated value is identified
/// by its own source span, never by a search for its decoded content.
pub(crate) fn strings<'a>(item: &'a Item, key: &'a str, out: &mut Vec<(&'a str, &'a Item)>) {
    if item.is_str() {
        out.push((key, item));
    } else if let Some(list) = item.list() {
        for v in list {
            strings(v, key, out);
        }
    } else {
        for (k, v) in item.entries() {
            strings(v, k, out);
        }
    }
}

pub(crate) fn find<'a>(root: &'a Item, key: &str) -> Vec<(String, &'a Item)> {
    // Reuse one path buffer for the walk. Most nodes are scalars and almost
    // none have the requested key, so only materialize paths for actual hits.
    fn visit<'a>(item: &'a Item, key: &str, path: &mut String, hits: &mut Vec<(String, &'a Item)>) {
        use std::fmt::Write;
        let start = path.len();
        if let Some(table) = item.as_table_like() {
            for (name, value) in table.iter() {
                if name == key {
                    hits.push((format!("{path}{name}"), value));
                }
                if value.is_table_like() || value.is_array() || value.is_array_of_tables() {
                    path.push_str(name);
                    path.push('.');
                    visit(value, key, path, hits);
                    path.truncate(start);
                }
            }
        } else if item.is_array() || item.is_array_of_tables() {
            for (i, value) in (0..).map_while(|i: usize| item.get(i)).enumerate() {
                if value.is_table_like() || value.is_array() || value.is_array_of_tables() {
                    write!(path, "[{i}].").unwrap();
                    visit(value, key, path, hits);
                    path.truncate(start);
                }
            }
        }
    }
    let mut hits = Vec::new();
    visit(root, key, &mut String::new(), &mut hits);
    hits
}

pub(crate) fn resolve(path: &str, value: &str) -> Option<String> {
    let mut parts = Vec::new();
    let reference = if let Some(p) = value
        .strip_prefix(".hachi/")
        .or_else(|| value.strip_prefix(".code-generation-config/"))
    {
        p.strip_prefix("stack/").unwrap_or(p)
    } else {
        if value.starts_with('/') {
            return None;
        }
        parts.extend(path.split('/'));
        parts.pop();
        value
    };
    for part in reference.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

pub(crate) fn feature_scope_rows<'a>(
    data: &'a Item,
    result: &mut configuration_domain::report::Report,
) -> Vec<&'a Item> {
    use configuration_domain::targets::FEATURES;
    let features = data.field("features").list().unwrap_or_default();
    if features.is_empty() {
        result
            .failures
            .push(format!("{FEATURES}: no [[features]] id rows"));
    }
    let mut seen = BTreeSet::new();
    let mut valid = Vec::new();
    for (index, row) in features.into_iter().enumerate() {
        let label = format!("{FEATURES}: [[features]] row {}", index + 1);
        if let Some(id) = row.field("id").as_str().filter(|s| !s.trim().is_empty()) {
            if seen.insert(id) {
                valid.push(row);
            } else {
                result
                    .failures
                    .push(format!("{label}: duplicate feature id {}", quote(id)));
            }
        } else {
            result
                .failures
                .push(format!("{label}: id is not a non-empty string"));
        }
    }
    valid
}

/// The legacy inventory visits each directory's own files before descending
/// into its sorted subdirectories. An embedded example is added last.
pub(crate) fn walk<'a>(ctx: &Context<'a>) -> Vec<(&'a str, &'a str)> {
    let mut files: Vec<_> = ctx.citation_files.iter().map(|(&k, &v)| (k, v)).collect();
    files.sort_by_cached_key(|&(path, _)| {
        // A separator must sort before every character of a file name.
        // NUL cannot occur in a directory entry. Encoding separators this
        // way preserves component order without a vector of borrowed slices.
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        (ctx.app_files.contains(path), dir.replace('/', "\0"), name)
    });
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Document;

    #[test]
    fn walk_orders_directory_components_before_names_and_app_files_last() {
        let mut ctx = Context::default();
        let paths = [
            "z",
            "a/a",
            "a/z",
            "a/b/child",
            "a-/b/child",
            "a./x",
            "é/readme",
            "config/z",
            "config/nested/a",
        ];
        for path in paths.into_iter().rev() {
            ctx.citation_files.insert(path, path);
            if path.starts_with("config/") {
                ctx.app_files.insert(path);
            }
        }
        assert_eq!(walk(&ctx), paths.map(|path| (path, path)));
    }

    #[test]
    fn finding_keys_preserves_array_indices_and_sibling_paths() {
        let doc = Document::parse(
            r#"
            steps = [[1, { "c\u006fde" = "A" }], [{code = "B"}]]
            [[jobs]]
            code = "C"
            [[jobs]]
            next.code = "D"
        "#
            .to_owned(),
        )
        .unwrap();
        let hits = find(doc.as_item(), "code");
        let paths = hits
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str().unwrap()))
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                ("steps.[0].[1].code", "A"),
                ("steps.[1].[0].code", "B"),
                ("jobs.[0].code", "C"),
                ("jobs.[1].next.code", "D"),
            ]
        );
    }
}
