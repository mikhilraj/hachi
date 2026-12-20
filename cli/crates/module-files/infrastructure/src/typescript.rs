//! Recognize re-exports only. Quoted module names are opaque to statement splitting.
use module_files_domain::Finding;
use shared_text_infrastructure::regex::Regex;
use std::sync::LazyLock;

static EXPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^export([ \t]+type)?[ \t]*(\*([ \t]+as[ \t]+[A-Za-z_$][A-Za-z0-9_$]*)?|\{[^{};]*\})[ \t]*from[ \t]*\x01[ \t]*$"
).unwrap()
});

#[derive(Default)]
struct Barrel<'a> {
    statement: String,
    first: Option<(usize, &'a str)>,
    findings: Vec<Finding>,
}

impl Barrel<'_> {
    fn finish(&mut self) {
        if let Some((line, source)) = self.first.take()
            && !EXPORT.is_match(&self.statement)
        {
            self.findings.push(Finding::new(line,format!("barrel index.ts must hold only export / export type re-exports (L-148): {source}")));
        }
        self.statement.clear();
    }
}

pub(super) fn read(text: &str) -> Vec<Finding> {
    let mut barrel = Barrel::default();
    let mut block = false;
    let mut quote = None;
    for (i, line) in text.lines().enumerate() {
        let mut chars = line.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            if block {
                if c == '*' && chars.next_if(|&(_, x)| x == '/').is_some() {
                    block = false;
                }
            } else if let Some(q) = quote {
                if c == '\\' {
                    chars.next();
                } else if c == q {
                    quote = None;
                    barrel.statement.push('\x01');
                }
            } else if c == '/' && chars.next_if(|&(_, x)| x == '/').is_some() {
                break;
            } else if c == '/' && chars.next_if(|&(_, x)| x == '*').is_some() {
                if barrel.first.is_some() {
                    barrel.statement.push(' ');
                }
                block = true;
            } else if c == ';' {
                barrel.finish();
            } else if barrel.first.is_some() || !matches!(c, ' ' | '\t') {
                barrel.first.get_or_insert((i + 1, &line[at..]));
                match c {
                    '"' | '\'' => quote = Some(c),
                    '\x01' => barrel.statement.push('\u{fffd}'),
                    _ => barrel.statement.push(c),
                }
            }
        }
        if barrel.first.is_some() {
            if quote.is_none() && EXPORT.is_match(&barrel.statement) {
                barrel.finish();
            } else {
                barrel.statement.push(' ');
            }
        }
    }
    barrel.finish();
    barrel.findings
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_each_non_export_after_multiline_and_quoted_specifiers() {
        let source = "/*hi*/ export type {\n Foo\n} from './a;b//c'; export * as api from 'x'\nexport * from 'z'; const x=0; run();";
        let result = read(source);
        assert_eq!(result.len(), 2);
        assert!(result[0].message.ends_with("const x=0; run();"));
        assert!(result[1].message.ends_with("run();"));
        assert_eq!(result[0].line, 4);
        assert!(!read("export * from './broken").is_empty());
    }
}
