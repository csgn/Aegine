mod common;

use common::{id, load, spawn};
use engine_core::{Entity, Schedule, Value, World};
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

const LINK: &str =
    "component P { x = 0.0 } component Dead {} component Link { to = none, lost = 0 }
    rule pull for Link {
        with Link.to as t for P without Dead { t.P.x += 1.0 } else { Link.lost += 1 }
    }";

fn linked() -> (World, Schedule, Entity, Entity) {
    let (mut w, s) = load(LINK);
    let (link, target) = (spawn(&mut w, &["Link"]), spawn(&mut w, &["P"]));
    w.set_field(link, id(&w, "Link"), "to", Value::Entity(Some(target)))
        .unwrap();
    (w, s, link, target)
}

fn state(w: &World, link: Entity, target: Entity) -> (Value, Value) {
    let x = w.get_field(target, id(w, "P"), "x").unwrap();
    (x, w.get_field(link, id(w, "Link"), "lost").unwrap())
}

#[test]
fn with_reads_and_writes_the_target() {
    let (mut w, mut s, link, target) = linked();
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    assert_eq!(state(&w, link, target), (Value::Float(2.0), Value::Int(0)));
}

#[test]
fn with_falls_back_when_the_target_does_not_match() {
    let (mut w, mut s, link, target) = linked();
    w.add(target, id(&w, "Dead")).unwrap();
    s.step(&mut w, 0.1);
    w.set_field(link, id(&w, "Link"), "to", Value::Entity(None))
        .unwrap();
    s.step(&mut w, 0.1);
    assert_eq!(state(&w, link, target), (Value::Float(0.0), Value::Int(2)));
}

#[test]
fn a_dead_target_is_not_replaced_by_the_new_owner_of_its_slot() {
    let (mut w, mut s, link, old) = linked();
    w.despawn(old).unwrap();
    let new = spawn(&mut w, &["P"]);
    assert_eq!(old.index, new.index);
    s.step(&mut w, 0.1);
    assert_eq!(state(&w, link, new), (Value::Float(0.0), Value::Int(1)));
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn with_self_gives_access_to_an_optional_component() {
    let (mut w, mut s) = load(
        "component A { n = 0 } component Shield { hp = 5 }
         rule r for A { with self as me for Shield { A.n = me.Shield.hp } else { A.n = -1 } }",
    );
    let (a, b) = (spawn(&mut w, &["A", "Shield"]), spawn(&mut w, &["A"]));
    s.step(&mut w, 0.1);
    let n = |e| w.get_field(e, id(&w, "A"), "n").unwrap();
    assert_eq!((n(a), n(b)), (Value::Int(5), Value::Int(-1)));
}
