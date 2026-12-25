//! Scripts that can be replaced while the game runs.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;

use engine_core::{ComponentId, Schedule, Value, World};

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
    running: String,
    /// The latest source, which is not running if it had errors.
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
/// Scripts run in the order in which their names were first loaded, and can use
/// what earlier ones declare. If a script has errors, everything stays as it was.
///
/// When a script is replaced, entities and their components stay. A component's
/// fields follow its new declaration: see `World::redefine`. Fibers that were
/// not edited go on where they were; edited ones start again.
///
/// A change that spans several scripts can fail until the last of them is
/// loaded. It then takes effect as a whole.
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

/// The name and source of every script, in order.
type Sources = Vec<(String, String)>;

impl Compiled {
    fn load(
        &mut self,
        name: &str,
        src: &str,
        world: &mut World,
        schedule: &mut Schedule,
    ) -> Result<(), Vec<LoadError>> {
        let scripts = &mut self.live.scripts;
        let known = scripts.iter_mut().find(|s| s.name == name);
        let is_new = known.is_none();
        if let Some(script) = known {
            script.latest = src.to_owned();
        }
        let sources = |source: fn(&LiveScript) -> &String| {
            let sources = self.live.scripts.iter().map(|s| {
                let src = if s.name == name { &s.latest } else { source(s) };
                (s.name.clone(), src.clone())
            });
            let new = is_new.then(|| (name.to_owned(), src.to_owned()));
            sources.chain(new).collect::<Sources>()
        };
        // An earlier edit may have waited for this one. If not, an error in it
        // must not hold this one back.
        let latest = sources(|s| &s.latest);
        let running = sources(|s| &s.running);
        let (sources, scripts) = match self.check(&latest, world) {
            Ok(scripts) => (latest, scripts),
            Err(_) => {
                let scripts = self.check(&running, world)?;
                (running, scripts)
            }
        };
        self.replace(sources, scripts, world, schedule);
        Ok(())
    }

    fn check(&self, sources: &Sources, world: &World) -> Result<Vec<Script>, Vec<LoadError>> {
        let mut known = registered(&world.registry);
        known.retain(|name, _| !self.live.components.contains_key(name));
        let mut events = Events::new();
        let mut scripts = Vec::new();
        let mut all = Vec::new();
        for (name, src) in sources {
            let located = |diagnostic| LoadError {
                script: name.clone(),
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

    /// Makes the checked `scripts` the running ones.
    fn replace(
        &mut self,
        sources: Sources,
        scripts: Vec<Script>,
        world: &mut World,
        schedule: &mut Schedule,
    ) {
        let retyped = self.declare_components(&scripts, world);
        let mut events = Events::new();
        for (i, ((name, src), script)) in sources.into_iter().zip(&scripts).enumerate() {
            if i == self.live.scripts.len() {
                let index = self.new_script();
                self.live.scripts.push(LiveScript {
                    name: name.clone(),
                    index,
                    running: src.clone(),
                    latest: src.clone(),
                    fibers: Vec::new(),
                });
            }
            let live = &mut self.live.scripts[i];
            if live.running != src {
                clear_errors(world, live.index);
                live.running = src;
            }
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
                    }
                    live.fibers.push(LiveFiber {
                        key,
                        used: names.used.into_inner(),
                        progress: Rc::clone(&progress),
                    });
                }
                systems.push(system.into_system(progress));
            }
            schedule.set_group(&name, systems);
            events.extend(own_events);
        }
        update_pending_events(&self.live.events, &events, world);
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
}

/// Passes on the arguments of events that wait for the next frame by name,
/// because their positions may have changed.
fn update_pending_events(old: &Events, new: &Events, world: &mut World) {
    for event in world.pending_events_mut() {
        let (Some(old), Some(new)) = (old.get(&event.name), new.get(&event.name)) else {
            continue;
        };
        // Leaves alone what the host emitted with wrong arguments.
        let types = old.fields.iter().map(|f| f.default.ty());
        if old == new || !types.eq(event.args.iter().map(Value::ty)) {
            continue;
        }
        let args = new.fields.iter().map(|field| {
            let same = |f: &engine_core::FieldDef| {
                f.name == field.name && f.default.ty() == field.default.ty()
            };
            let i = old.fields.iter().position(same);
            i.map_or(&field.default, |i| &event.args[i]).clone()
        });
        event.args = args.collect();
    }
}
