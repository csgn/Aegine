use engine_core::{EcsError, Entity, FieldDef, Reflect, Value, World};

#[derive(Reflect, Default)]
struct Health {
    value: i64,
    alive: bool,
}

#[test]
fn derive_builds_schema_and_accessors() {
    let s = Health::schema();
    assert_eq!(s.name, "Health");
    assert_eq!(s.fields.len(), 2);
    let mut h = Health::default();
    h.set("value", Value::Int(7)).unwrap();
    assert_eq!(h.get("value"), Some(Value::Int(7)));
    assert_eq!(h.get("alive"), Some(Value::Bool(false)));
}

#[derive(Reflect)]
struct Label {
    r#type: String,
    size: f64,
}

impl Default for Label {
    fn default() -> Self {
        Label {
            r#type: "plain".into(),
            size: 1.5,
        }
    }
}

#[test]
fn schema_defaults_come_from_default_impl() {
    let field = |name: &str, default| FieldDef {
        name: name.into(),
        default,
    };
    assert_eq!(
        Label::schema().fields,
        [
            field("type", Value::Str("plain".into())),
            field("size", Value::Float(1.5)),
        ]
    );
}

#[test]
fn bad_writes_are_rejected_and_keep_the_value() {
    let mut l = Label::default();
    assert_eq!(l.set("type", Value::Int(1)), Err(EcsError::TypeMismatch));
    assert_eq!(l.set("nope", Value::Int(1)), Err(EcsError::UnknownField));
    assert_eq!(l.get("type"), Some(Value::Str("plain".into())));
    assert_eq!(l.get("nope"), None);
}

#[derive(Reflect, Default)]
struct Grounded;

#[test]
fn derived_components_work_in_a_world() {
    let mut w = World::new();
    let label = w.registry.register::<Label>().unwrap();
    let grounded = w.registry.register::<Grounded>().unwrap();
    let e = w.spawn();
    w.add(e, label).unwrap();
    w.add(e, grounded).unwrap();
    assert_eq!(w.get_field(e, label, "size"), Ok(Value::Float(1.5)));
    assert_eq!(w.query(&[grounded], &[]), [e]);
}

macro_rules! component {
    ($name:ident, $ty:ty) => {
        #[derive(Reflect, Default)]
        struct $name {
            x: $ty,
        }
    };
}
component!(FromMacro, f64);

#[test]
fn field_type_may_come_from_a_macro() {
    assert_eq!(FromMacro::default().get("x"), Some(Value::Float(0.0)));
}

#[derive(Reflect, Default)]
struct Droppable {
    name: String,
}

impl Drop for Droppable {
    fn drop(&mut self) {}
}

#[test]
fn component_may_implement_drop() {
    assert_eq!(
        Droppable::schema().fields[0].default,
        Value::Str(String::new())
    );
}

#[derive(Reflect, Default)]
struct Follow {
    target: Option<Entity>,
}

#[test]
fn entity_fields_are_reflected() {
    assert_eq!(Follow::schema().fields[0].default, Value::Entity(None));
    let e = World::new().spawn();
    let mut f = Follow::default();
    f.set("target", Value::Entity(Some(e))).unwrap();
    assert_eq!(f.get("target"), Some(Value::Entity(Some(e))));
    assert_eq!(f.set("target", Value::Int(0)), Err(EcsError::TypeMismatch));
}
