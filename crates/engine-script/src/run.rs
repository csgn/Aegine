use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::Rc;

use engine_core::{
    Commands, ComponentId, ComponentInit, EcsError, Entity, Event, FieldType, Schedule, Schema,
    Value, World,
};

use crate::ast::*;
use crate::code::{lower, Op};
use crate::diagnostic::Pos;
use crate::fiber::Fibers;

/// Scripts cannot emit while this many events await the next frame. It keeps
/// handlers that emit their own event from exhausting memory.
pub const MAX_PENDING_EVENTS: usize = 10_000;

/// How many steps a body may take without reaching a `wait` or its end. Each
/// statement is a step, and so is each part of an expression. Each entity that
/// an `each` visits starts the count again. The limit
/// keeps loops that never wait from freezing the game.
pub const MAX_STEPS: usize = 10_000;

/// How many steps one rule may take in a frame, over all entities and events.
/// Each run of its body counts as one more. After that, the rule skips the
/// remaining entities or events in that frame. A body that has started may finish,
/// but fails if it alone takes this many steps.
pub const MAX_FRAME_STEPS: usize = 2_000_000;

/// How much one rule may queue in a frame with `add`, `remove`, `despawn`,
/// `spawn` and `emit`. Each command, event, component and field counts as one,
/// and long strings count as more.
pub const MAX_FRAME_COMMANDS: usize = 1_000_000;

/// Scripts cannot spawn while this many entities are alive or about to be.
pub const MAX_ENTITIES: usize = 100_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RuntimeErrorKind {
    IntOverflow,
    /// Division or remainder of an `Int` by zero.
    DivisionByZero,
    /// An event was emitted with arguments that do not match its declaration.
    BadEventArgs,
    /// `MAX_PENDING_EVENTS` was reached.
    TooManyEvents,
    /// `MAX_ENTITIES` was reached.
    TooManyEntities,
    /// The rule reached `MAX_FRAME_COMMANDS` in one frame.
    TooManyCommands,
    /// The body took `MAX_STEPS` steps without a `wait`.
    TooManySteps,
    /// The rule or a single body reached `MAX_FRAME_STEPS` in one frame.
    TooManyFrameSteps,
    /// The world refused an access, for example because the component's
    /// `Reflect` implementation did.
    Ecs(EcsError),
}

/// An error that stopped a rule for one entity. Repeats are counted, not listed.
#[derive(Clone, PartialEq, Debug)]
pub struct RuntimeError {
    /// Which script: 0 for the first one compiled for this world, and so on.
    pub script: u32,
    pub rule: String,
    pub pos: Pos,
    pub kind: RuntimeErrorKind,
    /// The entity of the latest occurrence.
    pub entity: Option<Entity>,
    pub count: u64,
}

#[derive(Default)]
struct ErrorLog(Vec<RuntimeError>);

/// Every distinct runtime error so far, in order of first occurrence.
pub fn runtime_errors(world: &World) -> &[RuntimeError] {
    world.resource::<ErrorLog>().map_or(&[], |log| &log.0)
}

/// A checked script, ready to run.
pub struct Program {
    pub(crate) script: u32,
    pub(crate) rules: Vec<Rule>,
    /// The declared events, by name.
    pub(crate) events: BTreeMap<String, Schema>,
}

impl Program {
    /// Adds every rule to `schedule` as a system, in source order. Step that
    /// schedule only with the world the script was compiled for.
    pub fn install(self, schedule: &mut Schedule) {
        let events = Rc::new(self.events);
        for mut rule in self.rules {
            let name = rule.name.text.clone();
            let code = lower(&std::mem::take(&mut rule.body));
            let system = RuleSystem {
                script: self.script,
                costs: code.iter().map(Op::cost).collect(),
                code,
                rule,
                events: Rc::clone(&events),
            };
            let mut fibers = Fibers::default();
            schedule.add(&name, move |w: &mut World, c: &mut Commands, dt: f64| {
                system.step(&mut fibers, w, c, dt);
            });
        }
    }
}

pub(crate) type Failure = (Pos, RuntimeErrorKind);

/// What a rule has used up in the current frame.
#[derive(Default)]
pub(crate) struct Usage {
    pub(crate) steps: usize,
    commands: usize,
    /// Where each queued command comes from.
    queued: Vec<Pos>,
    /// What each `EachStart` op matches, by its index. It stays the same while
    /// the rule runs, because changes to components are queued.
    matches: BTreeMap<usize, Rc<[Entity]>>,
}

/// A rule as the schedule runs it.
pub(crate) struct RuleSystem {
    script: u32,
    /// Its body was moved to `code`.
    rule: Rule,
    pub(crate) code: Vec<Op>,
    /// How many steps each op counts as.
    pub(crate) costs: Vec<usize>,
    pub(crate) events: Rc<BTreeMap<String, Schema>>,
}

impl RuleSystem {
    /// Runs one frame.
    fn step(&self, fibers: &mut Fibers, world: &mut World, commands: &mut Commands, dt: f64) {
        let mut usage = Usage::default();
        if let Err(failure) = self.run(fibers, world, commands, dt, &mut usage) {
            self.report(world, failure, None);
        }
        // Not left to the schedule: a Rust component may refuse a value, and a
        // script must not cause a panic.
        let mut refused = Vec::new();
        commands.apply_with(world, |i, e, error| refused.push((i, e, error)));
        for (i, e, error) in refused {
            let pos = usage.queued.get(i).copied().unwrap_or(self.rule.name.pos);
            self.report(world, (pos, RuntimeErrorKind::Ecs(error)), Some(e));
        }
    }

    /// Fails only if the rule cannot run or must stop for this frame.
    fn run(
        &self,
        fibers: &mut Fibers,
        world: &mut World,
        commands: &mut Commands,
        dt: f64,
        usage: &mut Usage,
    ) -> Result<(), Failure> {
        let with = component_ids(world, &self.rule.with)?;
        let without = component_ids(world, &self.rule.without)?;
        let name = match &self.rule.trigger {
            Trigger::Event(name) => name,
            Trigger::Frame => {
                for entity in world.query(&with, &without) {
                    self.run_once(world, commands, dt, entity, None, usage)?;
                }
                return Ok(());
            }
            Trigger::Fiber => {
                let matching = world.query(&with, &without);
                return fibers.step(self, &matching, world, commands, dt, usage);
            }
        };
        let schema = &self.events[&name.text];
        let received: Vec<Event> = world.events(&name.text).into_iter().cloned().collect();
        for event in received {
            if !args_match(schema, &event.args) {
                let failure = (self.rule.name.pos, RuntimeErrorKind::BadEventArgs);
                self.report(world, failure, event.source);
                continue;
            }
            let mut targets = match event.source {
                Some(e) => vec![e],
                None => world.query(&with, &without),
            };
            // Dead entities have no components, so this drops them too.
            targets.retain(|&e| {
                with.iter().all(|&c| world.has(e, c)) && !without.iter().any(|&c| world.has(e, c))
            });
            for entity in targets {
                let event = Some((schema, event.args.as_slice()));
                self.run_once(world, commands, dt, entity, event, usage)?;
            }
        }
        Ok(())
    }

    /// Fails if the rule has used up its steps for this frame.
    pub(crate) fn check_steps(&self, usage: &Usage) -> Result<(), Failure> {
        if usage.steps >= MAX_FRAME_STEPS {
            return Err((self.rule.name.pos, RuntimeErrorKind::TooManyFrameSteps));
        }
        Ok(())
    }

    /// Runs the whole body for `entity` and reports its failure. Fails only if
    /// the rule must stop for this frame.
    fn run_once(
        &self,
        world: &mut World,
        commands: &mut Commands,
        dt: f64,
        entity: Entity,
        event: Option<(&Schema, &[Value])>,
        usage: &mut Usage,
    ) -> Result<(), Failure> {
        self.check_steps(usage)?;
        let mut body = Body {
            world,
            commands,
            events: &self.events,
            event,
            dt,
            entity,
            frame: &mut Frame::default(),
            usage,
        };
        if let Err(failure) = body.run(self) {
            self.report(world, failure, Some(entity));
        }
        Ok(())
    }

    pub(crate) fn report(&self, world: &mut World, (pos, kind): Failure, entity: Option<Entity>) {
        if world.resource::<ErrorLog>().is_none() {
            world.insert_resource(ErrorLog::default());
        }
        let log = &mut world.resource_mut::<ErrorLog>().expect("just inserted").0;
        let known = log
            .iter_mut()
            .find(|e| e.script == self.script && e.pos == pos && e.kind == kind);
        if let Some(e) = known {
            e.count += 1;
            e.entity = entity;
        } else {
            log.push(RuntimeError {
                script: self.script,
                rule: self.rule.name.text.clone(),
                pos,
                kind,
                entity,
                count: 1,
            });
        }
    }
}

fn args_match(schema: &Schema, args: &[Value]) -> bool {
    let types = schema.fields.iter().map(|f| f.default.ty());
    types.eq(args.iter().map(Value::ty))
}

fn component_ids(world: &World, names: &[Name]) -> Result<Vec<ComponentId>, Failure> {
    names.iter().map(|n| component_id(world, n)).collect()
}

fn component_id(world: &World, name: &Name) -> Result<ComponentId, Failure> {
    let unknown = RuntimeErrorKind::Ecs(EcsError::UnknownComponent);
    world.registry.id(&name.text).ok_or((name.pos, unknown))
}

/// How far a body has run for one entity.
#[derive(Default)]
pub(crate) struct Frame {
    /// Index of the next op.
    at: usize,
    locals: Vec<(String, Value)>,
    /// The `each` loops being run, innermost last: the entities and how many
    /// of them are done.
    loops: Vec<(Rc<[Entity]>, usize)>,
}

/// Why a body stopped.
pub(crate) enum Outcome {
    Finished,
    /// `wait` with its number of seconds.
    Seconds(f64),
    /// `wait until`, with the index of its op.
    Until(usize),
}

/// Access to everything a rule's body can use while it runs for one entity.
pub(crate) struct Body<'a> {
    pub(crate) world: &'a mut World,
    pub(crate) commands: &'a mut Commands,
    pub(crate) events: &'a BTreeMap<String, Schema>,
    /// Declaration and arguments of the event being handled.
    pub(crate) event: Option<(&'a Schema, &'a [Value])>,
    pub(crate) dt: f64,
    pub(crate) entity: Entity,
    pub(crate) frame: &'a mut Frame,
    pub(crate) usage: &'a mut Usage,
}

impl Body<'_> {
    /// Continues at `frame.at` until a wait or the end of the body.
    pub(crate) fn run(&mut self, system: &RuleSystem) -> Result<Outcome, Failure> {
        self.usage.steps += 1;
        let mut limit = self.usage.steps + MAX_STEPS;
        let body_limit = self.usage.steps + MAX_FRAME_STEPS;
        let mut pos = Pos { line: 1, column: 1 };
        while let Some(op) = system.code.get(self.frame.at) {
            pos = op.pos().unwrap_or(pos);
            if self.usage.steps >= limit {
                return Err((pos, RuntimeErrorKind::TooManySteps));
            }
            let at = self.frame.at;
            self.usage.steps += system.costs[at];
            self.frame.at += 1;
            match op {
                Op::Do(stmt) => self.stmt(stmt)?,
                Op::JumpIfNot(condition, to) => {
                    if !self.condition(condition)? {
                        self.frame.at = *to;
                    }
                }
                Op::Bind {
                    target,
                    name,
                    with,
                    without,
                    otherwise,
                } => match self.entity_value(target)? {
                    Some(e) if self.matches(e, with, without)? => self.bind(name, e),
                    _ => self.frame.at = *otherwise,
                },
                Op::EachStart { with, without, .. } => {
                    let entities = match self.usage.matches.get(&at) {
                        Some(entities) => Rc::clone(entities),
                        None => {
                            let with = component_ids(self.world, with)?;
                            let without = component_ids(self.world, without)?;
                            let entities: Rc<[Entity]> = self.world.query(&with, &without).into();
                            self.usage.matches.insert(at, Rc::clone(&entities));
                            entities
                        }
                    };
                    self.frame.loops.push((entities, 0));
                }
                Op::EachNext { name, end, .. } => {
                    let (entities, done) = self.frame.loops.last_mut().expect("a loop is running");
                    if let Some(&e) = entities.get(*done) {
                        *done += 1;
                        self.bind(name, e);
                        // The loop ends by itself, so `MAX_STEPS` does not apply
                        // to it. What other entities have used up does not count:
                        // failing would end a fiber that did nothing wrong.
                        if self.usage.steps >= body_limit {
                            return Err((pos, RuntimeErrorKind::TooManyFrameSteps));
                        }
                        limit = self.usage.steps + MAX_STEPS;
                    } else {
                        self.frame.loops.pop();
                        self.frame.at = *end;
                    }
                }
                Op::Jump(to) => self.frame.at = *to,
                Op::KeepLocals(n) => self.frame.locals.truncate(*n),
                Op::Wait(seconds) => {
                    return match self.eval(seconds)? {
                        Value::Float(v) => Ok(Outcome::Seconds(v)),
                        _ => Err((seconds.pos, TYPE_MISMATCH)),
                    };
                }
                Op::WaitUntil(_) => return Ok(Outcome::Until(self.frame.at - 1)),
            }
        }
        Ok(Outcome::Finished)
    }

    /// Dead entities have no components, so they never match.
    fn matches(&self, e: Entity, with: &[Name], without: &[Name]) -> Result<bool, Failure> {
        for (names, want) in [(with, true), (without, false)] {
            for name in names {
                if self.world.has(e, component_id(self.world, name)?) != want {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn bind(&mut self, name: &str, e: Entity) {
        let local = (name.to_owned(), Value::Entity(Some(e)));
        self.frame.locals.push(local);
    }

    fn stmt(&mut self, stmt: &Stmt) -> Result<(), Failure> {
        match &stmt.kind {
            StmtKind::Let { name, value } => {
                let value = self.eval(value)?;
                self.frame.locals.push((name.text.clone(), value));
            }
            StmtKind::Assign {
                on,
                component,
                field,
                op,
                value,
            } => {
                let entity = on.as_ref().map_or(self.entity, |name| self.bound(name));
                let mut value = self.eval(value)?;
                if let Some(op) = op {
                    let old = self.field(entity, component, field)?;
                    value = binary(*op, old, value).map_err(|kind| (stmt.pos, kind))?;
                }
                let id = component_id(self.world, component)?;
                self.world
                    .set_field(entity, id, &field.text, value)
                    .map_err(|e| (field.pos, RuntimeErrorKind::Ecs(e)))?;
            }
            StmtKind::If { .. }
            | StmtKind::While { .. }
            | StmtKind::With { .. }
            | StmtKind::Each { .. }
            | StmtKind::Wait(_)
            | StmtKind::WaitUntil(_) => unreachable!("lowered to other ops"),
            StmtKind::Emit {
                event,
                fields,
                broadcast,
                to,
            } => {
                let schema = &self.events[&event.text];
                let mut args: Vec<Value> =
                    schema.fields.iter().map(|f| f.default.clone()).collect();
                for (name, value) in fields {
                    args[field_index(schema, name)] = self.eval(value)?;
                }
                let weight = args.iter().map(value_weight).sum::<usize>();
                self.charge(stmt.pos, 1 + weight)?;
                let source = match to {
                    _ if *broadcast => None,
                    None => Some(self.entity),
                    Some(to) => match self.entity_value(to)? {
                        // An event without a source would reach every entity.
                        None => return Ok(()),
                        target => target,
                    },
                };
                if self.world.pending_events() >= MAX_PENDING_EVENTS {
                    return Err((stmt.pos, RuntimeErrorKind::TooManyEvents));
                }
                self.world.emit(Event {
                    name: event.text.clone(),
                    args,
                    source,
                });
            }
            StmtKind::Add(init) => {
                let (component, fields) = self.init(init)?;
                let weight = self.weight(component, &fields);
                self.queue(stmt.pos, 1 + weight)?;
                self.commands.add_with(self.entity, component, fields);
            }
            StmtKind::Spawn(components) => {
                let components = components.iter().map(|init| self.init(init));
                let components: Vec<ComponentInit> = components.collect::<Result<_, _>>()?;
                if self.world.entity_count() + self.commands.pending_spawns() >= MAX_ENTITIES {
                    return Err((stmt.pos, RuntimeErrorKind::TooManyEntities));
                }
                let weights = components.iter().map(|(c, f)| 1 + self.weight(*c, f));
                let weight = weights.sum::<usize>();
                self.queue(stmt.pos, 1 + weight)?;
                self.commands.spawn(components);
            }
            StmtKind::Remove(name) => {
                let id = component_id(self.world, name)?;
                self.queue(stmt.pos, 1)?;
                self.commands.remove(self.entity, id);
            }
            StmtKind::Despawn => {
                self.queue(stmt.pos, 1)?;
                self.commands.despawn(self.entity);
            }
        }
        Ok(())
    }

    /// Must come right before each command.
    fn queue(&mut self, pos: Pos, weight: usize) -> Result<(), Failure> {
        self.charge(pos, weight)?;
        self.usage.queued.push(pos);
        Ok(())
    }

    /// What a component with these fields and defaults takes to create.
    fn weight(&self, c: ComponentId, fields: &[(String, Value)]) -> usize {
        let defaults = self.world.registry.schema(c).fields.iter();
        let fields = fields.iter().map(|(_, v)| v);
        let values = defaults.map(|f| &f.default).chain(fields);
        values.map(value_weight).sum()
    }

    fn charge(&mut self, pos: Pos, weight: usize) -> Result<(), Failure> {
        if self.usage.commands + weight > MAX_FRAME_COMMANDS {
            return Err((pos, RuntimeErrorKind::TooManyCommands));
        }
        self.usage.commands += weight;
        Ok(())
    }

    fn init(&self, init: &Init) -> Result<ComponentInit, Failure> {
        let id = component_id(self.world, &init.component)?;
        let fields = init.fields.iter();
        let fields = fields.map(|(name, value)| Ok((name.text.clone(), self.eval(value)?)));
        Ok((id, fields.collect::<Result<_, _>>()?))
    }

    fn local(&self, name: &str) -> &Value {
        let local = self.frame.locals.iter().find(|(n, _)| n == name);
        &local.expect("checked by compile").1
    }

    /// The entity a `with` or `each` calls `name`.
    fn bound(&self, name: &Name) -> Entity {
        match self.local(&name.text) {
            Value::Entity(Some(e)) => *e,
            other => unreachable!("'{}' is bound to {other:?}", name.text),
        }
    }

    fn field(&self, e: Entity, component: &Name, field: &Name) -> Result<Value, Failure> {
        let id = component_id(self.world, component)?;
        self.world
            .get_field(e, id, &field.text)
            .map_err(|e| (field.pos, RuntimeErrorKind::Ecs(e)))
    }

    pub(crate) fn condition(&self, e: &Expr) -> Result<bool, Failure> {
        match self.eval(e)? {
            Value::Bool(v) => Ok(v),
            _ => Err((e.pos, TYPE_MISMATCH)),
        }
    }

    fn entity_value(&self, e: &Expr) -> Result<Option<Entity>, Failure> {
        match self.eval(e)? {
            Value::Entity(v) => Ok(v),
            _ => Err((e.pos, TYPE_MISMATCH)),
        }
    }

    fn eval(&self, e: &Expr) -> Result<Value, Failure> {
        let at = |kind| (e.pos, kind);
        Ok(match &e.kind {
            ExprKind::Literal(v) => v.clone(),
            ExprKind::Dt => Value::Float(self.dt),
            ExprKind::SelfEntity => Value::Entity(Some(self.entity)),
            ExprKind::Local(name) => self.local(name).clone(),
            ExprKind::Field { component, field } => self.field(self.entity, component, field)?,
            ExprKind::BoundField {
                name,
                component,
                field,
            } => self.field(self.bound(name), component, field)?,
            ExprKind::EventField(field) => {
                let (schema, args) = self.event.expect("checked by compile");
                args[field_index(schema, field)].clone()
            }
            ExprKind::Has(name) => {
                let id = component_id(self.world, name)?;
                Value::Bool(self.world.has(self.entity, id))
            }
            ExprKind::Convert(to, value) => match (to, self.eval(value)?) {
                (FieldType::Int, Value::Float(v)) => Value::Int(v as i64),
                (FieldType::Float, Value::Int(v)) => Value::Float(v as f64),
                _ => return Err(at(TYPE_MISMATCH)),
            },
            ExprKind::Unary(UnaryOp::Not, value) => Value::Bool(!self.condition(value)?),
            ExprKind::Unary(UnaryOp::Neg, value) => match self.eval(value)? {
                Value::Int(v) => {
                    let negated = v.checked_neg();
                    Value::Int(negated.ok_or(at(RuntimeErrorKind::IntOverflow))?)
                }
                Value::Float(v) => Value::Float(-v),
                _ => return Err(at(TYPE_MISMATCH)),
            },
            ExprKind::Binary(BinaryOp::And, left, right) => {
                Value::Bool(self.condition(left)? && self.condition(right)?)
            }
            ExprKind::Binary(BinaryOp::Or, left, right) => {
                Value::Bool(self.condition(left)? || self.condition(right)?)
            }
            ExprKind::Binary(op, left, right) => {
                binary(*op, self.eval(left)?, self.eval(right)?).map_err(at)?
            }
        })
    }
}

fn value_weight(v: &Value) -> usize {
    match v {
        Value::Str(s) => 1 + s.len() / 64,
        _ => 1,
    }
}

fn field_index(schema: &Schema, field: &Name) -> usize {
    let mut fields = schema.fields.iter();
    let index = fields.position(|f| f.name == field.text);
    index.expect("checked by compile")
}

/// `compile` rules this out unless a component's `Reflect` implementation
/// disagrees with its own schema.
const TYPE_MISMATCH: RuntimeErrorKind = RuntimeErrorKind::Ecs(EcsError::TypeMismatch);

/// Every binary operator except `and` and `or`, which may skip an operand.
fn binary(op: BinaryOp, left: Value, right: Value) -> Result<Value, RuntimeErrorKind> {
    use BinaryOp::*;
    if left.ty() != right.ty() {
        return Err(TYPE_MISMATCH);
    }
    match op {
        Eq => return Ok(Value::Bool(left == right)),
        Ne => return Ok(Value::Bool(left != right)),
        _ => {}
    }
    match (left, right) {
        (Value::Int(l), Value::Int(r)) => {
            let result = match op {
                Add => l.checked_add(r),
                Sub => l.checked_sub(r),
                Mul => l.checked_mul(r),
                Div | Rem if r == 0 => return Err(RuntimeErrorKind::DivisionByZero),
                Div => l.checked_div(r),
                Rem => l.checked_rem(r),
                _ => return compare(op, Some(l.cmp(&r))),
            };
            result.map(Value::Int).ok_or(RuntimeErrorKind::IntOverflow)
        }
        (Value::Float(l), Value::Float(r)) => Ok(Value::Float(match op {
            Add => l + r,
            Sub => l - r,
            Mul => l * r,
            Div => l / r,
            Rem => l % r,
            _ => return compare(op, l.partial_cmp(&r)),
        })),
        _ => Err(TYPE_MISMATCH),
    }
}

/// `order` is `None` if a side is NaN; then every comparison is false.
fn compare(op: BinaryOp, order: Option<Ordering>) -> Result<Value, RuntimeErrorKind> {
    let result = match op {
        BinaryOp::Lt => order.is_some_and(Ordering::is_lt),
        BinaryOp::Le => order.is_some_and(Ordering::is_le),
        BinaryOp::Gt => order.is_some_and(Ordering::is_gt),
        BinaryOp::Ge => order.is_some_and(Ordering::is_ge),
        _ => return Err(TYPE_MISMATCH),
    };
    Ok(Value::Bool(result))
}
