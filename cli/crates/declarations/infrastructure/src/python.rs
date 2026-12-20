//! Resolve Python names statically in the lexical scopes of the parsed suite.
//! No code from a snippet is imported, compiled or executed.
mod collections;
mod expressions;
mod generators;
mod parameters;
mod statements;
use declarations_domain::{
    model::{Corpus, Names, PythonFacts, Snippet, Sources},
    rules::{primitive, type_name},
};
use shared_syntax_infrastructure::python::{
    Parse,
    ast::{self, Constant, Expr, Ranged, Stmt},
    suite,
};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

#[derive(Clone, Default, Debug)]
enum Origin {
    Imported(String),
    Module(String),
    Class(usize),
    Instance(usize),
    Generator(usize),
    Alias(usize),
    Collection(usize),
    Count(usize),
    Function(usize),
    Generic,
    Sequence(Rc<[Origin]>),
    #[default]
    Value,
    Unknown,
    CallResult,
}

#[derive(Default, Clone)]
struct Scope {
    bindings: BTreeMap<String, Origin>,
    locals: Names,
    globals: Names,
    nonlocal: Names,
    class: bool,
    annotation: bool,
    comprehension: bool,
}

struct Function<'a> {
    first_write: usize,
    args: &'a ast::Arguments,
    body: &'a [Stmt],
    params: &'a [ast::TypeParam],
    parent: usize,
    steps: Option<Rc<[generators::Step<'a>]>>,
}

// Adjacent calls to a helper may share a result when it overwrites the
// same bindings without depending on their previous values. Track every
// enclosing call so reads and mutations by nested helpers count as well.
struct Effects {
    first_collection: usize,
    reads: Names,
    writes: Names,
    repeatable: bool,
}

struct Visitor<'a> {
    observing: bool,
    effects: Vec<Effects>,
    writes: Vec<(String, Option<Origin>)>,
    generator_depth: usize,
    facts: PythonFacts,
    snippet: &'a Snippet,
    allowed: &'a Sources,
    classes: &'a Names,
    scopes: Vec<Scope>,
    modules: Names,
    attributes: BTreeMap<String, Origin>,
    functions: Vec<Function<'a>>,
    collections: Vec<collections::Collection>,
    generators: Vec<Option<generators::Generator<'a>>>,
    remaining: usize,
    bounds: Vec<(usize, &'a Expr, Names)>,
    pending: Vec<(usize, &'a Expr, &'static str)>,
    active: BTreeSet<usize>,
    visited: BTreeSet<usize>,
    quoted: Option<(usize, usize)>,
    forwards: Vec<(usize, usize, usize, String, &'static str)>,
}

fn offset(node: &impl Ranged) -> usize {
    u32::from(node.start()) as usize
}
fn builtin_exception(name: &str) -> bool {
    matches!(
        name,
        "ProcessLookupError"
            | "RecursionError"
            | "ModuleNotFoundError"
            | "BaseException"
            | "Exception"
            | "OSError"
            | "RuntimeError"
            | "ValueError"
            | "TypeError"
            | "LookupError"
            | "KeyError"
            | "AttributeError"
            | "TimeoutError"
            | "AssertionError"
            | "IndexError"
            | "ImportError"
            | "UnicodeError"
            | "StopIteration"
            | "NotImplementedError"
            | "PermissionError"
            | "FileNotFoundError"
            | "OverflowError"
            | "Warning"
            | "ArithmeticError"
    )
}
fn builtin_generic(name: &str) -> bool {
    matches!(
        name,
        "dict" | "list" | "set" | "tuple" | "type" | "frozenset"
    )
}
fn builtin_type(name: &str) -> bool {
    builtin_generic(name)
        || matches!(
            name,
            "int" | "str" | "bytes" | "bytearray" | "bool" | "float" | "complex" | "object"
        )
}
fn typing_factory(name: &str) -> bool {
    matches!(name, "NewType" | "TypeVar" | "ParamSpec" | "TypeVarTuple")
}
fn known_export(module: &str, name: &str, allow: &Sources) -> bool {
    match module {
        "types" => name == "SimpleNamespace",
        "typing" => matches!(
            name,
            "BinaryIO" | "ParamSpec" | "SupportsIndex" | "TextIO" | "TypeVarTuple"
        ),
        "typing_extensions" => {
            allow.contains_key("typing_extensions") && matches!(name, "ParamSpec" | "TypeVarTuple")
        }
        "httpcore._backends.anyio" => {
            allow.contains_key("httpcore") && matches!(name, "AnyIOBackend" | "AnyIOStream")
        }
        _ => false,
    }
}

pub(super) fn parse(corpus: &mut Corpus) {
    let mut snippets = Vec::new();
    let mut classes = BTreeMap::<&str, Names>::new();
    for (i, s) in corpus
        .snippets
        .iter()
        .enumerate()
        .filter(|(_, s)| s.language == "python")
    {
        if let Some(tree) = suite(&s.file, &s.text)
            .ok()
            .or_else(|| parameters::defaults(s))
        {
            if s.template() {
                for stmt in &tree {
                    if let Stmt::ClassDef(class) = stmt {
                        classes
                            .entry(&s.target)
                            .or_default()
                            .insert(class.name.to_string());
                    }
                }
            }
            snippets.push((i, s, tree));
        }
    }
    let empty = Sources::new();
    for (id, s, tree) in &snippets {
        let mut visible = Names::new();
        let mut visited = BTreeSet::new();
        let mut work = vec![&s.target];
        work.extend(corpus.binds.get(&s.file).into_iter().flatten());
        while let Some(target) = work.pop() {
            if visited.insert(target) {
                visible.extend(classes.get(target.as_str()).into_iter().flatten().cloned());
                work.extend(corpus.edges.get(target).into_iter().flatten());
            }
        }
        let mut v = Visitor {
            facts: PythonFacts::default(),
            snippet: s,
            allowed: corpus.allow.get(&s.target).unwrap_or(&empty),
            classes: &visible,
            scopes: vec![Scope::default()],
            modules: Names::new(),
            attributes: BTreeMap::new(),
            functions: Vec::new(),
            collections: Vec::new(),
            generators: Vec::new(),
            observing: false,
            effects: Vec::new(),
            writes: Vec::new(),
            generator_depth: 0,
            remaining: 16_384,
            bounds: Vec::new(),
            pending: Vec::new(),
            active: BTreeSet::new(),
            visited: BTreeSet::new(),
            quoted: None,
            forwards: Vec::new(),
        };
        v.block(tree);
        v.deferred(0);
        v.finish_generators();
        corpus.python.insert(*id, v.facts);
    }
}

impl<'a> Visitor<'a> {
    fn target(&self, name: &str) -> usize {
        let last = self.scopes.len() - 1;
        let scope = &self.scopes[last];
        if scope.globals.contains(name) {
            return 0;
        }
        if scope.nonlocal.contains(name) {
            return (0..last)
                .rev()
                .find(|&j| {
                    self.scopes[j].locals.contains(name)
                        || self.scopes[j].bindings.contains_key(name)
                })
                .unwrap_or(0);
        }
        last
    }
    fn resolve(&self, name: &str) -> (Option<&Origin>, bool) {
        for (i, s) in self.scopes.iter().enumerate().rev() {
            if s.class
                && i + 1 < self.scopes.len()
                && !self.scopes[i + 1].annotation
                && !matches!(s.bindings.get(name), Some(Origin::Generic))
            {
                continue;
            }
            if s.globals.contains(name) {
                break;
            }
            if let Some(origin) = s.bindings.get(name) {
                return (Some(origin), false);
            }
            if !s.class && s.locals.contains(name) {
                return (None, true);
            }
        }
        let root = &self.scopes[0];
        (root.bindings.get(name), root.locals.contains(name))
    }
    fn invalidate(&mut self) {
        for call in &mut self.effects {
            call.repeatable = false;
        }
    }
    fn bind(&mut self, name: &str, origin: Origin) {
        let i = self.target(name);
        if i == 0 {
            for call in &mut self.effects {
                if call.reads.contains(name)
                    && !matches!((&origin, self.scopes[0].bindings.get(name)),
                        (Origin::Collection(a), Some(Origin::Collection(b))) if a == b)
                {
                    call.repeatable = false;
                }
                call.writes.insert(name.to_owned());
            }
        } else if i + 1 != self.scopes.len() {
            self.invalidate();
        }
        let previous = self.scopes[i].bindings.insert(name.into(), origin);
        if i == 0
            && self.scopes.len() > 1
            && self.scopes.last().is_some_and(|s| s.globals.contains(name))
        {
            self.writes.push((name.into(), previous));
        }
    }
    fn declare(&mut self, name: &str, kind: &'static str) {
        if self.scopes.len() == 1
            && name.starts_with(char::is_uppercase)
            && !name.contains("Placeholder")
        {
            self.facts.definitions.insert((name.to_owned(), kind));
        }
    }
    fn record(&mut self, name: &str, at: usize, context: &'static str) {
        if !type_name(name, "python") || primitive("python", name) {
            return;
        }
        let (bound, mut unbound) = self.resolve(name);
        if context == "import" {
            unbound = false
        } else if bound.is_some()
            || matches!(context, "type" | "base" | "implicit")
                && builtin_exception(name)
                && !self
                    .scopes
                    .iter()
                    .skip(1)
                    .rev()
                    .any(|scope| scope.locals.contains(name) && !scope.globals.contains(name))
        {
            return;
        }
        let context = if context == "implicit" {
            "type"
        } else {
            context
        };
        let at = if let Some((next, end)) = self.quoted {
            let pos = self
                .snippet
                .text
                .get(next..end)
                .and_then(|s| s.find(name))
                .map_or(next, |at| next + at);
            self.quoted = Some(((pos + name.len()).min(end), end));
            pos
        } else {
            at
        };
        let key = (at, name.into());
        if unbound || !self.facts.sites.contains_key(&key) {
            self.facts.sites.insert(key, (context, unbound));
        }
    }
}
