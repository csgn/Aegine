mod common;

use common::Client;
use engine_core::{EcsError, FieldDef, FieldType, Reflect, Schema, Value};
use engine_mcp::Access;
use engine_script::{MAX_ENTITIES, MAX_PENDING_EVENTS};
use serde_json::{json, Value as Json};

const GAME: &str = "
component Health { value = 100, armor = 0.5 }
component Name { text = \"\", known = false }
component Target { who = none }
component Dead {}
event hit { by = none, amount = 1 }

on hit for Health { Health.value -= event.amount }
";

fn game() -> Client {
    let mut c = Client::new(Access::Control);
    let script = json!({"name": "game", "source": GAME});
    assert_eq!(c.call("load_script", script), Ok(json!({"loaded": "game"})));
    c
}

fn spawn(c: &mut Client, components: Json) -> Json {
    let spawned = c.call("spawn", json!({ "components": components }));
    spawned.unwrap()["entity"].clone()
}

/// The components of a living entity.
fn components(c: &mut Client, entity: &Json) -> Json {
    let got = c.call("get", json!({"entities": [entity]})).unwrap();
    got["result"]["entities"][0]["components"].clone()
}

fn error(c: &mut Client, tool: &str, arguments: Json) -> String {
    let result = c.call(tool, arguments.clone());
    result.expect_err(&format!("{tool} {arguments}"))
}

#[test]
fn a_whole_session() {
    let mut c = game();
    let world = c.call("describe", json!({})).unwrap();
    assert_eq!(world["scripts"], json!(["game"]));
    assert_eq!(world["systems"], json!(["on hit"]));
    assert_eq!(world["entities"], 0);
    let health = json!({"name": "Health", "fields": [
        {"name": "value", "type": "int", "default": 100},
        {"name": "armor", "type": "float", "default": 0.5},
    ]});
    assert_eq!(world["components"][0], health);
    let hit = json!([{"name": "hit", "fields": [
        {"name": "by", "type": "entity", "default": null},
        {"name": "amount", "type": "int", "default": 1},
    ]}]);
    assert_eq!(world["events"], hit);

    let a = spawn(&mut c, json!({"Health": {"value": 50}, "Dead": {}}));
    let b = spawn(&mut c, json!({"Health": {}}));
    assert_eq!(a, json!({"id": 0, "gen": 0}));
    let hit = json!({"event": "hit", "fields": {"amount": 20, "by": b}, "to": a});
    assert_eq!(c.call("emit", hit), Ok(json!({"emitted": "hit"})));
    let stepped = c.call("step", json!({})).unwrap();
    assert_eq!(stepped["frames"], 1);
    assert_eq!(stepped["errors"], json!([]));
    let expected = json!({"Health": {"value": 30, "armor": 0.5}, "Dead": {}});
    assert_eq!(components(&mut c, &a), expected);
    assert_eq!(components(&mut c, &b)["Health"]["value"], 100);

    // Without a target, everyone gets it.
    c.call("emit", json!({"event": "hit"})).unwrap();
    c.call("step", json!({})).unwrap();
    assert_eq!(components(&mut c, &a)["Health"]["value"], 29);
    assert_eq!(components(&mut c, &b)["Health"]["value"], 99);

    let change = json!({"entity": b, "components": {"Health": {"armor": 1}, "Name": {}}});
    assert_eq!(c.call("set", change), Ok(json!({ "entity": b })));
    let name = json!({"text": "", "known": false});
    let expected = json!({"Health": {"value": 99, "armor": 1.0}, "Name": name});
    assert_eq!(components(&mut c, &b), expected);
    let remove = json!({"entity": b, "components": ["Name"]});
    assert_eq!(c.call("remove", remove), Ok(json!({ "entity": b })));
    assert!(components(&mut c, &b).get("Name").is_none());
    let gone = c.call("despawn", json!({ "entity": b }));
    assert_eq!(gone, Ok(json!({ "entity": b })));
    let got = c.call("get", json!({"entities": [b, a]})).unwrap();
    assert_eq!(got["dead"], json!([b]));
    assert_eq!(got["result"]["entities"].as_array().unwrap().len(), 1);
    let errors = c.call("errors", json!({}));
    assert_eq!(errors, Ok(json!({"runtime": [], "files": []})));
}

#[test]
fn query_pages_through_all_entities() {
    let mut c = game();
    for i in 0..120 {
        let tag = if i % 2 == 0 { "Dead" } else { "Name" };
        spawn(&mut c, json!({"Health": {}, tag: {}}));
    }
    let mut ids = |arguments: Json| {
        let page = c.call("query", arguments).unwrap();
        let entities = page["result"]["entities"].as_array().unwrap().clone();
        let ids: Vec<u64> = entities.iter().map(|e| e["id"].as_u64().unwrap()).collect();
        (page["total"].clone(), page["next"].clone(), ids)
    };
    let (total, next, first) = ids(json!({}));
    assert_eq!((total, next), (json!(120), json!(49)));
    assert_eq!(first, (0..50).collect::<Vec<_>>());
    let (_, next, second) = ids(json!({"after": 49}));
    assert_eq!((next, second), (json!(99), (50..100).collect()));
    let (total, next, third) = ids(json!({"after": 99}));
    assert_eq!((total, next), (json!(120), Json::Null));
    assert_eq!(third, (100..120).collect::<Vec<_>>());
    // A page that ends with the last entity says so.
    let (_, next, all) = ids(json!({"limit": 120}));
    assert_eq!((next, all.len()), (Json::Null, 120));

    let filter = json!({"with": ["Health", "Dead"], "limit": 2});
    assert_eq!(ids(filter), (json!(60), json!(2), vec![0, 2]));
    let filter = json!({"with": ["Health"], "without": ["Dead"], "limit": 2, "after": 1});
    assert_eq!(ids(filter), (json!(60), json!(5), vec![3, 5]));

    // It goes on after an entity that is gone.
    let last = json!({"entity": {"id": 49, "gen": 0}});
    c.call("despawn", last).unwrap();
    let page = c.call("query", json!({"after": 49, "limit": 1})).unwrap();
    assert_eq!(page["result"]["entities"][0]["id"], 50);
    for (arguments, name) in [
        (json!({"limit": 0}), "limit"),
        (json!({"limit": 1001}), "limit"),
        (json!({"after": -1}), "after"),
        (json!({"with": "Health"}), "with"),
        (json!({"with": [1]}), "with"),
    ] {
        let error = error(&mut c, "query", arguments);
        assert!(error.contains(name), "{error}");
    }
}

#[test]
fn long_answers_are_refused() {
    let mut c = game();
    let text = "x".repeat(200 * 1024);
    let long = |c: &mut Client| spawn(c, json!({"Name": { "text": text }}));
    let (a, b) = (long(&mut c), long(&mut c));
    assert_eq!(components(&mut c, &a)["Name"]["text"], json!(text));
    let error1 = error(&mut c, "query", json!({}));
    let error2 = error(&mut c, "get", json!({"entities": [a, b]}));
    for error in [error1, error2] {
        assert!(error.contains("fewer entities"), "{error}");
    }
    assert!(c.call("query", json!({"limit": 1})).is_ok());
}

#[test]
fn values_are_converted() {
    let mut c = game();
    let e = spawn(&mut c, json!({"Health": {}, "Name": {}, "Target": {}}));
    let dead = spawn(&mut c, json!({}));
    c.call("despawn", json!({ "entity": dead })).unwrap();
    let mut set = |field: &str, value: &Json| {
        let (component, field) = field.split_once('.').unwrap();
        let change = json!({"entity": e, "components": {component: {field: value}}});
        c.call("set", change)?;
        Ok(components(&mut c, &e)[component][field].clone())
    };
    let largest = 1i64 << 53;
    for (field, value, expected) in [
        ("Health.value", json!(3), json!(3)),
        ("Health.value", json!(3.0), json!(3)),
        ("Health.value", json!(-0.0), json!(0)),
        ("Health.value", json!(i64::MIN), json!(i64::MIN)),
        ("Health.value", json!(i64::MAX), json!(i64::MAX)),
        ("Health.value", json!(largest as f64), json!(largest)),
        ("Health.armor", json!(2), json!(2.0)),
        ("Health.armor", json!(-1e300), json!(-1e300)),
        ("Name.text", json!("a\n\"ü\""), json!("a\n\"ü\"")),
        ("Name.known", json!(true), json!(true)),
        ("Target.who", e.clone(), e.clone()),
        ("Target.who", Json::Null, Json::Null),
    ] {
        assert_eq!(set(field, &value), Ok(expected), "{field} = {value}");
    }
    for (field, value) in [
        ("Health.value", json!(3.5)),
        ("Health.value", json!(1e30)),
        ("Health.value", json!(9_223_372_036_854_775_808u64)),
        ("Health.value", json!("3")),
        ("Health.value", Json::Null),
        ("Health.armor", json!(true)),
        ("Name.text", json!(1)),
        ("Name.known", json!(1)),
        ("Name.known", json!("true")),
        ("Target.who", json!(0)),
        ("Target.who", json!({"id": 0})),
        ("Target.who", json!({"id": -1, "gen": 0})),
        ("Target.who", json!({"id": 1u64 << 32, "gen": 0})),
        ("Target.who", dead),
    ] {
        let error: String = set(field, &value).expect_err(field);
        assert!(error.contains(field), "{field} = {value}: {error}");
    }
}

/// A component written in Rust that takes no negative value.
#[derive(Default)]
struct Stubborn(i64);

impl Reflect for Stubborn {
    fn schema() -> Schema {
        let value = FieldDef {
            name: "value".into(),
            default: Value::Int(0),
        };
        Schema {
            name: "Stubborn".into(),
            fields: vec![value],
        }
    }

    fn get(&self, _: &str) -> Option<Value> {
        Some(Value::Int(self.0))
    }

    fn set(&mut self, _: &str, v: Value) -> Result<(), EcsError> {
        assert_eq!(v.ty(), FieldType::Int);
        match v {
            Value::Int(v) if v >= 0 => self.0 = v,
            _ => return Err(EcsError::TypeMismatch),
        }
        Ok(())
    }
}

#[test]
fn failed_calls_change_nothing() {
    let mut c = Client::new(Access::Control);
    // Registered last, so that it is also changed last.
    let script = json!({"name": "game", "source": GAME});
    c.call("load_script", script).unwrap();
    c.w.registry.register::<Stubborn>().unwrap();
    let e = spawn(&mut c, json!({"Health": {"value": 7}, "Stubborn": {}}));
    c.call("emit", json!({"event": "hit"})).unwrap();
    let before = c.w.dump();
    let hit = |fields: Json| json!({"event": "hit", "fields": fields});
    let set = |components: Json| json!({"entity": e, "components": components});
    let spawn = |components: Json| json!({ "components": components });
    let refused = json!({"Health": {"value": 1}, "Dead": {}, "Stubborn": {"value": -1}});
    for (tool, arguments) in [
        ("spawn", spawn(json!({"Health": {}, "Healt": {}}))),
        ("spawn", spawn(json!({"Health": {"value": 1, "valu": 1}}))),
        ("spawn", spawn(json!({"Health": 1}))),
        ("spawn", spawn(json!([]))),
        ("spawn", spawn(refused.clone())),
        ("set", set(json!({"Dead": {}, "Name": {"known": 1}}))),
        ("set", set(json!({"Health": {"value": 1}, "Nam": {}}))),
        ("set", set(refused)),
        (
            "remove",
            json!({"entity": e, "components": ["Health", "Name"]}),
        ),
        (
            "remove",
            json!({"entity": e, "components": ["Health", "Health"]}),
        ),
        ("remove", json!({"entity": e, "components": "Health"})),
        ("emit", hit(json!({"amount": 1, "x": 1}))),
        ("emit", hit(json!({"amount": "1"}))),
        ("emit", json!({"event": "hit", "to": null})),
        ("emit", json!({"event": "hat"})),
        ("step", json!({"frames": 1, "dt": "1"})),
    ] {
        error(&mut c, tool, arguments.clone());
        assert_eq!(c.w.dump(), before, "{tool} {arguments}");
        assert_eq!(c.w.pending_events(), 1, "{tool} {arguments}");
    }
}

#[test]
fn old_ids_do_not_reach_new_entities() {
    let mut c = game();
    let old = spawn(&mut c, json!({"Health": {}}));
    c.call("despawn", json!({ "entity": old })).unwrap();
    let new = spawn(&mut c, json!({"Health": {}}));
    assert_eq!((&new["id"], &new["gen"]), (&json!(0), &json!(1)));
    let before = c.w.dump();
    for (tool, arguments) in [
        (
            "set",
            json!({"entity": old, "components": {"Health": {"value": 1}}}),
        ),
        ("remove", json!({"entity": old, "components": ["Health"]})),
        ("despawn", json!({ "entity": old })),
        ("emit", json!({"event": "hit", "to": old})),
    ] {
        let error = error(&mut c, tool, arguments);
        assert!(error.contains("dead"), "{tool}: {error}");
        assert_eq!(c.w.dump(), before);
    }
    let got = c.call("get", json!({"entities": [old]})).unwrap();
    assert_eq!(got, json!({"dead": [old], "result": {"entities": []}}));
    let nobody = json!({"entities": []});
    assert!(error(&mut c, "get", nobody).contains("entities"));
}

#[test]
fn unknown_names_are_explained() {
    let mut c = game();
    let e = spawn(&mut c, json!({"Health": {}}));
    for (tool, arguments, wrong, valid) in [
        (
            "spawn",
            json!({"components": {"Healt": {}}}),
            "Healt'",
            "Health",
        ),
        (
            "set",
            json!({"entity": e, "components": {"Health": {"valu": 1}}}),
            "valu'",
            "value",
        ),
        ("query", json!({"with": ["Healt"]}), "Healt'", "Health"),
        ("query", json!({"witout": []}), "witout'", "without"),
        ("emit", json!({"event": "hot"}), "hot'", "hit"),
        (
            "emit",
            json!({"event": "hit", "fields": {"am": 1}}),
            "am'",
            "amount",
        ),
        ("describe", json!({"x": 1}), "x'", ""),
        ("spawn", json!({}), "components'", "missing"),
    ] {
        let error = error(&mut c, tool, arguments);
        assert!(error.contains(wrong) && error.contains(valid), "{error}");
    }
}

#[test]
fn limits_hold() {
    let mut c = game();
    for _ in 1..MAX_ENTITIES {
        c.w.spawn();
    }
    spawn(&mut c, json!({}));
    let error1 = error(&mut c, "spawn", json!({"components": {}}));
    assert!(error1.contains("100000"), "{error1}");
    assert_eq!(c.w.entity_count(), MAX_ENTITIES);
    for _ in 0..MAX_PENDING_EVENTS {
        c.call("emit", json!({"event": "hit"})).unwrap();
    }
    let error2 = error(&mut c, "emit", json!({"event": "hit"}));
    assert!(error2.contains("step"), "{error2}");
    assert_eq!(c.w.pending_events(), MAX_PENDING_EVENTS);
}

#[test]
fn steps_report_what_happened() {
    let mut c = game();
    let stepped = c.call("step", json!({"frames": 60})).unwrap();
    assert_eq!(stepped["frames"], 60);
    assert_eq!(stepped["frame"], 60);
    assert!((stepped["time"].as_f64().unwrap() - 1.0).abs() < 1e-9);
    assert_eq!(stepped["stopped"], Json::Null);
    let stepped = c.call("step", json!({"dt": 1})).unwrap();
    assert_eq!(stepped["frame"], 61);
    assert!((stepped["time"].as_f64().unwrap() - 2.0).abs() < 1e-9);
    for wrong in [
        json!({"frames": 0}),
        json!({"frames": 10_001}),
        json!({"dt": 0}),
        json!({"dt": 1.5}),
        json!({"dt": -0.1}),
    ] {
        error(&mut c, "step", wrong);
    }

    let script = "rule fail for Health {\n  Health.value = 1 / 0\n}";
    let script = json!({"name": "bad", "source": script});
    c.call("load_script", script).unwrap();
    let e = spawn(&mut c, json!({"Health": {}}));
    let stepped = c.call("step", json!({"frames": 3})).unwrap();
    let expected = json!([{
        "script": "bad", "rule": "fail", "line": 2, "column": 20,
        "error": "DivisionByZero", "entity": e, "count": 3,
    }]);
    assert_eq!(stepped["errors"], expected);
    let errors = c.call("errors", json!({})).unwrap();
    assert_eq!(errors["runtime"], expected);
}

#[test]
fn emit_follows_an_edited_event() {
    let mut c = Client::new(Access::Control);
    let load = |c: &mut Client, event: &str| {
        let rule = "component A { a = 0, b = 0 } on e for A { A.a = event.a A.b = event.b }";
        let script = json!({"name": "s", "source": format!("{event} {rule}")});
        c.call("load_script", script).unwrap();
    };
    load(&mut c, "event e { a = 1, b = 2 }");
    let e = spawn(&mut c, json!({"A": {}}));
    load(&mut c, "event e { b = 3, a = 4 }");
    let event = json!({"event": "e", "fields": {"b": 9}});
    c.call("emit", event).unwrap();
    c.call("step", json!({})).unwrap();
    assert_eq!(components(&mut c, &e)["A"], json!({"a": 4, "b": 9}));
}

#[test]
fn a_broken_script_leaves_the_old_one_running() {
    let mut c = game();
    let e = spawn(&mut c, json!({"Health": {}}));
    let broken = json!({"name": "game", "source": "rule x for Nothing {\n}"});
    let error = error(&mut c, "load_script", broken);
    assert!(error.contains("game:1:12: "), "{error}");
    c.call("emit", json!({"event": "hit"})).unwrap();
    c.call("step", json!({})).unwrap();
    assert_eq!(components(&mut c, &e)["Health"]["value"], 99);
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

    fn pick(&mut self, from: &[Json]) -> Json {
        from[self.below(from.len())].clone()
    }

    /// Often something that fits, sometimes not.
    fn value(&mut self) -> Json {
        let entity = json!({"id": self.below(20), "gen": self.below(3)});
        let odd = json!({"id": 1.5, "gen": [], "Health": {"value": {}}});
        let from = [json!(1), json!(0.5), json!(-7), json!("x"), json!(true)];
        let more = [Json::Null, json!([]), json!({}), entity, odd, json!(1e308)];
        self.pick(&[&from[..], &more[..]].concat())
    }

    fn names(&mut self) -> Json {
        let names = ["Health", "Name", "Target", "Dead", "Nothing"].map(|n| json!(n));
        let n = self.below(3);
        (0..n).map(|_| self.pick(&names)).collect()
    }

    fn components(&mut self) -> Json {
        let mut components = json!({});
        for _ in 0..self.below(3) {
            let fields = [
                ("Health", "value"),
                ("Health", "armor"),
                ("Name", "text"),
                ("Target", "who"),
                ("Dead", "x"),
            ];
            let (component, field) = fields[self.below(5)];
            let fields = match self.below(3) {
                0 => json!({}),
                _ => json!({ field: self.value() }),
            };
            components[component] = fields;
        }
        components
    }

    /// A tool and arguments.
    fn call(&mut self) -> (&'static str, Json) {
        let entity = json!({"id": self.below(20), "gen": self.below(3)});
        let (tool, mut arguments) = match self.below(12) {
            0 => ("describe", json!({})),
            1 => ("errors", json!({})),
            2 => {
                let after = self.below(20);
                ("query", json!({"with": self.names(), "after": after}))
            }
            3 => ("get", json!({"entities": [entity, entity]})),
            4 => (
                "remove",
                json!({"entity": entity, "components": self.names()}),
            ),
            5 => ("despawn", json!({ "entity": entity })),
            6 => ("emit", json!({"event": "hit", "to": entity})),
            7 => {
                let fields = json!({"by": self.value(), "amount": self.value()});
                ("emit", json!({"event": "hit", "fields": fields}))
            }
            8 => ("step", json!({"frames": self.below(4)})),
            9 => ("spawn", json!({ "components": self.components() })),
            10 => ("spawn", json!({"components": {"Health": {}}})),
            _ => {
                let components = self.components();
                ("set", json!({"entity": entity, "components": components}))
            }
        };
        if self.below(5) == 0 {
            let names = ["entity", "entities", "components", "limit", "dt", "to"];
            arguments[names[self.below(6)]] = self.value();
        }
        (tool, arguments)
    }
}

#[test]
fn the_same_calls_give_the_same_world() {
    let run = || {
        let (mut c, mut random) = (game(), Lcg(5));
        let answers = (0..500).map(|_| {
            let (tool, arguments) = random.call();
            c.call(tool, arguments)
        });
        let answers: Vec<_> = answers.collect();
        assert!(answers.iter().filter(|a| a.is_ok()).count() > 100);
        (answers, c.w.dump())
    };
    assert_eq!(run(), run());
}

#[test]
fn random_calls_do_not_panic() {
    let (mut c, mut random) = (game(), Lcg(1));
    let mut done = 0;
    for _ in 0..20_000 {
        let (tool, arguments) = random.call();
        let before = c.w.dump();
        match c.call(tool, arguments.clone()) {
            Ok(_) => done += 1,
            Err(_) => assert_eq!(c.w.dump(), before, "{tool} {arguments}"),
        }
        if c.w.entity_count() > 20 {
            let first = c.w.query(&[], &[])[0];
            c.w.despawn(first).unwrap();
        }
    }
    assert!(done > 5_000, "{done}");
}
