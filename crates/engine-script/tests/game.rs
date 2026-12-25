mod common;

use common::{id, load, spawn};
use engine_core::{Event, Schedule, Value, World};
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
    const WORDS: [&str; 57] = [
        "component", "event", "rule", "on", "for", "without", "let", "if", "else", "emit",
        "broadcast", "add", "remove", "despawn", "has", "dt", "int", "float", "and", "or",
        "not", "true", "false", "A", "B", "e", "n", "x", "a", "0", "1", "9223372036854775807",
        "0.5", "\"s\"", "{", "}", "(", ")", ",", ".", "=", "+=", "-=", "*=", "/=", "==", "!=",
        "<", "<=", ">", ">=", "+", "-", "*", "/", "%", "//\n",
    ];
    // Whole statements make it likely that some scripts get past the checker.
    const STATEMENTS: [&str; 10] = [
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
                    "component A {{ n = 1, x = 1.0 }} component B {{}} event e {{ n = 0 }}
                     rule r for A {{ {a} {b} }}"
                )
            }
            _ => {
                let (a, b) = (soup(&STATEMENTS, 6), soup(&STATEMENTS, 3));
                format!(
                    "component A {{ n = 1, x = 1.0 }} component B {{}} event e {{ n = 0 }}
                     rule r for A {{ {a} }} on e for A without B {{ {b} A.n = event.n }}"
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
        for name in ["A", "B"] {
            if let Some(c) = w.registry.id(name) {
                w.add(e, c).unwrap();
            }
        }
        for _ in 0..2 {
            s.step(&mut w, 0.1);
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
        let shapes: [&dyn Fn(usize) -> String; 4] = [&parens, &mixed, &casts, &blocks];
        for shape in shapes {
            let mut deepest = 0;
            for depth in [30, 40, 50, 60, 5_000] {
                let src = format!(
                    "component A {{ n = 1 }} rule r for A {{ {} }}",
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
