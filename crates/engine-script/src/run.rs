use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::Rc;

use engine_core::{
    Commands, ComponentId, ComponentInit, EcsError, Entity, Event, FieldType, LastValues, Schedule,
    Schema, System, Value, WatchId, World,
};

use crate::ast::{BinaryOp, Name, Rule, Trigger, UnaryOp};
use crate::code::{
    lower, Action, Code, Expr, ExprKind, Field, Filter, Function, Init, Names, Near, Op, Receiver,
    StepKind, Targets,
};
use crate::diagnostic::Pos;
use crate::fiber::Progress;
use crate::near::{Points, Position};
use crate::random::Random;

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

/// What it counts as to note where one entity is, for searches by distance. It
/// takes several times as long as a usual step.
const LOCATE_STEPS: usize = 4;

/// `on end` keeps at most this many entities waiting for the next frame if it
/// cannot handle all of them. It keeps constant overload from exhausting memory.
pub const MAX_PENDING_ENDS: usize = 100_000;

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
    /// `MAX_PENDING_ENDS` was reached. `count` tells for how many entities `on end`
    /// did not run.
    TooManyEnds,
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
    /// Which script: 0 for the first one compiled or loaded for this world, and
    /// so on. Loading a script again keeps its number.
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

/// Forgets the errors of a script.
pub(crate) fn clear_errors(world: &mut World, script: u32) {
    if let Some(log) = world.resource_mut::<ErrorLog>() {
        log.0.retain(|e| e.script != script);
    }
}

/// A checked script, ready to run.
pub struct Program {
    pub(crate) rules: Vec<RuleSystem>,
}

impl Program {
    /// Adds every rule to `schedule` as a system, in source order. Step that
    /// schedule only with the world the script was compiled for.
    pub fn install(self, schedule: &mut Schedule) {
        for rule in self.rules {
            let (name, system) = rule.into_system(Rc::default());
            schedule.add(&name, system);
        }
    }
}

pub(crate) type Failure = (Pos, RuntimeErrorKind);

/// What a rule has used up in the current frame.
#[derive(Default)]
pub(crate) struct Usage {
    pub(crate) steps: usize,
    /// Steps in functions that are not in `steps` yet. The checker limits how many
    /// there can be in one statement.
    called: Cell<usize>,
    commands: usize,
    /// Where each queued command comes from.
    queued: Vec<Pos>,
    /// What each `EachStart` op matches, by its index. It stays the same while
    /// the rule runs, because changes to components are queued.
    matches: BTreeMap<usize, Rc<[Entity]>>,
    /// Where the entities of `Code::targets` were before the rule moved any, by
    /// index.
    points: BTreeMap<usize, Rc<Points>>,
    /// Whether `points` has those that the rule can move.
    located: bool,
}

/// A rule as the schedule runs it.
pub(crate) struct RuleSystem {
    script: u32,
    name: Name,
    start: Start,
    filter: Filter,
    pub(crate) code: Code,
    /// How many steps each op counts as.
    pub(crate) costs: Vec<usize>,
}

/// When a rule's body runs.
enum Start {
    EveryFrame,
    OnEvent(Rc<Schema>),
    Fiber,
    OnEnd,
}

impl RuleSystem {
    /// `rule` must have passed the checker.
    pub(crate) fn new(script: u32, rule: &Rule, names: &Names) -> RuleSystem {
        let (start, event) = match &rule.trigger {
            Trigger::Frame => (Start::EveryFrame, None),
            Trigger::Fiber => (Start::Fiber, None),
            Trigger::End => (Start::OnEnd, None),
            Trigger::Event(name) => (Start::OnEvent(Rc::clone(names.event(name))), Some(name)),
        };
        let code = lower(&rule.body, event, names);
        RuleSystem {
            script,
            name: rule.name.clone(),
            start,
            filter: names.filter(&rule.with, &rule.without),
            costs: code.ops.iter().map(Op::cost).collect(),
            code,
        }
    }

    /// Returns the name too. `progress` is how far it came before.
    pub(crate) fn into_system(self, progress: Rc<RefCell<Progress>>) -> (String, System) {
        let name = self.name.text.clone();
        let step = move |w: &mut World, c: &mut Commands, dt: f64| {
            self.step(&mut progress.borrow_mut(), w, c, dt);
        };
        (name, Box::new(step))
    }

    /// Runs one frame.
    fn step(&self, progress: &mut Progress, world: &mut World, commands: &mut Commands, dt: f64) {
        if world.resource::<Random>().is_none() {
            world.insert_resource(Random::default());
        }
        let mut usage = Usage::default();
        if let Err(failure) = self.run(progress, world, commands, dt, &mut usage) {
            self.report(world, failure, None);
        }
        // Not left to the schedule: a Rust component may refuse a value, and a
        // script must not cause a panic.
        let mut refused = Vec::new();
        commands.apply_with(world, |i, e, error| refused.push((i, e, error)));
        for (i, e, error) in refused {
            let pos = usage.queued.get(i).copied().unwrap_or(self.name.pos);
            self.report(world, (pos, RuntimeErrorKind::Ecs(error)), Some(e));
        }
    }

    /// Fails only if the rule must stop for this frame.
    fn run(
        &self,
        progress: &mut Progress,
        world: &mut World,
        commands: &mut Commands,
        dt: f64,
        usage: &mut Usage,
    ) -> Result<(), Failure> {
        let Filter { with, without } = &self.filter;
        let schema = match &self.start {
            Start::OnEvent(schema) => schema,
            Start::EveryFrame => {
                for entity in world.query(with, without) {
                    self.run_once(world, commands, dt, entity, None, usage)?;
                }
                return Ok(());
            }
            Start::Fiber => return progress.step(self, world, commands, dt, usage),
            Start::OnEnd => {
                let watch = &mut progress.watch;
                let watch = *watch.get_or_insert_with(|| self.watch(world, true));
                let result = self.run_ends(world, commands, dt, watch, usage);
                while world.left_count(watch) > MAX_PENDING_ENDS {
                    let entity = world.pop_left(watch).map(|left| left.entity);
                    let failure = (self.name.pos, RuntimeErrorKind::TooManyEnds);
                    self.report(world, failure, entity);
                }
                return result;
            }
        };
        let received: Vec<Event> = world.events(&schema.name).into_iter().cloned().collect();
        for event in received {
            if !args_match(schema, &event.args) {
                let failure = (self.name.pos, RuntimeErrorKind::BadEventArgs);
                self.report(world, failure, event.source);
                continue;
            }
            let mut targets = match event.source {
                Some(e) => vec![e],
                None => world.query(with, without),
            };
            targets.retain(|&e| matches(world, e, &self.filter));
            for entity in targets {
                self.run_once(world, commands, dt, entity, Some(&event.args), usage)?;
            }
        }
        Ok(())
    }

    /// Watches the entities that match the rule's filter.
    pub(crate) fn watch(&self, world: &mut World, keep_values: bool) -> WatchId {
        world.watch(&self.filter.with, &self.filter.without, keep_values)
    }

    /// Runs the body for every entity that left since the last frame. Those that
    /// do not fit into this frame's limits wait for the next one.
    fn run_ends(
        &self,
        world: &mut World,
        commands: &mut Commands,
        dt: f64,
        watch: WatchId,
        usage: &mut Usage,
    ) -> Result<(), Failure> {
        // Only those that were here in an earlier frame can leave.
        world.take_entered(watch);
        while world.left_count(watch) > 0 {
            self.check_steps(usage)?;
            let Some(mut left) = world.pop_left(watch) else {
                break;
            };
            let entity = left.entity;
            let mut body = Body {
                world,
                commands,
                event: None,
                last: Some(Last {
                    with: &self.filter.with,
                    components: &mut left.components,
                }),
                dt,
                entity,
                frame: &mut Frame::default(),
                usage,
            };
            if let Err(failure) = body.run(self) {
                use RuntimeErrorKind::{TooManyCommands, TooManyEvents};
                // The others would fail as well in this frame.
                let full = matches!(failure.1, TooManyCommands | TooManyEvents);
                self.report(world, failure, Some(entity));
                if full {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Fails if the rule has used up its steps for this frame.
    pub(crate) fn check_steps(&self, usage: &Usage) -> Result<(), Failure> {
        if usage.steps + usage.called.get() >= MAX_FRAME_STEPS {
            return Err((self.name.pos, RuntimeErrorKind::TooManyFrameSteps));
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
        event: Option<&[Value]>,
        usage: &mut Usage,
    ) -> Result<(), Failure> {
        self.check_steps(usage)?;
        let mut body = Body {
            world,
            commands,
            event,
            last: None,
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
        // Rules that use the same function can fail at the same place.
        let known = log.iter_mut().find(|e| {
            (e.script, e.pos, e.kind) == (self.script, pos, kind) && e.rule == self.name.text
        });
        if let Some(e) = known {
            e.count += 1;
            e.entity = entity;
        } else {
            log.push(RuntimeError {
                script: self.script,
                rule: self.name.text.clone(),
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

/// What an entity had when it stopped matching a filter.
pub(crate) struct Last<'a> {
    /// The components of the filter.
    with: &'a [ComponentId],
    /// In the same order.
    components: &'a mut [LastValues],
}

/// Dead entities have no components, so they never match.
fn matches(world: &World, e: Entity, filter: &Filter) -> bool {
    filter.with.iter().all(|&c| world.has(e, c)) && !filter.without.iter().any(|&c| world.has(e, c))
}

/// How far a body has run for one entity.
#[derive(Default)]
pub(crate) struct Frame {
    /// Index of the next op.
    at: usize,
    locals: Vec<Value>,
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
    /// Arguments of the event being handled.
    pub(crate) event: Option<&'a [Value]>,
    /// Set in `on end`.
    pub(crate) last: Option<Last<'a>>,
    pub(crate) dt: f64,
    pub(crate) entity: Entity,
    pub(crate) frame: &'a mut Frame,
    pub(crate) usage: &'a mut Usage,
}

impl Body<'_> {
    /// Continues at `frame.at` until a wait or the end of the body.
    pub(crate) fn run(&mut self, system: &RuleSystem) -> Result<Outcome, Failure> {
        self.usage.steps += self.usage.called.take();
        self.locate_moving(system);
        self.usage.steps += 1;
        let mut limit = self.usage.steps + MAX_STEPS;
        let body_limit = self.usage.steps + MAX_FRAME_STEPS;
        let mut pos = Pos { line: 1, column: 1 };
        while let Some(op) = system.code.ops.get(self.frame.at) {
            pos = op.pos().unwrap_or(pos);
            self.usage.steps += self.usage.called.take();
            if self.usage.steps >= limit {
                return Err((pos, RuntimeErrorKind::TooManySteps));
            }
            let at = self.frame.at;
            self.usage.steps += system.costs[at];
            self.frame.at += 1;
            match op {
                Op::Do(action, pos) => self.act(action, *pos)?,
                Op::JumpIfNot(condition, to) => {
                    if !self.condition(condition)? {
                        self.frame.at = *to;
                    }
                }
                Op::Bind {
                    target,
                    filter,
                    otherwise,
                } => match self.entity_value(target)? {
                    Some(e) if matches(self.world, e, filter) => self.bind(e),
                    _ => self.frame.at = *otherwise,
                },
                Op::EachNearStart(near, pos) => {
                    let before = self.usage.steps;
                    let (points, center, radius) = self.search(system, near)?;
                    let entities = points.within(center, radius, &mut self.usage.steps);
                    limit += self.usage.steps - before;
                    self.check_body(body_limit, *pos)?;
                    self.frame.loops.push((entities.into(), 0));
                }
                Op::Nearest {
                    near,
                    otherwise,
                    pos,
                } => {
                    let before = self.usage.steps;
                    let (points, center, radius) = self.search(system, near)?;
                    let steps = &mut self.usage.steps;
                    let found = points.nearest(center, radius, self.entity, steps);
                    limit += self.usage.steps - before;
                    self.check_body(body_limit, *pos)?;
                    match found {
                        Some(e) => self.bind(e),
                        None => self.frame.at = *otherwise,
                    }
                }
                Op::EachStart(filter, _) => {
                    let entities = match self.usage.matches.get(&at) {
                        Some(entities) => Rc::clone(entities),
                        None => {
                            let entities = self.world.query(&filter.with, &filter.without);
                            let entities: Rc<[Entity]> = entities.into();
                            self.usage.matches.insert(at, Rc::clone(&entities));
                            entities
                        }
                    };
                    self.frame.loops.push((entities, 0));
                }
                Op::EachNext { end, .. } => {
                    let (entities, done) = self.frame.loops.last_mut().expect("a loop is running");
                    if let Some(&e) = entities.get(*done) {
                        *done += 1;
                        self.bind(e);
                        // The loop ends by itself, so `MAX_STEPS` does not apply
                        // to it. Nor does it to searches.
                        self.check_body(body_limit, pos)?;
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

    /// Fails if this body alone has used up the steps of a frame. What other
    /// entities have used up does not count: failing would end a fiber that did
    /// nothing wrong.
    fn check_body(&self, limit: usize, pos: Pos) -> Result<(), Failure> {
        if self.usage.steps >= limit {
            return Err((pos, RuntimeErrorKind::TooManyFrameSteps));
        }
        Ok(())
    }

    /// Returns what to search, from where, and how far.
    fn search(
        &mut self,
        system: &RuleSystem,
        near: &Near,
    ) -> Result<(Rc<Points>, Position, f64), Failure> {
        let float = |value, pos| match value {
            Value::Float(v) => Ok(v),
            _ => Err((pos, TYPE_MISMATCH)),
        };
        let mut center = Position::default();
        for (x, field) in center.iter_mut().zip(&near.center) {
            *x = float(self.field(field)?, field.pos)?;
        }
        let radius = match &near.radius {
            Some(e) => float(self.eval(e)?, e.pos)?,
            None => f64::INFINITY,
        };
        let points = match self.usage.points.get(&near.targets) {
            Some(points) => Rc::clone(points),
            None => self.locate(near.targets, &system.code.targets[near.targets]),
        };
        Ok((points, center, radius))
    }

    /// Finds out where all entities are that the first body of the frame can move
    /// before a search. Otherwise the results would depend on which entity is
    /// first. Those that cannot move are left until a search needs them.
    fn locate_moving(&mut self, system: &RuleSystem) {
        if std::mem::replace(&mut self.usage.located, true) {
            return;
        }
        for (i, targets) in system.code.targets.iter().enumerate() {
            // Too many to fit into a frame. The rest is left to `search`, which
            // makes the body fail in the end.
            if self.usage.steps >= MAX_FRAME_STEPS {
                break;
            }
            if targets.can_move {
                self.locate(i, targets);
            }
        }
    }

    /// `index` is that of `targets` in the rule's code.
    fn locate(&mut self, index: usize, targets: &Targets) -> Rc<Points> {
        let position = |e: Entity| {
            let mut position = Position::default();
            for (x, (component, field)) in position.iter_mut().zip(&targets.fields) {
                let value = self.world.get_field_at(e, *component, *field);
                let Ok(Value::Float(v)) = value else {
                    return None;
                };
                *x = v;
            }
            Some((position, e))
        };
        let filter = &targets.filter;
        let entities = self.world.query(&filter.with, &filter.without);
        self.usage.steps += entities.len() * LOCATE_STEPS;
        let positions = entities.into_iter().filter_map(position).collect();
        let points = Rc::new(Points::new(positions, targets.fields.len()));
        self.usage.points.insert(index, Rc::clone(&points));
        points
    }

    fn bind(&mut self, e: Entity) {
        self.frame.locals.push(Value::Entity(Some(e)));
    }

    fn act(&mut self, action: &Action, pos: Pos) -> Result<(), Failure> {
        match action {
            Action::Let(value) => {
                let value = self.eval(value)?;
                self.frame.locals.push(value);
            }
            Action::Assign { field, op, value } => {
                let mut value = self.eval(value)?;
                if let Some(op) = op {
                    value = binary(*op, self.field(field)?, value).map_err(|kind| (pos, kind))?;
                }
                if let Some(last) = self.last_value(field) {
                    *last = value;
                    return Ok(());
                }
                self.world
                    .set_field_at(self.owner(field), field.component, field.index, value)
                    .map_err(|e| (field.pos, RuntimeErrorKind::Ecs(e)))?;
            }
            Action::Emit { event, fields, to } => {
                let defaults = event.fields.iter().map(|f| f.default.clone());
                let mut args: Vec<Value> = defaults.collect();
                for (index, value) in fields {
                    args[*index] = self.eval(value)?;
                }
                let weight = args.iter().map(value_weight).sum::<usize>();
                self.charge(pos, 1 + weight)?;
                let source = match to {
                    Receiver::Everyone => None,
                    Receiver::SelfEntity => Some(self.entity),
                    Receiver::One(to) => match self.entity_value(to)? {
                        // An event without a source would reach every entity.
                        None => return Ok(()),
                        target => target,
                    },
                };
                if self.world.pending_events() >= MAX_PENDING_EVENTS {
                    return Err((pos, RuntimeErrorKind::TooManyEvents));
                }
                self.world.emit(Event {
                    name: event.name.clone(),
                    args,
                    source,
                });
            }
            Action::Add(init) => {
                let (component, fields) = self.init(init)?;
                self.queue(pos, weight(init, &fields))?;
                self.commands.add_with(self.entity, component, fields);
            }
            Action::Spawn(inits) => {
                let components = inits.iter().map(|init| self.init(init));
                let components: Vec<ComponentInit> = components.collect::<Result<_, _>>()?;
                if self.world.entity_count() + self.commands.pending_spawns() >= MAX_ENTITIES {
                    return Err((pos, RuntimeErrorKind::TooManyEntities));
                }
                let weights = inits.iter().zip(&components);
                let weights = weights.map(|(init, (_, fields))| weight(init, fields));
                self.queue(pos, 1 + weights.sum::<usize>())?;
                self.commands.spawn(components);
            }
            Action::Remove(component) => {
                self.queue(pos, 1)?;
                self.commands.remove(self.entity, *component);
            }
            Action::Despawn => {
                self.queue(pos, 1)?;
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

    fn charge(&mut self, pos: Pos, weight: usize) -> Result<(), Failure> {
        if self.usage.commands + weight > MAX_FRAME_COMMANDS {
            return Err((pos, RuntimeErrorKind::TooManyCommands));
        }
        self.usage.commands += weight;
        Ok(())
    }

    fn init(&self, init: &Init) -> Result<ComponentInit, Failure> {
        let fields = init.fields.iter();
        let fields = fields.map(|(name, value)| Ok((name.clone(), self.eval(value)?)));
        Ok((init.component, fields.collect::<Result<_, _>>()?))
    }

    /// The entity whose field this is.
    fn owner(&self, field: &Field) -> Entity {
        match field.on.map(|local| &self.frame.locals[local]) {
            None => self.entity,
            Some(Value::Entity(Some(e))) => *e,
            Some(other) => unreachable!("a bound name holds {other:?}"),
        }
    }

    /// Index in `Last::components`, if the entity no longer has the field.
    fn lost(&self, field: &Field) -> Option<usize> {
        let last = self.last.as_ref().filter(|_| field.on.is_none())?;
        let i = last.with.iter().position(|&c| c == field.component)?;
        let lost = last.components[i].lost || !self.world.has(self.entity, field.component);
        lost.then_some(i)
    }

    /// The value the field had, if the entity no longer has it.
    fn last_value(&mut self, field: &Field) -> Option<&mut Value> {
        let i = self.lost(field)?;
        self.last.as_mut()?.components[i]
            .values
            .get_mut(field.index)
    }

    fn field(&self, field: &Field) -> Result<Value, Failure> {
        if let (Some(i), Some(last)) = (self.lost(field), &self.last) {
            return Ok(last.components[i].values[field.index].clone());
        }
        self.world
            .get_field_at(self.owner(field), field.component, field.index)
            .map_err(|e| (field.pos, RuntimeErrorKind::Ecs(e)))
    }

    pub(crate) fn condition(&self, e: &Expr) -> Result<bool, Failure> {
        self.condition_with(e, &self.frame.locals)
    }

    fn condition_with(&self, e: &Expr, locals: &[Value]) -> Result<bool, Failure> {
        match self.eval_with(e, locals)? {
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
        self.eval_with(e, &self.frame.locals)
    }

    /// Returns the value of a function. `locals` are the arguments.
    fn call(&self, function: &Function, mut locals: Vec<Value>) -> Result<Value, Failure> {
        let mut steps = function.body.iter();
        loop {
            let step = steps.next().expect("every block returns");
            let called = &self.usage.called;
            called.set(called.get() + step.cost);
            match &step.kind {
                StepKind::Let(value) => {
                    let value = self.eval_with(value, &locals)?;
                    locals.push(value);
                }
                StepKind::If(condition, then) => {
                    if self.condition_with(condition, &locals)? {
                        steps = then.iter();
                    }
                }
                StepKind::Return(value) => return self.eval_with(value, &locals),
            }
        }
    }

    fn eval_with(&self, e: &Expr, locals: &[Value]) -> Result<Value, Failure> {
        let at = |kind| (e.pos, kind);
        Ok(match &e.kind {
            ExprKind::Literal(v) => v.clone(),
            ExprKind::Dt => Value::Float(self.dt),
            ExprKind::SelfEntity => Value::Entity(Some(self.entity)),
            ExprKind::Local(local) => locals[*local].clone(),
            ExprKind::Field(field) => self.field(field)?,
            ExprKind::EventField(index) => {
                self.event.expect("the checker allows it only in `on`")[*index].clone()
            }
            ExprKind::Has(component) => Value::Bool(self.world.has(self.entity, *component)),
            ExprKind::Convert(to, value) => match (to, self.eval_with(value, locals)?) {
                (FieldType::Int, Value::Float(v)) => Value::Int(v as i64),
                (FieldType::Float, Value::Int(v)) => Value::Float(v as f64),
                _ => return Err(at(TYPE_MISMATCH)),
            },
            ExprKind::Call(function, args) => {
                let args = args.iter().map(|e| self.eval_with(e, locals));
                self.call(function, args.collect::<Result<_, _>>()?)?
            }
            ExprKind::Random(low, high) => {
                let ends = (self.eval_with(low, locals)?, self.eval_with(high, locals)?);
                let random = self.world.resource::<Random>();
                match (random.expect("added before the rule runs"), ends) {
                    (random, (Value::Int(l), Value::Int(h))) => Value::Int(random.int(l, h)),
                    (random, (Value::Float(l), Value::Float(h))) => {
                        Value::Float(random.float(l, h))
                    }
                    _ => return Err(at(TYPE_MISMATCH)),
                }
            }
            ExprKind::Unary(UnaryOp::Not, value) => {
                Value::Bool(!self.condition_with(value, locals)?)
            }
            ExprKind::Unary(UnaryOp::Sqrt, value) => match self.eval_with(value, locals)? {
                Value::Float(v) => Value::Float(v.sqrt()),
                _ => return Err(at(TYPE_MISMATCH)),
            },
            ExprKind::Unary(UnaryOp::Neg, value) => match self.eval_with(value, locals)? {
                Value::Int(v) => {
                    let negated = v.checked_neg();
                    Value::Int(negated.ok_or(at(RuntimeErrorKind::IntOverflow))?)
                }
                Value::Float(v) => Value::Float(-v),
                _ => return Err(at(TYPE_MISMATCH)),
            },
            ExprKind::Binary(BinaryOp::And, left, right) => Value::Bool(
                self.condition_with(left, locals)? && self.condition_with(right, locals)?,
            ),
            ExprKind::Binary(BinaryOp::Or, left, right) => Value::Bool(
                self.condition_with(left, locals)? || self.condition_with(right, locals)?,
            ),
            ExprKind::Binary(op, left, right) => binary(
                *op,
                self.eval_with(left, locals)?,
                self.eval_with(right, locals)?,
            )
            .map_err(at)?,
        })
    }
}

/// What a component with these values, besides its defaults, counts as towards
/// `MAX_FRAME_COMMANDS`.
fn weight(init: &Init, fields: &[(String, Value)]) -> usize {
    init.weight + fields.iter().map(|(_, v)| value_weight(v)).sum::<usize>()
}

pub(crate) fn value_weight(v: &Value) -> usize {
    match v {
        Value::Str(s) => 1 + s.len() / 64,
        _ => 1,
    }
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
