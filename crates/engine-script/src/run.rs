use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::Rc;

use engine_core::{
    Commands, ComponentId, EcsError, Entity, Event, FieldType, Schedule, Schema, Value, World,
};

use crate::ast::*;
use crate::diagnostic::Pos;

/// Scripts cannot emit while this many events await the next frame. It keeps
/// handlers that emit their own event from exhausting memory.
pub const MAX_PENDING_EVENTS: usize = 10_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RuntimeErrorKind {
    IntOverflow,
    /// Division or remainder of an `Int` by zero.
    DivisionByZero,
    /// An event was emitted with arguments that do not match its declaration.
    BadEventArgs,
    /// `MAX_PENDING_EVENTS` was reached.
    TooManyEvents,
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

fn report(
    world: &mut World,
    script: u32,
    rule: &Rule,
    (pos, kind): Failure,
    entity: Option<Entity>,
) {
    if world.resource::<ErrorLog>().is_none() {
        world.insert_resource(ErrorLog::default());
    }
    let log = &mut world.resource_mut::<ErrorLog>().expect("just inserted").0;
    let known = log
        .iter_mut()
        .find(|e| e.script == script && e.pos == pos && e.kind == kind);
    if let Some(e) = known {
        e.count += 1;
        e.entity = entity;
    } else {
        log.push(RuntimeError {
            script,
            rule: rule.name.text.clone(),
            pos,
            kind,
            entity,
            count: 1,
        });
    }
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
        for rule in self.rules {
            let events = Rc::clone(&events);
            let name = rule.name.text.clone();
            let script = self.script;
            schedule.add(&name, move |w: &mut World, c: &mut Commands, dt: f64| {
                if let Err(failure) = run_rule(script, &rule, &events, w, c, dt) {
                    report(w, script, &rule, failure, None);
                }
            });
        }
    }
}

type Failure = (Pos, RuntimeErrorKind);

/// Fails only if the rule cannot run at all.
fn run_rule(
    script: u32,
    rule: &Rule,
    events: &BTreeMap<String, Schema>,
    world: &mut World,
    commands: &mut Commands,
    dt: f64,
) -> Result<(), Failure> {
    let with = component_ids(world, &rule.with)?;
    let without = component_ids(world, &rule.without)?;
    let mut run = |world: &mut World, entity, event: Option<(&Schema, &[Value])>| {
        let mut body = Body {
            world,
            commands,
            events,
            event,
            dt,
            entity,
            locals: Vec::new(),
        };
        if let Err(failure) = body.block(&rule.body) {
            report(world, script, rule, failure, Some(entity));
        }
    };
    let Trigger::Event(name) = &rule.trigger else {
        for entity in world.query(&with, &without) {
            run(world, entity, None);
        }
        return Ok(());
    };
    let schema = &events[&name.text];
    let received: Vec<Event> = world.events(&name.text).into_iter().cloned().collect();
    for event in received {
        if !args_match(schema, &event.args) {
            let failure = (rule.name.pos, RuntimeErrorKind::BadEventArgs);
            report(world, script, rule, failure, event.source);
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
            run(world, entity, Some((schema, &event.args)));
        }
    }
    Ok(())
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

/// One run of a rule's body for one entity.
struct Body<'a> {
    world: &'a mut World,
    commands: &'a mut Commands,
    events: &'a BTreeMap<String, Schema>,
    /// Declaration and arguments of the event being handled.
    event: Option<(&'a Schema, &'a [Value])>,
    dt: f64,
    entity: Entity,
    locals: Vec<(&'a str, Value)>,
}

impl<'a> Body<'a> {
    fn block(&mut self, body: &'a [Stmt]) -> Result<(), Failure> {
        let outer = self.locals.len();
        for stmt in body {
            self.stmt(stmt)?;
        }
        self.locals.truncate(outer);
        Ok(())
    }

    fn stmt(&mut self, stmt: &'a Stmt) -> Result<(), Failure> {
        match &stmt.kind {
            StmtKind::Let { name, value } => {
                let value = self.eval(value)?;
                self.locals.push((&name.text, value));
            }
            StmtKind::Assign {
                component,
                field,
                op,
                value,
            } => {
                let mut value = self.eval(value)?;
                if let Some(op) = op {
                    let old = self.field(component, field)?;
                    value = binary(*op, old, value).map_err(|kind| (stmt.pos, kind))?;
                }
                let id = component_id(self.world, component)?;
                self.world
                    .set_field(self.entity, id, &field.text, value)
                    .map_err(|e| (field.pos, RuntimeErrorKind::Ecs(e)))?;
            }
            StmtKind::If {
                condition,
                then,
                otherwise,
            } => {
                let body = if self.condition(condition)? {
                    then
                } else {
                    otherwise
                };
                self.block(body)?;
            }
            StmtKind::Emit {
                event,
                fields,
                broadcast,
            } => {
                let schema = &self.events[&event.text];
                let mut args: Vec<Value> =
                    schema.fields.iter().map(|f| f.default.clone()).collect();
                for (name, value) in fields {
                    args[field_index(schema, name)] = self.eval(value)?;
                }
                if self.world.pending_events() >= MAX_PENDING_EVENTS {
                    return Err((stmt.pos, RuntimeErrorKind::TooManyEvents));
                }
                self.world.emit(Event {
                    name: event.text.clone(),
                    args,
                    source: (!broadcast).then_some(self.entity),
                });
            }
            StmtKind::Add(name) => {
                let id = component_id(self.world, name)?;
                self.commands.add(self.entity, id);
            }
            StmtKind::Remove(name) => {
                let id = component_id(self.world, name)?;
                self.commands.remove(self.entity, id);
            }
            StmtKind::Despawn => self.commands.despawn(self.entity),
        }
        Ok(())
    }

    fn field(&self, component: &Name, field: &Name) -> Result<Value, Failure> {
        let id = component_id(self.world, component)?;
        self.world
            .get_field(self.entity, id, &field.text)
            .map_err(|e| (field.pos, RuntimeErrorKind::Ecs(e)))
    }

    fn condition(&self, e: &Expr) -> Result<bool, Failure> {
        match self.eval(e)? {
            Value::Bool(v) => Ok(v),
            _ => Err((e.pos, TYPE_MISMATCH)),
        }
    }

    fn eval(&self, e: &Expr) -> Result<Value, Failure> {
        let at = |kind| (e.pos, kind);
        Ok(match &e.kind {
            ExprKind::Literal(v) => v.clone(),
            ExprKind::Dt => Value::Float(self.dt),
            ExprKind::Local(name) => {
                let local = self.locals.iter().find(|(n, _)| n == name);
                local.expect("checked by compile").1.clone()
            }
            ExprKind::Field { component, field } => self.field(component, field)?,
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
