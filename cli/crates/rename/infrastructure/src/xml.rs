//! Display-name positions in Android, Apple and Windows resource files.
use crate::catalog::blank;
use shared_text_infrastructure::regex::{Captures, Regex};
use std::sync::LazyLock;

static ENTITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"&(?:#[xX]([0-9A-Fa-f]{1,6})|#([0-9]{1,7})|(amp|lt|gt|quot|apos));").unwrap()
});

fn decode(text: &str) -> String {
    ENTITY
        .replace_all(text, |c: &Captures<'_>| {
            let ch = match c.get(3).map(|m| m.as_str()) {
                Some("amp") => '&',
                Some("lt") => '<',
                Some("gt") => '>',
                Some("quot") => '"',
                Some("apos") => '\'',
                _ => {
                    let code = if let Some(hex) = c.get(1) {
                        u32::from_str_radix(hex.as_str(), 16).ok()
                    } else {
                        c[2].parse().ok()
                    };
                    let Some(ch) = code.and_then(char::from_u32) else {
                        return String::new();
                    };
                    ch
                }
            };
            ch.to_string()
        })
        .into_owned()
}

fn android_text(text: &str) -> String {
    let decoded = decode(text);
    let mut chars = decoded.trim_ascii().chars();
    let mut result = String::new();
    let (mut quote, mut space) = (false, false);
    while let Some(c) = chars.next() {
        if !quote && c.is_ascii_whitespace() {
            if !space {
                result.push(' ');
            }
            space = true;
            continue;
        }
        space = false;
        if c == '"' {
            quote = !quote;
        } else if c == '\\' {
            match chars.next() {
                Some('t') => result.push('\t'),
                Some('n') => result.push('\n'),
                Some('u') => {
                    if let Some(hex) = chars.as_str().get(..4)
                        && let Ok(value) = u32::from_str_radix(hex, 16)
                    {
                        chars.nth(3);
                        if let Some(ch) = char::from_u32(value) {
                            result.push(ch);
                        }
                    } else {
                        result.push('u');
                    }
                }
                Some(other) => result.push(other),
                None => break,
            }
        } else {
            result.push(c);
        }
    }
    result
}

static RESOURCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^android/(?:.*/)?res/values(?:-[^/]+)?/[^/]+\.xml$").unwrap());
static STRING: LazyLock<Regex> = LazyLock::new(|| {
    let attr = r#"\s+[\w:.-]+\s*=\s*(?:"[^"]*"|'[^']*')"#;
    Regex::new(&format!(r#"^\s*<string(?:{attr})*\s+name\s*=\s*(?:"app_name"|'app_name')(?:{attr})*\s*>([^<]*)</string\s*>\s*$"#)).unwrap()
});

pub(super) fn resource(path: &str, text: &str, previous: &str, display: &str) -> bool {
    if RESOURCE.is_match(path) {
        return STRING
            .captures(text)
            .is_some_and(|c| android_text(&c[1]) == display);
    }
    if path.ends_with("/Info.plist")
        && matches!(path.split('/').next(), Some("ios" | "macos" | "watchos"))
    {
        let key = previous.trim();
        if key == "<key>CFBundleDisplayName</key>"
            || (path.starts_with("macos/") && key == "<key>CFBundleName</key>")
        {
            return text
                .trim()
                .strip_prefix("<string>")
                .and_then(|t| t.strip_suffix("</string>"))
                .is_some_and(|t| !t.contains('<') && decode(t) == display);
        }
    }
    false
}

static ELEMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^<DisplayName\s*>([^<]*)</DisplayName\s*>").unwrap());
static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^<[A-Za-z_][\w.-]*(?::[A-Za-z_][\w.-]*)?").unwrap());
static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s+([A-Za-z_][\w.-]*(?::[A-Za-z_][\w.-]*)?)\s*=\s*("[^"]*"|'[^']*')"#).unwrap()
});
static DECLARATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^<![^>\[]*(?:\[.*?\][^>]*)?>?").unwrap());

pub(super) fn appx(text: &str, display: &str) -> Option<String> {
    let mut spans = Vec::new();
    let mut offset = 0;
    while let Some(at) = text[offset..].find('<') {
        offset += at;
        let rest = &text[offset..];
        let ignored = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")];
        if let Some((_, close)) = ignored.into_iter().find(|(open, _)| rest.starts_with(open)) {
            offset += rest.find(close).map_or(rest.len(), |i| i + close.len());
        } else if let Some(decl) = DECLARATION.find(rest) {
            offset += decl.end();
        } else if let Some(cap) = ELEMENT.captures(rest) {
            let end = offset + cap.get(0).unwrap().end();
            if decode(&cap[1]) == display {
                spans.push(offset..end);
            }
            offset = end;
        } else if let Some(tag) = TAG.find(rest) {
            offset += tag.end();
            while let Some(cap) = ATTRIBUTE.captures(&text[offset..]) {
                let key = cap.get(1).unwrap();
                let value = &cap[2];
                let end = offset + cap.get(0).unwrap().end();
                if key.as_str().rsplit(':').next() == Some("DisplayName") {
                    let plain = value[1..value.len() - 1]
                        .replace("\r\n", " ")
                        .replace(['\t', '\n', '\r'], " ");
                    if decode(&plain) == display {
                        spans.push(offset + key.start()..end);
                    }
                }
                offset = end;
            }
        } else {
            offset += 1;
        }
    }
    blank(text, spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escapes_are_decoded_once_before_space_folding() {
        assert_eq!(android_text(r#"Acme   Labs&#92;u0020"#), "Acme Labs ");
        assert_eq!(android_text(r#""Acme    Labs""#), "Acme    Labs");
        assert_eq!(android_text(r#"Acme\\u0041"#), r#"Acme\u0041"#);
    }
    #[test]
    fn incomplete_unicode_escape_keeps_the_following_characters() {
        assert_eq!(android_text(r"\u00"), "u00");
        assert_eq!(android_text(r"\u00ZZ\u0041"), "u00ZZA");
        assert_eq!(android_text(r"\u000é"), "u000é");
    }
    #[test]
    fn only_real_display_sites_are_hidden() {
        let xml = "<?note x='>'\n<DisplayName>Acme Labs</DisplayName>?>\n<App DisplayName='Acme\nLabs' Description='Acme Labs'/>";
        let masked = appx(xml, "Acme Labs").unwrap();
        assert_eq!(masked.matches("Acme").count(), 2);
        assert_eq!(masked.lines().count(), xml.lines().count());
    }
}
