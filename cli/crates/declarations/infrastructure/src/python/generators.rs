//! Model lazy evaluation of generator bodies. Resume at the suspended
//! statement and keep the function's local scope between iterations.
use super::*;

pub(super) enum Step<'a> {
    Statement(&'a Stmt),
    Yield(&'a Expr, &'a [Expr]),
    Stop,
}

pub(super) struct Frame<'a> {
    function: usize,
    steps: Rc<[Step<'a>]>,
    scope: Scope,
    pc: usize,
    remaining: usize,
    delegate: Option<Origin>,
    pending: &'a [Expr],
}

pub(super) enum Generator<'a> {
    Body(Box<Frame<'a>>),
    Expression(Box<Expr>, Box<Expr>, Origin, usize),
}

pub(super) fn plan(body: &[Stmt]) -> Option<Rc<[Step<'_>]>> {
    let mut steps = Vec::new();
    collect(body, &mut steps).then(|| steps.into())
}

fn collect<'a>(body: &'a [Stmt], steps: &mut Vec<Step<'a>>) -> bool {
    let mut generator = false;
    for stmt in body {
        let (value, targets) = match stmt {
            Stmt::Expr(n) => (Some(n.value.as_ref()), &[][..]),
            Stmt::Assign(n) => (Some(n.value.as_ref()), n.targets.as_slice()),
            _ => (None, &[][..]),
        };
        match value {
            Some(expr @ (Expr::Yield(_) | Expr::YieldFrom(_))) => {
                generator = true;
                steps.push(Step::Yield(expr, targets));
            }
            _ => match stmt {
                Stmt::Return(_) => steps.push(Step::Stop),
                Stmt::If(n) => {
                    // A conditional return can prevent reaching the next
                    // yield. Only a known-false condition rules that out.
                    let skip = matches!(n.test.as_ref(),Expr::Constant(c) if c.value==Constant::Bool(false));
                    let start = steps.len();
                    generator |= collect(&n.body, steps);
                    if skip {
                        steps.truncate(start);
                    }
                    let start = steps.len();
                    generator |= collect(&n.orelse, steps);
                    if !skip {
                        steps.truncate(start);
                    }
                }
                _ => steps.push(Step::Statement(stmt)),
            },
        }
    }
    generator
}

impl<'a> Visitor<'a> {
    fn generator(&mut self, body: Generator<'a>) -> Origin {
        self.invalidate();
        let index = self.generators.len();
        self.generators.push(Some(body));
        Origin::Generator(index)
    }
    pub(super) fn invoke(&mut self, id: usize) -> Origin {
        let body = self.functions[id].body;
        let Some(steps) = self.functions[id].steps.clone() else {
            self.function(id);
            return Origin::Value;
        };
        self.visited.insert(id);
        self.scopes.push(Scope::default());
        self.bind_parameters(self.functions[id].args);
        self.prepare(body);
        let scope = self.scopes.pop().unwrap();
        self.generator(Generator::Body(Box::new(Frame {
            function: id,
            steps,
            scope,
            pc: 0,
            remaining: 0,
            delegate: None,
            pending: &[],
        })))
    }
    pub(super) fn generator_expression(&mut self, n: &ast::ExprGeneratorExp) -> Origin {
        let source = self.expr(&n.generators[0].iter, "");
        self.generator(Generator::Expression(
            Box::new(n.generators[0].target.clone()),
            n.elt.clone(),
            source,
            self.scopes.len(),
        ))
    }
    fn advance(&mut self, frame: &mut Frame<'a>, one: bool) -> usize {
        let mut yielded = 0usize;
        loop {
            if let Some(source) = frame.delegate.take() {
                frame.remaining = self.consume(&source, one);
                if one && frame.remaining != 0 && matches!(source, Origin::Generator(_)) {
                    frame.delegate = Some(source);
                }
            }
            if frame.remaining != 0 {
                if one {
                    frame.remaining -= 1;
                    return 1;
                }
                yielded = yielded.saturating_add(frame.remaining);
                frame.remaining = 0;
            }
            for target in std::mem::take(&mut frame.pending) {
                self.assign(target, Origin::Value);
            }
            let Some(step) = frame.steps.get(frame.pc) else {
                break;
            };
            frame.pc += 1;
            match step {
                Step::Stop => {
                    frame.pc = frame.steps.len();
                    break;
                }
                Step::Statement(stmt) => self.stmt(stmt),
                Step::Yield(expr, targets) => {
                    frame.pending = targets;
                    if let Expr::YieldFrom(n) = expr {
                        frame.delegate = Some(self.expr(&n.value, ""));
                    } else {
                        self.expr(expr, "");
                        frame.remaining = 1;
                    }
                }
            }
        }
        yielded
    }
    pub(super) fn consume(&mut self, origin: &Origin, one: bool) -> usize {
        let index = match origin {
            Origin::Collection(i) => return self.collections[*i].len,
            Origin::Sequence(items) => return items.len(),
            Origin::Count(n) => return *n,
            Origin::Generator(i) => *i,
            _ => return 1,
        };
        let Some(generator) = self.generators[index].take() else {
            return 0;
        };
        self.invalidate();
        if self.generator_depth >= 48 || self.remaining == 0 {
            return 0;
        }
        self.remaining -= 1;
        self.generator_depth += 1;
        let n = self.resume(index, generator, one);
        self.generator_depth -= 1;
        n
    }
    fn resume(&mut self, index: usize, generator: Generator<'a>, one: bool) -> usize {
        match generator {
            Generator::Expression(target, value, source, level) => {
                let n = self.consume(&source, one);
                if n != 0 {
                    // The assignment expression belongs to the defining scope,
                    // even when another function advances the generator.
                    let saved = self.scopes.split_off(level.min(self.scopes.len()));
                    self.scopes.push(Scope {
                        comprehension: true,
                        ..Scope::default()
                    });
                    self.assign(&target, Origin::Value);
                    self.expr(&value, "");
                    self.scopes.pop();
                    self.scopes.extend(saved);
                    if one && (n > 1 || matches!(source, Origin::Generator(_))) {
                        let rest = if matches!(source, Origin::Generator(_)) {
                            source
                        } else {
                            Origin::Count(n - 1)
                        };
                        self.generators[index] =
                            Some(Generator::Expression(target, value, rest, level));
                    }
                }
                if one { n.min(1) } else { n }
            }
            Generator::Body(mut frame) => {
                let i = frame.function;
                if self.active.len() >= 48 || !self.active.insert(i) {
                    return 0;
                }
                let outer = self
                    .scopes
                    .split_off((self.functions[i].parent + 1).min(self.scopes.len()));
                self.scopes.push(std::mem::take(&mut frame.scope));
                let yielded = self.advance(&mut frame, one);
                frame.scope = self.scopes.pop().unwrap();
                self.scopes.extend(outer);
                self.active.remove(&i);
                if one && yielded != 0 {
                    self.generators[index] = Some(Generator::Body(frame));
                }
                yielded
            }
        }
    }
    // A deferred body still contributes diagnostic sites in its unvisited tail.
    // Its writes must not affect the caller that stopped consuming it.
    pub(super) fn finish_generators(&mut self) {
        for index in 0..self.generators.len() {
            if self.generators[index].is_none() {
                continue;
            }
            let saved = self.scopes.clone();
            let fields = self.attributes.clone();
            self.consume(&Origin::Generator(index), false);
            self.scopes = saved;
            self.attributes = fields;
        }
    }
    pub(super) fn first_access(&mut self, index: usize) {
        self.invalidate();
        if let Some(at) = self
            .pending
            .iter()
            .position(|(_, node, _)| offset(*node) == index)
        {
            let (scope, node, context) = self.pending.remove(at);
            let saved = self.scopes.split_off((scope + 1).min(self.scopes.len()));
            self.expr(node, context);
            self.scopes.extend(saved);
        }
    }
}
