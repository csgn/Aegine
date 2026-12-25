//! Conditions at which `step` stops.

use engine_core::{ComponentId, Entity, Value, World};
use serde_json::{json, Map, Value as Json};

use crate::values;

/// True if some entity matches, or none does.
pub(crate) struct Until {
    /// Only this one can match.
    pub(crate) entity: Option<Entity>,
    with: Vec<ComponentId>,
    without: Vec<ComponentId>,
    /// All of them must be true.
    comparisons: Vec<Comparison>,
    pub(crate) none: bool,
}

struct Comparison {
    component: ComponentId,
    field: usize,
    op: &'static str,
    value: Value,
}

const NAMES: [&str; 5] = ["entity", "with", "without", "where", "none"];
const OPERATORS: [&str; 6] = ["==", "!=", "<", "<=", ">", ">="];

/// Each is checked for up to every entity after every frame.
const MAX_COMPARISONS: usize = 20;

/// The JSON Schema of a condition.
pub(crate) fn schema(entity: Json, with: Json, without: Json) -> Json {
    let comparison = json!({
        "type": "object",
        "properties": {
            "component": {"type": "string"},
            "field": {"type": "string"},
            "op": {"enum": OPERATORS},
            "value": {"description": "Of the same type as the field"},
        },
        "required": ["component", "field", "op", "value"],
        "additionalProperties": false,
    });
    json!({
        "type": "object",
        "properties": {
            "entity": entity,
            "with": with,
            "without": without,
            "where": {
                "type": "array",
                "items": comparison,
                "maxItems": MAX_COMPARISONS,
                "description": "Only entities whose values pass all of these comparisons",
            },
            "none": {
                "type": "boolean",
                "default": false,
                "description": "Stop when no entity matches instead",
            },
        },
        "additionalProperties": false,
        "description": "Stop after the first frame in which an entity matches all of this",
    })
}

impl Until {
    pub(crate) fn read(world: &World, json: &Json) -> Result<Until, String> {
        let example = "{\"with\": [\"Health\"]}";
        let parts = json.as_object();
        let parts = parts.ok_or_else(|| format!("'until' must be an object, such as {example}"))?;
        if parts.is_empty() {
            return Err(format!("'until' is empty. It looks like {example}"));
        }
        if let Some(name) = parts.keys().find(|n| !NAMES.contains(&n.as_str())) {
            return Err(values::unknown("part of 'until'", name, NAMES.into_iter()));
        }
        let entity = parts.get("entity").map(|e| values::read_living(world, e));
        let comparisons = match parts.get("where") {
            None => Vec::new(),
            Some(list) => {
                let list = list.as_array().ok_or_else(wrong_where)?;
                if list.len() > MAX_COMPARISONS {
                    return Err(format!(
                        "'where' can have at most {MAX_COMPARISONS} comparisons"
                    ));
                }
                let read = |json| Comparison::read(world, json);
                list.iter().map(read).collect::<Result<_, _>>()?
            }
        };
        let none = parts.get("none").map_or(Some(false), Json::as_bool);
        Ok(Until {
            entity: entity.transpose()?,
            with: values::listed(world, parts, "with")?,
            without: values::listed(world, parts, "without")?,
            comparisons,
            none: none.ok_or("'none' must be true or false")?,
        })
    }

    /// The first entity that matches.
    pub(crate) fn find(&self, world: &World) -> Option<Entity> {
        let compared = |e: Entity| self.comparisons.iter().all(|c| c.is_true(world, e));
        let Some(e) = self.entity else {
            let mut with = self.with.clone();
            with.extend(self.comparisons.iter().map(|c| c.component));
            let all = world.query(&with, &self.without);
            return all.into_iter().find(|&e| compared(e));
        };
        let has = |&c: &ComponentId| world.has(e, c);
        let matches = world.is_alive(e)
            && self.with.iter().all(has)
            && !self.without.iter().any(has)
            && compared(e);
        matches.then_some(e)
    }
}

fn wrong_where() -> String {
    let example = r#"{"component": "Health", "field": "value", "op": "<=", "value": 0}"#;
    format!("'where' must be a list of comparisons, such as {example}")
}

impl Comparison {
    fn read(world: &World, json: &Json) -> Result<Comparison, String> {
        let text = |name: &str| json.get(name).and_then(Json::as_str);
        let parts = (text("component"), text("field"), text("op"));
        let (Some(component), Some(field), Some(op)) = parts else {
            return Err(wrong_where());
        };
        let value = json.get("value").ok_or_else(wrong_where)?;
        if json.as_object().is_some_and(|parts| parts.len() > 4) {
            return Err(wrong_where());
        }
        let known = OPERATORS.into_iter().find(|&o| o == op);
        let op = known.ok_or_else(|| values::unknown("operator", op, OPERATORS.into_iter()))?;
        let component = values::component(world, component)?;
        let schema = world.registry.schema(component);
        let fields = Json::Object(Map::from_iter([(field.to_owned(), value.clone())]));
        let mut fields = values::read_fields(world, schema, &fields)?;
        let (field, value) = fields.pop().ok_or_else(wrong_where)?;
        let number = matches!(value, Value::Int(_) | Value::Float(_));
        if !number && op != "==" && op != "!=" {
            return Err(format!(
                "'{op}' needs a number. Other values have '==' and '!='"
            ));
        }
        Ok(Comparison {
            component,
            field,
            op,
            value,
        })
    }

    fn is_true(&self, world: &World, e: Entity) -> bool {
        let Ok(value) = world.get_field_at(e, self.component, self.field) else {
            return false;
        };
        let order = match (&value, &self.value) {
            (Value::Int(l), Value::Int(r)) => Some(l.cmp(r)),
            (Value::Float(l), Value::Float(r)) => l.partial_cmp(r),
            _ => None,
        };
        match self.op {
            "==" => value == self.value,
            "!=" => value != self.value,
            "<" => order.is_some_and(|o| o.is_lt()),
            "<=" => order.is_some_and(|o| o.is_le()),
            ">" => order.is_some_and(|o| o.is_gt()),
            _ => order.is_some_and(|o| o.is_ge()),
        }
    }
}
