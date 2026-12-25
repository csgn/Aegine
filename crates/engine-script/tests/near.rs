mod common;

use common::{id, load, only_error, spawn};
use engine_core::{Entity, Reflect, Schedule, Value, World};
use engine_script::{compile, runtime_errors, RuntimeErrorKind};

const DT: f64 = 0.1;

fn set(w: &mut World, e: Entity, field: &str, value: Value) {
    let (component, field) = field.split_once('.').unwrap();
    w.set_field(e, id(w, component), field, value).unwrap();
}

fn get(w: &World, e: Entity, field: &str) -> Value {
    let (component, field) = field.split_once('.').unwrap();
    w.get_field(e, id(w, component), field).unwrap()
}

/// Spawns an entity whose `P.x` is `x`.
fn at(w: &mut World, x: f64, components: &[&str]) -> Entity {
    let e = spawn(w, components);
    set(w, e, "P.x", Value::Float(x));
    e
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
fn nearest_finds_the_target_or_takes_else() {
    let (mut w, mut s) = load(
        "component P { x = 0.0 } component Enemy {} component Dead {}
         component Turret { target = none, range = 5.0 }
         rule aim for Turret, P {
             nearest e for Enemy, P without Dead by P.x within Turret.range {
                 Turret.target = e
             } else {
                 Turret.target = none
             }
         }",
    );
    let enemy = |w: &mut World, x| at(w, x, &["P", "Enemy"]);
    // An enemy itself, but it does not find itself.
    let turret = at(&mut w, 0.0, &["P", "Turret", "Enemy"]);
    let (second, first, _far) = (enemy(&mut w, 5.0), enemy(&mut w, -4.0), enemy(&mut w, 5.1));
    let dead = id(&w, "Dead");
    for want in [Some(first), Some(second), None] {
        s.step(&mut w, DT);
        assert_eq!(get(&w, turret, "Turret.target"), Value::Entity(want));
        if let Some(e) = want {
            w.add(e, dead).unwrap();
        }
    }
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn each_within_visits_in_id_order() {
    let (mut w, mut s) = load(
        "component P { x = 0.0 } component Tag { n = 0 } component Bomb { seen = 0 }
         rule r for Bomb, P {
             each e for P, Tag by P.x within 3.0 { Bomb.seen = Bomb.seen * 10 + e.Tag.n }
         }",
    );
    let bomb = at(&mut w, 1.0, &["P", "Bomb", "Tag"]);
    for (i, x) in [4.0, 1.5, -2.0, 4.1, 1.0].into_iter().enumerate() {
        let e = at(&mut w, x, &["P", "Tag"]);
        set(&mut w, e, "Tag.n", Value::Int(i as i64 + 1));
    }
    set(&mut w, bomb, "Tag.n", Value::Int(9));
    s.step(&mut w, DT);
    assert_eq!(get(&w, bomb, "Bomb.seen"), Value::Int(91_235));
}

#[test]
fn searches_match_a_full_search() {
    const DECLS: &str = "
        component P { x = 0.0, y = 0.0 } component Off {}
        component A { near = none, n = 0, best = 0.0, sum = 0.0 }";
    let with_search = "rule r for A, P {
        A.n = 0 A.sum = 0.0 A.near = none A.best = 0.0
        each e for P without Off by P.x, P.y within 2.5 { A.n += 1 A.sum += e.P.x }
        nearest e for P without Off by P.x, P.y within 4.0 {
            A.near = e
            let x = e.P.x - P.x let y = e.P.y - P.y
            A.best = x * x + y * y
        }
    }";
    let by_hand = "rule r for A, P {
        A.n = 0 A.sum = 0.0 A.near = none A.best = 0.0
        each e for P without Off {
            let x = e.P.x - P.x let y = e.P.y - P.y let d = x * x + y * y
            if d <= 6.25 { A.n += 1 A.sum += e.P.x }
            if e != self and d <= 16.0 and (A.near == none or d < A.best) {
                A.near = e A.best = d
            }
        }
    }";
    let run = |rule: &str| {
        let move_all = "rule move for P { P.x += P.y * dt }";
        let (mut w, mut s) = load(&format!("{DECLS} {rule} {move_all}"));
        let mut random = Lcg(3);
        for i in 0..200 {
            let kind: &[&str] = if i % 7 == 0 {
                &["P", "Off"]
            } else {
                &["P", "A"]
            };
            let e = spawn(&mut w, kind);
            for field in ["P.x", "P.y"] {
                // Steps of 0.25 make many distances equal.
                let value = random.below(80) as f64 / 4.0 - 10.0;
                set(&mut w, e, field, Value::Float(value));
            }
        }
        let mut dumps = Vec::new();
        for _ in 0..10 {
            s.step(&mut w, 0.25);
            assert!(runtime_errors(&w).is_empty());
            dumps.push(w.dump());
        }
        dumps
    };
    assert!(run(with_search) == run(by_hand));
}

#[test]
fn targets_stay_where_the_first_search_saw_them() {
    let src = "component Q { x = 0.0, near = 0, id = 0 }
        rule look for Q { nearest e for Q by Q.x { Q.near = e.Q.id } Q.x += 100.0 }";
    let xs = [0.0, 1.0, 3.0, 7.0, 15.0];
    let run = |order: &[usize]| {
        let (mut w, mut s) = load(src);
        for &i in order {
            let e = spawn(&mut w, &["Q"]);
            set(&mut w, e, "Q.x", Value::Float(xs[i]));
            set(&mut w, e, "Q.id", Value::Int(i as i64));
        }
        s.step(&mut w, DT);
        let mut found = Vec::new();
        for e in w.query(&[id(&w, "Q")], &[]) {
            let Value::Int(i) = get(&w, e, "Q.id") else {
                panic!()
            };
            found.push((i, get(&w, e, "Q.near")));
        }
        found.sort_by_key(|(i, _)| *i);
        found.into_iter().map(|(_, near)| near).collect::<Vec<_>>()
    };
    // Each has moved away by the time the next one searches.
    let want = [1, 0, 1, 2, 3].map(Value::Int);
    assert_eq!(run(&[0, 1, 2, 3, 4]), want);
    assert_eq!(run(&[4, 3, 2, 1, 0]), want);
}

#[test]
fn works_in_on_end_and_fibers() {
    let (mut w, mut s) = load(
        "component P { x = 0.0 } component Bomb {} component Hurt { n = 0 }
         component Scout { seen = none }
         on end for Bomb, P {
             each e for Hurt, P by P.x within 1.0 { e.Hurt.n += 1 }
             nearest e for Hurt, P by P.x { e.Hurt.n += 10 }
         }
         fiber look for Scout, P {
             while true { nearest e for Hurt, P by P.x { Scout.seen = e } wait 0.1 }
         }",
    );
    let bomb = at(&mut w, 5.0, &["P", "Bomb"]);
    let near = at(&mut w, 5.5, &["P", "Hurt"]);
    let far = at(&mut w, 0.0, &["P", "Hurt"]);
    let scout = at(&mut w, 1.0, &["P", "Scout"]);
    s.step(&mut w, DT);
    assert_eq!(get(&w, scout, "Scout.seen"), Value::Entity(Some(far)));
    w.despawn(bomb).unwrap();
    set(&mut w, scout, "P.x", Value::Float(4.0));
    s.step(&mut w, DT);
    assert_eq!(get(&w, near, "Hurt.n"), Value::Int(11));
    assert_eq!(get(&w, far, "Hurt.n"), Value::Int(0));
    assert_eq!(get(&w, scout, "Scout.seen"), Value::Entity(Some(near)));
    assert!(runtime_errors(&w).is_empty());
}

#[derive(Reflect, Default)]
struct Place {
    name: String,
    x: f64,
    z: f64,
}

#[test]
fn rust_components_work() {
    let mut w = World::new();
    let place = w.registry.register::<Place>().unwrap();
    let mut s = Schedule::default();
    let src = "component Near { e = none }
        rule r for Place, Near { nearest e for Place by Place.z, Place.x { Near.e = e } }";
    compile(src, &mut w).unwrap().install(&mut s);
    let e = [(0.0, 0.0), (3.0, 4.0), (4.0, 0.0)].map(|(x, z)| {
        let e = spawn(&mut w, &["Place", "Near"]);
        w.set_field(e, place, "x", Value::Float(x)).unwrap();
        w.set_field(e, place, "z", Value::Float(z)).unwrap();
        e
    });
    s.step(&mut w, DT);
    let near = e.map(|e| get(&w, e, "Near.e"));
    let want = [e[2], e[2], e[0]].map(|e| Value::Entity(Some(e)));
    assert_eq!(near, want);
}

#[test]
fn strange_radii_and_places_find_nothing() {
    let (mut w, mut s) = load(
        "component P { x = 0.0 } component A { radius = 0.0, n = 0, found = false }
         rule r for A, P {
             A.n = 0
             each e for P by P.x within A.radius { A.n += 1 }
             nearest e for P by P.x within A.radius { A.found = true } else { A.found = false }
         }",
    );
    let a = at(&mut w, 0.0, &["P", "A"]);
    at(&mut w, 1.0, &["P"]);
    at(&mut w, f64::NAN, &["P"]);
    let inf = f64::INFINITY;
    for (x, radius, n) in [
        (0.0, inf, 2),
        (0.0, 1.0, 2),
        (0.0, -1.0, 0),
        (0.0, f64::NAN, 0),
        (f64::NAN, inf, 0),
        (inf, inf, 0),
    ] {
        set(&mut w, a, "P.x", Value::Float(x));
        set(&mut w, a, "A.radius", Value::Float(radius));
        s.step(&mut w, DT);
        assert_eq!(get(&w, a, "A.n"), Value::Int(n), "{x} {radius}");
        assert_eq!(get(&w, a, "A.found"), Value::Bool(n > 0));
    }
    assert!(runtime_errors(&w).is_empty());
}

/// Steps one frame with 3,000 entities.
fn crowd(rule: &str) -> (World, Schedule) {
    let (mut w, mut s) = load(&format!("component P {{ x = 0.0, n = 0 }} {rule}"));
    for i in 0..3_000 {
        at(&mut w, f64::from(i), &["P"]);
    }
    s.step(&mut w, DT);
    (w, s)
}

#[test]
fn wide_searches_stop_at_the_frame_limit() {
    let wide = "each e for P by P.x within 1.0 / 0.0 { P.n += 1 }";
    let (mut w, mut s) = crowd(&format!("rule r for P {{ {wide} }}"));
    assert_eq!(only_error(&w).1, RuntimeErrorKind::TooManyFrameSteps);
    s.step(&mut w, DT);
    assert_eq!(only_error(&w).2, 2);
}

#[test]
fn searches_in_a_loop_stop_at_the_frame_limit() {
    // Each search looks at every place, and the loop never ends.
    let search = "each e for P by P.x within 3000.0 { }";
    let (w, _) = crowd(&format!("fiber f for P {{ while true {{ {search} }} }}"));
    assert!(!runtime_errors(&w).is_empty());
    for e in runtime_errors(&w) {
        assert_eq!(e.kind, RuntimeErrorKind::TooManyFrameSteps);
    }
}

#[test]
fn one_wide_search_does_not_count_as_too_many_steps() {
    // Looks at 30,000 places, which is more than `MAX_STEPS`.
    let (mut w, mut s) = load(
        "component P { x = 0.0, y = 0.0 } component A { n = 0 }
         rule r for A, P {
             each e for P by P.x, P.y within 0.5 { A.n += 1 }
             each e for P by P.x within 1.0 / 0.0 { A.n += 1 }
             A.n += 1
         }",
    );
    let a = spawn(&mut w, &["P", "A"]);
    for i in 1..30_000 {
        at(&mut w, f64::from(i), &["P"]);
    }
    s.step(&mut w, DT);
    assert!(runtime_errors(&w).is_empty(), "{:?}", runtime_errors(&w));
    assert_eq!(get(&w, a, "A.n"), Value::Int(30_002));
}
