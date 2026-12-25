//! Keeps the description of the language true.

use engine_core::{Schedule, Value, World};
use engine_script::{compile, runtime_errors, LANGUAGE};

/// The code blocks that start with a line like "```aegine".
fn examples() -> Vec<&'static str> {
    let blocks = LANGUAGE.split("```aegine\n").skip(1);
    blocks.map(|b| b.split("```").next().unwrap()).collect()
}

#[test]
fn every_example_runs() {
    assert_eq!(examples().len(), 5);
    for src in examples() {
        let mut w = World::new();
        let program = compile(src, &mut w).unwrap_or_else(|e| panic!("{src}\n{e:?}"));
        let mut s = Schedule::default();
        program.install(&mut s);
        for _ in 0..3 {
            let e = w.spawn();
            let all: Vec<_> = w.registry.schemas().map(|s| s.name.clone()).collect();
            for name in all {
                let id = w.registry.id(&name).unwrap();
                w.add(e, id).unwrap();
            }
        }
        for _ in 0..200 {
            s.step(&mut w, 1.0 / 60.0);
        }
        assert!(runtime_errors(&w).is_empty(), "{:?}", runtime_errors(&w));
    }
}

#[test]
fn mistakes_it_warns_about_are_errors() {
    let mistakes = LANGUAGE.split("```wrong\n").nth(1).unwrap();
    let mistakes = mistakes.split("```").next().unwrap().trim();
    let errors = [
        "expected '.', found '-='",
        "expected Float, found Int; write 2.0",
        "expected Float, found Int; use float(...)",
        "expected '.', found '='",
        "expected Bool, found Int",
        "'wait' is only available in fibers",
        "comparisons cannot be chained; use 'and'",
    ];
    assert_eq!(mistakes.lines().count(), errors.len());
    for (line, want) in mistakes.lines().zip(errors) {
        let (code, _) = line.split_once("//").unwrap();
        let src = format!(
            "component Health {{ value = 100 }} component Speed {{ value = 1.0 }}
            rule r for Health, Speed {{ {code} }}"
        );
        let found = compile(&src, &mut World::new()).err().unwrap();
        assert_eq!(
            (found.len(), found[0].message.as_str()),
            (1, want),
            "{code}"
        );
    }
}

/// Runs a script for `frames` with one entity that has the components `with`.
/// Returns the field `N.n` of that entity, and how many entities there are.
fn run(src: &str, with: &[&str], frames: usize) -> (Value, usize) {
    let mut w = World::new();
    let mut s = Schedule::default();
    compile(src, &mut w)
        .unwrap_or_else(|e| panic!("{src}\n{e:?}"))
        .install(&mut s);
    let e = w.spawn();
    for name in with {
        let c = w.registry.id(name).unwrap();
        w.add(e, c).unwrap();
    }
    for _ in 0..frames {
        s.step(&mut w, 1.0 / 60.0);
    }
    let n = w.registry.id("N").unwrap();
    let n = w.get_field(e, n, "n").unwrap_or(Value::Int(-1));
    (n, w.entity_count())
}

#[test]
fn what_it_says_about_time_and_errors_is_true() {
    let n = "component N { n = 0, zero = 0 } component A {} event e {}";
    for (src, with, frames, want) in [
        // `wait 1.0` in frame 1 goes on in frame 61.
        ("fiber f for N { wait 1.0 N.n = 1 }", "N", 60, (0, 1)),
        ("fiber f for N { wait 1.0 N.n = 1 }", "N", 61, (1, 1)),
        // Every wait takes at least one frame.
        (
            "fiber f for N { while true { N.n += 1 wait 0.0 } }",
            "N",
            5,
            (5, 1),
        ),
        (
            "fiber f for N { while true { N.n += 1 wait -1.0 } }",
            "N",
            5,
            (5, 1),
        ),
        (
            "fiber f for N { while true { N.n += 1 wait until true } }",
            "N",
            5,
            (5, 1),
        ),
        // An error ends a fiber, but a rule runs again. Earlier changes stay.
        (
            "fiber f for N { N.n += 1 N.n = 1 / N.zero }",
            "N",
            5,
            (1, 1),
        ),
        ("rule f for N { N.n += 1 N.n = 1 / N.zero }", "N", 5, (5, 1)),
        // An entity that never matched at a turn of the rule does not end.
        (
            "rule r for A { despawn } on end for A { spawn { A } }",
            "N A",
            1,
            (-1, 0),
        ),
        (
            "on end for A { spawn { N } } rule r for A { despawn }",
            "N A",
            2,
            (-1, 1),
        ),
        (
            "rule r for N { emit e to none } on e for N { N.n += 1 }",
            "N",
            3,
            (0, 1),
        ),
        (
            "rule r for N { emit e emit e } on e for N { N.n += 1 }",
            "N",
            2,
            (2, 1),
        ),
        (
            "rule r for N { broadcast e } on e for N { N.n += 1 }",
            "N",
            2,
            (1, 1),
        ),
        ("rule r for N { each o for N { N.n += 1 } }", "N", 1, (1, 1)),
        ("rule r for N { despawn N.n += 1 }", "N", 0, (0, 1)),
    ] {
        let with: Vec<&str> = with.split(' ').collect();
        let found = run(&format!("{n} {src}"), &with, frames);
        assert_eq!(found, (Value::Int(want.0), want.1), "{src}");
    }
}

#[test]
fn what_it_says_is_missing_is_missing() {
    let names = "component N { n = 0 } component A {} event e {}";
    for src in [
        "component B",
        "component B { n = 1 + 1 }",
        "rule r { }",
        "rule r for N { let a = 1; }",
        "rule r for N { let a = 1e3 }",
        "rule r for N { let a = .5 }",
        "rule r for N { N.n %= 2 }",
        "rule r for N { return }",
        "fiber f for N { while true { break } }",
        "rule r for N { each o for N { let a = has o.A } }",
        "rule r for N { nearest o for N { } }",
        "rule r for N { let a = 1 if true { let a = 2 } }",
        "rule r for N { } rule r for N { }",
        "/* text */",
    ] {
        assert!(
            compile(&format!("{names} {src}"), &mut World::new()).is_err(),
            "{src}"
        );
    }
    let valid =
        "rule r for N { let a = -(N.n + 1) } fiber r2 for N { } on e for N { } on e for N { }";
    compile(&format!("{names} {valid}"), &mut World::new())
        .ok()
        .unwrap();
}

#[test]
fn square_roots() {
    let n = "component N { n = 0, x = 9.0 }";
    for (condition, want) in [
        ("sqrt(N.x) == 3.0", 1),
        ("sqrt(N.x * 4.0 + 13.0) == 7.0", 1),
        ("-sqrt(N.x) * 2.0 == -6.0", 1),
        ("sqrt(-1.0) == sqrt(-1.0)", 0),
        ("sqrt(0.0) == 0.0", 1),
    ] {
        let src = format!("{n} rule r for N {{ if {condition} {{ N.n = 1 }} }}");
        assert_eq!(run(&src, &["N"], 1).0, Value::Int(want), "{condition}");
    }
    for (src, want) in [
        (
            "rule r for N { N.x = sqrt(9) }",
            "expected Float, found Int; write 9.0",
        ),
        (
            "rule r for N { N.x = sqrt(N.n) }",
            "expected Float, found Int; use float(...)",
        ),
        (
            "rule r for N { N.n = sqrt(N.x) }",
            "expected Int, found Float; use int(...)",
        ),
        ("component sqrt {}", "'sqrt' is a reserved word"),
        (
            "rule r for N { N.x = sqrt 9.0 }",
            "expected '(', found '9.0'",
        ),
    ] {
        let errors = compile(&format!("{n} {src}"), &mut World::new())
            .err()
            .unwrap();
        assert_eq!(errors[0].message, want, "{src}");
    }
}
