//! Mutable containers have identities. Aliases share length and key evidence.
//! Large ranges contribute their cardinality without allocating their elements.
use super::*;

#[derive(Clone, Default)]
pub(super) struct Collection {
    pub(super) len: usize,
    pub(super) list: bool,
    pub(super) elements: Rc<[Origin]>,
    pub(super) keys: BTreeSet<String>,
}

pub(super) fn literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::UnaryOp(n) if n.op == ast::UnaryOp::USub => {
            Some(format!("-{}", literal(&n.operand)?))
        }
        Expr::Constant(n) => Some(match &n.value {
            Constant::Bool(value) => usize::from(*value).to_string(),
            Constant::Int(number) => number.to_string(),
            Constant::Float(number) => number.to_string(),
            value => format!("{value:?}"),
        }),
        _ => None,
    }
}

pub(super) fn range_len(args: &[Expr]) -> usize {
    let number = |arg: &Expr| literal(arg)?.parse::<i128>().ok();
    let (start, end, step) = match args {
        [end] => (Some(0), number(end), Some(1)),
        [start, end] => (number(start), number(end), Some(1)),
        [start, end, step] => (number(start), number(end), number(step)),
        _ => return 1,
    };
    let (Some(start), Some(end), Some(step)) = (start, end, step) else {
        return 1;
    };
    if step == 0 || step > 0 && start >= end || step < 0 && start <= end {
        return 0;
    }
    usize::try_from(start.abs_diff(end).div_ceil(step.unsigned_abs())).unwrap_or(usize::MAX)
}

impl Collection {
    pub(super) fn put(&mut self, key: &Expr) {
        if !self.list && literal(key).is_none_or(|key| self.keys.insert(key)) {
            self.len = self.len.saturating_add(1);
        }
    }
    pub(super) fn remove(&mut self, key: Option<&Expr>) {
        if self.list
            || key
                .and_then(literal)
                .is_none_or(|key| self.keys.remove(&key))
        {
            self.len = self.len.saturating_sub(1);
        }
    }
}

impl Visitor<'_> {
    pub(super) fn new_collection(&mut self, value: Collection) -> Origin {
        let id = self.collections.len();
        self.collections.push(value);
        Origin::Collection(id)
    }
    pub(super) fn list(&mut self, len: usize) -> Origin {
        self.new_collection(Collection {
            list: true,
            len,
            ..Collection::default()
        })
    }
    fn mutation(&mut self, id: usize) {
        for call in &mut self.effects {
            if id < call.first_collection {
                call.repeatable = false;
            }
        }
    }
    pub(super) fn assign_index(&mut self, sub: &ast::ExprSubscript, value: &Origin) {
        let target = self.expr(&sub.value, "");
        if let Origin::Collection(id) = target {
            self.mutation(id);
        }
        self.expr(&sub.slice, "");
        if let Expr::Slice(slice) = sub.slice.as_ref() {
            // An extended slice assignment cannot change the list length.
            if slice.step.is_some() {
                return;
            }
            let len = self.consume(value, false);
            if let Origin::Collection(id) = target {
                self.collections[id].len = len;
            }
        } else if let Origin::Collection(id) = target {
            self.collections[id].put(&sub.slice);
        }
    }
    pub(super) fn method(
        &mut self,
        receiver: Origin,
        method: &str,
        args: &[Expr],
        first: &Origin,
    ) -> Origin {
        if matches!(receiver, Origin::Unknown | Origin::CallResult) && method == "copy" {
            return receiver;
        }
        if matches!(receiver, Origin::Unknown | Origin::CallResult) && method == "extend" {
            self.consume(first, false);
        }
        let Origin::Collection(id) = receiver else {
            return Origin::Value;
        };
        self.mutation(id);
        let list = self.collections[id].list;
        match method {
            "extend" if list => {
                let n = self.consume(first, false);
                self.collections[id].len = self.collections[id].len.saturating_add(n);
            }
            "append" | "insert" if list => {
                self.collections[id].len = self.collections[id].len.saturating_add(1)
            }
            "discard" | "pop" | "popitem" | "remove" => self.collections[id].remove(args.first()),
            "add" => {
                if let Some(key) = args.first() {
                    self.collections[id].put(key);
                }
            }
            "clear" => {
                self.collections[id] = Collection {
                    list,
                    ..Collection::default()
                }
            }
            "copy" if list => return self.list(self.collections[id].len),
            _ => (),
        }
        Origin::Value
    }
}
