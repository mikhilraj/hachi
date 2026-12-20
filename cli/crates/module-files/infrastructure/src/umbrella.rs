//! Validate the order of an umbrella's guard, C linkage blocks and includes.
use module_files_domain::{Finding, Kind};
use shared_text_infrastructure::regex::Regex;
use std::sync::LazyLock;

static OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#[ \t]*ifndef[ \t]+([A-Za-z_][A-Za-z_0-9]*)$").unwrap());
static LINKAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^#[ \t]*(ifdef[ \t]+__cplusplus|if[ \t]+defined[ \t]*\([ \t]*__cplusplus[ \t]*\))$",
    )
    .unwrap()
});
static EXTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^extern[ \t]+"C"[ \t]*\{$"#).unwrap());
static INCLUDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^#[ \t]*include[ \t]*("[^"]+"|<[^>]+>)$"#).unwrap());
static ALIAS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^namespace[ \t]+[A-Za-z_][A-Za-z_0-9]*[ \t]*=[ \t]*(::)?[A-Za-z_][A-Za-z_0-9]*(::[A-Za-z_][A-Za-z_0-9]*)*[ \t]*;$").unwrap()
});

#[derive(Default)]
enum Guard {
    #[default]
    Start,
    Define(String),
    Once,
    Open,
    Closed,
}

#[derive(Default)]
enum Linkage {
    #[default]
    Idle,
    Brace,
    End,
}

#[derive(Default)]
struct Header {
    guard: Guard,
    linkage: Linkage,
    in_c: bool,
    block: bool,
}

impl Header {
    fn strip_comments(&mut self, line: &str) -> String {
        let mut chars = line.chars().peekable();
        let mut code = String::new();
        while let Some(c) = chars.next() {
            if self.block {
                if c == '*' && chars.next_if_eq(&'/').is_some() {
                    self.block = false;
                }
            } else if c == '/' && chars.next_if_eq(&'/').is_some() {
                break;
            } else if c == '/' && chars.next_if_eq(&'*').is_some() {
                self.block = true;
                code.push(' ');
            } else {
                code.push(c);
            }
        }
        code
    }

    fn accept(&mut self, kind: Kind, cpp: bool, code: &str) -> Result<(), &'static str> {
        let directive = code.strip_prefix('#').map(str::trim_start);
        match &self.guard {
            Guard::Start => {
                self.guard = if cpp
                    && directive.is_some_and(|d| d.split_whitespace().eq(["pragma", "once"]))
                {
                    Guard::Once
                } else if kind != Kind::CppSdk
                    && let Some(group) = OPEN.captures(code)
                {
                    Guard::Define(group[1].to_owned())
                } else {
                    return Err("expected opening header guard");
                };
                return Ok(());
            }
            Guard::Define(name) => {
                if !directive.is_some_and(|d| d.split_whitespace().eq(["define", name.as_str()])) {
                    return Err("mismatched guard");
                }
                self.guard = Guard::Open;
                return Ok(());
            }
            Guard::Closed => return Err("content after guard"),
            Guard::Once | Guard::Open => {}
        }
        let endif = directive == Some("endif");
        match self.linkage {
            Linkage::Idle if kind == Kind::CSdk && LINKAGE.is_match(code) => {
                self.linkage = Linkage::Brace
            }
            Linkage::Brace => {
                let valid = if self.in_c {
                    code == "}"
                } else {
                    EXTERN.is_match(code)
                };
                if !valid {
                    return Err("expected C linkage guard");
                }
                self.in_c = !self.in_c;
                self.linkage = Linkage::End;
            }
            Linkage::End => {
                if !endif {
                    return Err("expected end of linkage guard");
                }
                self.linkage = Linkage::Idle;
            }
            Linkage::Idle if endif && matches!(self.guard, Guard::Open) => {
                self.guard = Guard::Closed
            }
            Linkage::Idle if INCLUDE.is_match(code) || cpp && ALIAS.is_match(code) => {}
            Linkage::Idle if cpp => return Err("expected only includes or namespace aliases"),
            Linkage::Idle => return Err("expected only includes"),
        }
        Ok(())
    }
}

pub(super) fn read(kind: Kind, text: &str) -> Option<Finding> {
    let cpp = matches!(kind, Kind::CppRuntime | Kind::CppSdk);
    let fail = |line, msg: &str| {
        Finding::new(
            line,
            format!("{} umbrella (L-148): {msg}", if cpp { "C++" } else { "C" }),
        )
    };
    let mut header = Header::default();
    let mut carry = String::new();
    let mut line = 0;
    for physical in text.lines() {
        line += 1;
        if let Some(head) = physical.strip_suffix('\\') {
            carry.push_str(head);
            continue;
        }
        carry.push_str(physical);
        let source = header.strip_comments(&carry);
        carry.clear();
        let code = source.trim();
        if !code.is_empty()
            && let Err(reason) = header.accept(kind, cpp, code)
        {
            return Some(fail(line, reason));
        }
    }
    (!matches!(header.guard, Guard::Once | Guard::Closed)
        || !matches!(header.linkage, Linkage::Idle)
        || header.in_c
        || header.block
        || !carry.is_empty())
    .then(|| fail(line, "empty or unterminated header"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guards_aliases_and_spliced_directives_are_scoped() {
        let guarded = "#ifndef API_H\n#define API_H\n#inc\\\nlude <x.h>\n#endif";
        for k in [Kind::CSdk, Kind::CRuntime, Kind::CppRuntime] {
            assert_eq!(read(k, guarded), None);
        }
        assert_eq!(read(Kind::CppSdk, guarded).unwrap().line, 1);
        assert_eq!(
            read(Kind::CSdk, &format!("{guarded}\nint x;"))
                .unwrap()
                .line,
            6
        );
        assert_eq!(
            read(Kind::CppSdk, "# pragma once\nnamespace x = ::books::api;"),
            None
        );
    }
    #[test]
    fn c_sdk_linkage_must_be_paired() {
        let open = "#ifndef SDK_H\n#define SDK_H\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n#include \"books.h\"";
        let header = format!("{open}\n#if defined(__cplusplus)\n}}\n#endif\n#endif");
        assert_eq!(read(Kind::CSdk, &header), None);
        assert_eq!(read(Kind::CRuntime, &header).unwrap().line, 3);
        assert_eq!(
            read(Kind::CSdk, &format!("{open}\n#endif")).unwrap().line,
            7
        );
    }
}
