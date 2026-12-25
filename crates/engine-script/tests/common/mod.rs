//! Helpers shared by the tests.
#![allow(dead_code)]

use engine_core::{ComponentId, Entity, Schedule, World};
use engine_script::compile;

pub fn load(src: &str) -> (World, Schedule) {
    let (mut w, mut s) = (World::new(), Schedule::default());
    compile(src, &mut w).unwrap().install(&mut s);
    (w, s)
}

pub fn spawn(w: &mut World, components: &[&str]) -> Entity {
    let e = w.spawn();
    for c in components {
        let c = w.registry.id(c).unwrap();
        w.add(e, c).unwrap();
    }
    e
}

pub fn id(w: &World, name: &str) -> ComponentId {
    w.registry.id(name).unwrap()
}
