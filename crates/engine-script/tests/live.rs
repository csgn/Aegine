mod common;

use common::{id, spawn};
use engine_core::{Entity, Event, Schedule, Value, World};
use engine_script::{
    check_script, compile, event_schemas, load, runtime_errors, script_name, script_names,
    script_text, waiting_scripts, FileError, RuntimeErrorKind, ScriptFile,
};

const DT: f64 = 0.1;

struct Game {
    w: World,
    s: Schedule,
}

impl Game {
    fn new(scripts: &[(&str, &str)]) -> Game {
        let (w, s) = (World::new(), Schedule::default());
        let mut game = Game { w, s };
        for (name, src) in scripts {
            assert_eq!(game.load(name, src), [""; 0]);
        }
        game
    }

    /// Loads a script and returns the errors.
    fn load(&mut self, name: &str, src: &str) -> Vec<String> {
        let errors = load(name, src, &mut self.w, &mut self.s).err();
        let errors = errors.unwrap_or_default();
        errors.iter().map(ToString::to_string).collect()
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.s.step(&mut self.w, DT);
        }
    }

    fn get(&self, e: Entity, field: &str) -> Value {
        let (component, field) = field.split_once('.').unwrap();
        self.w.get_field(e, id(&self.w, component), field).unwrap()
    }

    fn names(&self) -> Vec<&str> {
        self.s.names().collect()
    }
}

#[test]
fn an_edited_rule_runs_from_the_next_frame() {
    let mut g = Game::new(&[("a", "component A { n = 0 } rule r for A { A.n += 1 }")]);
    let e = spawn(&mut g.w, &["A"]);
    g.steps(2);
    let edited = "component A { n = 0 } rule r for A { A.n += 10 }";
    assert_eq!(g.load("a", edited), [""; 0]);
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(12));
}

#[test]
fn a_script_with_errors_leaves_the_old_one_running() {
    let mut g = Game::new(&[(
        "a.script",
        "component A { n = 0 } rule r for A { A.n += 1 }",
    )]);
    let e = spawn(&mut g.w, &["A"]);
    for (src, want) in [
        (
            "component A { n = 0 ",
            "a.script:1:21: expected '}', found end of file",
        ),
        (
            "component A { m = 0 } rule r for A { A.n += 1 }",
            "a.script:1:40: component 'A' has no field 'n'",
        ),
    ] {
        assert_eq!(g.load("a.script", src), [want]);
    }
    g.steps(3);
    assert_eq!(g.get(e, "A.n"), Value::Int(3));
}

#[test]
fn entities_follow_an_edited_component() {
    let mut g = Game::new(&[("a", "component A { speed = 1, hp = 5 }")]);
    let (a, b) = (spawn(&mut g.w, &["A"]), spawn(&mut g.w, &["A"]));
    let component = id(&g.w, "A");
    g.w.set_field(b, component, "hp", Value::Int(3)).unwrap();
    let src = "component A { shield = 9, hp = 6, speed = 2 } rule r for A { A.shield += A.speed }";
    assert_eq!(g.load("a", src), [""; 0]);
    assert_eq!(id(&g.w, "A"), component);
    g.steps(1);
    let values = |e| ["A.shield", "A.hp", "A.speed"].map(|f| g.get(e, f));
    assert_eq!(values(a), [11, 6, 2].map(Value::Int));
    assert_eq!(values(b), [11, 3, 2].map(Value::Int));
}

#[test]
fn a_removed_component_keeps_its_values_until_it_returns() {
    let mut g = Game::new(&[("a", "component A { n = 0 } rule r for A { A.n += 1 }")]);
    let e = spawn(&mut g.w, &["A"]);
    g.steps(2);
    assert_eq!(g.load("a", ""), [""; 0]);
    g.steps(2);
    let unknown = "a:1:12: unknown component 'A'";
    assert_eq!(g.load("a", "rule r for A { }"), [unknown]);
    let src = "component A { n = 0 } rule r for A { A.n += 1 }";
    assert_eq!(g.load("a", src), [""; 0]);
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(3));
}

#[test]
fn only_edited_fibers_start_again() {
    let src = |comment, step| {
        format!(
            "{comment} component A {{ x = 0, y = 0 }} component B {{ n = 1 }}
             fiber same for A, B {{ let start = 10 wait 0.35 A.x = start + B.n }}
             fiber edited for A {{ A.y += {step} wait 100.0 }}"
        )
    };
    let mut g = Game::new(&[("a", &src("", 1))]);
    let e = spawn(&mut g.w, &["A", "B"]);
    g.steps(3);
    assert_eq!(g.load("a", &src("// moved down\n\n", 5)), [""; 0]);
    g.steps(2);
    assert_eq!(g.get(e, "A.x"), Value::Int(11));
    assert_eq!(g.get(e, "A.y"), Value::Int(6));
    assert!(runtime_errors(&g.w).is_empty());
}

#[test]
fn fibers_start_again_if_a_field_they_use_changes_its_type() {
    let src = |n| {
        format!(
            "component A {{ n = {n} }} component Done {{}}
             fiber f for A {{ let old = A.n wait 0.25 if old == A.n {{ add Done }} }}"
        )
    };
    let mut g = Game::new(&[("a", &src("1"))]);
    let e = spawn(&mut g.w, &["A"]);
    g.steps(2);
    assert_eq!(g.load("a", &src("1.0")), [""; 0]);
    g.steps(5);
    assert!(runtime_errors(&g.w).is_empty());
    assert!(g.w.has(e, id(&g.w, "Done")));
}

#[test]
fn fibers_go_on_with_an_edited_function() {
    let src = |result| {
        format!(
            "component A {{ n = 0, starts = 0 }}
             function plus(n: Int) {{ return n + 0 }}
             function f(n: Int) {{ return {result} }}
             fiber r for A {{ A.starts += 1 let old = f(1) wait 0.25 A.n = old * 100 + f(1) }}"
        )
    };
    let mut g = Game::new(&[("a", &src("n"))]);
    let e = spawn(&mut g.w, &["A"]);
    g.steps(2);
    assert_eq!(g.load("a", &src("plus(n) + 6")), [""; 0]);
    g.steps(2);
    assert_eq!(g.get(e, "A.starts"), Value::Int(1));
    assert_eq!(g.get(e, "A.n"), Value::Int(107));
}

#[test]
fn fibers_start_again_if_a_function_changes_its_type() {
    // "f" gets its type from "g".
    let src = |n| {
        format!(
            "component A {{ x = 0 }} component Done {{}}
             function g() {{ return {n} }} function f() {{ return g() }}
             fiber r for A {{ let old = f() wait 0.25 if old == f() {{ add Done }} }}
             fiber other for A {{ A.x += 1 wait 100.0 }}"
        )
    };
    let mut g = Game::new(&[("a", &src("1"))]);
    let e = spawn(&mut g.w, &["A"]);
    g.steps(2);
    assert_eq!(g.load("a", &src("1.0")), [""; 0]);
    g.steps(5);
    assert!(
        runtime_errors(&g.w).is_empty(),
        "{:?}",
        runtime_errors(&g.w)
    );
    assert!(g.w.has(e, id(&g.w, "Done")));
    assert_eq!(g.get(e, "A.x"), Value::Int(1));
}

#[test]
fn functions_belong_to_their_script() {
    let a = "component A { n = 0, m = 0 } function f() { return 1 } rule a for A { A.n = f() }";
    let b = "function f() { return 2 } rule b for A { A.m = f() }";
    let mut g = Game::new(&[("a", a), ("b", b)]);
    let e = spawn(&mut g.w, &["A"]);
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(1));
    assert_eq!(g.get(e, "A.m"), Value::Int(2));
    let unknown = "b:1:22: unknown function 'f'";
    assert_eq!(g.load("b", "rule b for A { A.m = f() }"), [unknown]);
    g.w.set_field(e, id(&g.w, "A"), "m", Value::Int(0)).unwrap();
    g.steps(1);
    assert_eq!(g.get(e, "A.m"), Value::Int(2));
}

#[test]
fn scripts_keep_their_place_in_the_order() {
    let mut g = Game::new(&[
        ("a", "component A {} rule a for A {}"),
        ("b", "rule b for A {}"),
    ]);
    assert_eq!(g.names(), ["a", "b"]);
    let src = "component A {} rule a2 for A {} rule a3 for A {}";
    assert_eq!(g.load("a", src), [""; 0]);
    assert_eq!(g.names(), ["a2", "a3", "b"]);
}

#[test]
fn a_change_across_two_scripts_waits_for_both() {
    let b = |field| format!("rule b for A {{ A.{field} += 1 }}");
    let mut g = Game::new(&[("a", "component A { n = 0 }"), ("b", &b("n"))]);
    let e = spawn(&mut g.w, &["A"]);
    let renamed = "component A { count = 0 }";
    let want = "b:1:18: component 'A' has no field 'n'";
    assert_eq!(g.load("a", renamed), [want]);
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(1));
    assert_eq!(g.load("b", &b("count")), [""; 0]);
    g.steps(1);
    assert_eq!(g.get(e, "A.count"), Value::Int(1));
}

#[test]
fn a_broken_script_does_not_block_the_others() {
    let b = |n| format!("rule b for A {{ A.n += {n} }}");
    let mut g = Game::new(&[("a", "component A { n = 0 }"), ("b", &b(1))]);
    let e = spawn(&mut g.w, &["A"]);
    assert_eq!(g.load("a", "component").len(), 1);
    assert_eq!(g.load("b", &b(5)), [""; 0]);
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(5));
}

#[test]
fn a_new_script_waits_for_what_it_needs() {
    let mut g = Game::new(&[]);
    let src = "component A { n = 0 } rule a for A { A.n += 1 }";
    assert_eq!(g.load("a", "component A { n = 0 ").len(), 1);
    let unknown = "b:1:12: unknown component 'A'";
    assert_eq!(g.load("b", "rule b for A { A.n *= 2 }"), [unknown]);
    // It does not hold others back.
    assert_eq!(g.load("c", "component C {} rule c for C { }"), [""; 0]);
    assert_eq!(g.names(), ["c"]);
    assert_eq!(g.load("a", src), [""; 0]);
    // As if nothing had been wrong.
    assert_eq!(g.names(), ["a", "b", "c"]);
}

#[test]
fn code_can_move_to_a_new_script() {
    let src = "component A { n = 0 } rule r for A { A.n += 1 }";
    let mut g = Game::new(&[("a", src)]);
    let e = spawn(&mut g.w, &["A"]);
    assert_eq!(g.load("b", src).len(), 1);
    assert_eq!(g.load("a", ""), [""; 0]);
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(1));
}

#[test]
fn errors_describe_the_latest_versions() {
    let b = "rule b for A { A.n += 1 }";
    let mut g = Game::new(&[("a", "component A { n = 0 }"), ("b", b)]);
    let renamed = "component A { count = 0 }";
    assert_eq!(g.load("a", renamed).len(), 1);
    let want = "b:1:27: expected Int, found Float; use int(...)";
    assert_eq!(g.load("b", "rule b for A { A.count += 1.5 }"), [want]);
    // Not the error in the version of `b` that still runs.
    assert_eq!(g.load("a", renamed), [want]);
    // What `b` waits for may be wrong itself.
    assert_eq!(g.load("b", b), [""; 0]);
}

#[test]
fn a_change_across_scripts_ignores_a_broken_one() {
    let b = |field| format!("rule b for A {{ A.{field} += 1 }}");
    let mut g = Game::new(&[
        ("x", "component X {}"),
        ("a", "component A { n = 0 }"),
        ("b", &b("n")),
    ]);
    assert_eq!(g.load("x", "component").len(), 1);
    let want = "b:1:18: component 'A' has no field 'n'";
    assert_eq!(g.load("a", "component A { count = 0 }"), [want]);
    assert_eq!(g.load("b", &b("count")), [""; 0]);
}

/// `e` uses a field that a waiting edit to `c` removes.
fn with_a_waiting_edit(others: &[(&str, &str)]) -> Game {
    let mut g = Game::new(&[
        ("c", "component C { n = 0 }"),
        ("e", "rule e for C { C.n += 1 }"),
    ]);
    for (name, src) in others {
        assert_eq!(g.load(name, src), [""; 0]);
    }
    let want = "e:1:18: component 'C' has no field 'n'";
    assert_eq!(g.load("c", "component C { count = 0 }"), [want]);
    g
}

#[test]
fn an_edit_that_waits_does_not_block_a_new_script() {
    let mut g = with_a_waiting_edit(&[("x", "")]);
    assert_eq!(g.load("d", "rule d for X {}").len(), 2);
    assert_eq!(g.load("x", "component X {}"), [""; 0]);
    assert_eq!(g.names(), ["e", "d"]);
}

#[test]
fn an_edit_that_waits_does_not_block_a_change_across_scripts() {
    let b = |field| format!("rule b for A {{ A.{field} += 1 }}");
    let mut g = with_a_waiting_edit(&[("a", "component A { n = 0 }"), ("b", &b("n"))]);
    assert_eq!(g.load("a", "component A { count = 0 }").len(), 2);
    assert_eq!(g.load("b", &b("count")), [""; 0]);
    let e = spawn(&mut g.w, &["A", "C"]);
    g.steps(1);
    assert_eq!(g.get(e, "A.count"), Value::Int(1));
    assert_eq!(g.get(e, "C.n"), Value::Int(1));
    // The first edit still waits.
    assert_eq!(g.load("e", "rule e for C { C.count += 1 }"), [""; 0]);
    g.steps(1);
    assert_eq!(g.get(e, "C.count"), Value::Int(1));
}

#[test]
fn a_broken_edit_does_not_block_what_only_fails_because_of_it() {
    let mut g = Game::new(&[("a", ""), ("b", "component X {}"), ("c", "rule c for X {}")]);
    assert!(!g.load("a", "component X {} rule a for Y {}").is_empty());
    // `X` moves from `b` to `c`, but the broken `a` declares it too.
    assert!(!g.load("c", "component X {} rule c2 for X {}").is_empty());
    assert_eq!(g.load("b", ""), [""; 0]);
    assert_eq!(g.names(), ["c2"]);
}

#[test]
fn several_edits_that_wait_leave_out_only_the_causes() {
    let mut g = Game::new(&[
        ("c1", "component C1 { n = 0 }"),
        ("c2", "component C2 { n = 0 }"),
        ("x", ""),
        ("e", "rule e for C1, C2 { C1.n += C2.n }"),
    ]);
    assert_eq!(g.load("c1", "component C1 { m = 0 }").len(), 1);
    assert_eq!(g.load("c2", "component C2 { m = 0 }").len(), 2);
    assert_eq!(g.load("d", "rule d for X {}").len(), 3);
    assert_eq!(g.load("x", "component X {}"), [""; 0]);
    assert_eq!(g.names(), ["e", "d"]);
}

#[test]
fn edits_that_break_a_script_together_do_not_block_others() {
    let mut g = Game::new(&[
        ("a1", "component X { v = 1 }"),
        ("a2", "component Z { v = 1 }"),
        ("h1", "component H { v = 1 }"),
        ("h2", "rule h for H { H.v += 1 }"),
        ("c", "rule c for X, Z { X.v += Z.v }"),
    ]);
    for (name, src) in [
        ("a1", "component X2 {}"),
        ("a2", "component Z2 {}"),
        ("h1", "component H { k = 1 }"),
    ] {
        assert!(!g.load(name, src).is_empty());
    }
    assert_eq!(g.load("h2", "rule h2 for H { H.k += 1 }"), [""; 0]);
    assert_eq!(g.names(), ["h2", "c"]);
}

#[test]
fn many_edits_that_wait_do_not_make_loading_slow() {
    const N: usize = 60;
    let scripts: Vec<_> = (0..N)
        .map(|i| format!("component C{i} {{ n = 0 }}"))
        .collect();
    let names: Vec<_> = (0..N).map(|i| format!("s{i}")).collect();
    let rules = (0..N).map(|i| format!("rule r{i} for C{i} {{ C{i}.n += 1 }} "));
    let mut g = Game::new(&[]);
    for (name, src) in names.iter().zip(&scripts) {
        assert_eq!(g.load(name, src), [""; 0]);
    }
    assert_eq!(g.load("user", &rules.collect::<String>()), [""; 0]);
    let start = std::time::Instant::now();
    for (name, src) in names.iter().zip(&scripts) {
        assert!(!g.load(name, &src.replace("n =", "m =")).is_empty());
    }
    assert_eq!(g.load("other", "component Other {}"), [""; 0]);
    let time = start.elapsed();
    assert!(time.as_secs() < 5, "{time:?}");
}

#[test]
fn failed_fibers_start_again() {
    let src = |n| {
        format!(
            "component A {{ n = {n}, out = 0 }}
             fiber f for A {{ while true {{ A.out += 10 / A.n wait 0.1 }} }}"
        )
    };
    let mut g = Game::new(&[("a", &src(0))]);
    let e = spawn(&mut g.w, &["A"]);
    g.steps(3);
    assert_eq!(runtime_errors(&g.w).len(), 1);
    assert_eq!(g.load("a", &src(5)), [""; 0]);
    g.steps(3);
    assert_eq!(g.get(e, "A.out"), Value::Int(6));
    assert!(runtime_errors(&g.w).is_empty());
}

#[test]
fn events_that_lost_their_declaration_are_dropped() {
    let src = |fields| {
        format!(
            "component A {{ n = 0 }} event e {{ {fields} }}
             on e for A {{ A.n = event.b * 10 + event.a }}"
        )
    };
    let mut g = Game::new(&[("a", &src("a = 1, b = 1"))]);
    let e = spawn(&mut g.w, &["A"]);
    for name in ["e", "unknown to scripts"] {
        g.w.emit(Event {
            name: name.into(),
            args: vec![Value::Int(3), Value::Int(4)],
            source: None,
        });
    }
    assert_eq!(g.load("a", "component A { n = 0 }"), [""; 0]);
    assert_eq!(g.load("a", &src("b = 1, a = 1")), [""; 0]);
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(0));
    assert_eq!(g.w.events("unknown to scripts").len(), 1);
}

#[test]
fn an_edited_component_is_searched_by_the_right_field() {
    let src = |fields| format!("component P {{ {fields} }}");
    let find = "component A { near = none }
                rule r for A, P { nearest e for P by P.x { A.near = e } }";
    let mut g = Game::new(&[("p", &src("x = 0.0, y = 0.0")), ("find", find)]);
    let a = spawn(&mut g.w, &["A", "P"]);
    let p = id(&g.w, "P");
    let [by_x, _by_y] = [(1.0, 9.0), (9.0, 1.0)].map(|(x, y)| {
        let e = spawn(&mut g.w, &["P"]);
        g.w.set_field(e, p, "x", Value::Float(x)).unwrap();
        g.w.set_field(e, p, "y", Value::Float(y)).unwrap();
        e
    });
    for fields in ["y = 0.0, x = 0.0", "z = 0.0, y = 0.0, x = 0.0"] {
        assert_eq!(g.load("p", &src(fields)), [""; 0]);
        g.steps(1);
        assert_eq!(g.get(a, "A.near"), Value::Entity(Some(by_x)));
    }
}

#[test]
fn scripts_and_groups_of_the_host_can_share_a_name() {
    let mut g = Game::new(&[]);
    let host: (String, engine_core::System) = ("host".into(), Box::new(|_, _, _| {}));
    g.s.set_group("physics", vec![host]);
    assert_eq!(g.load("physics", "component A {} rule a for A {}"), [""; 0]);
    assert_eq!(g.names(), ["host", "a"]);
}

#[test]
fn an_edited_end_rule_handles_what_waits() {
    let src = |fields, value| {
        format!(
            "component Mark {{ n = 0 }} component A {{ {fields} }}
             on end for A {{ spawn {{ Mark {{ n = {value} }} }} }}"
        )
    };
    let old = src("a = 1, b = 2", "0");
    // The filter decides whether it is still the same rule.
    let other = src("b = 2, a = 1", "0").replace("for A", "for A without Mark");
    for (new, want) in [(src("b = 2, a = 1", "A.a * 10 + A.b"), 1), (other, 0)] {
        let mut g = Game::new(&[("a", &old)]);
        let e = spawn(&mut g.w, &["A"]);
        g.steps(1);
        let a = id(&g.w, "A");
        g.w.set_field(e, a, "a", Value::Int(4)).unwrap();
        g.w.despawn(e).unwrap();
        assert_eq!(g.load("a", &new), [""; 0]);
        g.steps(1);
        let marks = g.w.query(&[id(&g.w, "Mark")], &[]);
        assert_eq!(marks.len(), want);
        if let Some(&mark) = marks.first() {
            assert_eq!(g.get(mark, "Mark.n"), Value::Int(42));
        }
    }
}

#[test]
fn reloading_does_not_collect_watches() {
    let src = |i, field| {
        format!(
            "component A {{ n = {field} }} component B{i} {{}}
             on end for A {{ A.n = A.n }} on end for A {{ }} on end for B{i} {{ }}
             fiber f for A {{ let old = A.n wait 1.0 }} fiber g for B{i} {{ wait {i}.0 }}"
        )
    };
    let mut g = Game::new(&[("a", &src(0, "0"))]);
    spawn(&mut g.w, &["A"]);
    g.steps(1);
    let watches = g.w.watch_count();
    for i in 1..200 {
        let field = if i % 2 == 0 { "0" } else { "0.0" };
        assert_eq!(g.load("a", &src(i, field)), [""; 0]);
        g.steps(1);
        assert_eq!(g.w.watch_count(), watches);
    }
    assert_eq!(g.load("a", ""), [""; 0]);
    assert_eq!(g.w.watch_count(), 0);
}

#[test]
fn waiting_events_fit_the_edited_declaration() {
    let src = |fields| {
        format!(
            "component A {{ n = 0 }} event e {{ {fields} }}
             on e for A {{ A.n = event.b * 10 + event.a }}"
        )
    };
    let mut g = Game::new(&[("a", &src("a = 1, b = 1"))]);
    let e = spawn(&mut g.w, &["A"]);
    g.w.emit(Event {
        name: "e".into(),
        args: vec![Value::Int(3), Value::Int(4)],
        source: None,
    });
    assert_eq!(g.load("a", &src("new = 0, b = 1, a = 1")), [""; 0]);
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(43));
    assert!(runtime_errors(&g.w).is_empty());
}

#[test]
fn compiled_scripts_are_protected() {
    let mut g = Game::new(&[(
        "a",
        "component A { n = 0 } component Free { n = 0 } event e { a = 1 }",
    )]);
    let fixed = "rule fixed for A { A.n += 1 } on e for A { }";
    assert!(compile("event e { a = 1 }", &mut g.w).is_ok());
    assert!(compile("event e { a = 1.0 }", &mut g.w).is_err());
    let fixed = compile(&format!("event e {{ a = 1 }} {fixed}"), &mut g.w);
    fixed.unwrap().install(&mut g.s);
    let src = "component A { x = 0, n = 0 } component Free { x = 1 } event e { b = 1 }";
    assert_eq!(
        g.load("a", src),
        [
            "a:1:11: 'A' is used by a script that cannot be reloaded, so its fields must stay the same",
            "a:1:61: event 'e' is declared differently by an earlier script",
        ]
    );
    let src = "component A { n = 5 } component Free { x = 1 } event e { a = 2 }";
    assert_eq!(g.load("a", src), [""; 0]);
    let e = spawn(&mut g.w, &["A"]);
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(6));
}

#[test]
fn runtime_errors_of_the_old_version_are_dropped() {
    let src = |n| format!("component A {{ n = 0 }} rule r for A {{ A.n = 1 / {n} }}");
    let b = "rule b for A { A.n = 1 / 0 }";
    let mut g = Game::new(&[("a", &src(0)), ("b", b)]);
    spawn(&mut g.w, &["A"]);
    g.steps(1);
    assert_eq!(runtime_errors(&g.w).len(), 2);
    assert_eq!(g.load("a", &src(1)), [""; 0]);
    // Those of `b` too, because an edit to `a` can fix them.
    assert!(runtime_errors(&g.w).is_empty());
    g.steps(1);
    let errors: Vec<_> = runtime_errors(&g.w)
        .iter()
        .map(|e| (e.script, e.count))
        .collect();
    assert_eq!(errors, [(1, 1)]);
    assert_eq!(
        runtime_errors(&g.w)[0].kind,
        RuntimeErrorKind::DivisionByZero
    );
}

#[test]
fn files_are_loaded_again_when_they_change() {
    let name = format!("aegine-live-{}.script", std::process::id());
    let path = std::env::temp_dir().join(name);
    let write = |n: &str| {
        let src = format!("component A {{ n = 0 }} rule r for A {{ A.n += {n} }}");
        std::fs::write(&path, src).unwrap();
    };
    let mut g = Game::new(&[]);
    let mut file = ScriptFile::new(&path);
    assert!(matches!(
        file.poll(&mut g.w, &mut g.s),
        Err(FileError::Io(_))
    ));
    write("1");
    assert!(file.poll(&mut g.w, &mut g.s).unwrap());
    let e = spawn(&mut g.w, &["A"]);
    assert!(!file.poll(&mut g.w, &mut g.s).unwrap());
    write("100");
    // The editor may still be writing, so the file must stay the same for one
    // more poll.
    assert!(!file.poll(&mut g.w, &mut g.s).unwrap());
    assert!(file.poll(&mut g.w, &mut g.s).unwrap());
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(100));
    write("'broken'");
    assert!(!file.poll(&mut g.w, &mut g.s).unwrap());
    let error = file.poll(&mut g.w, &mut g.s).unwrap_err().to_string();
    assert!(error.starts_with(path.to_str().unwrap()), "{error}");
    // Reported once.
    assert!(!file.poll(&mut g.w, &mut g.s).unwrap());
    // Not UTF-8.
    std::fs::write(&path, [0xff]).unwrap();
    assert!(!file.poll(&mut g.w, &mut g.s).unwrap());
    assert!(matches!(
        file.poll(&mut g.w, &mut g.s),
        Err(FileError::Io(_))
    ));
    assert!(!file.poll(&mut g.w, &mut g.s).unwrap());
    // Many editors empty a file before they write it.
    std::fs::write(&path, "").unwrap();
    for _ in 0..5 {
        assert!(!file.poll(&mut g.w, &mut g.s).unwrap());
    }
    std::fs::remove_file(&path).unwrap();
    assert!(!file.poll(&mut g.w, &mut g.s).unwrap());
    g.steps(1);
    assert_eq!(g.get(e, "A.n"), Value::Int(200));
}

#[test]
fn event_schemas_lists_events_of_all_scripts() {
    let (mut w, mut s) = (World::new(), Schedule::default());
    assert!(event_schemas(&w).is_empty());
    let src = "event b { x = 1 }";
    compile(src, &mut w).unwrap().install(&mut s);
    load("s", "event a {} event b { x = 1 }", &mut w, &mut s).unwrap();
    let events = event_schemas(&w);
    let names: Vec<_> = events.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    let [x] = &events[1].fields[..] else { panic!() };
    assert_eq!((x.name.as_str(), &x.default), ("x", &Value::Int(1)));
}

#[test]
fn event_schemas_follow_an_edit() {
    let (mut w, mut s) = (World::new(), Schedule::default());
    let fields = |w: &World| -> Vec<String> {
        let events = event_schemas(w);
        events[0].fields.iter().map(|f| f.name.clone()).collect()
    };
    load("s", "event e { x = 1, y = 2 }", &mut w, &mut s).unwrap();
    assert_eq!(fields(&w), ["x", "y"]);
    load("s", "event e { y = 2 }", &mut w, &mut s).unwrap();
    assert_eq!(fields(&w), ["y"]);
    load("s", "event e { z = 2 } rule", &mut w, &mut s).unwrap_err();
    assert_eq!(fields(&w), ["y"]);
}

#[test]
fn scripts_have_names() {
    let (mut w, mut s) = (World::new(), Schedule::default());
    assert!(script_names(&w).is_empty());
    let first = compile("component A { x = 0 }", &mut w).unwrap();
    first.install(&mut s);
    load("one", "// Nothing yet.", &mut w, &mut s).unwrap();
    let src = "rule fail for A { A.x = 1 / A.x }";
    load("two", src, &mut w, &mut s).unwrap();
    assert_eq!(script_names(&w), ["one", "two"]);
    let names = [0, 1, 2, 3].map(|i| script_name(&w, i));
    assert_eq!(names, [None, Some("one"), Some("two"), None]);

    let e = w.spawn();
    w.add(e, w.registry.id("A").unwrap()).unwrap();
    s.step(&mut w, 0.1);
    let [error] = runtime_errors(&w) else {
        panic!()
    };
    assert_eq!(script_name(&w, error.script), Some("two"));
}

#[test]
fn only_scripts_that_run_are_listed() {
    let (mut w, mut s) = (World::new(), Schedule::default());
    load("a", "", &mut w, &mut s).unwrap();
    load("b", "rule r for C {}", &mut w, &mut s).unwrap_err();
    assert!(script_names(&w).is_empty());
    assert_eq!(waiting_scripts(&w), ["b"]);
    load("a", "component C {}", &mut w, &mut s).unwrap();
    assert_eq!(script_names(&w), ["a", "b"]);
    assert!(waiting_scripts(&w).is_empty());
    load("b", "rule", &mut w, &mut s).unwrap_err();
    assert_eq!(script_names(&w), ["a", "b"]);
    assert_eq!(waiting_scripts(&w), ["b"]);
    load("b", " ", &mut w, &mut s).unwrap();
    assert_eq!(script_names(&w), ["a"]);
}

#[test]
fn checking_a_script_changes_nothing() {
    let (mut w, mut s) = (World::new(), Schedule::default());
    load("a", "component A { x = 0 }", &mut w, &mut s).unwrap();
    load("b", "rule r for A { A.x += 1 }", &mut w, &mut s).unwrap();
    let e = w.spawn();
    let a = w.registry.id("A").unwrap();
    w.add(e, a).unwrap();
    let mut check = |name, src| {
        let found = check_script(name, src, &mut w);
        found.map_err(|e| e.iter().map(ToString::to_string).collect::<Vec<_>>())
    };
    // A new script comes last, and a known one stays where it is.
    assert_eq!(
        check("c", "rule c for A { despawn } component C {}"),
        Ok(())
    );
    let unknown = "c:1:12: unknown component 'B'".to_owned();
    assert_eq!(check("c", "rule c for B {}"), Err(vec![unknown]));
    assert_eq!(check("a", "component A { x = 0, y = 0 }"), Ok(()));
    let in_b = check("a", "component A { y = 0 }").unwrap_err();
    assert!(in_b[0].starts_with("b:1:18:"), "{in_b:?}");
    assert_eq!(check("b", "rule").unwrap_err().len(), 1);

    assert_eq!(script_names(&w), ["a", "b"]);
    assert!(waiting_scripts(&w).is_empty());
    assert!(w.registry.id("C").is_none());
    assert_eq!(s.names().collect::<Vec<_>>(), ["r"]);
    s.step(&mut w, 1.0);
    assert_eq!(w.get_field(e, a, "x"), Ok(Value::Int(1)));
    // The check did not take a place in the order.
    load("d", "component D {}", &mut w, &mut s).unwrap();
    load("c", "rule c for D {}", &mut w, &mut s).unwrap();
    assert_eq!(script_names(&w), ["a", "b", "d", "c"]);
}

#[test]
fn checking_keeps_scripts_that_wait() {
    let (mut w, mut s) = (World::new(), Schedule::default());
    load("a", "component A {}", &mut w, &mut s).unwrap();
    load("b", "rule r for B {}", &mut w, &mut s).unwrap_err();
    check_script("b", "", &mut w).unwrap();
    check_script("a", "component A {} component B {}", &mut w).unwrap();
    assert_eq!(waiting_scripts(&w), ["b"]);
    load("a", "component A {} component B {}", &mut w, &mut s).unwrap();
    assert_eq!(s.names().collect::<Vec<_>>(), ["r"]);
}

#[test]
fn the_text_of_scripts_can_be_read() {
    let (mut w, mut s) = (World::new(), Schedule::default());
    assert_eq!(script_text(&w, "a"), None);
    let old = "component A {} // first";
    load("a", old, &mut w, &mut s).unwrap();
    let text = script_text(&w, "a").unwrap();
    assert_eq!((text.running, text.latest), (Some(old), old));
    load("a", "rule", &mut w, &mut s).unwrap_err();
    let text = script_text(&w, "a").unwrap();
    assert_eq!((text.running, text.latest), (Some(old), "rule"));
    load("b", "event", &mut w, &mut s).unwrap_err();
    let text = script_text(&w, "b").unwrap();
    assert_eq!((text.running, text.latest), (None, "event"));
}

#[test]
fn only_the_first_errors_of_a_script_are_listed() {
    let (mut w, mut s) = (World::new(), Schedule::default());
    let src = "component A {} ".to_owned() + &"rule r for B {} ".repeat(5000);
    let errors = load("a", &src, &mut w, &mut s).unwrap_err();
    assert_eq!(errors.len(), 101);
    assert_eq!(errors[0].to_string(), "a:1:27: unknown component 'B'");
    // Each of them has an unknown component, and all but the first a duplicate name.
    assert_eq!(errors[100].diagnostic.message, "9899 more errors");
    load("b", "rule r for A {}", &mut w, &mut s).unwrap_err();
}

#[test]
fn a_file_with_a_problem_can_be_loaded_again() {
    let path = std::env::temp_dir().join(format!("aegine-again-{}", std::process::id()));
    std::fs::write(&path, "rule r for A {}").unwrap();
    let (mut w, mut s) = (World::new(), Schedule::default());
    let mut file = ScriptFile::new(&path);
    file.poll(&mut w, &mut s).unwrap_err();
    assert!(!file.poll(&mut w, &mut s).unwrap());
    file.load_again();
    file.poll(&mut w, &mut s).unwrap_err();
    // Even then, a file that was just emptied has to stay so.
    std::fs::write(&path, "component A {}").unwrap();
    file.poll(&mut w, &mut s).unwrap();
    assert!(file.poll(&mut w, &mut s).unwrap());
    std::fs::write(&path, "").unwrap();
    file.load_again();
    for _ in 0..3 {
        assert!(!file.poll(&mut w, &mut s).unwrap());
    }
    std::fs::remove_file(&path).unwrap();
    file.load_again();
    file.poll(&mut w, &mut s).unwrap_err();
}
