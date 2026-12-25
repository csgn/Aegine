//! What is measured. Each scenario isolates one cost, except the last one.

use engine_core::{ComponentId, Entity, Reflect, Schedule, Value, World};
use engine_script::compile;

/// Prepares a scenario and returns its repeated part.
pub type Setup = fn() -> Work;

pub enum Work {
    /// Each repetition is one frame.
    Frames(Box<World>, Schedule),
    /// Each repetition is one call.
    Calls(Box<dyn FnMut()>),
}

pub struct Scenario {
    pub name: &'static str,
    pub what: &'static str,
    pub setup: Setup,
}

/// Entities in most scenarios.
const MANY: usize = 10_000;

#[rustfmt::skip]
pub const SCENARIOS: &[Scenario] = &[
    Scenario { name: "core/query", what: "find 10,000 entities", setup: query },
    Scenario { name: "core/typed", what: "move 10,000 entities with `get` and `get_mut`", setup: typed },
    Scenario { name: "core/by-name", what: "the same with `get_field` and `set_field`", setup: by_name },
    Scenario { name: "core/add-remove", what: "add a component to 10,000 entities, or remove it", setup: add_remove },
    Scenario { name: "core/spawn", what: "spawn and despawn 1,000 entities", setup: spawn_despawn },
    Scenario { name: "core/dump", what: "`World::dump` with 10,000 entities", setup: dump },
    Scenario { name: "core/write", what: "the same entities with `World::write_json`", setup: write },
    Scenario { name: "script/rule", what: "the same movement as `core/typed`, as a rule", setup: rule },
    Scenario { name: "script/function", what: "the same movement, calculated by a function", setup: function },
    Scenario { name: "script/branches", what: "`let`, `if` and arithmetic for 10,000 entities", setup: branches },
    Scenario { name: "script/waiting", what: "10,000 fibers that only wait", setup: waiting },
    Scenario { name: "script/waking", what: "10,000 fibers that continue every frame", setup: waking },
    Scenario { name: "script/events", what: "5,000 events, each sent to one entity", setup: events },
    Scenario { name: "script/with", what: "10,000 entities that each read another one", setup: with },
    Scenario { name: "script/each", what: "200 × 200 entities compared", setup: each },
    Scenario { name: "script/nearest", what: "`nearest` in 2D for each of 2,000 entities", setup: nearest },
    Scenario { name: "script/within", what: "`each ... within` in 2D for each of 2,000 entities, with 10 matches", setup: within },
    Scenario { name: "script/spawn", what: "spawn and despawn 1,000 entities", setup: script_spawn },
    Scenario { name: "script/end", what: "`on end` for 1,000 entities that despawn", setup: end },
    Scenario { name: "script/compile", what: "compile a script with 200 rules", setup: compiling },
    Scenario { name: "game", what: "2,000 moving enemies, 50 turrets, their bullets and hits", setup: game },
];

#[derive(Reflect, Default)]
struct Position {
    x: f64,
}

#[derive(Reflect, Default)]
struct Velocity {
    x: f64,
}

fn spawn(w: &mut World, n: usize, components: &[ComponentId]) -> Vec<Entity> {
    let mut spawn = || {
        let e = w.spawn();
        for &c in components {
            w.add(e, c).unwrap();
        }
        e
    };
    (0..n).map(|_| spawn()).collect()
}

/// Many entities with `Position` and `Velocity`.
fn moving() -> (World, ComponentId, ComponentId) {
    let mut w = World::new();
    let position = w.registry.register::<Position>().unwrap();
    let velocity = w.registry.register::<Velocity>().unwrap();
    for e in spawn(&mut w, MANY, &[position, velocity]) {
        w.get_mut::<Velocity>(e).unwrap().x = 1.0;
    }
    (w, position, velocity)
}

fn load(src: &str) -> (World, Schedule) {
    let mut w = World::new();
    let s = install(src, &mut w);
    (w, s)
}

fn install(src: &str, w: &mut World) -> Schedule {
    let mut s = Schedule::default();
    match compile(src, w) {
        Ok(program) => program.install(&mut s),
        Err(errors) => panic!("{}", errors[0]),
    }
    s
}

fn id(w: &World, name: &str) -> ComponentId {
    w.registry.id(name).unwrap()
}

/// A script and `n` entities that have all of `components`.
fn script(src: &str, n: usize, components: &[&str]) -> Work {
    let (mut w, s) = load(src);
    let components: Vec<_> = components.iter().map(|c| id(&w, c)).collect();
    spawn(&mut w, n, &components);
    Work::Frames(w.into(), s)
}

fn query() -> Work {
    let (w, p, v) = moving();
    let mut s = Schedule::default();
    s.add("query", move |w, _, _| {
        std::hint::black_box(w.query(&[p, v], &[]));
    });
    Work::Frames(w.into(), s)
}

fn typed() -> Work {
    let (w, p, v) = moving();
    let mut s = Schedule::default();
    s.add("move", move |w, _, dt| {
        for e in w.query(&[p, v], &[]) {
            let v = w.get::<Velocity>(e).unwrap().x;
            w.get_mut::<Position>(e).unwrap().x += v * dt;
        }
    });
    Work::Frames(w.into(), s)
}

fn by_name() -> Work {
    let (w, p, v) = moving();
    let mut s = Schedule::default();
    s.add("move", move |w, _, dt| {
        for e in w.query(&[p, v], &[]) {
            let fields = (w.get_field(e, p, "x"), w.get_field(e, v, "x"));
            let (Ok(Value::Float(x)), Ok(Value::Float(v))) = fields else {
                unreachable!("both fields are floats");
            };
            w.set_field(e, p, "x", Value::Float(x + v * dt)).unwrap();
        }
    });
    Work::Frames(w.into(), s)
}

fn add_remove() -> Work {
    let (mut w, p, _) = moving();
    let tag = w.registry.register::<Tag>().unwrap();
    let mut s = Schedule::default();
    s.add("toggle", move |w, c, _| {
        for e in w.query(&[p], &[]) {
            if w.has(e, tag) {
                c.remove(e, tag);
            } else {
                c.add(e, tag);
            }
        }
    });
    Work::Frames(w.into(), s)
}

#[derive(Reflect, Default)]
struct Tag {}

fn spawn_despawn() -> Work {
    let (mut w, p, v) = moving();
    let tag = w.registry.register::<Tag>().unwrap();
    let mut s = Schedule::default();
    s.add("spawn", move |_, c, _| {
        for _ in 0..1_000 {
            c.spawn([p, v, tag].map(|c| (c, Vec::new())).into());
        }
    });
    s.add("despawn", move |w, c, _| {
        for e in w.query(&[tag], &[]) {
            c.despawn(e);
        }
    });
    Work::Frames(w.into(), s)
}

fn dump() -> Work {
    let (w, ..) = moving();
    Work::Calls(Box::new(move || {
        std::hint::black_box(w.dump());
    }))
}

fn write() -> Work {
    let (w, ..) = moving();
    Work::Calls(Box::new(move || {
        w.write_json(&mut std::io::sink()).unwrap();
    }))
}

fn rule() -> Work {
    let (mut w, ..) = moving();
    let src = "rule move for Position, Velocity { Position.x += Velocity.x * dt }";
    let s = install(src, &mut w);
    Work::Frames(w.into(), s)
}

fn function() -> Work {
    let (mut w, ..) = moving();
    let src = "function moved(x: Float, speed: Float, time: Float) { return x + speed * time }
        rule move for Position, Velocity { Position.x = moved(Position.x, Velocity.x, dt) }";
    let s = install(src, &mut w);
    Work::Frames(w.into(), s)
}

fn branches() -> Work {
    script(
        "component A { n = 0, x = 0.0 }
         rule r for A {
             let next = A.n + 1
             if next % 2 == 0 { A.x += float(next) * 0.5 } else { A.x -= 1.0 }
             A.n = next
         }",
        MANY,
        &["A"],
    )
}

fn waiting() -> Work {
    script(
        "component A {} fiber f for A { wait 1000000.0 }",
        MANY,
        &["A"],
    )
}

fn waking() -> Work {
    script(
        "component A { n = 0 } fiber f for A { while true { wait 0.0 A.n += 1 } }",
        MANY,
        &["A"],
    )
}

fn events() -> Work {
    script(
        "component A { n = 0 } event e { by = 1 }
         rule send for A { emit e { by = 2 } }
         on e for A { A.n += event.by }",
        5_000,
        &["A"],
    )
}

fn with() -> Work {
    let (mut w, s) = load(
        "component P { x = 1.0 } component Follow { target = none, x = 0.0 }
         rule r for Follow { with Follow.target as t for P { Follow.x = t.P.x } }",
    );
    let (p, follow) = (id(&w, "P"), id(&w, "Follow"));
    let target = spawn(&mut w, 1, &[p])[0];
    for e in spawn(&mut w, MANY, &[follow]) {
        w.set_field(e, follow, "target", Value::Entity(Some(target)))
            .unwrap();
    }
    Work::Frames(w.into(), s)
}

fn each() -> Work {
    script(
        "component P { x = 0.0, near = 0 }
         rule r for P {
             each e for P {
                 let d = e.P.x - P.x
                 if d * d > 1.0 { P.near += 1 }
             }
         }",
        200,
        &["P"],
    )
}

/// 2,000 entities in random places, each of which searches with `rule`. A circle
/// of radius 1 holds 10 of them on average.
fn searching(rule: &str) -> Work {
    let (mut w, s) = load(&format!(
        "component P {{ x = 0.0, y = 0.0, n = 0 }} rule r for P {{ {rule} }}"
    ));
    let p = id(&w, "P");
    let mut random = 1_u64;
    for e in spawn(&mut w, 2_000, &[p]) {
        for field in ["x", "y"] {
            random = random
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let x = (random >> 32) as f64 / f64::from(u32::MAX) * 25.0;
            w.set_field(e, p, field, Value::Float(x)).unwrap();
        }
    }
    Work::Frames(w.into(), s)
}

fn nearest() -> Work {
    searching("nearest e for P by P.x, P.y { P.n += 1 }")
}

fn within() -> Work {
    searching("each e for P by P.x, P.y within 1.0 { P.n += 1 }")
}

fn script_spawn() -> Work {
    script(
        "component Gun {} component Bullet { x = 0.0, power = 1 }
         rule fire for Gun { spawn { Bullet { x = 1.0 } } }
         rule expire for Bullet { despawn }",
        1_000,
        &["Gun"],
    )
}

fn end() -> Work {
    script(
        "component Gun { ended = 0 } component Bullet { x = 0.0, owner = none }
         event ended {}
         rule fire for Gun { spawn { Bullet { x = 1.0, owner = self } } }
         rule expire for Bullet { despawn }
         on end for Bullet { emit ended to Bullet.owner }
         on ended for Gun { Gun.ended += 1 }",
        1_000,
        &["Gun"],
    )
}

fn compiling() -> Work {
    let mut src = String::from("component A { n = 0, x = 0.0 } event e { by = 1 }\n");
    for i in 0..200 {
        src += &format!(
            "rule r{i} for A {{
                 let next = A.n + {i}
                 if next % 2 == 0 {{ A.x += float(next) * 0.5 }} else {{ emit e {{ by = next }} }}
                 A.n = next
             }}\n"
        );
    }
    Work::Calls(Box::new(move || {
        std::hint::black_box(load(&src));
    }))
}

fn game() -> Work {
    let (mut w, s) = load(include_str!("game.script"));
    let c = |w: &World, names: &[&str]| names.iter().map(|n| id(w, n)).collect::<Vec<_>>();
    let enemy = c(&w, &["Position", "Velocity", "Health", "Enemy"]);
    let turret = c(&w, &["Position", "Turret"]);
    for (n, components) in [(2_000, &enemy), (50, &turret)] {
        for (i, e) in spawn(&mut w, n, components).into_iter().enumerate() {
            let x = 200.0 * i as f64 / n as f64 - 100.0;
            w.set_field(e, components[0], "x", Value::Float(x)).unwrap();
            if n == 2_000 {
                let v = Value::Float((i % 7) as f64 - 3.0);
                w.set_field(e, components[1], "x", v).unwrap();
            }
        }
    }
    Work::Frames(w.into(), s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_script::runtime_errors;

    #[test]
    fn scenarios_run_without_errors() {
        for scenario in SCENARIOS {
            match (scenario.setup)() {
                Work::Calls(mut call) => call(),
                Work::Frames(mut w, mut s) => {
                    for _ in 0..5 {
                        s.step(&mut w, 0.1);
                    }
                    assert_eq!(runtime_errors(&w), [], "{}", scenario.name);
                }
            }
        }
    }
}
