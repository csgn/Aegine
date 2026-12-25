mod common;

use common::{id, load, spawn};
use engine_core::{Entity, Value, World};
use engine_script::runtime_errors;

const GUN: &str = "component Gun { target = none } component H { hp = 10, by = none }
    event hit { amount = 1, by = none }
    rule fire for Gun { emit hit { amount = 2, by = self } to Gun.target }
    on hit for H { H.hp -= event.amount H.by = event.by }";

fn hp(w: &World, e: Entity) -> Value {
    w.get_field(e, id(w, "H"), "hp").unwrap()
}

#[test]
fn a_targeted_event_reaches_only_its_target() {
    let (mut w, mut s) = load(GUN);
    let (gun, a, b) = (
        spawn(&mut w, &["Gun"]),
        spawn(&mut w, &["H"]),
        spawn(&mut w, &["H"]),
    );
    w.set_field(gun, id(&w, "Gun"), "target", Value::Entity(Some(a)))
        .unwrap();
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    assert_eq!((hp(&w, a), hp(&w, b)), (Value::Int(8), Value::Int(10)));
    assert_eq!(
        w.get_field(a, id(&w, "H"), "by"),
        Ok(Value::Entity(Some(gun)))
    );
}

#[test]
fn an_event_to_none_is_not_a_broadcast() {
    let (mut w, mut s) = load(GUN);
    let (_, a) = (spawn(&mut w, &["Gun"]), spawn(&mut w, &["H"]));
    s.step(&mut w, 0.1);
    assert_eq!(w.pending_events(), 0);
    s.step(&mut w, 0.1);
    assert_eq!(hp(&w, a), Value::Int(10));
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn a_spawned_entity_can_know_its_spawner() {
    let (mut w, mut s) = load(
        "component Gun {} component Bullet { owner = none }
         rule fire for Gun { spawn { Bullet { owner = self } } }",
    );
    let gun = spawn(&mut w, &["Gun"]);
    s.step(&mut w, 0.1);
    let bullet = id(&w, "Bullet");
    let e = w.query(&[bullet], &[])[0];
    assert_eq!(
        w.get_field(e, bullet, "owner"),
        Ok(Value::Entity(Some(gun)))
    );
}
