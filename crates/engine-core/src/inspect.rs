use serde_json::{json, Map, Value as Json};

use crate::entity::Entity;
use crate::value::Value;
use crate::world::World;

impl World {
    /// Every live entity with all its component values, in id order.
    /// JSON has no NaN or infinity, so those floats appear as `null`.
    pub fn dump(&self) -> Json {
        let entities: Vec<Json> = self
            .query(&[], &[])
            .into_iter()
            .map(|e| self.dump_entity(e))
            .collect();
        json!({ "entities": entities })
    }

    fn dump_entity(&self, e: Entity) -> Json {
        let mut components = Map::new();
        for &c in self.components_of(e) {
            let schema = self.registry.schema(c);
            let fields: Map<String, Json> = schema
                .fields
                .iter()
                .filter_map(|f| {
                    let value = self.get_field(e, c, &f.name).ok()?;
                    Some((f.name.clone(), to_json(value)))
                })
                .collect();
            components.insert(schema.name.clone(), Json::Object(fields));
        }
        json!({ "id": e.index, "gen": e.generation, "components": components })
    }
}

fn to_json(v: Value) -> Json {
    match v {
        Value::Float(v) => json!(v),
        Value::Int(v) => json!(v),
        Value::Bool(v) => json!(v),
        Value::Str(v) => json!(v),
        Value::Entity(v) => v.map_or(
            Json::Null,
            |e| json!({ "id": e.index, "gen": e.generation }),
        ),
    }
}
