//! Keeps the description of the language true.

use engine_core::{Schedule, World};
use engine_script::{compile, runtime_errors, LANGUAGE};

/// The code blocks that start with a line like "```aegine".
fn examples() -> Vec<&'static str> {
    let blocks = LANGUAGE.split("```aegine\n").skip(1);
    blocks.map(|b| b.split("```").next().unwrap()).collect()
}

#[test]
fn every_example_runs() {
    assert_eq!(examples().len(), 4);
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
    assert!(mistakes.lines().count() >= 5);
    for line in mistakes.lines() {
        let (code, _) = line.split_once("//").unwrap();
        let src = format!(
            "component Health {{ value = 100 }} component Speed {{ value = 1.0 }}
            rule r for Health, Speed {{ {code} }}"
        );
        assert!(compile(&src, &mut World::new()).is_err(), "{code}");
    }
}
