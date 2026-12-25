mod common;

use std::io::{self, ErrorKind, Write};

use common::{health_schema, Position};
use engine_core::{ComponentId, Entity, FieldDef, Schema, Value, World};
use serde_json::json;

#[test]
fn dump_lists_typed_and_dynamic_components() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let health = w.registry.register_dynamic(health_schema()).unwrap();
    let e = w.spawn();
    w.add(e, pos).unwrap();
    w.add(e, health).unwrap();
    w.set_field(e, pos, "x", Value::Float(1.0)).unwrap();
    assert_eq!(
        w.dump(),
        json!({"entities": [{
            "id": 0,
            "gen": 0,
            "components": {"Position": {"x": 1.0}, "Health": {"value": 100}},
        }]})
    );
}

#[test]
fn dump_is_sorted_by_id_and_skips_dead_entities() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let (a, b, _c) = (w.spawn(), w.spawn(), w.spawn());
    w.add(a, pos).unwrap();
    w.despawn(b).unwrap();
    assert_eq!(
        w.dump(),
        json!({"entities": [
            {"id": 0, "gen": 0, "components": {"Position": {"x": 0.0}}},
            {"id": 2, "gen": 0, "components": {}},
        ]})
    );
    w.spawn();
    assert_eq!(w.dump()["entities"][1]["gen"], json!(1));
}

#[test]
fn dump_writes_entity_values_as_id_and_generation() {
    let mut w = World::new();
    let link = Schema {
        name: "Link".into(),
        fields: ["a", "b"]
            .map(|n| FieldDef {
                name: n.into(),
                default: Value::Entity(None),
            })
            .into(),
    };
    let link = w.registry.register_dynamic(link).unwrap();
    let e = w.spawn();
    w.add(e, link).unwrap();
    w.set_field(e, link, "b", Value::Entity(Some(e))).unwrap();
    assert_eq!(
        w.dump()["entities"][0]["components"]["Link"],
        json!({"a": null, "b": {"id": 0, "gen": 0}})
    );
}

fn schema(name: &str, fields: &[(&str, Value)]) -> Schema {
    let fields = fields.iter().map(|(name, default)| FieldDef {
        name: (*name).into(),
        default: default.clone(),
    });
    Schema {
        name: name.into(),
        fields: fields.collect(),
    }
}

fn written(w: &World) -> String {
    let mut out = Vec::new();
    w.write_json(&mut out).unwrap();
    String::from_utf8(out).unwrap()
}

/// A fixed-seed generator, so failures repeat.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 32) as usize % n
    }
}

#[test]
fn write_json_equals_dump() {
    let floats = [0.1, -0.0, 1e300, 5e-324, f64::NAN, f64::INFINITY, 1.0];
    let ints = [i64::MIN, i64::MAX, 0, -7];
    let texts = ["a \"b\" \\ ü\n\u{1}", "", "plain"];
    let mut random = Lcg(11);
    for _ in 0..200 {
        let mut w = World::new();
        let float = || Value::Float(0.0);
        let mut ids: Vec<(ComponentId, &[&str])> = Vec::new();
        ids.push((w.registry.register::<Position>().unwrap(), &["x"]));
        for (name, fields) in [
            ("Tag", &[][..]),
            (
                "Zeta",
                &[("z", float()), ("m", Value::Int(1)), ("a", float())],
            ),
            ("Alpha", &[("text", Value::Str("t".into()))]),
            ("Link", &[("to", Value::Entity(None))]),
            ("Flag", &[("on", Value::Bool(false))]),
        ] {
            let id = w.registry.register_dynamic(schema(name, fields)).unwrap();
            let names: &[&str] = match name {
                "Zeta" => &["z", "m", "a"],
                "Alpha" => &["text"],
                "Link" => &["to"],
                "Flag" => &["on"],
                _ => &[],
            };
            ids.push((id, names));
        }
        let mut entities: Vec<Entity> = Vec::new();
        for _ in 0..random.below(41) {
            if !entities.is_empty() && random.below(4) == 0 {
                // Dead ones stay in the list, so that some references are to them.
                let _ = w.despawn(entities[random.below(entities.len())]);
            }
            let e = w.spawn();
            entities.push(e);
            for (c, fields) in &ids {
                if random.below(2) == 0 {
                    continue;
                }
                w.add(e, *c).unwrap();
                for field in *fields {
                    let value = match w.get_field(e, *c, field).unwrap() {
                        Value::Float(_) => Value::Float(floats[random.below(floats.len())]),
                        Value::Int(_) => Value::Int(ints[random.below(ints.len())]),
                        Value::Bool(_) => Value::Bool(random.below(2) == 0),
                        Value::Str(_) => Value::Str(texts[random.below(texts.len())].into()),
                        Value::Entity(_) => {
                            let other = entities[random.below(entities.len())];
                            Value::Entity((random.below(3) > 0).then_some(other))
                        }
                    };
                    w.set_field(e, *c, field, value).unwrap();
                }
            }
        }
        assert_eq!(written(&w), w.dump().to_string());
    }
}

#[test]
fn write_json_writes_an_empty_world() {
    assert_eq!(written(&World::new()), r#"{"entities":[]}"#);
}

#[test]
fn names_are_escaped() {
    let mut w = World::new();
    let odd = schema("A \"q\"", &[("ü\n", Value::Int(1))]);
    let odd = w.registry.register_dynamic(odd).unwrap();
    let e = w.spawn();
    w.add(e, odd).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&written(&w)).unwrap();
    assert_eq!(parsed, w.dump());
}

#[test]
fn write_entities_keeps_the_order_and_skips_the_dead() {
    let mut w = World::new();
    let (a, b, c) = (w.spawn(), w.spawn(), w.spawn());
    w.despawn(b).unwrap();
    let mut out = Vec::new();
    w.write_entities(&[b, c, b, a, c, b], &mut out).unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&out).unwrap();
    let entities = parsed["entities"].as_array().unwrap();
    let ids: Vec<_> = entities.iter().map(|e| e["id"].as_u64().unwrap()).collect();
    assert_eq!(ids, [2, 0, 2]);
}

#[test]
fn write_json_follows_a_redefinition() {
    let mut w = World::new();
    let old = schema("P", &[("a", Value::Int(1)), ("b", Value::Int(2))]);
    let p = w.registry.register_dynamic(old).unwrap();
    let e = w.spawn();
    w.add(e, p).unwrap();
    w.set_field(e, p, "b", Value::Int(5)).unwrap();
    assert_eq!(written(&w), w.dump().to_string());
    let new = schema("P", &[("c", Value::Int(3)), ("b", Value::Int(2))]);
    w.redefine(p, new.fields).unwrap();
    assert_eq!(written(&w), w.dump().to_string());
    assert!(written(&w).contains(r#"{"b":5,"c":3}"#));
}

#[test]
fn large_worlds_are_written_in_several_parts() {
    struct Parts(Vec<Vec<u8>>);
    impl Write for Parts {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.push(bytes.to_vec());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut w = World::new();
    for _ in 0..2_000 {
        w.spawn();
    }
    let mut parts = Parts(Vec::new());
    w.write_json(&mut parts).unwrap();
    assert!(parts.0.iter().all(|p| p.len() < 10_000));
    assert_eq!(parts.0.concat(), w.dump().to_string().into_bytes());
}

/// Takes a number of bytes and then fails.
struct Full(usize);

impl Write for Full {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.0 == 0 {
            return Err(ErrorKind::StorageFull.into());
        }
        let n = bytes.len().min(self.0);
        self.0 -= n;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn write_errors_are_returned() {
    let mut w = World::new();
    for _ in 0..2_000 {
        w.spawn();
    }
    for room in [0, 10_000] {
        let error = w.write_json(&mut Full(room)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::StorageFull);
    }
}
