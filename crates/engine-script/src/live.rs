//! Scripts that can be replaced while the game runs.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;

use engine_core::{ComponentId, FieldDef, Schedule, Value, World};

use crate::ast::{Rule, Script, Trigger};
use crate::check::{field_types, registered};
use crate::code::{Events, Names};
use crate::diagnostic::Diagnostic;
use crate::fiber::Fibers;
use crate::lexer::TokenKind;
use crate::parser::parse;
use crate::run::{clear_errors, RuleSystem};
use crate::{compiled, errors, events_of, same_fields, schema, Compiled};

/// An error in a script given to `load`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LoadError {
    /// The name of the script that has the error. It can be another one than the
    /// script being loaded, if that one no longer has what the other needs.
    pub script: String,
    pub diagnostic: Diagnostic,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.script, self.diagnostic)
    }
}

impl std::error::Error for LoadError {}

/// Everything loaded into a world.
#[derive(Default)]
pub(crate) struct Live {
    scripts: Vec<LiveScript>,
    /// Every component a script ever declared here, even if none does now.
    components: BTreeMap<String, ComponentId>,
    /// The events the running scripts declare.
    pub(crate) events: Events,
}

struct LiveScript {
    name: String,
    index: u32,
    /// `None` until a version without errors was loaded.
    running: Option<String>,
    /// The latest source. If it is not running, it had errors.
    latest: String,
    fibers: Vec<LiveFiber>,
}

/// Lets a fiber go on after its script was replaced.
struct LiveFiber {
    key: FiberKey,
    /// The components it uses.
    used: BTreeSet<ComponentId>,
    progress: Rc<RefCell<Fibers>>,
}

/// Two fibers with the same key do the same.
#[derive(PartialEq)]
struct FiberKey {
    /// The name and the filter, which a behavior adds to.
    names: Vec<String>,
    tokens: Vec<TokenKind>,
}

impl FiberKey {
    fn new(rule: &Rule) -> FiberKey {
        let names = [&rule.name].into_iter().chain(&rule.with);
        FiberKey {
            names: names.map(|n| n.text.clone()).collect(),
            tokens: rule.tokens.clone(),
        }
    }
}

/// Loads a script, or replaces the one that was loaded under the same `name`.
/// Call it between two frames, always with the same `schedule` for a `world`.
///
/// Scripts run in the order in which their names were first given to `load`, and
/// can use what earlier ones declare. If a script has errors, everything stays as
/// it was. The script then waits, and is tried again whenever another one loads,
/// because a change can span several scripts.
///
/// When a script is replaced, entities and their components stay. A component's
/// fields follow its new declaration: see `World::redefine`. Fibers that were
/// not edited go on where they were; edited and failed ones start again. The
/// runtime errors of all loaded scripts are cleared.
pub fn load(
    name: &str,
    src: &str,
    world: &mut World,
    schedule: &mut Schedule,
) -> Result<(), Vec<LoadError>> {
    // Taken out, so that the world can change meanwhile.
    let mut state = std::mem::take(compiled(world));
    let result = state.load(name, src, world, schedule);
    *compiled(world) = state;
    result
}

/// Which source of each script to run, in the order of `Live::scripts`. `None`
/// leaves the script out.
type Sources = Vec<Option<String>>;

impl Compiled {
    fn load(
        &mut self,
        name: &str,
        src: &str,
        world: &mut World,
        schedule: &mut Schedule,
    ) -> Result<(), Vec<LoadError>> {
        let known = self.live.scripts.iter().position(|s| s.name == name);
        let loaded = known.unwrap_or_else(|| {
            let index = self.new_script();
            self.live.scripts.push(LiveScript {
                name: name.to_owned(),
                index,
                running: None,
                latest: String::new(),
                fibers: Vec::new(),
            });
            // Takes its place in the order, even if it has errors for now.
            schedule.set_group(&group(name), Vec::new());
            self.live.scripts.len() - 1
        });
        self.live.scripts[loaded].latest = src.to_owned();
        let (sources, scripts) = self.newest_that_fit(loaded, world)?;
        let running = self.live.scripts.iter().map(|s| &s.running);
        if !running.eq(&sources) {
            self.replace(sources, scripts, world, schedule);
        }
        Ok(())
    }

    /// Finds sources without errors that include the latest one of the script
    /// `loaded`. The errors, if there are none, are those in the latest sources.
    fn newest_that_fit(
        &self,
        loaded: usize,
        world: &World,
    ) -> Result<(Sources, Vec<Script>), Vec<LoadError>> {
        // Edits that wait may fit now. Leave out only those with errors.
        let scripts = &self.live.scripts;
        let mut sources: Sources = scripts.iter().map(|s| Some(s.latest.clone())).collect();
        let mut left_out = BTreeMap::new();
        let errors = loop {
            let errors = match self.check(&sources, world) {
                Ok(checked) => return Ok((sources, checked)),
                Err(errors) => errors,
            };
            let mut changed = false;
            for (i, script) in scripts.iter().enumerate() {
                let own = errors.iter().filter(|e| e.script == script.name);
                let own: Vec<LoadError> = own.cloned().collect();
                if i != loaded && !own.is_empty() && sources[i] != script.running {
                    sources[i] = script.running.clone();
                    left_out.insert(&script.name, own);
                    changed = true;
                }
            }
            if !changed {
                break errors;
            }
        };
        // An edit that waits may have been the cause.
        let mut sources: Sources = scripts.iter().map(|s| s.running.clone()).collect();
        sources[loaded] = Some(scripts[loaded].latest.clone());
        if let Ok(checked) = self.check(&sources, world) {
            return Ok((sources, checked));
        }
        // An error in a version that only still runs would point to text that its
        // author no longer sees.
        let mut reported = Vec::new();
        for e in errors {
            match left_out.get_mut(&e.script) {
                Some(latest) => reported.append(latest),
                None => reported.push(e),
            }
        }
        Err(reported)
    }

    fn check(&self, sources: &Sources, world: &World) -> Result<Vec<Script>, Vec<LoadError>> {
        let mut known = registered(&world.registry);
        known.retain(|name, _| !self.live.components.contains_key(name));
        let mut events = Events::new();
        let mut scripts = Vec::new();
        let mut all = Vec::new();
        for (live, src) in self.live.scripts.iter().zip(sources) {
            let Some(src) = src else { continue };
            let located = |diagnostic| LoadError {
                script: live.name.clone(),
                diagnostic,
            };
            let script = match parse(src) {
                Ok(script) => script,
                Err(e) => {
                    // Nothing is known of what it declares, so the scripts after
                    // it would only have misleading errors.
                    all.push(located(e));
                    return Err(all);
                }
            };
            let mut found = errors(&script, &known, &[&self.events, &events]);
            found.extend(self.fixed_components(&script, world));
            for component in &script.components {
                let schema = schema(component);
                let fields = field_types(&schema);
                known.entry(schema.name).or_insert(fields);
            }
            events.extend(events_of(&script));
            scripts.push(script);
            found.sort_by_key(|e| (e.pos.line, e.pos.column));
            all.extend(found.into_iter().map(located));
        }
        if all.is_empty() {
            Ok(scripts)
        } else {
            Err(all)
        }
    }

    /// Finds changes to components that scripts from `compile` rely on.
    fn fixed_components(&self, script: &Script, world: &World) -> Vec<Diagnostic> {
        let changed = script.components.iter().filter(|d| {
            let id = self.live.components.get(&d.name.text);
            id.is_some_and(|id| {
                self.fixed.contains(id) && !same_fields(world.registry.schema(*id), d)
            })
        });
        changed
            .map(|d| {
                let message = format!(
                    "'{}' is used by a script that cannot be reloaded, so its fields must stay the same",
                    d.name.text
                );
                Diagnostic::new(d.name.pos, message)
            })
            .collect()
    }

    /// Makes `sources` the running ones. `checked` has their contents.
    fn replace(
        &mut self,
        sources: Sources,
        checked: Vec<Script>,
        world: &mut World,
        schedule: &mut Schedule,
    ) {
        let retyped = self.declare_components(&checked, world);
        let mut events = Events::new();
        let scripts = self.live.scripts.iter_mut().zip(sources);
        let present = scripts.filter_map(|(live, src)| Some((live, src?)));
        for ((live, src), script) in present.zip(&checked) {
            live.running = Some(src);
            // An edit to one script can fix an error in another.
            clear_errors(world, live.index);
            let own_events = events_of(script);
            let mut old = std::mem::take(&mut live.fibers);
            old.retain(|f| f.used.is_disjoint(&retyped));
            let mut systems = Vec::new();
            for rule in &script.rules {
                let names = Names {
                    registry: &world.registry,
                    events: &own_events,
                    used: RefCell::default(),
                };
                let system = RuleSystem::new(live.index, rule, &names);
                let mut progress = Rc::default();
                if let Trigger::Fiber = rule.trigger {
                    let key = FiberKey::new(rule);
                    if let Some(same) = old.iter().find(|f| f.key == key) {
                        progress = Rc::clone(&same.progress);
                        same.progress.borrow_mut().restart_failed();
                    }
                    live.fibers.push(LiveFiber {
                        key,
                        used: names.used.into_inner(),
                        progress: Rc::clone(&progress),
                    });
                }
                systems.push(system.into_system(progress));
            }
            schedule.set_group(&group(&live.name), systems);
            events.extend(own_events);
        }
        self.update_pending_events(&events, world);
        self.live.events = events;
    }

    /// Registers or redefines every component. Returns those with a field that
    /// changed its type.
    fn declare_components(
        &mut self,
        scripts: &[Script],
        world: &mut World,
    ) -> BTreeSet<ComponentId> {
        const CHECKED: &str = "components were checked";
        let mut retyped = BTreeSet::new();
        for schema in scripts.iter().flat_map(|s| &s.components).map(schema) {
            let Some(&id) = self.live.components.get(&schema.name) else {
                let name = schema.name.clone();
                let id = world.registry.register_dynamic(schema).expect(CHECKED);
                self.live.components.insert(name, id);
                continue;
            };
            let old = world.registry.schema(id);
            if *old == schema {
                continue;
            }
            let (old, new) = (field_types(old), field_types(&schema));
            if new
                .iter()
                .any(|(f, ty)| old.get(f).is_some_and(|old| old != ty))
            {
                retyped.insert(id);
            }
            world.redefine(id, schema.fields).expect(CHECKED);
        }
        retyped
    }

    /// Passes on the arguments of events that wait for the next frame by name,
    /// because their positions may have changed. Drops those that are no longer
    /// declared: they could be declared differently before they are delivered.
    fn update_pending_events(&self, new: &Events, world: &mut World) {
        world.retain_pending_events(|event| {
            let Some(old) = self.live.events.get(&event.name) else {
                return true;
            };
            let Some(new) = new.get(&event.name) else {
                return self.events.contains_key(&event.name);
            };
            // Leaves alone what the host emitted with wrong arguments.
            let types = old.fields.iter().map(|f| f.default.ty());
            if old == new || !types.eq(event.args.iter().map(Value::ty)) {
                return true;
            }
            let args = new.fields.iter().map(|field| {
                let same =
                    |f: &FieldDef| f.name == field.name && f.default.ty() == field.default.ty();
                let i = old.fields.iter().position(same);
                i.map_or(&field.default, |i| &event.args[i]).clone()
            });
            event.args = args.collect();
            true
        });
    }
}

/// The group of systems that belongs to a script. The host may use the plain name
/// for its own.
fn group(script: &str) -> String {
    format!("script {script}")
}
