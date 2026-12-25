mod common;

use common::{tag_schema, Position, Velocity};
use engine_core::{Value, World};

#[test]
fn query_filters_with_and_without() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let vel = w.registry.register::<Velocity>().unwrap();
    let grounded = w.registry.register_dynamic(tag_schema("Grounded")).unwrap();
    let (a, b, c) = (w.spawn(), w.spawn(), w.spawn());
    for (e, components) in [
        (a, vec![pos, vel]),
        (b, vec![pos]),
        (c, vec![pos, vel, grounded]),
    ] {
        for component in components {
            w.add(e, component).unwrap();
        }
    }
    assert_eq!(w.query(&[pos, vel], &[grounded]), [a]);
    // Spread over three archetypes, created in the order b, a, c.
    assert_eq!(w.query(&[pos], &[]), [a, b, c]);
}

#[test]
fn typed_access_writes_through() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let e = w.spawn();
    assert!(w.get::<Position>(e).is_none());
    w.add(e, pos).unwrap();
    w.get_mut::<Position>(e).unwrap().x = 4.0;
    assert_eq!(w.get_field(e, pos, "x"), Ok(Value::Float(4.0)));
    assert_eq!(w.get::<Position>(e), Some(&Position { x: 4.0 }));
    // Never registered.
    assert!(w.get::<Velocity>(e).is_none());
    w.despawn(e).unwrap();
    assert!(w.get::<Position>(e).is_none());
    assert!(w.get_mut::<Position>(e).is_none());
}
