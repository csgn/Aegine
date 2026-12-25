mod common;

use common::{health_schema, Position};
use engine_core::{Value, World};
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
