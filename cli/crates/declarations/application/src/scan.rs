use crate::index::{Index, Scope};
use crate::{calls, conformance, index, report, typescript};
use declarations_domain::{
    declaration::{Declaration, declarations},
    lexer::Tokens,
    model::{Corpus, Report},
    uses::{Uses, analyze},
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct Sample<'a> {
    pub(crate) tokens: Tokens<'a>,
    pub(crate) decls: Vec<Declaration>,
    pub(crate) uses: Uses,
}

pub fn check(
    mut corpus: Corpus,
    show_accepted: bool,
    unicode: declarations_domain::lexer::IdentifierRules,
) -> Report {
    let mut index = Index::default();
    let empty = Default::default();
    let mut samples = Vec::with_capacity(corpus.snippets.len());
    for (id, source) in corpus.snippets.iter().enumerate() {
        let tokens = Tokens::new(source, unicode);
        let (mut decls, uses) =
            if let Some(facts) = corpus.python.remove(&id) {
                let mut uses = Uses::default();
                uses.sites.extend(facts.sites.into_iter().map(
                    |((at, name), (context, unbound))| declarations_domain::uses::Site {
                        name,
                        at: 0,
                        module: None,
                        context,
                        offset: Some(at),
                        unbound,
                    },
                ));
                let decls = facts
                    .definitions
                    .into_iter()
                    .map(|(name, kind)| Declaration {
                        name,
                        kind,
                        line: source.line,
                        complete: true,
                        concrete: true,
                        exported: true,
                        ..Declaration::default()
                    })
                    .collect::<Vec<_>>();
                (decls, uses)
            } else {
                let mut decls = declarations(&tokens);
                let uses = analyze(
                    &tokens,
                    &mut decls,
                    corpus.allow.get(&source.target).unwrap_or(&empty),
                );
                (decls, uses)
            };
        for d in &mut decls {
            if source.language == "kotlin" && d.namespace.is_empty() {
                if d.kind == "class" {
                    d.members.extend(
                        corpus
                            .structured
                            .get(&source.file)
                            .into_iter()
                            .flatten()
                            .filter(|(_, kind)| *kind == "method")
                            .map(|(name, _)| name.clone()),
                    );
                } else if d.kind == "interface"
                    && d.start > 0
                    && corpus
                        .edges
                        .get(&source.target)
                        .is_some_and(|v| v.iter().any(|dep| dep == "rust-sdk"))
                    && source.text[tokens.pos(d.start)..tokens.pos(d.end)]
                        .contains("one per rust-sdk export")
                {
                    d.members.extend(corpus.operations.iter().cloned());
                }
            }
            if source.template() && source.language != "typescript" {
                index.add(source, d)
            } else if source.file.starts_with("examples/library/") && d.kind != "typealias" {
                corpus
                    .data
                    .entry(source.target.clone())
                    .or_default()
                    .entry("rust")
                    .or_default()
                    .insert(
                        d.name.clone(),
                        format!("{}:{} ({})", source.file, source.line, source.target),
                    );
            }
        }
        samples.push(Sample {
            tokens,
            decls,
            uses,
        });
    }
    let graph = typescript::Graph::new(&samples, &corpus);
    graph.publish(&mut index);
    index.variants();
    let fallback = index::Fallback {
        contract: &corpus.contract,
        data: &corpus.data,
        allow: &corpus.allow,
    };
    let mut views = BTreeMap::new();
    let mut checked = BTreeSet::new();
    for (id, sample) in samples.iter().enumerate() {
        let s = sample.tokens.source;
        let binds = corpus.binds.get(&s.file).map_or(&[][..], Vec::as_slice);
        let view = views
            .entry((&s.target, s.language, binds))
            .or_insert_with(|| Scope::new(&index, s, binds, &corpus.edges));
        if s.language == "typescript" {
            let mut out = index::Results {
                stats: &mut corpus.stats,
                errors: &mut corpus.errors,
            };
            graph.references(id, view, &fallback, &mut out);
            graph.check(id, corpus.structured.get(&s.file), &mut out);
            continue;
        }
        for site in &sample.uses.sites {
            view.resolve(
                sample,
                site,
                &fallback,
                &mut index::Results {
                    stats: &mut corpus.stats,
                    errors: &mut corpus.errors,
                },
            );
        }

        conformance::check(
            sample,
            view,
            corpus.structured.get(&s.file),
            &mut checked,
            &mut corpus.stats,
            &mut corpus.errors,
        );
        calls::check(sample, view, &mut corpus.stats, &mut corpus.errors);
    }
    report::check(corpus, show_accepted)
}
