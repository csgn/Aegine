//! A small, statically checked rule language for `engine-core`.

mod ast;
mod check;
mod diagnostic;
mod lexer;
mod parser;
mod run;

use engine_core::{FieldDef, Schema, World};

pub use diagnostic::{Diagnostic, Pos};
pub use run::{runtime_errors, Program, RuntimeError, RuntimeErrorKind};

/// Compiles a script and registers its components in `world`. Components the
/// script uses but does not declare must already be registered. On error the
/// world is unchanged.
pub fn compile(src: &str, world: &mut World) -> Result<Program, Vec<Diagnostic>> {
    let script = parser::parse(src).map_err(|e| vec![e])?;
    let errors = check::check(&script, &world.registry);
    if !errors.is_empty() {
        return Err(errors);
    }
    if let Some(event) = script.events.first() {
        let message = "events are not supported yet";
        return Err(vec![Diagnostic::new(event.name.pos, message)]);
    }
    for component in script.components {
        world
            .registry
            .register_dynamic(schema(component))
            .expect("names were checked");
    }
    Ok(Program {
        rules: script.rules,
    })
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
