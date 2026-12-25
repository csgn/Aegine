//! A small, statically checked rule language for `engine-core`.

mod ast;
mod check;
mod code;
mod diagnostic;
mod lexer;
mod parser;
mod run;

use std::collections::BTreeMap;

use engine_core::{FieldDef, Schema, World};

pub use diagnostic::{Diagnostic, Pos};
pub use run::{runtime_errors, Program, RuntimeError, RuntimeErrorKind, MAX_PENDING_EVENTS};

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
    let is_fiber = |r: &&ast::Rule| matches!(r.trigger, ast::Trigger::Fiber);
    if let Some(fiber) = script.rules.iter().find(is_fiber) {
        let message = "fibers are not supported yet";
        return Err(vec![Diagnostic::new(fiber.name.pos, message)]);
    }
    for component in script.components {
        world
            .registry
            .register_dynamic(schema(component))
            .expect("names were checked");
    }
    let events = script.events.into_iter().map(schema);
    let events: BTreeMap<String, Schema> = events.map(|s| (s.name.clone(), s)).collect();
    if world.resource::<Compiled>().is_none() {
        world.insert_resource(Compiled::default());
    }
    let compiled = world.resource_mut::<Compiled>().expect("just inserted");
    let script_index = compiled.scripts;
    compiled.scripts += 1;
    compiled.events.extend(events.clone());
    Ok(Program {
        script: script_index,
        rules: script.rules,
        events,
    })
}

/// What earlier scripts brought into a world.
#[derive(Default)]
struct Compiled {
    scripts: u32,
    events: BTreeMap<String, Schema>,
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
