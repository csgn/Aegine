//! The form of a rule body that runs: a flat list of ops in which every name is
//! resolved to an id or index.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use engine_core::{ComponentId, FieldType, Registry, Schema, Value};

use crate::ast::{self, BinaryOp, Name, Stmt, StmtKind, UnaryOp};
use crate::diagnostic::Pos;
use crate::run::value_weight;

/// The declared events, by name.
pub(crate) type Events = BTreeMap<String, Rc<Schema>>;

/// Index of a local, counted from the first one that is visible.
type Local = usize;

pub(crate) struct Expr {
    pub(crate) kind: ExprKind,
    pub(crate) pos: Pos,
}

pub(crate) enum ExprKind {
    Literal(Value),
    Dt,
    SelfEntity,
    Local(Local),
    Field(Field),
    /// Index of the event's field.
    EventField(usize),
    Has(ComponentId),
    /// The target type is `Int` or `Float`.
    Convert(FieldType, Box<Expr>),
    Random(Box<Expr>, Box<Expr>),
    Call(Rc<Function>, Vec<Expr>),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
}

/// A function. Its locals are the parameters and then those of `Step::Let`.
pub(crate) struct Function {
    pub(crate) body: Vec<Step>,
}

pub(crate) struct Step {
    pub(crate) kind: StepKind,
    /// How many steps it counts as, without the block of an `If`.
    pub(crate) cost: usize,
}

pub(crate) enum StepKind {
    /// Adds a local.
    Let(Expr),
    /// Goes on with the block if the condition is true.
    If(Expr, Vec<Step>),
    Return(Expr),
}

/// The functions of a script, by name.
pub(crate) type Functions = BTreeMap<String, Rc<Function>>;

/// A component's field, of the entity the body runs for or of another one.
pub(crate) struct Field {
    /// The local that holds the other entity.
    pub(crate) on: Option<Local>,
    pub(crate) component: ComponentId,
    pub(crate) index: usize,
    pub(crate) pos: Pos,
}

#[derive(PartialEq)]
pub(crate) struct Filter {
    pub(crate) with: Vec<ComponentId>,
    pub(crate) without: Vec<ComponentId>,
}

/// The entities that some ops of a body search by distance.
pub(crate) struct Targets {
    pub(crate) filter: Filter,
    /// The fields with the coordinates.
    pub(crate) fields: Vec<(ComponentId, usize)>,
    /// Whether the body can change the coordinates of an entity.
    pub(crate) can_move: bool,
}

/// A search by distance from the entity the body runs for.
pub(crate) struct Near {
    /// Index in `Code::targets`.
    pub(crate) targets: usize,
    /// Its coordinates. The same fields of the others are theirs.
    pub(crate) center: Vec<Field>,
    pub(crate) radius: Option<Expr>,
}

/// A component to add and the fields that differ from its defaults.
pub(crate) struct Init {
    pub(crate) component: ComponentId,
    pub(crate) fields: Vec<(String, Expr)>,
    /// What the component and its defaults count as towards
    /// `MAX_FRAME_COMMANDS`.
    pub(crate) weight: usize,
}

/// A statement without a body of its own.
pub(crate) enum Action {
    /// Adds a local.
    Let(Expr),
    Assign {
        field: Field,
        op: Option<BinaryOp>,
        value: Expr,
    },
    Emit {
        event: Rc<Schema>,
        /// Values that differ from the defaults, by index of the field.
        fields: Vec<(usize, Expr)>,
        to: Receiver,
    },
    Add(Init),
    Spawn(Vec<Init>),
    Remove(ComponentId),
    Despawn,
}

pub(crate) enum Receiver {
    /// The entity the body runs for.
    SelfEntity,
    Everyone,
    One(Expr),
}

/// One step of a rule body. A flat list can stop at any step and go on later.
pub(crate) enum Op {
    Do(Action, Pos),
    /// Continues at the index if the condition is false.
    JumpIfNot(Expr, usize),
    Jump(usize),
    /// Ends a block: keeps only the first n locals.
    KeepLocals(usize),
    /// Starts a `with` block: adds the target as a local if it matches the
    /// filter, or else continues at `otherwise`.
    Bind {
        target: Expr,
        filter: Filter,
        otherwise: usize,
    },
    /// Starts a loop over the entities that match.
    EachStart(Filter, Pos),
    /// Starts a loop over the entities that are near enough.
    EachNearStart(Near, Pos),
    /// Starts a `nearest` block: adds the entity found as a local, or else
    /// continues at `otherwise`.
    Nearest {
        near: Near,
        otherwise: usize,
        pos: Pos,
    },
    /// Adds the loop's next entity as a local, or ends the loop and continues
    /// at `end`.
    EachNext {
        end: usize,
        pos: Pos,
    },
    /// Stops for a number of seconds.
    Wait(Expr),
    /// Stops until the condition is true.
    WaitUntil(Expr),
}

impl Expr {
    /// How many operations evaluating this takes at most, without those in the
    /// functions it calls. They are counted while they run.
    fn cost(&self) -> usize {
        1 + match &self.kind {
            ExprKind::Convert(_, e) | ExprKind::Unary(_, e) => e.cost(),
            ExprKind::Call(_, args) => args.iter().map(Expr::cost).sum::<usize>(),
            ExprKind::Random(left, right) | ExprKind::Binary(_, left, right) => {
                left.cost() + right.cost()
            }
            _ => 0,
        }
    }
}

impl Init {
    fn cost(&self) -> usize {
        self.fields.iter().map(|(_, e)| e.cost()).sum()
    }
}

impl Near {
    fn cost(&self) -> usize {
        self.center.len() + self.radius.as_ref().map_or(0, Expr::cost)
    }
}

impl Op {
    /// Where the op comes from, if it stands for something in the source.
    pub(crate) fn pos(&self) -> Option<Pos> {
        match self {
            Op::JumpIfNot(e, _) | Op::Wait(e) | Op::WaitUntil(e) => Some(e.pos),
            Op::Bind { target, .. } => Some(target.pos),
            Op::Do(_, pos)
            | Op::EachStart(_, pos)
            | Op::EachNearStart(_, pos)
            | Op::EachNext { pos, .. }
            | Op::Nearest { pos, .. } => Some(*pos),
            Op::Jump(_) | Op::KeepLocals(_) => None,
        }
    }

    /// How many steps the op counts as: one, plus its expressions.
    pub(crate) fn cost(&self) -> usize {
        1 + match self {
            Op::JumpIfNot(e, _) | Op::Wait(e) | Op::WaitUntil(e) => e.cost(),
            Op::Bind { target, filter, .. } => {
                target.cost() + filter.with.len() + filter.without.len()
            }
            Op::EachNearStart(near, _) | Op::Nearest { near, .. } => near.cost(),
            Op::EachStart(..) | Op::EachNext { .. } | Op::Jump(_) | Op::KeepLocals(_) => 0,
            Op::Do(action, _) => match action {
                Action::Let(value) | Action::Assign { value, .. } => value.cost(),
                Action::Emit { fields, to, .. } => {
                    let to = match to {
                        Receiver::One(e) => e.cost(),
                        Receiver::SelfEntity | Receiver::Everyone => 0,
                    };
                    fields.iter().map(|(_, e)| e.cost()).sum::<usize>() + to
                }
                Action::Add(init) => init.cost(),
                Action::Spawn(components) => components.iter().map(|init| 1 + init.cost()).sum(),
                Action::Remove(_) | Action::Despawn => 0,
            },
        }
    }
}

/// A rule body.
pub(crate) struct Code {
    pub(crate) ops: Vec<Op>,
    pub(crate) targets: Vec<Targets>,
}

/// What the names in a checked script stand for.
pub(crate) struct Names<'a> {
    pub(crate) registry: &'a Registry,
    pub(crate) events: &'a Events,
    pub(crate) functions: &'a Functions,
    /// The components looked up so far.
    pub(crate) used: RefCell<BTreeSet<ComponentId>>,
}

const CHECKED: &str = "the checker finds unknown names";

impl Names<'_> {
    pub(crate) fn filter(&self, with: &[Name], without: &[Name]) -> Filter {
        let ids = |names: &[Name]| names.iter().map(|n| self.component(n)).collect();
        Filter {
            with: ids(with),
            without: ids(without),
        }
    }

    pub(crate) fn event(&self, name: &Name) -> &Rc<Schema> {
        &self.events[&name.text]
    }

    fn component(&self, name: &Name) -> ComponentId {
        let id = self.registry.id(&name.text).expect(CHECKED);
        self.used.borrow_mut().insert(id);
        id
    }
}

fn field_index(schema: &Schema, field: &Name) -> usize {
    let mut fields = schema.fields.iter();
    let index = fields.position(|f| f.name == field.text);
    index.expect(CHECKED)
}

pub(crate) fn lower_functions(functions: &[ast::Function]) -> Functions {
    let mut lowered = Functions::new();
    for f in functions {
        // They use nothing of the world.
        let names = Names {
            registry: &Registry::default(),
            events: &Events::new(),
            functions: &lowered,
            used: RefCell::default(),
        };
        let mut lowering = Lowering::new(&names, None);
        lowering.locals = f
            .params
            .iter()
            .map(|(name, _)| name.text.as_str())
            .collect();
        let body = lowering.steps(&f.body);
        let function = Rc::new(Function { body });
        lowered.insert(f.name.text.clone(), function);
    }
    lowered
}

/// `event` is the name of the event the body handles.
pub(crate) fn lower(body: &[Stmt], event: Option<&Name>, names: &Names) -> Code {
    let mut lowering = Lowering::new(names, event.map(|name| names.event(name).as_ref()));
    // The locals of the outermost block end with the run itself.
    for stmt in body {
        lowering.stmt(stmt);
    }
    let Lowering {
        ops, mut targets, ..
    } = lowering;
    let assigned: BTreeSet<(ComponentId, usize)> = ops
        .iter()
        .filter_map(|op| match op {
            Op::Do(Action::Assign { field, .. }, _) => Some((field.component, field.index)),
            _ => None,
        })
        .collect();
    for t in &mut targets {
        t.can_move = t.fields.iter().any(|f| assigned.contains(f));
    }
    Code { ops, targets }
}

struct Lowering<'a> {
    names: &'a Names<'a>,
    /// The event the body handles.
    event: Option<&'a Schema>,
    ops: Vec<Op>,
    targets: Vec<Targets>,
    /// The locals visible at this point.
    locals: Vec<&'a str>,
}

impl<'a> Lowering<'a> {
    fn new(names: &'a Names<'a>, event: Option<&'a Schema>) -> Self {
        Lowering {
            names,
            event,
            ops: Vec::new(),
            targets: Vec::new(),
            locals: Vec::new(),
        }
    }

    /// Lowers a block of a function.
    fn steps(&mut self, body: &'a [ast::Step]) -> Vec<Step> {
        let outer = self.locals.len();
        let mut steps = Vec::new();
        for step in body {
            let (kind, cost) = match step {
                ast::Step::Let(name, value) => {
                    let value = self.expr(value);
                    self.locals.push(&name.text);
                    let cost = value.cost();
                    (StepKind::Let(value), cost)
                }
                ast::Step::If(condition, then) => {
                    let condition = self.expr(condition);
                    let cost = condition.cost();
                    (StepKind::If(condition, self.steps(then)), cost)
                }
                ast::Step::Return(value) => {
                    let value = self.expr(value);
                    let cost = value.cost();
                    (StepKind::Return(value), cost)
                }
            };
            let cost = 1 + cost;
            steps.push(Step { kind, cost });
        }
        self.locals.truncate(outer);
        steps
    }

    fn block(&mut self, body: &'a [Stmt]) {
        let outer = self.locals.len();
        for stmt in body {
            self.stmt(stmt);
        }
        if self.locals.len() > outer {
            self.ops.push(Op::KeepLocals(outer));
            self.locals.truncate(outer);
        }
    }

    /// Lowers a block that begins with one local added by the op before it.
    fn bound_block(&mut self, name: &'a Name, body: &'a [Stmt]) {
        let outer = self.locals.len();
        self.locals.push(&name.text);
        for stmt in body {
            self.stmt(stmt);
        }
        self.ops.push(Op::KeepLocals(outer));
        self.locals.truncate(outer);
    }

    /// Lowers the `else` block, if any, of the branch at `from`.
    fn otherwise(&mut self, from: usize, body: &'a [Stmt]) {
        if body.is_empty() {
            self.land(from);
            return;
        }
        let skip = self.ops.len();
        self.ops.push(Op::Jump(0));
        self.land(from);
        self.block(body);
        self.land(skip);
    }

    fn stmt(&mut self, stmt: &'a Stmt) {
        let action = match &stmt.kind {
            StmtKind::If {
                condition,
                then,
                otherwise,
            } => {
                let branch = self.jump_if_not(condition);
                self.block(then);
                return self.otherwise(branch, otherwise);
            }
            StmtKind::With {
                target,
                name,
                with,
                without,
                then,
                otherwise,
            } => {
                let branch = self.ops.len();
                let bind = Op::Bind {
                    target: self.expr(target),
                    filter: self.names.filter(with, without),
                    otherwise: 0,
                };
                self.ops.push(bind);
                self.bound_block(name, then);
                return self.otherwise(branch, otherwise);
            }
            StmtKind::While { condition, body } => {
                let start = self.jump_if_not(condition);
                self.block(body);
                self.ops.push(Op::Jump(start));
                return self.land(start);
            }
            StmtKind::Each {
                name,
                with,
                without,
                near,
                body,
            } => {
                let pos = stmt.pos;
                let filter = self.names.filter(with, without);
                let start = match near {
                    Some(near) => Op::EachNearStart(self.near(near, filter), pos),
                    None => Op::EachStart(filter, pos),
                };
                self.ops.push(start);
                let next = self.ops.len();
                self.ops.push(Op::EachNext { end: 0, pos });
                self.bound_block(name, body);
                self.ops.push(Op::Jump(next));
                return self.land(next);
            }
            StmtKind::Nearest {
                name,
                with,
                without,
                near,
                then,
                otherwise,
            } => {
                let branch = self.ops.len();
                let near = self.near(near, self.names.filter(with, without));
                self.ops.push(Op::Nearest {
                    near,
                    otherwise: 0,
                    pos: stmt.pos,
                });
                self.bound_block(name, then);
                return self.otherwise(branch, otherwise);
            }
            StmtKind::Wait(seconds) => return self.ops.push(Op::Wait(self.expr(seconds))),
            StmtKind::WaitUntil(condition) => {
                return self.ops.push(Op::WaitUntil(self.expr(condition)))
            }
            StmtKind::Let { name, value } => {
                let value = self.expr(value);
                self.locals.push(&name.text);
                Action::Let(value)
            }
            StmtKind::Assign {
                on,
                component,
                field,
                op,
                value,
            } => Action::Assign {
                field: self.field(on.as_ref(), component, field),
                op: *op,
                value: self.expr(value),
            },
            StmtKind::Emit {
                event,
                fields,
                broadcast,
                to,
            } => {
                let event = self.names.event(event);
                let fields = fields.iter();
                Action::Emit {
                    event: Rc::clone(event),
                    fields: fields
                        .map(|(name, value)| (field_index(event, name), self.expr(value)))
                        .collect(),
                    to: match to {
                        _ if *broadcast => Receiver::Everyone,
                        None => Receiver::SelfEntity,
                        Some(to) => Receiver::One(self.expr(to)),
                    },
                }
            }
            StmtKind::Add(init) => Action::Add(self.init(init)),
            StmtKind::Spawn(components) => {
                Action::Spawn(components.iter().map(|init| self.init(init)).collect())
            }
            StmtKind::Remove(name) => Action::Remove(self.names.component(name)),
            StmtKind::Despawn => Action::Despawn,
        };
        self.ops.push(Op::Do(action, stmt.pos));
    }

    fn near(&mut self, near: &ast::Near, filter: Filter) -> Near {
        let fields = near.fields.iter();
        let center: Vec<Field> = fields.map(|(c, f)| self.field(None, c, f)).collect();
        let fields: Vec<_> = center.iter().map(|f| (f.component, f.index)).collect();
        let same = |t: &Targets| t.filter == filter && t.fields == fields;
        let targets = self.targets.iter().position(same);
        let targets = targets.unwrap_or_else(|| {
            self.targets.push(Targets {
                filter,
                fields,
                can_move: false,
            });
            self.targets.len() - 1
        });
        Near {
            targets,
            center,
            radius: near.radius.as_ref().map(|e| self.expr(e)),
        }
    }

    fn init(&self, init: &ast::Init) -> Init {
        let component = self.names.component(&init.component);
        let defaults = self.names.registry.schema(component).fields.iter();
        let fields = init.fields.iter();
        Init {
            component,
            fields: fields
                .map(|(name, value)| (name.text.clone(), self.expr(value)))
                .collect(),
            weight: 1 + defaults.map(|f| value_weight(&f.default)).sum::<usize>(),
        }
    }

    fn field(&self, on: Option<&Name>, component: &Name, field: &Name) -> Field {
        let component = self.names.component(component);
        Field {
            on: on.map(|name| self.local(&name.text)),
            component,
            index: field_index(self.names.registry.schema(component), field),
            pos: field.pos,
        }
    }

    fn local(&self, name: &str) -> Local {
        self.locals.iter().position(|n| *n == name).expect(CHECKED)
    }

    fn expr(&self, e: &ast::Expr) -> Expr {
        let boxed = |e| Box::new(self.expr(e));
        let kind = match &e.kind {
            ast::ExprKind::Literal(v) => ExprKind::Literal(v.clone()),
            ast::ExprKind::Dt => ExprKind::Dt,
            ast::ExprKind::SelfEntity => ExprKind::SelfEntity,
            ast::ExprKind::Local(name) => ExprKind::Local(self.local(name)),
            ast::ExprKind::Field { component, field } => {
                ExprKind::Field(self.field(None, component, field))
            }
            ast::ExprKind::BoundField {
                name,
                component,
                field,
            } => ExprKind::Field(self.field(Some(name), component, field)),
            ast::ExprKind::EventField(field) => {
                ExprKind::EventField(field_index(self.event.expect(CHECKED), field))
            }
            ast::ExprKind::Has(name) => ExprKind::Has(self.names.component(name)),
            ast::ExprKind::Convert(to, value) => ExprKind::Convert(*to, boxed(value)),
            ast::ExprKind::Call(name, args) => {
                let function = Rc::clone(&self.names.functions[&name.text]);
                ExprKind::Call(function, args.iter().map(|e| self.expr(e)).collect())
            }
            ast::ExprKind::Random(low, high) => ExprKind::Random(boxed(low), boxed(high)),
            ast::ExprKind::Unary(op, value) => ExprKind::Unary(*op, boxed(value)),
            ast::ExprKind::Binary(op, left, right) => {
                ExprKind::Binary(*op, boxed(left), boxed(right))
            }
        };
        Expr { kind, pos: e.pos }
    }

    /// Adds a branch whose target `land` sets later. Returns its index.
    fn jump_if_not(&mut self, condition: &ast::Expr) -> usize {
        self.ops.push(Op::JumpIfNot(self.expr(condition), 0));
        self.ops.len() - 1
    }

    /// Makes the jump at `from` go to the next op.
    fn land(&mut self, from: usize) {
        let here = self.ops.len();
        match &mut self.ops[from] {
            Op::JumpIfNot(_, to)
            | Op::Jump(to)
            | Op::Bind { otherwise: to, .. }
            | Op::Nearest { otherwise: to, .. }
            | Op::EachNext { end: to, .. } => *to = here,
            _ => unreachable!("only jumps are given a target"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;
    use engine_core::FieldDef;

    /// One word per op of the first rule's body.
    fn list(src: &str) -> Vec<String> {
        let script = parse(src).unwrap();
        let mut registry = Registry::default();
        let a = Schema {
            name: "A".into(),
            fields: vec![FieldDef {
                name: "x".into(),
                default: Value::Float(0.0),
            }],
        };
        registry.register_dynamic(a).unwrap();
        let names = Names {
            registry: &registry,
            events: &Events::new(),
            functions: &Functions::new(),
            used: RefCell::default(),
        };
        let ops = lower(&script.rules[0].body, None, &names).ops;
        ops.iter()
            .map(|op| match op {
                Op::Do(action, _) => match action {
                    Action::Let(_) => "let".into(),
                    Action::Add(_) => "add".into(),
                    Action::Remove(_) => "remove".into(),
                    Action::Despawn => "despawn".into(),
                    Action::Assign { .. } | Action::Emit { .. } | Action::Spawn(_) => panic!(),
                },
                Op::JumpIfNot(_, to) => format!("unless -> {to}"),
                Op::Bind { otherwise, .. } => format!("bind -> {otherwise}"),
                Op::EachStart(..) | Op::EachNearStart(..) => "each".into(),
                Op::Nearest { otherwise, .. } => format!("nearest -> {otherwise}"),
                Op::EachNext { end, .. } => format!("next -> {end}"),
                Op::Jump(to) => format!("goto {to}"),
                Op::KeepLocals(n) => format!("keep {n}"),
                Op::Wait(_) => "wait".into(),
                Op::WaitUntil(_) => "until".into(),
            })
            .collect()
    }

    #[test]
    fn lowers_branches_to_jumps() {
        assert_eq!(
            list(
                "rule r for A { let a = true if a { let b = 1 despawn } else { remove A } add A }"
            ),
            [
                "let",
                "unless -> 6",
                "let",
                "despawn",
                "keep 1",
                "goto 7",
                "remove",
                "add"
            ]
        );
        assert_eq!(
            list("rule r for A { if true { despawn } add A }"),
            ["unless -> 2", "despawn", "add"]
        );
    }

    #[test]
    fn lowers_loops_and_waits() {
        assert_eq!(
            list("fiber f for A { while true { let a = 1.0 wait a } wait until true }"),
            ["unless -> 5", "let", "wait", "keep 0", "goto 0", "until"]
        );
    }

    #[test]
    fn lowers_with_to_a_bind() {
        assert_eq!(
            list("rule r for A { with self as t for A { despawn } else { add A } remove A }"),
            ["bind -> 4", "despawn", "keep 0", "goto 5", "add", "remove"]
        );
    }

    #[test]
    fn lowers_each_to_a_loop() {
        assert_eq!(
            list("rule r for A { each e for A { let b = e } despawn }"),
            ["each", "next -> 5", "let", "keep 0", "goto 1", "despawn"]
        );
    }

    #[test]
    fn lowers_nearest_to_a_branch() {
        let src = "rule r for A { nearest e for A by A.x { despawn } else { add A } remove A }";
        assert_eq!(
            list(src),
            [
                "nearest -> 4",
                "despawn",
                "keep 0",
                "goto 5",
                "add",
                "remove"
            ]
        );
    }
}
