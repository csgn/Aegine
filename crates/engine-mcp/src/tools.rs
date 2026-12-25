//! What clients can do with a world.

use std::io;
use std::time::{Duration, Instant};

use engine_core::{ComponentId, EcsError, Entity, Event, Schedule, Value, World};
use engine_script::{
    event_schemas, load, runtime_errors, script_name, script_names, RuntimeError, MAX_ENTITIES,
    MAX_PENDING_EVENTS,
};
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

const TOOLS: &[Tool] = &[
    Tool {
        name: "describe",
        access: Access::Read,
        description: "Lists the components and events with their fields, the loaded scripts, the \
            systems in the order they run, the number of entities, and how many frames and \
            seconds have passed.",
        arguments: || (json!({}), &[]),
        run: describe,
    },
    Tool {
        name: "query",
        access: Access::Read,
        description: "Finds entities by their components and returns them with all values, in \
            the order of their ids. `total` is the number of all matches. If `next` is not null, \
            there are more: call again with `after` set to it.",
        arguments: || {
            let properties = json!({
                "with": names("Only entities that have all of these components"),
                "without": names("Only entities that have none of these components"),
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_PAGE, "default": 50},
                "after": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Only entities with a higher id",
                },
            });
            (properties, &[])
        },
        run: query,
    },
    Tool {
        name: "get",
        access: Access::Read,
        description: "Returns the components and values of certain entities, in the given order. \
            Those that no longer exist are listed in `dead`.",
        arguments: || {
            let entities = json!({
                "type": "array",
                "items": entity(""),
                "minItems": 1,
                "maxItems": MAX_PAGE,
            });
            (json!({ "entities": entities }), &["entities"])
        },
        run: get,
    },
    Tool {
        name: "errors",
        access: Access::Read,
        description: "Lists the errors that rules had while they ran, with the place in the \
            script and how often each occurred, and the script files that could not be loaded.",
        arguments: || (json!({}), &[]),
        run: errors,
    },
    Tool {
        name: "spawn",
        access: Access::Control,
        description: "Creates an entity. Fields that are not given get their default value.",
        arguments: || (json!({ "components": components() }), &["components"]),
        run: spawn,
    },
    Tool {
        name: "set",
        access: Access::Control,
        description: "Changes values of an entity. Adds the components it does not have yet. \
            Everything that is not given stays as it is.",
        arguments: || {
            let properties = json!({"entity": entity(""), "components": components()});
            (properties, &["entity", "components"])
        },
        run: set,
    },
    Tool {
        name: "remove",
        access: Access::Control,
        description: "Removes components from an entity.",
        arguments: || {
            let components = names("The components to remove. The entity must have them all");
            let properties = json!({"entity": entity(""), "components": components});
            (properties, &["entity", "components"])
        },
        run: remove,
    },
    Tool {
        name: "despawn",
        access: Access::Control,
        description: "Removes an entity from the world.",
        arguments: || (json!({ "entity": entity("") }), &["entity"]),
        run: despawn,
    },
    Tool {
        name: "emit",
        access: Access::Control,
        description: "Sends an event that a script declares. Rules receive it in the next frame, \
            so call `step` afterwards.",
        arguments: || {
            let fields = json!({
                "type": "object",
                "description": "Values by field name. Others get their default value",
            });
            let properties = json!({
                "event": {"type": "string"},
                "fields": fields,
                "to": entity("Who receives it. Without this, every entity does"),
            });
            (properties, &["event"])
        },
        run: emit,
    },
    Tool {
        name: "step",
        access: Access::Control,
        description: "Runs frames. Stops early if this takes more than about 5 seconds: `frames` \
            in the answer tells how many ran. The answer also lists the same errors as \
            `errors`.",
        arguments: || {
            let dt = json!({
                "type": "number",
                "exclusiveMinimum": 0,
                "maximum": 1,
                "description": "Seconds that pass in each frame. The default is 1/60",
            });
            let frames = json!({
                "type": "integer",
                "minimum": 1,
                "maximum": MAX_FRAMES,
                "default": 1,
            });
            (json!({"frames": frames, "dt": dt}), &[])
        },
        run: step,
    },
    Tool {
        name: "load_script",
        access: Access::Control,
        description: "Loads a script, or replaces the one with the same name while entities and \
            their values stay. If it has errors, nothing changes. This does not write any file: \
            if the name is the path of a script file, the version in the file returns when the \
            file is saved again. To remove a script, load an empty one.",
        arguments: || {
            let properties = json!({
                "name": {"type": "string", "minLength": 1},
                "source": {"type": "string"},
            });
            (properties, &["name", "source"])
        },
        run: load_script,
    },
];

/// How many entities one answer can have.
const MAX_PAGE: i64 = 1_000;

/// How many frames one call can run.
const MAX_FRAMES: i64 = 10_000;

/// How much text one answer can have, in bytes. More would fill the memory of an
/// AI assistant.
const MAX_ANSWER: usize = 256 * 1024;

/// How much of an answer a list of errors can take, in bytes.
const MAX_ERRORS: usize = 64 * 1024;

fn names(description: &str) -> Json {
    json!({"type": "array", "items": {"type": "string"}, "description": description})
}

fn entity(description: &str) -> Json {
    let number = json!({"type": "integer", "minimum": 0});
    json!({
        "type": "object",
        "properties": {"id": number, "gen": number},
        "required": ["id", "gen"],
        "description": description,
    })
}

fn components() -> Json {
    json!({
        "type": "object",
        "additionalProperties": {"type": "object"},
        "description": "Values by component and field, such as {\"Health\": {\"value\": 50}}. \
            A reference to another entity looks like {\"id\": 3, \"gen\": 0}, or null for none",
    })
}

/// The tools for one world, and what they need to remember about it.
pub(crate) struct Tools {
    access: Access,
    /// Frames and seconds that `step` has run.
    frame: u64,
    time: f64,
    /// How long one call of `step` may take. It always finishes a frame.
    time_limit: Duration,
    pub(crate) file_errors: Vec<String>,
}

/// One call of a tool.
struct Call<'a> {
    tools: &'a mut Tools,
    /// Only those that the tool has, and all that it requires.
    arguments: &'a Map<String, Json>,
    world: &'a mut World,
    schedule: &'a mut Schedule,
}

impl Tools {
    pub(crate) fn new(access: Access) -> Tools {
        Tools {
            access,
            frame: 0,
            time: 0.0,
            time_limit: Duration::from_secs(5),
            file_errors: Vec::new(),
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
            arguments,
            world,
            schedule,
        }))
    }
}

/// Finds arguments that the tool does not have, and required ones that are missing.
fn check_names(tool: &Tool, arguments: &Map<String, Json>) -> Result<(), String> {
    let (properties, required) = (tool.arguments)();
    if let Some(name) = arguments
        .keys()
        .find(|&name| properties.get(name).is_none())
    {
        let known = properties.as_object().into_iter().flat_map(Map::keys);
        return Err(values::unknown("argument", name, known.map(String::as_str)));
    }
    match required.iter().find(|&&name| !arguments.contains_key(name)) {
        Some(name) => Err(format!("the argument '{name}' is missing")),
        None => Ok(()),
    }
}

impl Call<'_> {
    fn text(&self, name: &str) -> Result<&str, String> {
        let text = self.arguments[name].as_str();
        text.ok_or_else(|| format!("'{name}' must be a string"))
    }

    /// An integer from `min` to `max`, or `default` if it is not given.
    fn number(&self, name: &str, min: i64, max: i64, default: i64) -> Result<i64, String> {
        let Some(json) = self.arguments.get(name) else {
            return Ok(default);
        };
        let number = values::integer(json).filter(|n| (min..=max).contains(n));
        number.ok_or_else(|| format!("'{name}' must be an integer from {min} to {max}"))
    }

    fn entity(&self, name: &str) -> Result<Entity, String> {
        let e = values::read_living(self.world, &self.arguments[name]);
        e.map_err(|e| format!("{name}: {e}"))
    }

    /// Components from a list of names, which may be missing.
    fn listed(&self, name: &str) -> Result<Vec<ComponentId>, String> {
        let Some(json) = self.arguments.get(name) else {
            return Ok(Vec::new());
        };
        let wrong = || format!("'{name}' must be a list of component names");
        let names = json.as_array().ok_or_else(wrong)?;
        let component = |json: &Json| {
            let name = json.as_str().ok_or_else(wrong)?;
            values::component(self.world, name)
        };
        names.iter().map(component).collect()
    }

    fn components(&self) -> Result<Vec<Init>, String> {
        let Some(components) = self.arguments["components"].as_object() else {
            return Err("'components' must be an object, such as {\"Health\": {}}".into());
        };
        let init = |(name, fields): (&String, &Json)| {
            let c = values::component(self.world, name)?;
            let schema = self.world.registry.schema(c);
            Ok((c, values::read_fields(self.world, schema, fields)?))
        };
        components.iter().map(init).collect()
    }

    /// `write_json` for some entities, as part of an answer.
    fn write(&self, entities: &[Entity]) -> Answer {
        let mut out = Limited(Vec::new());
        // Only `out` can fail.
        let written = self.world.write_entities(entities, &mut out);
        written.map_err(|_| {
            format!("the answer is longer than {MAX_ANSWER} bytes. Ask for fewer entities")
        })?;
        String::from_utf8(out.0).map_err(|e| e.to_string())
    }
}

/// Takes at most `MAX_ANSWER` bytes.
struct Limited(Vec<u8>);

impl io::Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.0.len() + bytes.len() > MAX_ANSWER {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A component and the values of some fields, by index.
type Init = (ComponentId, Vec<(usize, Value)>);

/// Adds components that are missing and sets values. Changes nothing if that
/// fails, which only components defined in Rust can cause.
fn apply(world: &mut World, e: Entity, inits: Vec<Init>) -> Result<(), String> {
    let mut added = Vec::new();
    let mut replaced = Vec::new();
    let change = || {
        for (c, fields) in inits {
            if !world.has(e, c) {
                world.add(e, c)?;
                added.push(c);
            }
            for (field, value) in fields {
                let old = world.get_field_at(e, c, field)?;
                world.set_field_at(e, c, field, value)?;
                replaced.push((c, field, old));
            }
        }
        Ok(())
    };
    let result: Result<(), EcsError> = change();
    result.map_err(|error| {
        for (c, field, old) in replaced.into_iter().rev() {
            // The component had this value, so it takes it again.
            let _ = world.set_field_at(e, c, field, old);
        }
        for c in added {
            let _ = world.remove(e, c);
        }
        format!("a component refused a value: {error}")
    })
}

/// As many items as fit into `MAX_ERRORS` bytes of JSON.
fn first(items: impl Iterator<Item = Json>) -> Vec<Json> {
    let mut size = 0;
    let fits = |item: &Json| {
        size += item.to_string().len();
        size <= MAX_ERRORS
    };
    items.take_while(fits).collect()
}

/// Shortens `text` to at most `max` bytes.
fn shorten(text: &mut String, max: usize) {
    if text.len() > max {
        let end = (0..=max).rev().find(|&i| text.is_char_boundary(i));
        text.truncate(end.unwrap_or(0));
        text.push_str("...");
    }
}

fn runtime(world: &World) -> Vec<Json> {
    let error = |e: &RuntimeError| {
        json!({
            "script": script_name(world, e.script),
            "rule": e.rule,
            "line": e.pos.line,
            "column": e.pos.column,
            "error": format!("{:?}", e.kind),
            "entity": e.entity.map(values::entity),
            "count": e.count,
        })
    };
    first(runtime_errors(world).iter().map(error))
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

fn query(call: &mut Call) -> Answer {
    let (with, without) = (call.listed("with")?, call.listed("without")?);
    let limit = call.number("limit", 1, MAX_PAGE, 50)? as usize;
    let after = call.number("after", 0, u32::MAX.into(), -1)?;
    let mut found = call.world.query(&with, &without);
    let total = found.len();
    // Sorted by id.
    let start = found.partition_point(|e| i64::from(e.index) <= after);
    let more = total - start > limit;
    found.truncate(start + limit);
    let page = &found[start..];
    let next = page.last().filter(|_| more).map(|e| e.index);
    let (next, result) = (json!(next), call.write(page)?);
    Ok(format!(
        r#"{{"total":{total},"next":{next},"result":{result}}}"#
    ))
}

fn get(call: &mut Call) -> Answer {
    let entities = call.arguments["entities"].as_array();
    let size = 1..=MAX_PAGE as usize;
    let Some(entities) = entities.filter(|e| size.contains(&e.len())) else {
        return Err(format!(
            "'entities' must be a list of 1 to {MAX_PAGE} entities"
        ));
    };
    let entities = entities.iter().map(values::read_entity);
    let entities: Vec<Entity> = entities.collect::<Result<_, _>>()?;
    let dead = entities.iter().filter(|&&e| !call.world.is_alive(e));
    let dead: Json = dead.map(|&e| values::entity(e)).collect();
    let result = call.write(&entities)?;
    Ok(format!(r#"{{"dead":{dead},"result":{result}}}"#))
}

fn errors(call: &mut Call) -> Answer {
    let runtime = runtime(call.world);
    let files = first(call.tools.file_errors.iter().map(|e| json!(e)));
    Ok(json!({"runtime": runtime, "files": files}).to_string())
}

fn spawn(call: &mut Call) -> Answer {
    let components = call.components()?;
    if call.world.entity_count() >= MAX_ENTITIES {
        return Err(format!("there are already {MAX_ENTITIES} entities"));
    }
    let e = call.world.spawn();
    if let Err(error) = apply(call.world, e, components) {
        let _ = call.world.despawn(e);
        return Err(error);
    }
    done(e)
}

fn set(call: &mut Call) -> Answer {
    let (e, components) = (call.entity("entity")?, call.components()?);
    apply(call.world, e, components)?;
    done(e)
}

fn remove(call: &mut Call) -> Answer {
    let (e, components) = (call.entity("entity")?, call.listed("components")?);
    for (i, &c) in components.iter().enumerate() {
        let name = &call.world.registry.schema(c).name;
        if !call.world.has(e, c) {
            return Err(format!("the entity does not have '{name}'"));
        }
        if components[..i].contains(&c) {
            return Err(format!("'{name}' is listed twice"));
        }
    }
    for c in components {
        call.world.remove(e, c).map_err(|e| e.to_string())?;
    }
    done(e)
}

fn despawn(call: &mut Call) -> Answer {
    let e = call.entity("entity")?;
    call.world.despawn(e).map_err(|e| e.to_string())?;
    done(e)
}

fn done(e: Entity) -> Answer {
    Ok(json!({ "entity": values::entity(e) }).to_string())
}

fn emit(call: &mut Call) -> Answer {
    let name = call.text("event")?;
    let events = event_schemas(call.world);
    let Some(schema) = events.iter().find(|s| s.name == name) else {
        let names = events.iter().map(|s| s.name.as_str());
        return Err(values::unknown("event", name, names));
    };
    let mut args: Vec<Value> = schema.fields.iter().map(|f| f.default.clone()).collect();
    if let Some(fields) = call.arguments.get("fields") {
        for (index, value) in values::read_fields(call.world, schema, fields)? {
            args[index] = value;
        }
    }
    let to = call.arguments.get("to").map(|_| call.entity("to"));
    let source = to.transpose()?;
    if call.world.pending_events() >= MAX_PENDING_EVENTS {
        let error = "events already wait for the next frame. Call `step` first";
        return Err(format!("{MAX_PENDING_EVENTS} {error}"));
    }
    let name = name.to_owned();
    let answer = json!({ "emitted": name }).to_string();
    call.world.emit(Event { name, args, source });
    Ok(answer)
}

fn step(call: &mut Call) -> Answer {
    let frames = call.number("frames", 1, MAX_FRAMES, 1)?;
    let dt = match call.arguments.get("dt") {
        None => 1.0 / 60.0,
        Some(dt) => {
            let dt = dt.as_f64().filter(|&dt| dt > 0.0 && dt <= 1.0);
            dt.ok_or("'dt' must be a number above 0 and at most 1")?
        }
    };
    let start = Instant::now();
    let mut ran = 0;
    while ran < frames {
        call.schedule.step(call.world, dt);
        ran += 1;
        call.tools.frame += 1;
        call.tools.time += dt;
        if start.elapsed() >= call.tools.time_limit {
            break;
        }
    }
    let answer = json!({
        "frames": ran,
        "frame": call.tools.frame,
        "time": call.tools.time,
        "entities": call.world.entity_count(),
        "stopped": (ran < frames).then_some("time limit"),
        "errors": runtime(call.world),
    });
    Ok(answer.to_string())
}

fn load_script(call: &mut Call) -> Answer {
    let (name, source) = (
        call.text("name")?.to_owned(),
        call.text("source")?.to_owned(),
    );
    if name.is_empty() {
        return Err("'name' must not be empty".into());
    }
    let loaded = load(&name, &source, call.world, call.schedule);
    loaded.map_err(|errors| {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        let mut text = lines.join("\n");
        shorten(&mut text, MAX_ERRORS);
        text + "\nThe previous version keeps running. This one is tried again when another \
            script is loaded."
    })?;
    Ok(json!({ "loaded": name }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stop_after_a_while() {
        let mut tools = Tools::new(Access::Control);
        tools.time_limit = Duration::ZERO;
        let (mut w, mut s) = (World::new(), Schedule::default());
        let mut step = |frames: i64| {
            let Json::Object(arguments) = json!({ "frames": frames }) else {
                panic!()
            };
            let answer = tools.call("step", &arguments, &mut w, &mut s);
            let answer = answer.expect("a tool").expect("an answer");
            serde_json::from_str::<Json>(&answer).expect("JSON")
        };
        let answer = step(100);
        assert_eq!(
            (&answer["frames"], &answer["frame"]),
            (&json!(1), &json!(1))
        );
        assert_eq!(answer["stopped"], "time limit");
        // It did all it had to.
        assert_eq!(step(1)["stopped"], Json::Null);
    }

    #[test]
    fn lists_of_errors_are_shortened() {
        let long = json!("x".repeat(MAX_ERRORS / 4));
        assert_eq!(first(std::iter::repeat_n(long, 10)).len(), 3);
        let mut text = "aüb".to_owned();
        shorten(&mut text, 2);
        assert_eq!(text, "a...");
        shorten(&mut text, 4);
        assert_eq!(text, "a...");
    }
}
