//! Bind each decision citation to a single confirmation. A link label is
//! visible text, but a URL, reference destination or title cannot be evidence.
use super::{citation_at, citations};
use std::{collections::BTreeSet, ops::Range};

fn next(text: &str, pos: &mut usize) -> Option<char> {
    let c = text[*pos..].chars().next()?;
    *pos += c.len_utf8();
    Some(c)
}

fn destination(line: &str, start: usize) -> Option<usize> {
    let mut pos = start;
    let opener = next(line, &mut pos)?;
    let closer = if opener == '(' { ')' } else { ']' };
    let mut nested = 1;
    let mut quote = None;
    let mut first = true;
    let mut previous = opener;
    while let Some(c) = next(line, &mut pos) {
        if c == '\\' {
            next(line, &mut pos);
        } else if let Some(end) = quote {
            if end == c {
                quote = None;
            }
        } else if opener == '(' && nested == 1 && first && c == '<' {
            quote = Some('>');
        } else if opener == '('
            && nested == 1
            && matches!(c, '\'' | '"')
            && previous.is_whitespace()
        {
            quote = Some(c);
        } else if opener == '('
            && !first
            && c.is_whitespace()
            && !line[pos..].trim_start().starts_with(['\'', '"', ')', '('])
        {
            return None;
        } else if c == opener {
            nested += 1;
        } else if c == closer {
            nested -= 1;
            if nested == 0 {
                return Some(pos);
            }
        }
        previous = c;
        first &= c.is_whitespace();
    }
    None
}

pub fn visible(line: &str, marker_starts: &[usize]) -> String {
    let mut out = String::new();
    let (mut start, mut pos, mut brackets) = (0, 0, 0);
    while let Some(c) = next(line, &mut pos) {
        match c {
            '\\' => {
                next(line, &mut pos);
            }
            '[' => brackets += 1,
            ']' if brackets > 0 => {
                brackets -= 1;
                if line[pos..].starts_with('[') && marker_starts.binary_search(&pos).is_ok() {
                    continue;
                }
                if line[pos..].starts_with(['[', '(']) {
                    if let Some(end) = destination(line, pos) {
                        out.push_str(&line[start..pos]);
                        start = end;
                        pos = end;
                    } else {
                        pos += 1;
                    }
                }
            }
            _ => {}
        }
    }
    out.push_str(&line[start..]);
    out
}

#[derive(Default)]
struct List<'a> {
    ids: Vec<&'a str>,
    end: usize,
}

fn connected(gap: &[String]) -> bool {
    let comma = gap.first().is_some_and(|s| matches!(s.as_str(), "," | ";"));
    let join = &gap[usize::from(comma)..];
    comma && join.is_empty()
        || join == ["and", "/", "or"]
        || join.len() == 1 && matches!(join[0].as_str(), "and" | "or" | "&" | "/" | "+")
}

/// Collect consecutive groups joined by explicit list connectors. Only the
/// first list after a marker or the nearest unclaimed one before it can bind.
fn lists<'a>(text: &'a str, marker: Option<&'a str>, consumed: usize) -> Vec<List<'a>> {
    let mut current = List::default();
    if let Some(m) = marker {
        current.ids.extend(citations(m));
    }
    let following = marker.is_some() && current.ids.is_empty();
    let mut groups = Vec::new();
    let mut gap = Vec::new();
    let mut rows = Vec::new();
    let (mut pos, mut depth) = (0, 0);
    while pos < text.len() || depth > 0 && !rows.is_empty() && marker.is_none() {
        let start = pos;
        let mut group = false;
        if let Some(c) = next(text, &mut pos) {
            if c == '\\' {
                next(text, &mut pos);
                continue;
            }
            if c.is_whitespace() || matches!(c, '*' | '_' | '`' | '[' | ']') {
                continue;
            }
            if c == '(' {
                depth += 1;
                continue;
            }
            if c == ')' && depth > 0 {
                depth -= 1;
                if depth > 0 {
                    continue;
                }
                group = true;
            } else if let Some(id) = citation_at(text, start) {
                pos = start + id.len();
                rows.push(id);
                if depth > 0 {
                    continue;
                }
            } else if depth == 0 {
                if c.is_alphanumeric() {
                    while let Some(ch) =
                        text[pos..].chars().next().filter(|ch| ch.is_alphanumeric())
                    {
                        pos += ch.len_utf8();
                    }
                }
                if pos > consumed {
                    gap.push(text[start..pos].to_lowercase());
                }
                continue;
            } else {
                continue;
            }
        } else {
            depth = 0;
            group = true;
        }
        if pos <= consumed {
            rows.clear();
            continue;
        }
        if rows.is_empty() {
            gap.push("group".into());
            continue;
        }
        if current.ids.is_empty() && following && !gap.is_empty() && !group {
            rows.clear();
            continue;
        }
        if !current.ids.is_empty() && !connected(&gap) {
            groups.push(std::mem::take(&mut current));
        }
        current.ids.append(&mut rows);
        current.end = pos;
        gap.clear();
    }
    if !current.ids.is_empty() {
        groups.push(current);
    }
    groups
}

pub fn cited<'a>(text: &'a str, markers: &[Range<usize>], i: usize) -> Vec<&'a str> {
    let range = &markers[i];
    let after = &text[range.end..markers.get(i + 1).map_or(text.len(), |r| r.start)];
    let mut ids = if let Some(found) = lists(after, Some(&text[range.clone()]), 0)
        .into_iter()
        .next()
    {
        found.ids
    } else {
        let previous = i.checked_sub(1).map(|j| &markers[j]);
        let prefix = &text[previous.map_or(0, |r| r.end)..range.start];
        let consumed = previous
            .and_then(|r| {
                lists(prefix, Some(&text[r.clone()]), 0)
                    .first()
                    .map(|list| list.end)
            })
            .unwrap_or(0);
        lists(prefix, None, consumed)
            .into_iter()
            .next_back()
            .filter(|list| prefix[list.end..].chars().count() < 45)
            .unwrap_or_default()
            .ids
    };
    let mut seen = BTreeSet::new();
    ids.retain(|id| seen.insert(*id));
    ids
}
