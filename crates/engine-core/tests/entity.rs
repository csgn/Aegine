use engine_core::Entities;

#[test]
fn stale_entity_is_dead_after_slot_reuse() {
    let mut es = Entities::default();
    let a = es.alloc();
    assert!(es.free(a));
    let b = es.alloc();
    assert_eq!(a.index, b.index);
    assert!(!es.is_alive(a));
    assert!(es.is_alive(b));
    assert!(!es.free(a));
}
