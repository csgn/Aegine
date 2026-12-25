//! A small, statically checked rule language for `engine-core`.

mod ast;
mod check;
mod code;
mod diagnostic;
mod fiber;
mod file;
mod lexer;
mod live;
mod near;
mod parser;
mod random;
mod run;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use engine_core::{ComponentId, FieldDef, Schema, Value, World};

pub use diagnostic::{Diagnostic, Pos};
pub use file::{FileError, ScriptFile};
pub use live::{check_script, load, LoadError, ScriptText};
pub use random::set_random_seed;
pub use run::{
    runtime_errors, Program, RuntimeError, RuntimeErrorKind, MAX_ENTITIES, MAX_FRAME_COMMANDS,
    MAX_FRAME_STEPS, MAX_PENDING_ENDS, MAX_PENDING_EVENTS, MAX_STEPS,
};

/// A description of the language with examples, in Markdown.
pub const LANGUAGE: &str = include_str!("../LANGUAGE.md");

/// Compiles a script and registers its components in `world`. Components the
/// script uses but does not declare must already be registered. On error the
/// world is unchanged.
///
/// The script cannot change afterwards. Use `load` for one that can.
pub fn compile(src: &str, world: &mut World) -> Result<Program, Vec<Diagnostic>> {
    let script = parser::parse(src).map_err(|e| vec![e])?;
    let earlier = world.resource::<Compiled>();
    let events = earlier.map_or(Vec::new(), |c| vec![&c.events, &c.live.events]);
    let known = check::registered(&world.registry);
    let errors = errors(&script, &known, &events);
    if !errors.is_empty() {
        return Err(errors);
    }
    for component in &script.components {
        world
            .registry
            .register_dynamic(schema(component))
            .expect("names were checked");
    }
    let events = events_of(&script);
    let index = compiled(world).new_script();
    let functions = code::lower_functions(&script.functions);
    let names = code::Names {
        functions: &functions,
        registry: &world.registry,
        events: &events,
        used: Default::default(),
    };
    let rules = script.rules.iter();
    let rules = rules.map(|rule| run::RuleSystem::new(index, rule, &names));
    let rules = rules.collect();
    let used = names.used.into_inner();
    let compiled = compiled(world);
    compiled.events.extend(events);
    compiled.fixed.extend(used);
    Ok(Program { rules })
}

/// The events that scripts in this world declare, sorted by name.
pub fn event_schemas(world: &World) -> Vec<&Schema> {
    let Some(compiled) = world.resource::<Compiled>() else {
        return Vec::new();
    };
    // Scripts that declare the same event declare the same fields.
    let all = compiled.events.iter().chain(&compiled.live.events);
    let by_name: BTreeMap<&String, &Schema> = all.map(|(name, s)| (name, &**s)).collect();
    by_name.into_values().collect()
}

/// The name of a script given to `load`, for the number in `RuntimeError`.
/// `None` for scripts from `compile`.
pub fn script_name(world: &World, script: u32) -> Option<&str> {
    world.resource::<Compiled>()?.live.name(script)
}

/// The names of the scripts from `load` that run and are not empty, in order.
pub fn script_names(world: &World) -> Vec<&str> {
    let compiled = world.resource::<Compiled>();
    compiled.map_or(Vec::new(), |c| c.live.running().collect())
}

/// The text of a script from `load`. `None` if there is no script with this name.
pub fn script_text<'a>(world: &'a World, name: &str) -> Option<ScriptText<'a>> {
    world.resource::<Compiled>()?.live.text(name)
}

/// The names of the scripts whose latest version has errors, so that it waits.
pub fn waiting_scripts(world: &World) -> Vec<&str> {
    let compiled = world.resource::<Compiled>();
    compiled.map_or(Vec::new(), |c| c.live.waiting().collect())
}

/// What scripts brought into a world.
#[derive(Default)]
struct Compiled {
    /// How many scripts there are.
    scripts: u32,
    /// Declared by scripts from `compile`.
    events: code::Events,
    /// Components used by scripts from `compile`, which rely on their fields.
    fixed: BTreeSet<ComponentId>,
    live: live::Live,
}

impl Compiled {
    /// Returns the index of the script.
    fn new_script(&mut self) -> u32 {
        self.scripts += 1;
        self.scripts - 1
    }
}

fn compiled(world: &mut World) -> &mut Compiled {
    if world.resource::<Compiled>().is_none() {
        world.insert_resource(Compiled::default());
    }
    world.resource_mut().expect("just inserted")
}

/// Checks a script against the components and events that exist already.
fn errors(
    script: &ast::Script,
    known: &check::Components,
    events: &[&code::Events],
) -> Vec<Diagnostic> {
    let mut errors = check::check(script, known);
    errors.extend(conflicting_events(script, events));
    errors.sort_by_key(|e| (e.pos.line, e.pos.column));
    errors
}

/// Arguments are passed by position, so every script must declare an event
/// with the same fields in the same order. Defaults may differ.
fn conflicting_events(script: &ast::Script, events: &[&code::Events]) -> Vec<Diagnostic> {
    let differs = |d: &&ast::Declaration| {
        let mut earlier = events.iter().filter_map(|events| events.get(&d.name.text));
        earlier.any(|earlier| !same_fields(earlier, d))
    };
    let conflicts = script.events.iter().filter(differs);
    conflicts
        .map(|d| {
            let name = &d.name.text;
            let message = format!("event '{name}' is declared differently by an earlier script");
            Diagnostic::new(d.name.pos, message)
        })
        .collect()
}

/// Whether the names, types and order of the fields match.
fn same_fields(schema: &Schema, d: &ast::Declaration) -> bool {
    let fields = schema.fields.iter().map(|f| (&f.name, f.default.ty()));
    fields.eq(d.fields.iter().map(|(name, v)| (&name.text, v.ty())))
}

fn events_of(script: &ast::Script) -> code::Events {
    let events = script.events.iter().map(schema);
    events.map(|s| (s.name.clone(), Rc::new(s))).collect()
}

fn schema(d: &ast::Declaration) -> Schema {
    let field = |(name, default): &(ast::Name, Value)| FieldDef {
        name: name.text.clone(),
        default: default.clone(),
    };
    Schema {
        name: d.name.text.clone(),
        fields: d.fields.iter().map(field).collect(),
    }
}
