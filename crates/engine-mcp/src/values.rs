//! Values, entities and schemas as JSON.

use engine_core::{ComponentId, Entity, FieldDef, FieldType, Schema, Value, World};
use serde_json::{json, Map, Value as Json};

pub(crate) fn entity(e: Entity) -> Json {
    json!({"id": e.index, "gen": e.generation})
}

pub(crate) fn value(v: &Value) -> Json {
    match v {
        Value::Float(v) => json!(v),
        Value::Int(v) => json!(v),
        Value::Bool(v) => json!(v),
        Value::Str(v) => json!(v),
        Value::Entity(v) => v.map_or(Json::Null, entity),
    }
}

pub(crate) fn type_name(ty: FieldType) -> &'static str {
    match ty {
        FieldType::Float => "float",
        FieldType::Int => "int",
        FieldType::Bool => "bool",
        FieldType::Str => "string",
        FieldType::Entity => "entity",
    }
}

pub(crate) fn schema(schema: &Schema) -> Json {
    let field = |f: &FieldDef| {
        json!({
            "name": f.name,
            "type": type_name(f.default.ty()),
            "default": value(&f.default),
        })
    };
    let fields: Vec<Json> = schema.fields.iter().map(field).collect();
    json!({"name": schema.name, "fields": fields})
}

/// Reads an entity, which may be dead.
pub(crate) fn read_entity(json: &Json) -> Result<Entity, String> {
    let part = |name: &str| {
        let number = json.get(name).and_then(integer);
        number.and_then(|n| u32::try_from(n).ok())
    };
    match (part("id"), part("gen")) {
        (Some(index), Some(generation)) => Ok(Entity { index, generation }),
        _ => Err("an entity looks like {\"id\": 3, \"gen\": 0}".into()),
    }
}

pub(crate) fn read_living(world: &World, json: &Json) -> Result<Entity, String> {
    let e = read_entity(json)?;
    if world.is_alive(e) {
        Ok(e)
    } else {
        Err(format!("entity {} is dead", entity(e)))
    }
}

/// Also takes numbers like `3.0`, as JSON does not tell them apart.
pub(crate) fn integer(json: &Json) -> Option<i64> {
    // Above this, not every integer has its own `f64`.
    const EXACT: f64 = (1u64 << 53) as f64;
    let whole = |v: &f64| v.fract() == 0.0 && v.abs() <= EXACT;
    let float = || json.as_f64().filter(whole).map(|v| v as i64);
    json.as_i64().or_else(float)
}

fn read_value(world: &World, json: &Json, ty: FieldType) -> Result<Value, String> {
    let value = match ty {
        FieldType::Float => json.as_f64().map(Value::Float),
        FieldType::Int => integer(json).map(Value::Int),
        FieldType::Bool => json.as_bool().map(Value::Bool),
        FieldType::Str => json.as_str().map(|s| Value::Str(s.into())),
        FieldType::Entity if json.is_null() => Some(Value::Entity(None)),
        FieldType::Entity => Some(Value::Entity(Some(read_living(world, json)?))),
    };
    value.ok_or_else(|| format!("expected a value of type {}", type_name(ty)))
}

/// Reads an object with values for some fields of `schema`. Returns them with
/// the index of their field.
pub(crate) fn read_fields(
    world: &World,
    schema: &Schema,
    json: &Json,
) -> Result<Vec<(usize, Value)>, String> {
    let component = shorten(&schema.name, MAX_NAME);
    let Some(fields) = json.as_object() else {
        let example = "an object with fields, for example {}";
        return Err(format!("the value of '{component}' must be {example}"));
    };
    let read = |(name, json): (&String, &Json)| {
        let Some(index) = schema.fields.iter().position(|f| f.name == *name) else {
            let names = schema.fields.iter().map(|f| f.name.as_str());
            return Err(unknown(&format!("field of '{component}'"), name, names));
        };
        let value = read_value(world, json, schema.fields[index].default.ty());
        let name = shorten(name, MAX_NAME);
        let value = value.map_err(|e| format!("{component}.{name}: {e}"))?;
        Ok((index, value))
    };
    fields.iter().map(read).collect()
}

/// Reads the components in the list called `name`, which may be missing.
pub(crate) fn listed(
    world: &World,
    parts: &Map<String, Json>,
    name: &str,
) -> Result<Vec<ComponentId>, String> {
    let Some(json) = parts.get(name) else {
        return Ok(Vec::new());
    };
    let wrong = || format!("'{name}' must be a list of component names");
    let names = json.as_array().ok_or_else(wrong)?;
    let read = |json: &Json| component(world, json.as_str().ok_or_else(wrong)?);
    names.iter().map(read).collect()
}

pub(crate) fn component(world: &World, name: &str) -> Result<ComponentId, String> {
    world.registry.id(name).ok_or_else(|| {
        let names = world.registry.schemas().map(|s| s.name.as_str());
        unknown("component", name, names)
    })
}

/// Says that `name` is wrong, and lists some names that are not.
pub(crate) fn unknown<'a>(kind: &str, name: &str, valid: impl Iterator<Item = &'a str>) -> String {
    const LISTED: usize = 20;
    let name = shorten(name, MAX_NAME);
    let mut names: Vec<String> = valid
        .take(LISTED + 1)
        .map(|n| shorten(n, MAX_NAME))
        .collect();
    let more = if names.len() > LISTED { ", ..." } else { "" };
    names.truncate(LISTED);
    if names.is_empty() {
        return format!("unknown {kind} '{name}'. There are none");
    }
    format!("unknown {kind} '{name}'. Valid: {}{more}", names.join(", "))
}

/// How much of a name to show in an error, in bytes.
pub(crate) const MAX_NAME: usize = 200;

/// Cuts off what exceeds about `max` bytes.
pub(crate) fn shorten(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let end = (0..=max).rev().find(|&i| text.is_char_boundary(i));
    format!("{}...", &text[..end.unwrap_or(0)])
}
