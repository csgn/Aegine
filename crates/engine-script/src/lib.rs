//! A small, statically checked rule language for `engine-core`.

mod ast;
mod check;
mod code;
mod diagnostic;
mod fiber;
mod lexer;
mod parser;
mod run;

use std::rc::Rc;

use engine_core::{FieldDef, Schema, World};

pub use diagnostic::{Diagnostic, Pos};
pub use run::{
    runtime_errors, Program, RuntimeError, RuntimeErrorKind, MAX_ENTITIES, MAX_FRAME_COMMANDS,
    MAX_FRAME_STEPS, MAX_PENDING_EVENTS, MAX_STEPS,
};

/// Compiles a script and registers its components in `world`. Components the
/// script uses but does not declare must already be registered. On error the
/// world is unchanged.
pub fn compile(src: &str, world: &mut World) -> Result<Program, Vec<Diagnostic>> {
    let script = parser::parse(src).map_err(|e| vec![e])?;
    let mut errors = check::check(&script, &world.registry);
    errors.extend(conflicting_events(&script, world));
    errors.sort_by_key(|e| (e.pos.line, e.pos.column));
    if !errors.is_empty() {
        return Err(errors);
    }
    for component in script.components {
        world
            .registry
            .register_dynamic(schema(component))
            .expect("names were checked");
    }
    let events = script.events.into_iter().map(schema);
    let events: code::Events = events.map(|s| (s.name.clone(), Rc::new(s))).collect();
    if world.resource::<Compiled>().is_none() {
        world.insert_resource(Compiled::default());
    }
    let compiled = world.resource_mut::<Compiled>().expect("just inserted");
    let script_index = compiled.scripts;
    compiled.scripts += 1;
    compiled.events.extend(events.clone());
    let names = code::Names {
        registry: &world.registry,
        events: &events,
    };
    let rules = script.rules.iter();
    let rules = rules.map(|rule| run::RuleSystem::new(script_index, rule, &names));
    Ok(Program {
        rules: rules.collect(),
    })
}

/// What earlier scripts brought into a world.
#[derive(Default)]
struct Compiled {
    scripts: u32,
    events: code::Events,
}

/// Arguments are passed by position, so every script must declare an event
/// with the same fields in the same order. Defaults may differ.
fn conflicting_events(script: &ast::Script, world: &World) -> Vec<Diagnostic> {
    let Some(compiled) = world.resource::<Compiled>() else {
        return Vec::new();
    };
    let differs = |d: &&ast::Declaration| {
        compiled.events.get(&d.name.text).is_some_and(|earlier| {
            let earlier = earlier.fields.iter().map(|f| (&f.name, f.default.ty()));
            !earlier.eq(d.fields.iter().map(|(name, v)| (&name.text, v.ty())))
        })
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

fn schema(d: ast::Declaration) -> Schema {
    let field = |(name, default): (ast::Name, _)| FieldDef {
        name: name.text,
        default,
    };
    Schema {
        name: d.name.text,
        fields: d.fields.into_iter().map(field).collect(),
    }
}
