use super::*;

fn root(expr: &Expr) -> Option<&ast::ExprName> {
    match expr {
        Expr::Name(name) => Some(name),
        Expr::Attribute(attr) => root(&attr.value),
        Expr::Subscript(sub) => root(&sub.value),
        _ => None,
    }
}
fn known_generic(name: &str) -> bool {
    builtin_generic(name)
        || matches!(
            name,
            "Dict"
                | "List"
                | "Set"
                | "Tuple"
                | "FrozenSet"
                | "Union"
                | "Optional"
                | "Callable"
                | "Sequence"
                | "Mapping"
                | "Iterable"
                | "Iterator"
                | "ClassVar"
                | "Final"
                | "Awaitable"
                | "Coroutine"
                | "Generator"
                | "AsyncIterator"
                | "AsyncIterable"
                | "Type"
                | "Generic"
                | "Protocol"
                | "NamedTuple"
                | "TypedDict"
                | "Deque"
                | "DefaultDict"
                | "Counter"
                | "OrderedDict"
                | "NewType"
                | "Literal"
                | "Annotated"
                | "collections.deque"
                | "collections.defaultdict"
                | "typing.IO"
                | "weakref.ref"
        )
}
impl Visitor<'_> {
    pub(super) fn imported(&self, path: String) -> Origin {
        self.attributes.get(&path).cloned().unwrap_or_else(|| {
            if self.modules.contains(&path) {
                Origin::Module(path)
            } else {
                Origin::Imported(path)
            }
        })
    }
    fn key(&self, attr: &ast::ExprAttribute) -> Option<String> {
        let key = match self.origin(&attr.value) {
            Origin::Class(id) | Origin::Instance(id) => format!("#{id}"),
            Origin::Module(path) | Origin::Imported(path) => path,
            _ => return None,
        };
        Some(format!("{key}.{}", attr.attr))
    }
    pub(super) fn origin(&self, expr: &Expr) -> Origin {
        match expr {
            Expr::Name(name) => {
                let (bound, local) = self.resolve(name.id.as_str());
                if let Some(origin) = bound {
                    return origin.clone();
                }
                if !local && builtin_type(name.id.as_str()) {
                    return Origin::Imported(format!("builtins.{}", name.id));
                }
                Origin::Unknown
            }
            Expr::Attribute(attr) => self
                .key(attr)
                .map_or(Origin::Unknown, |path| self.imported(path)),
            Expr::Subscript(sub) => self.origin(&sub.value),
            _ => Origin::Value,
        }
    }
    pub(super) fn typing(&self, expr: &Expr) -> String {
        if let Expr::Constant(ast::ExprConstant {
            value: Constant::Str(value),
            ..
        }) = expr
        {
            if let Ok(node) = Expr::parse(value.trim(), "type marker")
                && !matches!(node, Expr::Constant(_))
            {
                return self.typing(&node);
            }
            return String::new();
        }
        if let Origin::Imported(path) = self.origin(expr)
            && let Some(("typing" | "typing_extensions", target)) = path.rsplit_once('.')
        {
            return target.to_string();
        }
        if let Expr::Name(name) = expr
            && matches!(
                name.id.as_str(),
                "TypeAlias" | "Literal" | "NewType" | "Annotated"
            )
            && matches!(self.resolve(name.id.as_str()), (None, false))
        {
            return name.id.to_string();
        }
        String::new()
    }
    fn generic(&self, expr: &Expr, operand: bool) -> Option<(String, bool)> {
        let key = match expr {
            Expr::Name(n) => n.id.as_str(),
            Expr::Attribute(n) => n.attr.as_str(),
            _ => return None,
        };
        match self.origin(expr) {
            Origin::Generic | Origin::Class(_) => Some((key.into(), true)),
            Origin::Imported(path) => {
                let (module, name) = path.rsplit_once('.')?;
                if known_generic(&path) {
                    return Some((path, true));
                }
                if name.contains(char::is_uppercase)
                    && !name.contains(char::is_lowercase)
                    && (matches!(
                        module.split('.').next(),
                        Some("subprocess" | "typing" | "sys" | "os" | "builtins" | "types")
                    ) || !self.classes.contains(name))
                {
                    return None;
                }
                if name.starts_with(char::is_uppercase)
                    || module == "builtins"
                        && (builtin_generic(name) || operand && builtin_type(name))
                {
                    Some((name.into(), true))
                } else {
                    None
                }
            }
            Origin::Unknown if key.starts_with(char::is_uppercase) => Some((key.into(), false)),
            _ => None,
        }
    }
    pub(super) fn implicit(&self, expr: &Expr, operand: bool) -> bool {
        match expr {
            Expr::BinOp(node) if node.op == ast::Operator::BitOr => {
                let mut any = false;
                for part in [&node.left, &node.right] {
                    if !matches!(
                        part.as_ref(),
                        Expr::Constant(ast::ExprConstant {
                            value: Constant::None,
                            ..
                        })
                    ) {
                        any = true;
                        if !self.implicit(part, true) {
                            return false;
                        }
                    }
                }
                any
            }
            Expr::Call(call) => {
                typing_factory(&self.typing(&call.func))
                    || matches!(call.func.as_ref(),Expr::Name(n) if matches!(n.id.as_str(),"Literal"|"Annotated"))
            }
            Expr::Subscript(sub) => {
                let Some((name, declared)) = self.generic(&sub.value, false) else {
                    return false;
                };
                let known = known_generic(&name);
                if name == "Literal" {
                    return true;
                }
                let args = match sub.slice.as_ref() {
                    Expr::Tuple(t) => t.elts.as_slice(),
                    expr => std::slice::from_ref(expr),
                };
                for arg in args
                    .iter()
                    .take(if name == "Annotated" { 1 } else { args.len() })
                {
                    if let Expr::Constant(ast::ExprConstant {
                        value: Constant::Str(text),
                        ..
                    }) = arg
                    {
                        let Ok(parsed) = Expr::parse(text.trim(), "type argument") else {
                            return false;
                        };
                        if known && matches!(parsed, Expr::Name(_))
                            || matches!(
                                parsed,
                                Expr::Constant(ast::ExprConstant {
                                    value: Constant::None,
                                    ..
                                })
                            )
                        {
                            continue;
                        }
                        if !self.implicit(&parsed, true) {
                            return false;
                        }
                    }
                }
                known
                    || args.first().is_some_and(|arg| match arg {
                        Expr::Constant(c) => {
                            matches!(c.value, Constant::None | Constant::Ellipsis)
                                || declared && matches!(c.value, Constant::Str(_))
                        }
                        _ => self.implicit(arg, true),
                    })
            }
            _ => operand && self.generic(expr, true).is_some(),
        }
    }
    pub(super) fn assign(&mut self, target: &Expr, value: Origin) {
        let items = match target {
            Expr::Name(n) => {
                self.bind(n.id.as_str(), value);
                return;
            }
            Expr::Attribute(attr) => {
                if let Some(key) = self.key(attr) {
                    self.attributes.insert(key, value);
                }
                return;
            }
            Expr::List(items) => &items.elts,
            Expr::Tuple(items) => &items.elts,
            Expr::Starred(item) => {
                self.assign(&item.value, value);
                return;
            }
            _ => return,
        };
        let paired = if let Origin::Sequence(values) = value {
            values
        } else {
            Vec::new()
        };
        for (i, item) in items.iter().enumerate() {
            let origin = paired.get(i).cloned().unwrap_or_default();
            if let Expr::Name(name) = item
                && matches!(origin, Origin::Generic)
            {
                self.declare(name.id.as_str(), "type");
            }
            self.assign(item, origin);
        }
    }
    pub(super) fn opt(&mut self, expr: Option<&Expr>, ctx: &'static str) {
        if let Some(node) = expr {
            self.expr(node, ctx);
        }
    }
    fn arguments(&mut self, call: &ast::ExprCall) -> Origin {
        let mut callee = call.func.as_ref();
        while let Expr::Subscript(sub) = callee {
            callee = &sub.value;
        }
        if let Some(name) = root(callee) {
            self.record(
                name.id.as_str(),
                offset(name),
                if matches!(callee, Expr::Name(_)) {
                    "ctor"
                } else {
                    "receiver"
                },
            );
        }
        let factory = self.typing(&call.func);
        let function = self.expr(&call.func, "");
        for (i, arg) in call.args.iter().enumerate() {
            let ctx = if i == 1 && factory == "NewType" || i > 0 && factory == "TypeVar" {
                "type"
            } else if i == 1
                && matches!(callee,Expr::Name(n) if matches!(n.id.as_str(),"isinstance"|"issubclass"))
            {
                "isinstance"
            } else {
                ""
            };
            let item = self.expr(arg, ctx);
            if let Origin::Generator(writes) = item
                && i == 0
                && matches!(callee,Expr::Attribute(a) if a.attr.as_str()=="extend"&&matches!(self.origin(&a.value),Origin::Sequence(_)))
            {
                for (name, value) in writes {
                    self.bind(&name, value)
                }
            }
        }
        for key in &call.keywords {
            let annotation = matches!(
                factory.as_str(),
                "TypeVar" | "ParamSpec" | "TypeVarTuple" | "NewType"
            ) && key
                .arg
                .as_ref()
                .is_some_and(|name| matches!(name.as_str(), "bound" | "default" | "tp"));
            self.expr(&key.value, if annotation { "type" } else { "" });
        }
        if let Origin::Function(id) = function {
            self.function(id)
        }
        if let Origin::Class(id) = function {
            return Origin::Instance(id);
        }
        if matches!(function,Origin::Imported(ref n) if n=="builtins.list") {
            return Origin::Sequence(Vec::new());
        }
        if typing_factory(&factory) {
            Origin::Generic
        } else {
            Origin::Value
        }
    }
    fn comprehension(&mut self, items: &[ast::Comprehension], values: &[&Expr]) {
        self.scopes.push(Scope::default());
        for item in items {
            self.expr(&item.iter, "");
            self.assign(&item.target, Origin::Value);
            for filter in &item.ifs {
                self.expr(filter, "");
            }
        }
        for value in values {
            self.expr(value, "");
        }
        self.scopes.pop();
    }
    pub(super) fn expr(&mut self, expr: &Expr, ctx: &'static str) -> Origin {
        match expr {
            Expr::Name(n) => {
                if !ctx.is_empty() {
                    self.record(n.id.as_str(), offset(n), ctx);
                }
                return self.origin(expr);
            }
            Expr::Attribute(n) => {
                self.expr(&n.value, ctx);
                return self.origin(expr);
            }
            Expr::Subscript(n) => {
                let key = self.typing(&n.value);
                let context = if ctx.is_empty() && self.generic(&n.value, false).is_some() {
                    "implicit"
                } else {
                    ctx
                };
                let origin = self.expr(&n.value, ctx);
                if key == "Annotated"
                    && let Expr::Tuple(tuple) = n.slice.as_ref()
                {
                    for (i, arg) in tuple.elts.iter().enumerate() {
                        self.expr(arg, if i == 0 { context } else { "" });
                    }
                } else {
                    self.expr(&n.slice, if key == "Literal" { "" } else { context });
                }
                if matches!(origin, Origin::Class(_) | Origin::Imported(_)) {
                    return origin;
                }
            }
            Expr::Call(call) => return self.arguments(call),
            Expr::Constant(c) => {
                if matches!(ctx, "type" | "base" | "return")
                    && self.quoted.is_none()
                    && let Constant::Str(text) = &c.value
                {
                    self.forwards.push((
                        self.scopes.len() - 1,
                        offset(expr),
                        u32::from(expr.end()) as usize,
                        text.clone(),
                        ctx,
                    ));
                }
            }
            Expr::BinOp(n) => {
                self.expr(&n.left, ctx);
                self.expr(&n.right, ctx);
            }
            Expr::BoolOp(n) => {
                for value in &n.values {
                    self.expr(value, ctx);
                }
            }
            Expr::UnaryOp(n) => {
                self.expr(&n.operand, ctx);
            }
            Expr::Compare(n) => {
                self.expr(&n.left, ctx);
                for value in &n.comparators {
                    self.expr(value, ctx);
                }
            }
            Expr::Slice(n) => {
                self.opt(n.lower.as_deref(), ctx);
                self.opt(n.upper.as_deref(), ctx);
                self.opt(n.step.as_deref(), ctx);
            }
            Expr::Tuple(n) => {
                return Origin::Sequence(n.elts.iter().map(|item| self.expr(item, ctx)).collect());
            }
            Expr::List(n) => {
                return Origin::Sequence(n.elts.iter().map(|item| self.expr(item, ctx)).collect());
            }
            Expr::Dict(n) => {
                for (key, value) in n.keys.iter().zip(&n.values) {
                    self.opt(key.as_ref(), ctx);
                    self.expr(value, ctx);
                }
            }
            Expr::Set(n) => {
                for item in &n.elts {
                    self.expr(item, ctx);
                }
            }
            Expr::ListComp(n) => self.comprehension(&n.generators, &[&n.elt]),
            Expr::DictComp(n) => self.comprehension(&n.generators, &[&n.key, &n.value]),
            Expr::SetComp(n) => self.comprehension(&n.generators, &[&n.elt]),
            Expr::GeneratorExp(n) => {
                self.comprehension(&n.generators, &[&n.elt]);
                let mut changes = Vec::new();
                if let Expr::NamedExpr(item) = n.elt.as_ref()
                    && let Expr::Name(name) = item.target.as_ref()
                {
                    changes.push((name.id.to_string(), self.origin(&item.value)));
                }
                return Origin::Generator(changes);
            }
            Expr::Await(n) => {
                self.expr(&n.value, ctx);
            }
            Expr::Starred(n) => return self.expr(&n.value, ctx),
            Expr::Yield(n) => self.opt(n.value.as_deref(), ctx),
            Expr::YieldFrom(n) => {
                self.expr(&n.value, ctx);
            }
            Expr::JoinedStr(n) => {
                for value in &n.values {
                    self.expr(value, "");
                }
            }
            Expr::FormattedValue(n) => {
                self.expr(&n.value, "");
                self.opt(n.format_spec.as_deref(), "");
            }
            Expr::IfExp(n) => {
                self.expr(&n.test, "");
                self.expr(&n.body, ctx);
                self.expr(&n.orelse, ctx);
            }
            Expr::NamedExpr(n) => {
                let value = self.expr(&n.value, ctx);
                self.assign(&n.target, value.clone());
                return value;
            }
            Expr::Lambda(n) => {
                self.scopes.push(Scope::default());
                self.bind_parameters(&n.args);
                self.expr(&n.body, ctx);
                self.scopes.pop();
            }
        }
        Origin::Value
    }
}
