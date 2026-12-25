//! What clients can do with a world.

use engine_core::{Schedule, World};
use engine_script::{event_schemas, script_names};
use serde_json::{json, Map, Value as Json};

use crate::{values, Access};

struct Tool {
    name: &'static str,
    /// Clients need this much access to see it.
    access: Access,
    description: &'static str,
    /// The arguments as JSON Schema properties, and which ones are required.
    arguments: fn() -> (Json, &'static [&'static str]),
    run: fn(&mut Call) -> Answer,
}

/// JSON text, or what went wrong and how to do better.
type Answer = Result<String, String>;

const TOOLS: &[Tool] = &[Tool {
    name: "describe",
    access: Access::Read,
    description: "Lists the components and events with their fields, the loaded scripts, the \
        systems in the order they run, the number of entities, and how many frames and seconds \
        have passed.",
    arguments: || (json!({}), &[]),
    run: describe,
}];

/// The tools for one world, and what they need to remember about it.
pub(crate) struct Tools {
    access: Access,
    /// Frames and seconds that `step` has run.
    frame: u64,
    time: f64,
}

/// One call of a tool.
struct Call<'a> {
    tools: &'a mut Tools,
    world: &'a mut World,
    schedule: &'a mut Schedule,
}

impl Tools {
    pub(crate) fn new(access: Access) -> Tools {
        Tools {
            access,
            frame: 0,
            time: 0.0,
        }
    }

    fn available(&self) -> impl Iterator<Item = &'static Tool> {
        let all = self.access == Access::Control;
        TOOLS
            .iter()
            .filter(move |t| all || t.access == Access::Read)
    }

    pub(crate) fn list(&self) -> Vec<Json> {
        let tool = |t: &Tool| {
            let (properties, required) = (t.arguments)();
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": {
                    "type": "object",
                    "properties": properties,
                    "required": required,
                    "additionalProperties": false,
                },
                "annotations": {
                    "readOnlyHint": t.access == Access::Read,
                    "openWorldHint": false,
                },
            })
        };
        self.available().map(tool).collect()
    }

    /// Returns `None` if there is no such tool.
    pub(crate) fn call(
        &mut self,
        name: &str,
        arguments: &Map<String, Json>,
        world: &mut World,
        schedule: &mut Schedule,
    ) -> Option<Answer> {
        let tool = self.available().find(|t| t.name == name)?;
        if let Err(error) = check_names(tool, arguments) {
            return Some(Err(error));
        }
        Some((tool.run)(&mut Call {
            tools: self,
            world,
            schedule,
        }))
    }
}

/// Finds arguments that the tool does not have, and required ones that are missing.
fn check_names(tool: &Tool, arguments: &Map<String, Json>) -> Result<(), String> {
    let (properties, required) = (tool.arguments)();
    let known: Vec<&String> = properties
        .as_object()
        .into_iter()
        .flatten()
        .map(|p| p.0)
        .collect();
    if let Some(name) = arguments.keys().find(|name| !known.contains(name)) {
        return Err(format!("unknown argument '{name}'. Valid ones: {known:?}"));
    }
    match required.iter().find(|&&name| !arguments.contains_key(name)) {
        Some(name) => Err(format!("argument '{name}' is missing")),
        None => Ok(()),
    }
}

fn describe(call: &mut Call) -> Answer {
    let components = call.world.registry.schemas().map(values::schema);
    let components: Vec<Json> = components.collect();
    let events = event_schemas(call.world);
    let events: Vec<Json> = events.into_iter().map(values::schema).collect();
    let answer = json!({
        "frame": call.tools.frame,
        "time": call.tools.time,
        "entities": call.world.entity_count(),
        "components": components,
        "events": events,
        "scripts": script_names(call.world),
        "systems": call.schedule.names().collect::<Vec<_>>(),
    });
    Ok(answer.to_string())
}
