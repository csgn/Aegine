//! Values, entities and schemas as JSON.

use engine_core::{Entity, FieldType, Schema, Value};
use serde_json::{json, Value as Json};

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
    let field = |f: &engine_core::FieldDef| {
        json!({
            "name": f.name,
            "type": type_name(f.default.ty()),
            "default": value(&f.default),
        })
    };
    let fields: Vec<Json> = schema.fields.iter().map(field).collect();
    json!({"name": schema.name, "fields": fields})
}
