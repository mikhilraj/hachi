//! Query paging and compliance section selection.
use shared_kernel_domain::error::{HachiError, Result};
/// What narrows and pages a `hachi_list_rules` listing.
///
/// `category` is the folder/category substring filter `list_rules` has always applied; `query` is
/// a case-insensitive substring searched across every listed field and the rule file's raw TOML
/// text; `offset` and `limit` page the matching rules.
#[derive(Debug, Clone, Default)]
pub struct RuleListFilter<'a> {
    pub category: Option<&'a str>,
    pub query: Option<&'a str>,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

/// The longest `query` a listing searches for, measured before case folding.
const MAX_RULE_QUERY_BYTES: usize = 1024;

pub fn nonblank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

/// The validated search and paging part of a [`RuleListFilter`].
pub struct RulePageQuery {
    pub needle: Option<String>,
    pub offset: usize,
    pub limit: Option<usize>,
}

impl RulePageQuery {
    pub fn from_filter(filter: &RuleListFilter<'_>, case_fold: fn(&str) -> String) -> Result<Self> {
        let needle = nonblank(filter.query)
            .map(|query| {
                if query.len() > MAX_RULE_QUERY_BYTES {
                    return Err(HachiError::InvalidArgument(format!(
                        "query is longer than the {MAX_RULE_QUERY_BYTES}-byte search limit"
                    )));
                }
                Ok(case_fold(query))
            })
            .transpose()?;
        let offset = filter.offset.unwrap_or(0);
        if let Some(limit) = filter.limit
            && limit == 0
        {
            return Err(HachiError::InvalidArgument(
                "limit must be at least 1; omit it to return every matching rule".to_string(),
            ));
        }
        Ok(Self {
            needle,
            offset,
            limit: filter.limit,
        })
    }

    /// Whether `text`, matched case-insensitively, holds the query.
    pub fn matches(&self, text: &str, case_fold: fn(&str) -> String) -> bool {
        match &self.needle {
            Some(needle) => case_fold(text).contains(needle),
            None => true,
        }
    }
}

/// Skip indented code and fenced code, including the fence delimiters.
pub fn in_markdown_code(active: &mut Option<(u8, usize)>, line: &str) -> bool {
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    let line = &line[indent..];
    if indent >= 4 || line.starts_with('\t') {
        return true;
    }
    let Some(marker @ (b'`' | b'~')) = line.as_bytes().first().copied() else {
        return active.is_some();
    };
    let len = line.bytes().take_while(|&b| b == marker).count();
    if let Some((opener, minimum)) = *active {
        if marker == opener && len >= minimum && line[len..].trim().is_empty() {
            *active = None;
        }
        true
    } else if len >= 3 && (marker != b'`' || !line[len..].contains('`')) {
        *active = Some((marker, len));
        true
    } else {
        false
    }
}

/// Split markdown into sections at its headings, the text before the first heading included when
/// it holds anything but whitespace, and keep the sections matching `category` (in heading or
/// body) with their tables narrowed to the `query` rows when one is given.
///
/// Returns the narrowed text (none when no section matched) and how many sections matched.
pub fn narrow_markdown_sections(
    case_fold: fn(&str) -> String,
    content: &str,
    category: &str,
    query: Option<&str>,
) -> (Option<String>, usize) {
    struct Section<'a> {
        heading: Option<&'a str>,
        body: Vec<&'a str>,
    }
    let mut sections: Vec<Section<'_>> = Vec::new();
    let mut current = Section {
        heading: None,
        body: Vec::new(),
    };
    let mut fence = None;
    for line in content.lines() {
        if !in_markdown_code(&mut fence, line) && line.trim_start().starts_with('#') {
            sections.push(current);
            current = Section {
                heading: Some(line),
                body: Vec::new(),
            };
        } else {
            current.body.push(line);
        }
    }
    sections.push(current);

    let mut out = String::new();
    let mut matched = 0usize;
    for section in sections {
        let body = section.body.join("\n");
        let holds_category = section
            .heading
            .is_some_and(|heading| case_fold(heading).contains(category))
            || case_fold(&body).contains(category);
        // The text before the first heading is an introduction: it only matches by its body.
        if !holds_category {
            continue;
        }
        let Some(narrowed_body) = narrow_markdown_tables(case_fold, &body, query) else {
            continue;
        };
        matched += 1;
        if let Some(heading) = section.heading {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(heading);
            out.push('\n');
        }
        out.push_str(narrowed_body.trim_end_matches('\n'));
        out.push('\n');
    }
    let kept = !out.trim().is_empty();
    (kept.then_some(out.trim_end().to_string()), matched)
}

/// Keep the markdown table rows of `body` matching `query` (a case-folded substring), each with the
/// header and separator row of its table, and drop every other table row. `body` is returned
/// unchanged when no query is given, and `None` when a query is given and no row matches.
pub fn narrow_markdown_tables(
    case_fold: fn(&str) -> String,
    body: &str,
    query: Option<&str>,
) -> Option<String> {
    let Some(query) = query else {
        return Some(body.to_string());
    };
    /// The rows of the table being read: its header and separator when it has them, and its rows
    /// that matched.
    #[derive(Default)]
    struct Table<'a> {
        header: Option<&'a str>,
        separator: Option<&'a str>,
        rows: Vec<&'a str>,
    }
    impl Table<'_> {
        fn write(&self, out: &mut String) {
            if self.rows.is_empty() {
                return;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            for line in self.header.iter().chain(&self.separator).chain(&self.rows) {
                out.push_str(line);
                out.push('\n');
            }
        }
    }

    let mut out = String::new();
    let mut table = Table::default();
    let mut in_table = false;
    let mut fence = None;
    for line in body.lines() {
        if in_markdown_code(&mut fence, line) || !line.trim().starts_with('|') {
            table.write(&mut out);
            table = Table::default();
            in_table = false;
            continue;
        }
        if !in_table {
            in_table = true;
            table.header = Some(line);
            continue;
        }
        if table.separator.is_none() && is_markdown_separator_row(line.trim()) {
            table.separator = Some(line);
            continue;
        }
        if case_fold(line).contains(query) {
            table.rows.push(line);
        }
    }
    table.write(&mut out);
    (!out.trim().is_empty()).then_some(out)
}

/// Whether `row` (a `|`-led table line, trimmed) is the `|---|---|` separator under a header.
pub fn is_markdown_separator_row(row: &str) -> bool {
    row.starts_with('|')
        && row
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
        && row.contains('-')
}
