use engine_core::{Event, Value, World};

fn event(name: &str) -> Event {
    Event {
        name: name.into(),
        args: vec![Value::Int(3)],
        source: None,
    }
}

#[test]
fn event_visible_for_exactly_one_frame() {
    let mut w = World::new();
    w.emit(event("hit"));
    assert!(w.events("hit").is_empty());
    w.swap_events();
    assert_eq!(w.events("hit"), [&event("hit")]);
    assert!(w.events("jump").is_empty());
    w.swap_events();
    assert!(w.events("hit").is_empty());
}

#[test]
fn resources_are_stored_by_type() {
    struct Score(u32);
    let mut w = World::new();
    assert!(w.resource::<Score>().is_none());
    w.insert_resource(Score(1));
    w.insert_resource("other");
    w.resource_mut::<Score>().unwrap().0 += 1;
    assert_eq!(w.resource::<Score>().unwrap().0, 2);
    w.insert_resource(Score(9));
    assert_eq!(w.resource::<Score>().unwrap().0, 9);
}
