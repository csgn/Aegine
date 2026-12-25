mod common;

use common::{id, load, spawn};
use engine_core::{Entity, Event, Schedule, Value, World};
use engine_script::{compile, runtime_errors};

#[test]
fn sample_game_is_deterministic() {
    let run = || {
        let (mut w, mut s) = load(include_str!("sample.script"));
        let es = [1.0, 2.0, 3.0].map(|x| {
            let e = spawn(&mut w, &["Position", "Velocity", "Health"]);
            let velocity = id(&w, "Velocity");
            w.set_field(e, velocity, "x", Value::Float(x)).unwrap();
            e
        });
        for frame in 0..120 {
            if frame % 30 == 0 {
                w.emit(Event {
                    name: "hit".into(),
                    args: vec![Value::Int(40)],
                    source: Some(es[1]),
                });
            }
            s.step(&mut w, 1.0 / 60.0);
        }
        assert!(runtime_errors(&w).is_empty());
        let dead = id(&w, "Dead");
        assert_eq!(es.map(|e| w.has(e, dead)), [false, true, false]);
        // Moved for all 120 frames; the second one stopped when it died.
        let x = es.map(|e| match w.get_field(e, id(&w, "Position"), "x") {
            Ok(Value::Float(x)) => x,
            other => panic!("{other:?}"),
        });
        assert!((x[0] - 2.0).abs() < 1e-9 && (x[2] - 6.0).abs() < 1e-9);
        assert!(x[1] < 2.1);
        w.dump()
    };
    assert_eq!(run(), run());
}

const DT: f64 = 1.0 / 60.0;

fn turret() -> (World, Schedule, Entity) {
    let (mut w, s) = load(include_str!("turret.script"));
    let e = spawn(&mut w, &["Position", "Turret"]);
    (w, s, e)
}

#[test]
fn turret_scenario() {
    let run = || {
        let (mut w, mut s, e) = turret();
        let mut dumps = Vec::new();
        for frame in 1..=991 {
            s.step(&mut w, DT);
            if frame == 91 {
                let ammo = w.get_field(e, id(&w, "Turret"), "ammo");
                assert_eq!(ammo, Ok(Value::Int(0)));
                assert_eq!(w.query(&[id(&w, "Bullet")], &[]).len(), 3);
                assert_eq!(w.entity_count(), 4);
            }
            if frame % 100 == 0 {
                dumps.push(w.dump());
            }
        }
        assert_eq!(w.entity_count(), 1);
        assert!(runtime_errors(&w).is_empty());
        dumps
    };
    assert_eq!(run(), run());
}

#[test]
fn a_dead_turret_stops_shooting() {
    let (mut w, mut s, e) = turret();
    for frame in 1..=231 {
        s.step(&mut w, DT);
        if frame == 31 {
            w.emit(Event {
                name: "hit".into(),
                args: vec![Value::Int(1)],
                source: Some(e),
            });
        }
    }
    let ammo = w.get_field(e, id(&w, "Turret"), "ammo");
    assert_eq!(ammo, Ok(Value::Int(2)));
}

#[test]
fn homing_scenario() {
    let run = || {
        let (mut w, mut s) = load(include_str!("homing.script"));
        let mut place = |x, components: &[&str]| {
            let e = spawn(&mut w, components);
            let position = id(&w, "Position");
            w.set_field(e, position, "x", Value::Float(x)).unwrap();
            e
        };
        let shooter = place(0.0, &["Position", "Health"]);
        let near = place(3.0, &["Position", "Enemy", "Health"]);
        let far = place(-8.0, &["Position", "Enemy", "Health"]);
        let bullet = place(0.0, &["Position", "Bullet", "Homing"]);
        let health = id(&w, "Health");
        for e in [near, far] {
            w.set_field(e, health, "value", Value::Int(1)).unwrap();
        }
        let owner = Value::Entity(Some(shooter));
        w.set_field(bullet, id(&w, "Bullet"), "owner", owner)
            .unwrap();
        let mut dumps = Vec::new();
        for frame in 1..=60 {
            s.step(&mut w, DT);
            if frame % 10 == 0 {
                dumps.push(w.dump());
            }
        }
        assert_eq!(w.query(&[id(&w, "Dead")], &[]), [near]);
        assert!(!w.is_alive(bullet));
        assert_eq!(w.get_field(shooter, health, "value"), Ok(Value::Int(3)));
        assert_eq!(w.get_field(far, health, "value"), Ok(Value::Int(1)));
        assert!(runtime_errors(&w).is_empty());
        dumps
    };
    assert_eq!(run(), run());
}

#[test]
fn slowed_enemies_recover_and_leave_loot() {
    let run = || {
        let (mut w, mut s) = load(include_str!("loot.script"));
        let e = spawn(&mut w, &["Position", "Speed", "Health", "Enemy"]);
        let float = |w: &World, e, c, f| match w.get_field(e, id(w, c), f) {
            Ok(Value::Float(v)) => v,
            other => panic!("{other:?}"),
        };
        let mut dumps = Vec::new();
        for frame in 1..=180 {
            if frame == 31 || frame == 151 {
                w.emit(Event {
                    name: "hit".into(),
                    args: vec![Value::Bool(frame == 31)],
                    source: Some(e),
                });
            }
            s.step(&mut w, DT);
            match frame {
                60 => assert_eq!(float(&w, e, "Speed", "value"), 2.0),
                150 => assert_eq!(float(&w, e, "Speed", "value"), 4.0),
                _ => {}
            }
            dumps.push(w.dump());
        }
        assert!(!w.is_alive(e));
        let loot = w.query(&[id(&w, "Loot")], &[]);
        // 151 frames, 60 of them at half speed.
        let x = float(&w, loot[0], "Position", "x");
        assert_eq!(loot.len(), 1);
        assert!((x - 121.0 * 4.0 * DT).abs() < 1e-9, "{x}");
        assert!(runtime_errors(&w).is_empty());
        dumps
    };
    assert_eq!(run(), run());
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
fn token_soup_never_panics() {
    #[rustfmt::skip]
    const WORDS: [&str; 69] = [
        "component", "event", "rule", "on", "for", "without", "let", "if", "else", "emit",
        "broadcast", "add", "remove", "despawn", "has", "dt", "int", "float", "and", "or",
        "not", "true", "false", "A", "B", "e", "n", "x", "a", "0", "1", "9223372036854775807",
        "0.5", "\"s\"", "{", "}", "(", ")", ",", ".", "=", "+=", "-=", "*=", "/=", "==", "!=",
        "<", "<=", ">", ">=", "+", "-", "*", "/", "%", "//\n",
        "fiber", "behavior", "spawn", "wait", "until", "while",
        "none", "self", "with", "as", "each", "to",
    ];
    // Whole statements make it likely that some scripts get past the checker.
    const STATEMENTS: [&str; 17] = [
        "A.n = A.n / A.n",
        "A.n *= 9223372036854775807",
        "A.x -= float(A.n) % dt",
        "add B",
        "remove A",
        "despawn",
        "broadcast e",
        "emit e { n = A.n }",
        "if has B { A.n += 1 } else { remove B }",
        "A.n = int(A.x / 0.0)",
        "spawn { A { n = A.n } }",
        "add A { x = A.x }",
        "spawn { A, B }",
        "A.t = self",
        "emit e { by = A.t } to A.t",
        "with A.t as u for A { u.A.n -= 1 } else { A.t = self }",
        "each v for A without B { v.A.t = self A.t = v }",
    ];
    const FIBER_STATEMENTS: [&str; 7] = [
        "wait 0.0",
        "wait A.x",
        "wait until has B",
        "while A.n > 0 { A.n -= 1 }",
        "while true { wait 0.05 emit e }",
        "spawn { A }",
        "A.n = A.n / A.n",
    ];
    let mut random = Lcg(1);
    let mut soup = |words: &[&str], max| {
        let words: Vec<&str> = (0..=random.below(max))
            .map(|_| words[random.below(words.len())])
            .collect();
        words.join(" ")
    };
    let mut ran = 0;
    for i in 0..20_000 {
        let src = match i % 3 {
            0 => soup(&WORDS, 40),
            1 => {
                let (a, b) = (soup(&STATEMENTS, 4), soup(&WORDS, 4));
                format!(
                    "component A {{ n = 1, x = 1.0, t = none }} component B {{}}
                     event e {{ n = 0, by = none }}
                     rule r for A {{ {a} {b} }}"
                )
            }
            _ => {
                let (a, b) = (soup(&STATEMENTS, 6), soup(&STATEMENTS, 3));
                let (f, g) = (soup(&FIBER_STATEMENTS, 5), soup(&FIBER_STATEMENTS, 5));
                format!(
                    "component A {{ n = 1, x = 1.0, t = none }} component B {{}}
                     event e {{ n = 0, by = none }}
                     rule r for A {{ {a} }} on e for A without B {{ {b} A.n = event.n }}
                     fiber f for A {{ {f} }}
                     behavior C {{ n = 1 }} for A {{ rule q {{ {b} C.n += 1 }} fiber g {{ {g} }} }}"
                )
            }
        };
        let (mut w, mut s) = (World::new(), Schedule::default());
        let Ok(program) = compile(&src, &mut w) else {
            continue;
        };
        ran += 1;
        program.install(&mut s);
        let e = w.spawn();
        for name in ["A", "B", "C"] {
            if let Some(c) = w.registry.id(name) {
                w.add(e, c).unwrap();
            }
        }
        for _ in 0..4 {
            s.step(&mut w, 0.1);
            // Growth has its own tests; here it would only take time.
            if w.entity_count() > 50 || w.pending_events() > 500 {
                break;
            }
        }
    }
    assert!(ran > 5_000, "only {ran} scripts ran");
}

/// The Windows main thread has 1 MB, and debug builds use the most stack.
#[test]
fn deepest_scripts_fit_a_small_stack() {
    let check = || {
        let parens = |n| format!("A.n = {}1{}", "(".repeat(n), ")".repeat(n));
        let mixed = |n| format!("A.n = {}1{}", "1 + (".repeat(n), ")".repeat(n));
        let casts = |n| {
            format!(
                "A.n = {}1{}",
                "int(float(".repeat(n / 2),
                "))".repeat(n / 2)
            )
        };
        let blocks = |n| format!("{}{}", "if true { ".repeat(n), "}".repeat(n));
        let loops = |n| format!("{}wait 1.0{}", "while true { ".repeat(n), "}".repeat(n));
        let numbered = |n, open: &dyn Fn(usize) -> String| {
            let opens: String = (0..n).map(open).collect();
            opens + &"}".repeat(n)
        };
        let withs = |n| numbered(n, &|i| format!("with self as t{i} for A {{ "));
        let eaches = |n| numbered(n, &|i| format!("each t{i} for A {{ "));
        let shapes: [&dyn Fn(usize) -> String; 7] =
            [&parens, &mixed, &casts, &blocks, &loops, &withs, &eaches];
        for shape in shapes {
            let mut deepest = 0;
            for depth in [30, 40, 50, 60, 5_000] {
                let src = format!(
                    "component A {{ n = 1 }} fiber f for A {{ {} }}",
                    shape(depth)
                );
                let (mut w, mut s) = (World::new(), Schedule::default());
                if let Ok(program) = compile(&src, &mut w) {
                    program.install(&mut s);
                    spawn(&mut w, &["A"]);
                    s.step(&mut w, 0.1);
                    deepest = depth;
                }
            }
            assert!((30..5_000).contains(&deepest), "{deepest}");
        }
    };
    let thread = std::thread::Builder::new().stack_size(1 << 20);
    thread.spawn(check).unwrap().join().unwrap();
}
