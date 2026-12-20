//! Ordered JSONC fields. Object deserialization would lose duplicate names,
//! repeated paths and the line number of each edge.
use super::lexer::{self, Kind};
use shared_text_infrastructure::regex::Regex;
use std::sync::LazyLock;

pub(super) struct Dependency {
    pub line: usize,
    pub section: String,
    pub name: String,
    pub spec: String,
}
#[derive(Default)]
pub(super) struct Config {
    pub name: Option<String>,
    pub duplicate: Option<usize>,
    pub deps: Vec<Dependency>,
    pub bases: Vec<(usize, String)>,
    pub paths: Vec<(usize, String, String)>,
    pub dom: Option<usize>,
}

fn section(key: &str) -> bool {
    matches!(
        key,
        "dependencies" | "devDependencies" | "peerDependencies" | "optionalDependencies"
    )
}

pub(super) fn parse(source: &str, web: bool) -> Config {
    let mut cfg = Config::default();
    let tokens = lexer::lex(source);
    let mut stack = Vec::<&str>::new();
    let mut named = false;
    let mut prop = "";
    for (i, t) in tokens.iter().enumerate() {
        let after_colon = i > 0 && tokens[i - 1].code() == ":";
        match t.code() {
            "{" | "[" => stack.push(if after_colon { prop } else { "" }),
            "}" | "]" => {
                stack.pop();
            }
            _ if t.kind == Kind::String => {
                let s = t.value.as_ref();
                if tokens.get(i + 1).is_some_and(|t| t.code() == ":") {
                    prop = s;
                    if stack.len() == 1 && prop == "name" {
                        if named {
                            cfg.duplicate = Some(t.line);
                        }
                        named = true;
                    }
                } else if after_colon {
                    match stack.as_slice() {
                        [_] if prop == "name" => cfg.name = Some(s.into()),
                        [_, "compilerOptions"] if prop == "baseUrl" && !s.is_empty() => {
                            cfg.bases.push((t.line, s.into()))
                        }
                        levels
                            if (levels.len() == 2 && section(levels[1]))
                                || (web
                                    && matches!(
                                        s.split_once(':').map(|p| p.0),
                                        Some("file" | "link" | "workspace")
                                    )
                                    && !matches!(
                                        prop,
                                        "name"
                                            | "version"
                                            | "description"
                                            | "license"
                                            | "homepage"
                                            | "repository"
                                            | "author"
                                    )) =>
                        {
                            cfg.deps.push(Dependency {
                                line: t.line,
                                name: prop.into(),
                                spec: s.into(),
                                section: levels.last().copied().unwrap_or("").into(),
                            });
                        }
                        _ => {}
                    }
                } else if let [_, "compilerOptions", "paths", key] = stack.as_slice() {
                    if !s.is_empty() {
                        cfg.paths.push((t.line, (*key).into(), s.into()));
                    }
                } else if s.eq_ignore_ascii_case("dom") || s.eq_ignore_ascii_case("dom.iterable") {
                    cfg.dom = Some(t.line);
                }
            }
            _ => {}
        }
    }
    cfg
}

pub(super) fn exact_version(spec: &str) -> bool {
    static PIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}(?:-([a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)*))?(?:\+[a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)*)?$").unwrap()
    });
    let Some(parts) = PIN.captures(spec) else {
        return false;
    };
    parts.get(1).is_none_or(|pre| {
        pre.as_str()
            .split('.')
            .all(|s| s.len() == 1 || !s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()))
    })
}

pub(super) fn package_name(spec: &str) -> &str {
    let start = if spec.starts_with('@') {
        spec.find('/').map_or(0, |i| i + 1)
    } else {
        0
    };
    &spec[..start + spec[start..].find(['@', '/']).unwrap_or(spec.len() - start)]
}
