use super::collections::Collection;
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
                if (!local || self.scopes.len() == 1)
                    && (builtin_type(name.id.as_str())
                        || matches!(
                            name.id.as_str(),
                            "range" | "min" | "max" | "sorted" | "next" | "sum" | "any" | "all"
                        ))
                {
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
                    self.invalidate();
                    self.attributes.insert(key, value);
                }
                return;
            }
            Expr::Subscript(sub) => {
                self.assign_index(sub, &value);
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
        let paired = match value {
            Origin::Sequence(values) => values,
            Origin::Collection(id) => self.collections[id].elements.clone(),
            _ => {
                self.consume(&value, false);
                Rc::default()
            }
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
        let mut receiver = None;
        let function = if let Expr::Attribute(attr) = call.func.as_ref() {
            let owner = self.expr(&attr.value, "");
            if attr.attr.as_str() == "__value__"
                && let Origin::Alias(index) = owner
            {
                self.first_access(index);
            }
            receiver = Some((owner, attr.attr.as_str()));
            self.origin(callee)
        } else {
            self.expr(&call.func, "")
        };
        let mut first = Origin::Value;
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
            if i == 0 {
                first = item;
            } else if i == 1
                && matches!(&function,Origin::Imported(path) if path=="builtins.list.extend")
            {
                self.consume(&item, false);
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
            return self.invoke(id);
        }
        if let Origin::Class(id) = function {
            return Origin::Instance(id);
        }
        if let Origin::Imported(ref path) = function
            && let Some(builtin) = path.strip_prefix("builtins.")
        {
            match builtin {
                "list" | "sorted" | "set" | "tuple" | "frozenset" | "dict" => {
                    let n = if call.args.is_empty() {
                        0
                    } else {
                        self.consume(&first, false)
                    };
                    return if matches!(builtin, "list" | "sorted") {
                        self.list(n)
                    } else {
                        self.new_collection(Collection {
                            len: n,
                            ..Collection::default()
                        })
                    };
                }
                "next" => {
                    self.consume(&first, true);
                }
                "min" | "max" | "sum" | "any" | "all"
                    if call.args.len() == 1
                        && !matches!(call.args.first(), Some(Expr::Starred(_))) =>
                {
                    self.consume(&first, false);
                }
                "range" => return Origin::Count(collections::range_len(&call.args)),
                _ => (),
            }
        }
        if matches!(function, Origin::Unknown)
            && matches!(callee,Expr::Name(n) if self.resolve(n.id.as_str()).0.is_none())
        {
            return Origin::CallResult;
        }
        if let Some((owner, method)) = receiver {
            return self.method(owner, method, &call.args, &first);
        }
        if typing_factory(&factory) {
            Origin::Generic
        } else {
            Origin::Value
        }
    }
    fn comprehension(&mut self, items: &[ast::Comprehension], values: &[&Expr]) -> usize {
        self.scopes.push(Scope {
            comprehension: true,
            ..Scope::default()
        });
        let mut count = 1usize;
        for item in items {
            let source = self.expr(&item.iter, "");
            count = count.saturating_mul(self.consume(&source, false));
            if count == 0 {
                break;
            }
            self.assign(&item.target, Origin::Value);
            for filter in &item.ifs {
                self.expr(filter, "");
            }
        }
        if count != 0 {
            for value in values {
                self.expr(value, "");
            }
        }
        self.scopes.pop();
        count
    }
    pub(super) fn expr(&mut self, expr: &Expr, ctx: &'static str) -> Origin {
        match expr {
            Expr::Name(n) => {
                for call in &mut self.effects {
                    if call.repeatable && !call.writes.contains(n.id.as_str()) {
                        call.reads.insert(n.id.to_string());
                    }
                }
                if !ctx.is_empty() {
                    self.record(n.id.as_str(), offset(n), ctx);
                }
                return self.origin(expr);
            }
            Expr::Attribute(n) => {
                let receiver = self.expr(&n.value, ctx);
                if n.attr.as_str() == "__value__"
                    && let Origin::Alias(index) = receiver
                {
                    self.first_access(index);
                }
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
                if matches!(n.slice.as_ref(), Expr::Slice(_)) {
                    match origin {
                        Origin::Collection(i) if self.collections[i].list => {
                            return self.list(self.collections[i].len);
                        }
                        Origin::Unknown | Origin::CallResult => return origin,
                        _ => (),
                    }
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
                let left = self.expr(&n.left, ctx);
                let right = self.expr(&n.right, ctx);
                let length = |origin| match origin {
                    Origin::Collection(i) if self.collections[i].list => {
                        Some(self.collections[i].len)
                    }
                    _ => None,
                };
                let repeated = |len: usize, factor: &Expr| {
                    let times = collections::literal(factor)
                        .and_then(|s| s.parse::<isize>().ok())
                        .map_or(1, |n| n.max(0) as usize);
                    len.saturating_mul(times)
                };
                match (n.op, length(left), length(right)) {
                    (ast::Operator::Add, Some(a), Some(b)) => {
                        return self.list(a.saturating_add(b));
                    }
                    (ast::Operator::Mult, Some(a), None) => {
                        return self.list(repeated(a, &n.right));
                    }
                    (ast::Operator::Mult, None, Some(b)) => return self.list(repeated(b, &n.left)),
                    _ => (),
                }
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
                let elements = n
                    .elts
                    .iter()
                    .map(|item| self.expr(item, ctx))
                    .collect::<Rc<[_]>>();
                return self.new_collection(Collection {
                    list: true,
                    len: elements.len(),
                    elements,
                    ..Collection::default()
                });
            }
            Expr::Dict(n) => {
                let mut collection = Collection::default();
                for (key, value) in n.keys.iter().zip(&n.values) {
                    if let Some(key) = key {
                        self.expr(key, ctx);
                        collection.put(key);
                    }
                    self.expr(value, ctx);
                }
                return self.new_collection(collection);
            }
            Expr::Set(n) => {
                let mut collection = Collection::default();
                for item in &n.elts {
                    self.expr(item, ctx);
                    collection.put(item);
                }
                return self.new_collection(collection);
            }
            Expr::ListComp(n) => {
                let len = self.comprehension(&n.generators, &[&n.elt]);
                return self.list(len);
            }
            Expr::DictComp(n) => {
                let len = self.comprehension(&n.generators, &[&n.key, &n.value]);
                return Origin::Count(len);
            }
            Expr::SetComp(n) => {
                let len = self.comprehension(&n.generators, &[&n.elt]);
                return Origin::Count(len);
            }
            Expr::GeneratorExp(n) => return self.generator_expression(n),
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
                let mut nested = Vec::new();
                while self.scopes.last().is_some_and(|s| s.comprehension) {
                    nested.push(self.scopes.pop().unwrap());
                }
                self.assign(&n.target, value.clone());
                self.scopes.extend(nested.into_iter().rev());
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
