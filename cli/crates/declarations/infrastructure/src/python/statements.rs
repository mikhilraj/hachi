use super::*;

fn variables(expr: &Expr, locals: &mut Names) {
    match expr {
        Expr::Name(n) => {
            locals.insert(n.id.to_string());
        }
        Expr::Tuple(t) => {
            for part in &t.elts {
                variables(part, locals)
            }
        }
        Expr::List(t) => {
            for part in &t.elts {
                variables(part, locals)
            }
        }
        Expr::Starred(x) => variables(&x.value, locals),
        _ => {}
    }
}

impl<'a> Visitor<'a> {
    pub(super) fn prepare(&mut self, body: &'a [Stmt]) {
        let scope = self.scopes.last_mut().unwrap();
        for statement in body {
            match statement {
                Stmt::Global(node) => scope
                    .globals
                    .extend(node.names.iter().map(ToString::to_string)),
                Stmt::Nonlocal(node) => scope
                    .nonlocal
                    .extend(node.names.iter().map(ToString::to_string)),
                Stmt::Assign(node) => {
                    for target in &node.targets {
                        variables(target, &mut scope.locals)
                    }
                }
                Stmt::AnnAssign(node) => variables(&node.target, &mut scope.locals),
                Stmt::TypeAlias(node) => variables(&node.name, &mut scope.locals),
                Stmt::ClassDef(node) => {
                    scope.locals.insert(node.name.to_string());
                }
                Stmt::FunctionDef(node) => {
                    scope.locals.insert(node.name.to_string());
                }
                Stmt::AsyncFunctionDef(node) => {
                    scope.locals.insert(node.name.to_string());
                }
                Stmt::Import(node) => {
                    for alias in &node.names {
                        Self::register(&mut self.modules, alias.name.as_str());
                        scope.locals.insert(alias.asname.as_ref().map_or_else(
                            || alias.name.as_str().split('.').next().unwrap().to_owned(),
                            ToString::to_string,
                        ));
                    }
                }
                Stmt::ImportFrom(node) => {
                    for item in &node.names {
                        scope
                            .locals
                            .insert(item.asname.as_ref().unwrap_or(&item.name).to_string());
                    }
                    if let Some(path) = &node.module {
                        let path = format!(
                            "{}{}",
                            ".".repeat(node.level.map_or(0, |n| n.to_usize())),
                            path
                        );
                        Self::register(&mut self.modules, &path);
                    }
                }
                Stmt::Delete(node) => {
                    for target in &node.targets {
                        variables(target, &mut scope.locals)
                    }
                }
                _ => {}
            }
        }
    }
    pub(super) fn block(&mut self, body: &'a [Stmt]) {
        self.prepare(body);
        let mut completed = None;
        for statement in body {
            // Reuse only consecutive, argument-free calls to a module function.
            // Even a single intervening assignment may capture an old alias.
            if let Stmt::Expr(stmt) = statement
                && let Expr::Call(call) = stmt.value.as_ref()
                && call.args.is_empty()
                && call.keywords.is_empty()
                && let Expr::Name(name) = call.func.as_ref()
                && let Some(Origin::Function(id)) = self.resolve(name.id.as_str()).0.cloned()
                && self.functions[id].parent == 0
            {
                if completed == Some(id) {
                    continue;
                }
                self.effects.push(Effects {
                    first_collection: self.collections.len(),
                    reads: Names::new(),
                    writes: Names::new(),
                    repeatable: true,
                });
                self.stmt(statement);
                completed = self.effects.pop().unwrap().repeatable.then_some(id);
            } else {
                completed = None;
                self.stmt(statement);
                if matches!(
                    statement,
                    Stmt::Return(_) | Stmt::Raise(_) | Stmt::Break(_) | Stmt::Continue(_)
                ) {
                    break;
                }
            }
        }
    }
    fn register(paths: &mut Names, mut name: &str) {
        loop {
            paths.insert(name.into());
            let Some((prefix, _)) = name.rsplit_once('.') else {
                break;
            };
            name = prefix;
        }
    }
    fn defer(&mut self, node: &'a Expr, ctx: &'static str) {
        self.pending.push((self.scopes.len() - 1, node, ctx));
    }
    pub(super) fn deferred(&mut self, id: usize) {
        let mut i = 0;
        while i < self.functions.len() {
            if self.functions[i].parent == id && !self.visited.contains(&i) {
                let outer = self.scopes.clone();
                let members = self.attributes.clone();
                // Only uncalled bodies use the lexical position. Suspended
                // callers see the actual effects at invocation instead.
                let saved = self.writes.len();
                for (name, prior) in self.writes[self.functions[i].first_write.min(saved)..]
                    .iter()
                    .rev()
                {
                    if let Some(value) = prior {
                        self.scopes[0].bindings.insert(name.clone(), value.clone());
                    } else {
                        self.scopes[0].bindings.remove(name);
                    }
                }
                self.function(i);
                self.writes.truncate(saved);
                self.attributes = members;
                self.scopes = outer;
            }
            i += 1;
        }
        for (level, node, names) in std::mem::take(&mut self.bounds) {
            if level == id {
                let mut scope = Scope {
                    annotation: true,
                    ..Scope::default()
                };
                scope
                    .bindings
                    .extend(names.into_iter().map(|name| (name, Origin::Generic)));
                self.scopes.push(scope);
                self.expr(node, "type");
                self.resolve_quoted(level + 1);
                self.scopes.pop();
            } else {
                self.bounds.push((level, node, names));
            }
        }
        let mut pending = std::mem::take(&mut self.pending);
        for (level, node, ctx) in pending.drain(..) {
            if level == id {
                self.expr(node, ctx);
            } else {
                self.pending.push((level, node, ctx));
            }
        }
        self.resolve_quoted(id);
    }
    fn resolve_quoted(&mut self, id: usize) {
        for (level, start, end, text, ctx) in std::mem::take(&mut self.forwards) {
            if level == id {
                if let Ok(node) = Expr::parse(text.trim(), "annotation") {
                    self.quoted = Some((start, end));
                    self.expr(&node, ctx);
                    self.quoted = None;
                }
            } else {
                self.forwards.push((level, start, end, text, ctx));
            }
        }
    }
    fn type_params(&mut self, params: &'a [ast::TypeParam], defer_bounds: bool) {
        let mut names = Names::new();
        for param in params {
            let name = match param {
                ast::TypeParam::TypeVar(v) => &v.name,
                ast::TypeParam::ParamSpec(v) => &v.name,
                ast::TypeParam::TypeVarTuple(v) => &v.name,
            };
            self.bind(name.as_str(), Origin::Generic);
            names.insert(name.to_string());
        }
        if defer_bounds {
            for param in params {
                if let ast::TypeParam::TypeVar(v) = param
                    && let Some(bound) = &v.bound
                {
                    self.bounds
                        .push((self.scopes.len() - 2, bound, names.clone()));
                }
            }
        }
    }
    // Collapse simple module-level forwarding chains without increasing
    // recursion limits. A cycle still consumes at most the shared budget.
    pub(super) fn function(&mut self, mut i: usize) {
        let mut chain = BTreeSet::new();
        while self.remaining > 0
            && self.functions[i].parent == 0
            && self.functions[i].params.is_empty()
            && self.functions[i].args.args.is_empty()
            && self.functions[i].args.posonlyargs.is_empty()
            && self.functions[i].args.kwonlyargs.is_empty()
            && self.functions[i].args.vararg.is_none()
            && self.functions[i].args.kwarg.is_none()
            && let [Stmt::Expr(stmt)] = self.functions[i].body
            && let Expr::Call(call) = stmt.value.as_ref()
            && call.args.is_empty()
            && call.keywords.is_empty()
            && let Expr::Name(name) = call.func.as_ref()
            && let Some(Origin::Function(next)) =
                self.scopes[0].bindings.get(name.id.as_str()).cloned()
            && self.functions[next].steps.is_none()
            && self.functions[next].parent == 0
        {
            if !chain.insert(i) {
                return;
            }
            self.remaining -= 1;
            self.visited.insert(i);
            i = next;
        }
        if self.remaining == 0 || self.active.len() >= 48 || !self.active.insert(i) {
            return;
        }
        self.remaining -= 1;
        self.visited.insert(i);
        let Function {
            args,
            body,
            params,
            parent,
            ..
        } = self.functions[i];
        let saved = self.scopes.split_off((parent + 1).min(self.scopes.len()));
        self.scopes.push(Scope::default());
        self.type_params(params, false);
        self.bind_parameters(args);
        self.block(body);
        self.deferred(self.scopes.len() - 1);
        self.scopes.pop();
        self.scopes.extend(saved);
        self.active.remove(&i);
    }
    pub(super) fn bind_parameters(&mut self, args: &ast::Arguments) {
        for arg in args
            .args
            .iter()
            .chain(&args.posonlyargs)
            .chain(&args.kwonlyargs)
        {
            self.bind(arg.def.arg.as_str(), Origin::Unknown)
        }
        for arg in args.vararg.iter().chain(&args.kwarg) {
            self.bind(arg.arg.as_str(), Origin::Unknown)
        }
    }
    fn definition(
        &mut self,
        name: &str,
        args: &'a ast::Arguments,
        body: &'a [Stmt],
        params: &'a [ast::TypeParam],
        decorators: &[Expr],
        returns: Option<&'a Expr>,
    ) {
        for expr in decorators {
            self.expr(expr, "");
        }
        let has_params = !params.is_empty();
        if has_params {
            self.scopes.push(Scope {
                annotation: true,
                ..Scope::default()
            });
            self.type_params(params, true);
        }
        for arg in args
            .args
            .iter()
            .chain(&args.posonlyargs)
            .chain(&args.kwonlyargs)
        {
            if let Some(ann) = &arg.def.annotation {
                self.defer(ann, "type")
            }
            if let Some(value) = &arg.default {
                self.expr(value, "");
            }
        }
        for arg in args.vararg.iter().chain(&args.kwarg) {
            if let Some(ann) = &arg.annotation {
                self.defer(ann, "type")
            }
        }
        if let Some(ann) = returns {
            self.defer(ann, "return")
        }
        if has_params {
            self.deferred(self.scopes.len() - 1);
            self.scopes.pop();
        }
        let id = self.functions.len();
        self.functions.push(Function {
            first_write: self.writes.len(),
            steps: generators::plan(body),
            args,
            body,
            params,
            parent: self.scopes.len() - 1,
        });
        self.bind(name, Origin::Function(id));
    }
    pub(super) fn stmt(&mut self, node: &'a Stmt) {
        match node {
            Stmt::FunctionDef(n) => self.definition(
                n.name.as_str(),
                &n.args,
                &n.body,
                &n.type_params,
                &n.decorator_list,
                n.returns.as_deref(),
            ),
            Stmt::AsyncFunctionDef(n) => self.definition(
                n.name.as_str(),
                &n.args,
                &n.body,
                &n.type_params,
                &n.decorator_list,
                n.returns.as_deref(),
            ),
            Stmt::ClassDef(n) => {
                self.invalidate();
                for expr in &n.decorator_list {
                    self.expr(expr, "");
                }
                let name = n.name.as_str();
                self.declare(name, "class");
                self.scopes.push(Scope {
                    class: true,
                    ..Scope::default()
                });
                self.type_params(&n.type_params, true);
                for base in &n.bases {
                    self.expr(base, "base");
                }
                for key in &n.keywords {
                    self.expr(&key.value, "");
                }
                self.block(&n.body);
                let parent = self.scopes.len() - 2;
                self.scopes[parent]
                    .bindings
                    .insert(name.into(), Origin::Class(offset(n)));
                self.deferred(self.scopes.len() - 1);
                let scope = self.scopes.pop().unwrap();
                let id = offset(n);
                for (key, value) in scope.bindings {
                    self.attributes.insert(format!("#{id}.{key}"), value);
                }
                self.bind(name, Origin::Class(id));
            }
            Stmt::Import(n) => {
                for item in &n.names {
                    let path = item.name.as_str();
                    let name = path.split('.').next().unwrap();
                    if let Some(alias) = &item.asname {
                        self.bind(alias.as_str(), Origin::Module(path.into()));
                    } else {
                        self.bind(name, Origin::Module(name.into()));
                    }
                }
            }
            Stmt::ImportFrom(n) => {
                let module = format!(
                    "{}{}",
                    ".".repeat(n.level.map_or(0, |i| i.to_usize())),
                    n.module.as_ref().map_or("", |n| n.as_str())
                );
                for item in &n.names {
                    let name = item.name.as_str();
                    let path = if module.ends_with('.') {
                        format!("{module}{name}")
                    } else {
                        format!("{module}.{name}")
                    };
                    if !known_export(&module, name, self.allowed) && !self.modules.contains(&path) {
                        self.record(name, offset(item), "import")
                    }
                    let origin = self.imported(path);
                    self.bind(item.asname.as_ref().map_or(name, |s| s.as_str()), origin);
                }
            }
            Stmt::Assign(n) => {
                let alias = self.scopes.len() == 1 && self.implicit(&n.value, false);
                let value = self.expr(&n.value, if alias { "implicit" } else { "" });
                for target in &n.targets {
                    let mut item = value.clone();
                    if alias && let Expr::Name(key) = target {
                        self.declare(key.id.as_str(), "type");
                        if !matches!(item, Origin::Class(_)) {
                            item = Origin::Generic;
                        }
                    }
                    self.assign(target, item);
                }
            }
            Stmt::AnnAssign(n) => {
                if let Some(value) = &n.value {
                    let alias = self.typing(&n.annotation) == "TypeAlias";
                    let mut origin = self.expr(value, if alias { "type" } else { "" });
                    if alias && let Expr::Name(key) = n.target.as_ref() {
                        self.declare(key.id.as_str(), "type");
                        if !matches!(origin, Origin::Class(_)) {
                            origin = Origin::Generic;
                        }
                    }
                    self.assign(&n.target, origin);
                }
                self.defer(&n.annotation, "type");
            }
            Stmt::TypeAlias(n) => {
                if let Expr::Name(key) = n.name.as_ref() {
                    self.declare(key.id.as_str(), "type");
                    let origin = match self.origin(&n.value) {
                        Origin::Class(id) => Origin::Class(id),
                        _ if n.type_params.is_empty() => Origin::Alias(offset(n.value.as_ref())),
                        _ => Origin::Generic,
                    };
                    self.bind(key.id.as_str(), origin);
                    if n.type_params.is_empty() {
                        self.defer(&n.value, "type")
                    } else {
                        self.scopes.push(Scope::default());
                        self.type_params(&n.type_params, true);
                        self.expr(&n.value, "type");
                        self.deferred(self.scopes.len() - 1);
                        self.scopes.pop();
                    }
                }
            }
            Stmt::Delete(n) => {
                self.invalidate();
                for target in &n.targets {
                    if let Expr::Name(name) = target {
                        let i = self.target(name.id.as_str());
                        self.scopes[i].bindings.remove(name.id.as_str());
                    } else if let Expr::Subscript(sub) = target
                        && let Origin::Collection(id) = self.origin(&sub.value)
                    {
                        self.collections[id].remove(Some(&sub.slice));
                    }
                }
            }
            Stmt::Expr(n) => {
                self.expr(&n.value, "");
            }
            Stmt::Return(n) => {
                self.opt(n.value.as_deref(), "");
            }
            Stmt::If(n) => {
                self.expr(&n.test, "");
                let truth = expressions::truth(&n.test);
                if truth != Some(false) {
                    self.block(&n.body);
                }
                if truth != Some(true) {
                    self.block(&n.orelse);
                }
            }
            Stmt::While(n) => {
                self.expr(&n.test, "");
                self.block(&n.body);
                self.block(&n.orelse);
            }
            Stmt::Raise(n) => {
                self.opt(n.exc.as_deref(), "");
                self.opt(n.cause.as_deref(), "");
            }
            Stmt::Assert(n) => {
                self.expr(&n.test, "");
                self.opt(n.msg.as_deref(), "");
            }
            Stmt::AugAssign(n) => {
                self.expr(&n.target, "");
                self.expr(&n.value, "");
            }
            Stmt::Try(n) => self.handlers(&n.body, &n.handlers, &n.orelse, &n.finalbody),
            Stmt::TryStar(n) => self.handlers(&n.body, &n.handlers, &n.orelse, &n.finalbody),
            Stmt::For(n) => self.for_body(&n.iter, &n.target, &n.body, &n.orelse),
            Stmt::AsyncFor(n) => self.for_body(&n.iter, &n.target, &n.body, &n.orelse),
            Stmt::With(n) => self.with_body(&n.items, &n.body),
            Stmt::AsyncWith(n) => self.with_body(&n.items, &n.body),
            Stmt::Match(n) => {
                self.expr(&n.subject, "");
                for case in &n.cases {
                    self.pattern(&case.pattern);
                    self.opt(case.guard.as_deref(), "");
                    self.block(&case.body);
                }
            }
            Stmt::Global(_)
            | Stmt::Nonlocal(_)
            | Stmt::Pass(_)
            | Stmt::Break(_)
            | Stmt::Continue(_) => {}
        }
    }
    fn pattern(&mut self, pat: &ast::Pattern) {
        use ast::Pattern::*;
        match pat {
            MatchClass(n) => {
                self.expr(&n.cls, "type");
                for p in n.patterns.iter().chain(&n.kwd_patterns) {
                    self.pattern(p)
                }
            }
            MatchAs(n) => {
                if let Some(p) = &n.pattern {
                    self.pattern(p)
                }
                if let Some(name) = &n.name {
                    self.bind(name.as_str(), Origin::Value)
                }
            }
            MatchOr(n) => {
                for p in &n.patterns {
                    self.pattern(p)
                }
            }
            MatchSequence(n) => {
                for p in &n.patterns {
                    self.pattern(p)
                }
            }
            MatchStar(n) => {
                if let Some(name) = &n.name {
                    self.bind(name.as_str(), Origin::Value)
                }
            }
            MatchMapping(n) => {
                for p in &n.patterns {
                    self.pattern(p)
                }
                if let Some(name) = &n.rest {
                    self.bind(name.as_str(), Origin::Value)
                }
            }
            MatchValue(n) => {
                self.expr(&n.value, "");
            }
            MatchSingleton(_) => {}
        }
    }
    fn for_body(&mut self, iter: &Expr, target: &Expr, body: &'a [Stmt], otherwise: &'a [Stmt]) {
        let source = self.expr(iter, "");
        if self.consume(&source, false) > 0 {
            self.assign(target, Origin::Unknown);
            self.block(body);
        }
        self.block(otherwise);
    }
    fn with_body(&mut self, items: &[ast::WithItem], body: &'a [Stmt]) {
        for item in items {
            self.expr(&item.context_expr, "");
            if let Some(target) = &item.optional_vars {
                self.assign(target, Origin::Unknown)
            }
        }
        self.block(body);
    }
    fn handlers(
        &mut self,
        body: &'a [Stmt],
        handlers: &'a [ast::ExceptHandler],
        otherwise: &'a [Stmt],
        finally: &'a [Stmt],
    ) {
        self.block(body);
        for ast::ExceptHandler::ExceptHandler(h) in handlers {
            self.opt(h.type_.as_deref(), "type");
            if let Some(n) = &h.name {
                self.bind(n.as_str(), Origin::Value);
            }
            self.block(&h.body);
            if let Some(n) = &h.name {
                self.invalidate();
                let i = self.target(n.as_str());
                self.scopes[i].bindings.remove(n.as_str());
                self.scopes[i].locals.insert(n.to_string());
            }
        }
        self.block(otherwise);
        self.block(finally);
    }
}
