use std::collections::BTreeMap;
use std::io::{self, Write};

use serde_json::{json, Map, Value as Json};

use crate::component::ComponentId;
use crate::entity::Entity;
use crate::value::{Schema, Value};
use crate::world::World;

/// How much text to collect before it is written.
const CHUNK: usize = 8 * 1024;

impl World {
    /// Every live entity with all its component values, in id order.
    /// JSON has no NaN or infinity, so those floats appear as `null`.
    ///
    /// This takes much time and memory in a large world. `write_json` does not.
    pub fn dump(&self) -> Json {
        let entities: Vec<Json> = self
            .query(&[], &[])
            .into_iter()
            .map(|e| self.dump_entity(e))
            .collect();
        json!({ "entities": entities })
    }

    /// Writes what `dump` returns as compact JSON text, without building it in
    /// memory first. Fails only if `out` does.
    ///
    /// Names are always sorted. In `dump` they are too, unless a crate in the
    /// build enables the `preserve_order` feature of `serde_json`.
    pub fn write_json(&self, out: &mut impl Write) -> io::Result<()> {
        self.write_entities(&self.query(&[], &[]), out)
    }

    /// Like `write_json`, but only for these entities, in this order. Leaves out
    /// dead ones.
    pub fn write_entities(&self, entities: &[Entity], out: &mut impl Write) -> io::Result<()> {
        let mut labels = BTreeMap::new();
        // The components of the last entity, as the world and as JSON sort them.
        // The next one often has the same.
        let mut components: &[ComponentId] = &[];
        let mut by_name: Vec<ComponentId> = Vec::new();
        let mut text = b"{\"entities\":[".to_vec();
        let alive = entities.iter().filter(|&&e| self.is_alive(e));
        for (i, &e) in alive.enumerate() {
            if self.components_of(e) != components {
                components = self.components_of(e);
                by_name = components.to_vec();
                by_name.sort_by_key(|&c| &self.registry.schema(c).name);
            }
            if i > 0 {
                text.push(b',');
            }
            text.extend(b"{\"components\":{");
            for (i, &c) in by_name.iter().enumerate() {
                if i > 0 {
                    text.push(b',');
                }
                let labels = labels
                    .entry(c)
                    .or_insert_with(|| Labels::new(self.registry.schema(c)));
                self.write_component(e, c, labels, &mut text)?;
            }
            write!(text, "}},\"gen\":{},\"id\":{}}}", e.generation, e.index)?;
            if text.len() >= CHUNK {
                out.write_all(&text)?;
                text.clear();
            }
        }
        text.extend(b"]}");
        out.write_all(&text)
    }

    fn write_component(
        &self,
        e: Entity,
        c: ComponentId,
        labels: &Labels,
        text: &mut Vec<u8>,
    ) -> io::Result<()> {
        text.extend(&labels.component);
        text.push(b'{');
        let mut first = true;
        for (field, label) in &labels.fields {
            let Ok(value) = self.get_field_at(e, c, *field) else {
                continue;
            };
            if !first {
                text.push(b',');
            }
            first = false;
            text.extend(label);
            write_value(&value, text)?;
        }
        text.push(b'}');
        Ok(())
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

/// The names in a component as JSON text, each with a colon.
struct Labels {
    component: Vec<u8>,
    /// With the index in the schema, sorted by name.
    fields: Vec<(usize, Vec<u8>)>,
}

impl Labels {
    fn new(schema: &Schema) -> Labels {
        let label = |name: &str| {
            let mut text = json!(name).to_string().into_bytes();
            text.push(b':');
            text
        };
        let mut fields: Vec<_> = schema.fields.iter().enumerate().collect();
        fields.sort_by_key(|(_, f)| &f.name);
        Labels {
            component: label(&schema.name),
            fields: fields
                .into_iter()
                .map(|(i, f)| (i, label(&f.name)))
                .collect(),
        }
    }
}

fn write_value(v: &Value, text: &mut Vec<u8>) -> io::Result<()> {
    match v {
        Value::Float(v) => serde_json::to_writer(text, v)?,
        Value::Int(v) => serde_json::to_writer(text, v)?,
        Value::Bool(v) => serde_json::to_writer(text, v)?,
        Value::Str(v) => serde_json::to_writer(text, v)?,
        Value::Entity(None) => text.extend(b"null"),
        Value::Entity(Some(e)) => {
            write!(text, "{{\"gen\":{},\"id\":{}}}", e.generation, e.index)?;
        }
    }
    Ok(())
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
