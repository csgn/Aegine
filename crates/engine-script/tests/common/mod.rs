//! Helpers shared by the tests.
#![allow(dead_code)]

use engine_core::{ComponentId, Entity, Schedule, World};
use engine_script::{compile, runtime_errors, RuntimeErrorKind};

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

/// The only runtime error, as (rule, kind, count).
pub fn only_error(w: &World) -> (String, RuntimeErrorKind, u64) {
    let [e] = runtime_errors(w) else {
        panic!("{:?}", runtime_errors(w))
    };
    (e.rule.clone(), e.kind, e.count)
}
