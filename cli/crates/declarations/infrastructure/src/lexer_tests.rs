//! Direct parser and type-use assertions from Hachi f3bdc436,
//! scripts/tests/test_declaration_lexer.py. Each pack row identifies the
//! source method. Shared TypeScript inputs are expanded in matrix.rs.
//! Numeric positions in use triples are zero-based physical lines.
mod matrix;
use declarations_domain::{
    declaration::{Declaration, declarations},
    lexer::Tokens,
    model::{Corpus, Snippet, Sources},
    rules::{fence_language, primitive, type_name},
    typescript,
    uses::analyze,
};
use shared_serialization_infrastructure::serde_json::{self as json, Value};

type Site = (String, usize, String);

fn snippet(language: &'static str, text: &str) -> Snippet {
    Snippet {
        target: "app".into(),
        language,
        file: format!("app/code-structures/{language}/sample.toml"),
        line: 0,
        text: text.into(),
        lines: text
            .match_indices('\n')
            .enumerate()
            .map(|(i, (at, _))| (at + 1, i + 1))
            .collect(),
        excerpt: false,
        body: true,
        module: true,
    }
}

fn sites(source: Snippet, allow: Sources) -> Vec<Site> {
    let mut corpus = Corpus::default();
    corpus.allow.insert(source.target.clone(), allow.clone());
    corpus.snippets.push(source);
    crate::python::parse(&mut corpus);
    let source = &corpus.snippets[0];
    if let Some(f) = corpus.python.remove(&0) {
        return f
            .sites
            .into_iter()
            .map(|((at, n), (c, _))| (n, source.line_at(at), c.into()))
            .collect();
    }
    let t = Tokens::new(source, crate::input::IDENTIFIERS);
    let analysis = analyze(&t, &mut declarations(&t), &allow);
    // A raw script token site precedes module binding lookup. As in the
    // production graph, local runtime names are resolved inside the module.
    let module = (t.lang == "typescript").then(|| typescript::parse(&t));
    let mut sites = Vec::new();
    for s in &analysis.sites {
        if matches!(s.context, "receiver" | "call" | "typeof")
            && module
                .as_ref()
                .is_some_and(|m| m.lookup(&s.name, s.at).iter().any(|v| v.runtime()))
        {
            continue;
        }
        let at = s.offset.unwrap_or_else(|| t.pos(s.at));
        sites.push((s.name.clone(), source.line_at(at), s.context.into()));
    }
    if let Some(module) = module {
        for i in module.heritage {
            if type_name(&t[i], t.lang)
                && !primitive(t.lang, &t[i])
                && !analysis.sites.iter().any(|s| s.at == i)
            {
                sites.push((t[i].into(), t.physical(i), "heritage".into()));
            }
        }
    }
    sites
}

fn parsed(source: Snippet) -> Vec<String> {
    if source.language == "python" {
        let mut corpus = Corpus::default();
        corpus.snippets.push(source);
        crate::python::parse(&mut corpus);
        return corpus
            .python
            .remove(&0)
            .unwrap()
            .definitions
            .into_iter()
            .map(|(name, _)| name)
            .collect();
    }
    let t = Tokens::new(&source, crate::input::IDENTIFIERS);
    if t.lang == "typescript" {
        let module = typescript::parse(&t);
        for item in &module.symbols {
            match item.name.as_str() {
                "Alias" => assert!(item.bases.is_empty()),
                "Hooks" => assert!(item.members.contains_key("onLoad")),
                _ => (),
            }
        }
        return module.symbols.into_iter().map(|s| s.name).collect();
    }
    let mut declarations = declarations(&t);
    analyze(&t, &mut declarations, &Sources::new());
    if t.lang == "kotlin" {
        for d in &declarations {
            kotlin(d, source.text.starts_with("import"));
        }
    }
    declarations.into_iter().map(|d| d.name).collect()
}

fn kotlin(d: &Declaration, import: bool) {
    if import {
        assert_eq!(d.kind, "typealias");
        assert!(!d.exported);
    } else {
        assert_eq!(
            d.exported,
            !matches!(d.name.as_str(), "Hidden" | "when"),
            "{}",
            d.name
        );
        match d.name.as_str() {
            "MyBox" | "when" => assert!(d.labels.contains("value")),
            "odd name" => assert!(d.bases.contains("MyBox")),
            _ => (),
        }
    }
}

// The native lexer preserves literal tokens for later property lookup.
// Project them to their source spans to compare the old masked-text contract.
fn masked(source: Snippet) -> String {
    let t = Tokens::new(&source, crate::input::IDENTIFIERS);
    let mut out = source
        .text
        .as_bytes()
        .iter()
        .map(|&b| if b.is_ascii_whitespace() { b } else { b' ' })
        .collect::<Vec<_>>();
    for i in 1..t.len() {
        let word = &t[i];
        if word.starts_with(['"', '\'', '`']) || word.starts_with('/') && word.len() > 1 {
            continue;
        }
        out[t.pos(i)..t.pos(i) + word.len()].copy_from_slice(word.as_bytes());
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn declaration_lexer_and_visibility() {
    let mut counts = [0; 4];
    for raw in include_str!("../tests/parity/lexer.cases").lines() {
        let row: Value = json::from_str(raw).unwrap();
        let label = row["origin"].as_str().unwrap();
        let lang = fence_language(row["language"].as_str().unwrap()).unwrap();
        for (i, key) in ["uses", "declarations", "mask", "division"]
            .iter()
            .enumerate()
        {
            for item in row[*key].as_array().into_iter().flatten() {
                counts[i] += 1;
                let text = item.as_str().or_else(|| item[0].as_str()).unwrap();
                let source = snippet(lang, text);
                match *key {
                    "uses" => {
                        let allow = item[2]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|v| (v.as_str().unwrap().to_owned(), "test".into()))
                            .collect();
                        let mut actual = sites(source, allow);
                        let mut expected: Vec<Site> = json::from_value(item[1].clone()).unwrap();
                        actual.sort();
                        expected.sort();
                        assert_eq!(actual, expected, "{label}: {text}");
                    }
                    "declarations" => {
                        let mut names = parsed(source);
                        let mut expected: Vec<String> = json::from_value(item[1].clone()).unwrap();
                        names.sort();
                        expected.sort();
                        assert_eq!(names, expected, "{label}: {text}");
                    }
                    "mask" => assert_eq!(masked(source), item[1], "{label}: {text}"),
                    "division" => assert!(
                        masked(source).ends_with("\n/ UndeclaredBogusType.size / 2"),
                        "{label}: {text}"
                    ),
                    _ => unreachable!(),
                }
            }
        }
    }
    assert_eq!(counts, [901, 31, 76, 81]);
}

#[test]
fn python_forward_calls_propagate_effects_through_long_chains() {
    let mut code = (0..300)
        .map(|i| format!("def step{i}(): step{}()\n", i + 1))
        .collect::<String>();
    code.push_str("def step300():\n    global Factory\n    def Factory(): pass\nFactory()\nstep0()\nFactory()");
    assert_eq!(
        sites(snippet("python", &code), Sources::new()),
        [("Factory".into(), 303, "ctor".into())]
    );
}

#[test]
fn rest_binding_trailing_comma() {
    // Array and object rest bindings stay in the parameter scope whether
    // the next token closes the pattern or recovery sees a trailing comma.
    for (open, close) in [("[", "]"), ("{", "}")] {
        for end in ["", ","] {
            let code = format!("function f({open}...Rest{end}{close}) {{ Rest(); }} Rest();");
            let uses = sites(snippet("typescript", &code), Sources::new());
            assert_eq!(uses, [("Rest".into(), 0, "call".into())], "{code}");
        }
    }
}
#[test]
fn static_calls_ignore_trivia_after_member_access() {
    for op in [".", "?.", "::"] {
        let code = format!("Factory{op} /* note */ Make()\nMake()");
        let s = snippet("kotlin", &code);
        let tokens = Tokens::new(&s, crate::input::IDENTIFIERS);
        let uses = analyze(&tokens, &mut declarations(&tokens), &Sources::new());
        let calls = uses
            .sites
            .into_iter()
            .filter(|s| s.context == "ctor")
            .map(|s| tokens.pos(s.at))
            .collect::<Vec<_>>();
        assert_eq!(calls, [code.rfind("Make").unwrap()], "{code}");
    }
}

#[test]
fn token_coordinates_survive_the_short_and_wide_storage_boundary() {
    for bytes in [u16::MAX as usize - 1, u16::MAX as usize, 80_000] {
        let prefix = "\n".repeat(bytes - 3);
        let sample = snippet("rust", &format!("{prefix}(x)"));
        let tokens = Tokens::new(&sample, crate::input::IDENTIFIERS);
        assert_eq!(tokens.len(), 4);
        assert_eq!(tokens.line(2), prefix.len() + 1);
        assert_eq!(tokens.pos(2), prefix.len() + 1);
        assert_eq!(tokens.parent(2), 1);
        assert_eq!(tokens.pair(3), 1);
        assert_eq!(&tokens[2], "x");
    }
    let prefix = ";".repeat(70_000);
    let sample = snippet("rust", &format!("{prefix}(x)"));
    let tokens = Tokens::new(&sample, crate::input::IDENTIFIERS);
    let open = prefix.len() + 1;
    assert_eq!(tokens.pair(open), open + 2);
    assert_eq!(tokens.parent(open + 1), open);
    assert_eq!(tokens.pair(open + 2), open);
}
