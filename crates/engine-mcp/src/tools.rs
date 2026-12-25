//! What clients can do with a world.

use std::collections::BTreeSet;
use std::io;
use std::time::{Duration, Instant};

use engine_core::{ComponentId, EcsError, Entity, Event, Schedule, Schema, Value, World};
use engine_script::{
    check_script, event_schemas, load, runtime_errors, script_name, script_names, script_text,
    waiting_scripts, RuntimeError, LANGUAGE, MAX_ENTITIES, MAX_PENDING_EVENTS,
};
use serde_json::{json, Map, Value as Json};

use crate::until::{self, Until};
use crate::values::{self, shorten, MAX_NAME};
use crate::Access;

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
            seconds have passed. If there are too many components, it gives only their names: \
            ask for the fields of some with `names`.",
        arguments: || {
            let names = names("Only these components and events");
            (json!({ "names": names }), &[])
        },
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
            script and how often each occurred, and the script files that could not be loaded. \
            `omitted` tells how many did not fit into the answer.",
        arguments: || (json!({}), &[]),
        run: errors,
    },
    Tool {
        name: "script_guide",
        access: Access::Read,
        description: "Explains the script language, with examples. Read it before you write a \
            script: the language is not like others.",
        arguments: || (json!({}), &[]),
        run: |_| Ok(LANGUAGE.to_owned()),
    },
    Tool {
        name: "read_script",
        access: Access::Read,
        description: "Returns the source of a script that `describe` lists. `waiting` is a newer \
            version that has errors and does not run, or null.",
        arguments: || (json!({"name": {"type": "string"}}), &["name"]),
        run: read_script,
    },
    Tool {
        name: "check_script",
        access: Access::Read,
        description: "Finds the errors that `load_script` would find with the same arguments, \
            but loads nothing. The script has none if `errors` is empty.",
        arguments: script,
        run: check,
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
        description: "Runs frames. To find out when something happens, give a condition in \
            `until`: then it stops after the first frame in which this is true. In the answer, \
            `frames` tells how many ran, `found` which entity matched, and `stopped` why it did \
            not go on: \"condition\", \"entity is gone\" if the one in `until` no longer exists, \
            \"time limit\" after about 5 seconds of real time, or null if all frames ran. The answer also \
            lists the same errors as `errors`.",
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
            let until = until::schema(
                entity("Only this entity"),
                names("Only entities that have all of these components"),
                names("Only entities that have none of these components"),
            );
            (json!({"frames": frames, "dt": dt, "until": until}), &[])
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
        arguments: script,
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

/// How much of that the errors of one script file can take.
const MAX_FILE_ERRORS: usize = 8 * 1024;

/// How long the name of a script can be, in bytes. It is often a path.
const MAX_SCRIPT_NAME: usize = 4 * 1024;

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

fn script() -> (Json, &'static [&'static str]) {
    let name = "Under the name of a loaded script, it replaces that one. Otherwise it is a new \
        script, which runs after the others";
    let properties = json!({
        "name": {"type": "string", "minLength": 1, "description": name},
        "source": {"type": "string"},
    });
    (properties, &["name", "source"])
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
    /// Whether `load_script` succeeded since the host last asked.
    pub(crate) loaded: bool,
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
            loaded: false,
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
        values::listed(self.world, self.arguments, name)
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
        written.map_err(|_| match entities {
            [_] => format!("this one entity takes more than {MAX_ANSWER} bytes"),
            _ => format!("the answer is longer than {MAX_ANSWER} bytes. Ask for fewer entities"),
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
    let (old, new): (Vec<_>, Vec<_>) = inits.iter().map(|i| i.0).partition(|&c| world.has(e, c));
    // All fields, because setting one can change others.
    let mut before = Vec::new();
    for c in old {
        for field in 0..world.registry.schema(c).fields.len() {
            if let Ok(value) = world.get_field_at(e, c, field) {
                before.push((c, field, value));
            }
        }
    }
    let result = change(world, e, inits);
    result.map_err(|error| {
        // Twice, because a component can refuse a value that does not fit the
        // others yet.
        for (c, field, value) in before.iter().chain(&before) {
            let _ = world.set_field_at(e, *c, *field, value.clone());
        }
        for c in new {
            let _ = world.remove(e, c);
        }
        format!("a component refused a value: {error}")
    })
}

fn change(world: &mut World, e: Entity, inits: Vec<Init>) -> Result<(), EcsError> {
    for (c, fields) in inits {
        world.add(e, c)?;
        for (field, value) in fields {
            world.set_field_at(e, c, field, value)?;
        }
    }
    Ok(())
}

/// As many items as fit into `MAX_ERRORS` bytes of JSON, and how many do not.
fn first(items: impl ExactSizeIterator<Item = Json>) -> (Vec<Json>, usize) {
    let (count, mut size) = (items.len(), 0);
    let fits = |item: &Json| {
        size += item.to_string().len();
        size <= MAX_ERRORS
    };
    let first: Vec<Json> = items.take_while(fits).collect();
    let omitted = count - first.len();
    (first, omitted)
}

fn runtime(world: &World) -> (Vec<Json>, usize) {
    let error = |e: &RuntimeError| {
        json!({
            "script": script_name(world, e.script).map(|n| shorten(n, MAX_NAME)),
            "rule": shorten(&e.rule, MAX_NAME),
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
    let mut components: Vec<&Schema> = call.world.registry.schemas().collect();
    let mut events = event_schemas(call.world);
    if let Some(json) = call.arguments.get("names") {
        let names = json.as_array().into_iter().flatten();
        let names: Option<BTreeSet<&str>> = names.map(Json::as_str).collect();
        let names = names.filter(|_| json.is_array());
        let names = names.ok_or("'names' must be a list of names")?;
        let all = || components.iter().chain(&events).map(|s| s.name.as_str());
        let known: BTreeSet<&str> = all().collect();
        if let Some(name) = names.difference(&known).next() {
            return Err(values::unknown("component or event", name, all()));
        }
        components.retain(|s| names.contains(s.name.as_str()));
        events.retain(|s| names.contains(s.name.as_str()));
    }
    let describe = |schema: fn(&Schema) -> Json| {
        let list = |schemas: &[&Schema]| schemas.iter().map(|s| schema(s)).collect::<Json>();
        json!({
            "frame": call.tools.frame,
            "time": call.tools.time,
            "entities": call.world.entity_count(),
            "components": list(&components),
            "events": list(&events),
            "scripts": script_names(call.world),
            "systems": call.schedule.names().collect::<Vec<_>>(),
        })
    };
    let answer = describe(values::schema).to_string();
    if answer.len() <= MAX_ANSWER {
        return Ok(answer);
    }
    let mut answer = describe(|schema| json!({ "name": schema.name }));
    let note = "too long, so the fields are left out. Ask for those of some with `names`";
    answer["note"] = json!(note);
    let answer = answer.to_string();
    if answer.len() <= MAX_ANSWER {
        return Ok(answer);
    }
    let error = "even the names of all components, events, scripts and systems take more than";
    Err(format!("{error} {MAX_ANSWER} bytes"))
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
    let living: Vec<Entity> = entities
        .iter()
        .copied()
        .filter(|&e| call.world.is_alive(e))
        .collect();
    let result = call.write(&living)?;
    Ok(format!(r#"{{"dead":{dead},"result":{result}}}"#))
}

fn errors(call: &mut Call) -> Answer {
    let (runtime, omitted) = runtime(call.world);
    let files = call.tools.file_errors.iter();
    let (files, more) = first(files.map(|e| json!(shorten(e, MAX_FILE_ERRORS))));
    let answer = json!({"runtime": runtime, "files": files, "omitted": omitted + more});
    Ok(answer.to_string())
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
        let name = shorten(&call.world.registry.schema(c).name, MAX_NAME);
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
    let until = call.arguments.get("until");
    let until = until
        .map(|json| Until::read(call.world, json))
        .transpose()?;
    let start = Instant::now();
    let (mut ran, mut found, mut stopped) = (0, None, None);
    while ran < frames {
        call.schedule.step(call.world, dt);
        ran += 1;
        call.tools.frame += 1;
        call.tools.time += dt;
        if let Some(until) = &until {
            let matching = until.find(call.world);
            if matching.is_some() != until.none {
                found = matching;
                stopped = Some("condition");
                break;
            }
            if until.entity.is_some_and(|e| !call.world.is_alive(e)) {
                stopped = Some("entity is gone");
                break;
            }
        }
        if ran < frames && start.elapsed() >= call.tools.time_limit {
            stopped = Some("time limit");
            break;
        }
    }
    let (errors, omitted) = runtime(call.world);
    let answer = json!({
        "frames": ran,
        "frame": call.tools.frame,
        "time": call.tools.time,
        "entities": call.world.entity_count(),
        "stopped": stopped,
        "found": found.map(values::entity),
        "errors": errors,
        "omitted": omitted,
    });
    Ok(answer.to_string())
}

/// The name and the source in the arguments of `script`.
fn named_source(call: &Call) -> Result<(String, String), String> {
    let (name, source) = (call.text("name")?, call.text("source")?);
    if name.is_empty() || name.len() > MAX_SCRIPT_NAME {
        return Err(format!("'name' must have 1 to {MAX_SCRIPT_NAME} bytes"));
    }
    Ok((name.to_owned(), source.to_owned()))
}

fn read_script(call: &mut Call) -> Answer {
    let name = call.text("name")?;
    let world = &*call.world;
    let known = || {
        script_names(world)
            .into_iter()
            .chain(waiting_scripts(world))
    };
    let text = script_text(world, name).filter(|_| known().any(|n| n == name));
    let text = text.ok_or_else(|| values::unknown("script", name, known()))?;
    let waiting = Some(text.latest).filter(|&latest| text.running != Some(latest));
    let answer = json!({"source": text.running, "waiting": waiting}).to_string();
    if answer.len() > MAX_ANSWER {
        return Err(format!("the source takes more than {MAX_ANSWER} bytes"));
    }
    Ok(answer)
}

fn check(call: &mut Call) -> Answer {
    let (name, source) = named_source(call)?;
    let errors = check_script(&name, &source, call.world).err();
    let errors = errors.unwrap_or_default().into_iter();
    let (errors, omitted) = first(errors.map(|e| json!(shorten(&e.to_string(), MAX_FILE_ERRORS))));
    Ok(json!({"errors": errors, "omitted": omitted}).to_string())
}

fn load_script(call: &mut Call) -> Answer {
    let (name, source) = named_source(call)?;
    let scripts = script_names(call.world);
    let known = scripts.contains(&name.as_str()) || waiting_scripts(call.world).contains(&&*name);
    // Otherwise a new script with errors would wait and take a place in the order.
    let mut result = if known {
        Ok(())
    } else {
        check_script(&name, &source, call.world)
    };
    if result.is_ok() {
        result = load(&name, &source, call.world, call.schedule);
    }
    let Err(errors) = result else {
        call.tools.loaded = true;
        return Ok(json!({ "loaded": name }).to_string());
    };
    let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
    let text = shorten(&lines.join("\n"), MAX_ERRORS);
    if known {
        let rest = "The previous version keeps running. This one waits, and is tried again when \
            another script is loaded.";
        return Err(format!("{text}\n{rest}"));
    }
    Err(format!("{text}\nThe script was not loaded."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stop_after_a_while() {
        let mut tools = Tools::new(Access::Control);
        assert_eq!(tools.time_limit, Duration::from_secs(5));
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
        let (listed, omitted) = first(std::iter::repeat_n(long, 10));
        assert_eq!((listed.len(), omitted), (3, 7));
        assert_eq!(shorten("aüb", 2), "a...");
        assert_eq!(shorten("aüb", 3), "aü...");
        assert_eq!(shorten("aüb", 4), "aüb");
    }
}
