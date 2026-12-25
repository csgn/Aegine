# Nesneye Başvuru (Ara Faz) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Script'lerin başka nesneleri değer olarak saklaması, bulması, okuyup yazması ve onlara olay göndermesi.

**Architecture:** Çekirdeğe `Value::Entity(Option<Entity>)` eklenir; bileşen alanı, olay argümanı ve `let` onu diğer değerler gibi taşır. Başka nesnenin alanlarına yalnız `with` ve `each` bloklarının bağladığı adla erişilir. Blok, nesnenin yaşadığını ve bileşenleri taşıdığını baştan denetler; yapısal değişiklikler sistem sonuna ertelendiğinden bu güvence blok boyunca sürer.

**Tech Stack:** Rust (edition 2021), mevcut üç crate. Yeni dış bağımlılık yok.

**Spec:** Mevcut dil: `2026-12-25-engine-script-phase-2.md` "Dil Tanımı" ve `2026-12-25-engine-fibers-behaviors-phase-3.md` "Dil Ekleri" (aynı klasörde). Bu fazın ekleri aşağıdaki "Dil Ekleri" bölümündedir; çelişkide bu dosya geçerlidir.

## Global Constraints

- Faz 2 ve Faz 3 "Global Constraints" aynen geçerlidir (tek iş parçacığı, determinizm, wasm, tür yazımı yok, script motoru çökertmez, İngilizce hata iletileri).
- Test önce yazılır; her görev bir commit ile biter.
- Mevcut testlerin beklentileri değişmez. Yeni alan veya değişken ekleyen derleme uyarlamaları serbesttir.
- Ölü veya eksik hedef hata değildir: olağan bir durumdur ve `else` ile ele alınır.

## Kapsam Dışı

- `spawn` sonucuna başvuru (nesne sistem sonunda oluşur). Tersi vardır: `spawn { Bullet { owner = self } }`.
- Başka nesneye `add`, `remove`, `despawn`. Hedefe olay gönderilir, değişikliği kendi kuralı yapar.
- Zincirli erişim (`A.target.B.other.C.x`), nesne listeleri, uzamsal dizin.

## Dil Ekleri

```
component Position { x = 0.0 }
component Enemy {}
component Health { value = 3 }
component Dead {}
component Bullet { owner = none, damage = 1 }
event hit { amount = 1, by = none }

behavior Homing { target = none, best = 0.0, speed = 5.0 } for Position {
    rule pick {
        Homing.target = none
        each e for Position, Enemy without Dead {
            let d = e.Position.x - Position.x
            if Homing.target == none or d * d < Homing.best {
                Homing.target = e
                Homing.best = d * d
            }
        }
    }
    rule steer {
        with Homing.target as t for Position {
            if t.Position.x > Position.x {
                Position.x += Homing.speed * dt
            } else {
                Position.x -= Homing.speed * dt
            }
        }
    }
}

rule collide for Bullet, Position {
    each e for Position, Health without Dead {
        let d = e.Position.x - Position.x
        if e != Bullet.owner and d * d < 0.25 {
            emit hit { amount = Bullet.damage, by = Bullet.owner } to e
            despawn
        }
    }
}

on hit for Health without Dead {
    Health.value -= event.amount
    if Health.value <= 0 { add Dead }
}
```

### Gramer

```
literal  = ... | "none"
primary  = ... | "self" | NAME "." NAME "." FIELD
stmt     = ...
         | NAME "." NAME "." FIELD ( "=" | "+=" | "-=" | "*=" | "/=" ) expr
         | "emit" NAME [ alanlar ] [ "to" expr ]
         | "with" expr "as" NAME filter block [ "else" block ]
         | "each" NAME filter block
```

- `filter`, `rule` içindekiyle aynıdır; `for` zorunludur.
- Yeni ayrılmış sözcükler: `none self with as each to`.
- Üç parçalı yolun ilk parçası `with` veya `each` ile bağlanmış bir addır; ikinci parça bileşendir.
- `broadcast` `to` almaz.

### Tür ve denetim kuralları

- Yeni tür: Entity. Sabiti yalnız `none`'dır. Yalnız `==` ve `!=` desteklenir.
- `self`: gövdenin çalıştığı nesne, türü Entity.
- `with` ve `each`'in bağladığı ad, Entity türünde bir `let` gibi davranır: değişmez, görünür bir adı yeniden tanımlayamaz, bloğunda yaşar, değer olarak saklanabilir.
- `t.C.f`: `t` bağlanmış bir ad, `C` o bloğun `for` listesinde olmalıdır. `let` ile saklanan nesne değeri bu erişimi vermez.
- `wait` ve `wait until`, `with` ve `each` içinde kullanılamaz: beklerken nesne ölebilir. `with`'in `else` bloğunda kullanılabilir.

### Çalışma kuralları

- `none` hiçbir nesneyi göstermez. Ölmüş nesnenin değeri `none`'a dönüşmez ve `none`'a eşit değildir. Yuvası yeniden kullanılsa da yeni nesneyi göstermez.
- `with E as t`: `E` yaşıyor ve filtreye uyuyorsa blok, değilse varsa `else` çalışır. `else` içinde ad görünmez. `with self as me for Shield { ... }` isteğe bağlı bileşene güvenli erişimdir.
- `each`: filtreye uyan nesneleri kimlik sırasıyla dolaşır. Gövdenin nesnesi de uyuyorsa dahildir. Dolaşılan küme sistem boyunca sabittir; alan yazımları anında görünür.
- `emit ... to E`: olay yalnız `E`'ye ulaşır (`Event::source = E`). `E` `none` ise hiçbir olay gönderilmez; herkese yayılmaz. `E` ölmüşse olay teslimde düşer. Alan ifadeleri her durumda değerlendirilir.
- `each`, bir öğe verdiğinde `MAX_STEPS` sayacı sıfırlanır: sonlu dolaşım bu sınıra takılmaz. Aynı anda gövdenin kendi işlem sayısı `MAX_FRAME_STEPS` ile denetlenir; aşmışsa gövde `each` konumunda `TooManyFrameSteps` ile durur. Diğer nesnelerin harcadığı işlemler sayılmaz: başlamış bir gövde bitirilir, böylece yoğun bir kare suçsuz bir fiber'ı sonlandırmaz.
- Olaylar ve bileşen varsayılanları da `MAX_FRAME_COMMANDS` hesabına girer; uzun dizeler daha çok sayılır.
- Bir `each`'in eşleşen kümesi sistem başına bir kez sorgulanır ve nesneler arasında paylaşılır.

### Rust ve JSON karşılığı

- `#[derive(Reflect)]`: `Option<Entity>` alan tipi.
- `World::dump`: `null` veya `{"id":0,"gen":0}`.

## Review Focus

1. Hedef ölür, yuvası yeniden kullanılır: `with` `else`'e düşer, yeni nesneye dokunulmaz. (Task 3)
2. `emit ... to none` olayı herkese yaymaz. (Task 2)
3. `with` / `each` içinde `wait` derlenmez. (Task 3, 4)
4. Binlerce nesnede `each` `TooManySteps` üretmez; `while true { each ... }` yine de durdurulur. (Task 4)
5. Bir mermi aynı karede iki hedefe değer: `despawn` iki kez kuyruğa girer, çökme olmaz. (Task 4)

## Dosya Yapısı

```
crates/engine-core/src/value.rs      Value::Entity, FieldType::Entity
crates/engine-core/src/inspect.rs    JSON biçimi
crates/engine-derive/src/lib.rs      Option<Entity> alanı
crates/engine-script/src/{ast,parser,check,code,run}.rs
crates/engine-script/tests/references.rs   (yeni)
crates/engine-script/tests/homing.script   (yeni)
docs/architecture.md
```

---

### Task 1: Çekirdekte nesne değeri

**Files:** Modify `crates/engine-core/src/{value,inspect}.rs`, `crates/engine-derive/src/lib.rs`, `crates/engine-script/src/check.rs`; Test `crates/engine-core/tests/{derive,inspect}.rs`

**Interfaces — Produces:**
- `Value::Entity(Option<Entity>)`, `FieldType::Entity`
- Derive, son parçası `Option` ve tek argümanının son parçası `Entity` olan yolu kabul eder. Desteklenmeyen tip iletisi: `Reflect supports only f64, i64, bool, String and Option<Entity> fields`

- [ ] **Step 1: Başarısız testleri yaz**

```rust
// derive.rs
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
```

```rust
// inspect.rs
#[test]
fn dump_writes_entity_values_as_id_and_generation() {
    let mut w = World::new();
    let link = Schema {
        name: "Link".into(),
        fields: ["a", "b"].map(|n| FieldDef { name: n.into(), default: Value::Entity(None) }).into(),
    };
    let link = w.registry.register_dynamic(link).unwrap();
    let e = w.spawn();
    w.add(e, link).unwrap();
    w.set_field(e, link, "b", Value::Entity(Some(e))).unwrap();
    assert_eq!(
        w.dump()["entities"][0]["components"]["Link"],
        json!({"a": null, "b": {"id": 0, "gen": 0}})
    );
}
```

- [ ] **Step 2:** `cargo test -p engine-core --test derive --test inspect` → FAIL (`Value::Entity` tanımsız)
- [ ] **Step 3:** Değeri, JSON biçimini ve derive desteğini ekle. `value.rs` ↔ `entity.rs` bağımlılığı tek yönlüdür (`value` → `entity`)
- [ ] **Step 4:** `cargo test --workspace` → tümü PASS
- [ ] **Step 5:** Commit: `feat: entity values`

### Task 2: `none`, `self` ve hedefli olay

**Files:** Modify `crates/engine-script/src/{ast,parser,check,code,run}.rs`; Test `tests/references.rs`

**Interfaces — Produces:**
- `none` → `ExprKind::Literal(Value::Entity(None))`; `ExprKind::SelfEntity`
- `StmtKind::Emit` yeni alanı: `to: Option<Expr>`; `Op::cost` onu da sayar
- Altı yeni ayrılmış sözcüğün tümü bu görevde eklenir

- [ ] **Step 1: Testleri yaz**

`check.rs`:

```rust
const REFS: &str =
    "component P { x = 0.0, t = none } component D {} event hit { amount = 1, by = none }\n";

#[test]
fn entity_values_are_checked() {
    for (body, want) in [
        ("rule r for P { P.t = 1 }", "2:22: expected Entity, found Int"),
        ("rule r for P { P.x = self }", "2:22: expected Float, found Entity"),
        ("rule r for P { if self < P.t { } }", "2:19: expected a number, found Entity"),
        ("rule r for P { emit hit to 1 }", "2:28: expected Entity, found Int"),
    ] {
        assert_eq!(errors(&format!("{REFS}{body}")), [want], "{body}");
    }
    let valid = "rule r for P { let me = self if P.t != none and P.t != me { P.t = none }
        emit hit { by = self } to P.t emit hit to me spawn { P { t = self } } }";
    assert_eq!(errors(&format!("{REFS}{valid}")), [""; 0]);
}
```

`parser.rs`, `syntax_errors_report_position_and_expectation` listesine: `("rule r for A { broadcast e to self }", "1:28: 'to' is a reserved word")`.

`tests/references.rs`:

```rust
const GUN: &str = "component Gun { target = none } component H { hp = 10, by = none }
    event hit { amount = 1, by = none }
    rule fire for Gun { emit hit { amount = 2, by = self } to Gun.target }
    on hit for H { H.hp -= event.amount H.by = event.by }";

fn hp(w: &World, e: Entity) -> Value {
    w.get_field(e, id(w, "H"), "hp").unwrap()
}

#[test]
fn a_targeted_event_reaches_only_its_target() {
    let (mut w, mut s) = load(GUN);
    let (gun, a, b) = (spawn(&mut w, &["Gun"]), spawn(&mut w, &["H"]), spawn(&mut w, &["H"]));
    w.set_field(gun, id(&w, "Gun"), "target", Value::Entity(Some(a))).unwrap();
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    assert_eq!((hp(&w, a), hp(&w, b)), (Value::Int(8), Value::Int(10)));
    assert_eq!(w.get_field(a, id(&w, "H"), "by"), Ok(Value::Entity(Some(gun))));
}

#[test]
fn an_event_to_none_is_not_a_broadcast() {
    let (mut w, mut s) = load(GUN);
    let (_, a) = (spawn(&mut w, &["Gun"]), spawn(&mut w, &["H"]));
    s.step(&mut w, 0.1);
    assert_eq!(w.pending_events(), 0);
    s.step(&mut w, 0.1);
    assert_eq!(hp(&w, a), Value::Int(10));
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn a_spawned_entity_can_know_its_spawner() {
    let (mut w, mut s) = load(
        "component Gun {} component Bullet { owner = none }
         rule fire for Gun { spawn { Bullet { owner = self } } }",
    );
    let gun = spawn(&mut w, &["Gun"]);
    s.step(&mut w, 0.1);
    let bullet = id(&w, "Bullet");
    let e = w.query(&[bullet], &[])[0];
    assert_eq!(w.get_field(e, bullet, "owner"), Ok(Value::Entity(Some(gun))));
}
```

- [ ] **Step 2:** `cargo test -p engine-script` → yeni testler FAIL
- [ ] **Step 3:** Ön ucu ve yürütmeyi ekle
- [ ] **Step 4:** Test → PASS
- [ ] **Step 5:** Commit: `feat: entity values and targeted events in scripts`

### Task 3: `with`

**Files:** Modify `crates/engine-script/src/{ast,parser,check,code,run}.rs`; Test `tests/references.rs`

**Interfaces — Produces:**
- `StmtKind::With { target: Expr, name: Name, with: Vec<Name>, without: Vec<Name>, then: Vec<Stmt>, otherwise: Vec<Stmt> }`
- `ExprKind::BoundField { name: Name, component: Name, field: Name }`
- `StmtKind::Assign` yeni alanı: `on: Option<Name>` (bağlanmış ad; `None`: gövdenin nesnesi)
- `Op::Bind { target: Expr, name: String, with: Vec<Name>, without: Vec<Name>, otherwise: usize }`: uyuyorsa adı yerel olarak ekler, uymuyorsa `otherwise`'a gider. Blok sonunda her zaman `KeepLocals` üretilir

Denetleyicide `with` ve `each` ortak bir "bağlanmış ad" kaydı kullanır: ad ve `for` listesi. Yerel listeyle birlikte açılıp kapanır.

- [ ] **Step 1: Testleri yaz**

`check.rs`:

```rust
#[test]
fn with_blocks_are_checked() {
    for (body, want) in [
        ("rule r for P { with 1 as t for P { } }", "2:21: expected Entity, found Int"),
        ("rule r for P { with P.t as t for Nope { } }", "2:34: unknown component 'Nope'"),
        ("rule r for P { with P.t as t for P without P { } }", "2:44: 'P' is both required and excluded"),
        ("rule r for P { with P.t as t for D { t.P.x = 1.0 } }", "2:40: 'P' is not in the 'for' list of 't'"),
        ("rule r for P { with P.t as t for P { t.P.y = 1.0 } }", "2:42: component 'P' has no field 'y'"),
        ("rule r for P { with P.t as t for P { t.P = 1.0 } }", "2:38: expected a field after 't.P'"),
        ("rule r for P { let t = P.t t.P.x = 1.0 }", "2:28: 't' is not bound by 'with' or 'each'"),
        ("rule r for P { with P.t as t for P { } else { t.P.x = 1.0 } }", "2:47: unknown name 't'"),
        ("rule r for P { let t = 1 with P.t as t for P { } }", "2:38: 't' is already defined"),
        ("fiber f for P { with P.t as t for P { wait 1.0 } }", "2:39: 'wait' is not available inside 'with' or 'each'"),
    ] {
        assert_eq!(errors(&format!("{REFS}{body}")), [want], "{body}");
    }
    let valid = "fiber f for P { with P.t as t for P without D { t.P.x += P.x P.t = t } else { wait 1.0 } }";
    assert_eq!(errors(&format!("{REFS}{valid}")), [""; 0]);
}
```

`code.rs` (`list` `Bind` için `bind -> N` yazar):

```rust
#[test]
fn lowers_with_to_a_bind() {
    assert_eq!(
        list("rule r for A { with self as t for A { despawn } else { add A } remove A }"),
        ["bind -> 4", "despawn", "keep 0", "goto 5", "add", "remove"]
    );
}
```

`tests/references.rs`:

```rust
const LINK: &str = "component P { x = 0.0 } component Dead {} component Link { to = none, lost = 0 }
    rule pull for Link {
        with Link.to as t for P without Dead { t.P.x += 1.0 } else { Link.lost += 1 }
    }";

fn linked() -> (World, Schedule, Entity, Entity) {
    let (mut w, s) = load(LINK);
    let (link, target) = (spawn(&mut w, &["Link"]), spawn(&mut w, &["P"]));
    w.set_field(link, id(&w, "Link"), "to", Value::Entity(Some(target))).unwrap();
    (w, s, link, target)
}

fn state(w: &World, link: Entity, target: Entity) -> (Value, Value) {
    let x = w.get_field(target, id(w, "P"), "x").unwrap();
    (x, w.get_field(link, id(w, "Link"), "lost").unwrap())
}

#[test]
fn with_reads_and_writes_the_target() {
    let (mut w, mut s, link, target) = linked();
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    assert_eq!(state(&w, link, target), (Value::Float(2.0), Value::Int(0)));
}

#[test]
fn with_falls_back_when_the_target_does_not_match() {
    let (mut w, mut s, link, target) = linked();
    w.add(target, id(&w, "Dead")).unwrap();
    s.step(&mut w, 0.1);
    w.set_field(link, id(&w, "Link"), "to", Value::Entity(None)).unwrap();
    s.step(&mut w, 0.1);
    assert_eq!(state(&w, link, target), (Value::Float(0.0), Value::Int(2)));
}

#[test]
fn a_dead_target_is_not_replaced_by_the_new_owner_of_its_slot() {
    let (mut w, mut s, link, old) = linked();
    w.despawn(old).unwrap();
    let new = spawn(&mut w, &["P"]);
    assert_eq!(old.index, new.index);
    s.step(&mut w, 0.1);
    assert_eq!(state(&w, link, new), (Value::Float(0.0), Value::Int(1)));
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn with_self_gives_access_to_an_optional_component() {
    let (mut w, mut s) = load(
        "component A { n = 0 } component Shield { hp = 5 }
         rule r for A { with self as me for Shield { A.n = me.Shield.hp } else { A.n = -1 } }",
    );
    let (a, b) = (spawn(&mut w, &["A", "Shield"]), spawn(&mut w, &["A"]));
    s.step(&mut w, 0.1);
    let n = |e| w.get_field(e, id(&w, "A"), "n").unwrap();
    assert_eq!((n(a), n(b)), (Value::Int(5), Value::Int(-1)));
}
```

- [ ] **Step 2:** `cargo test -p engine-script` → yeni testler FAIL
- [ ] **Step 3:** Uygula. `with` ve `each` blokları derinlik sınırına `block()` üzerinden girer
- [ ] **Step 4:** Test → PASS
- [ ] **Step 5:** Commit: `feat: access other entities with 'with'`

### Task 4: `each`

**Files:** Modify `crates/engine-script/src/{ast,parser,check,code,run}.rs`; Test `tests/references.rs`

**Interfaces — Consumes:** Task 3 bağlanmış ad kaydı
**Produces:**
- `StmtKind::Each { name: Name, with: Vec<Name>, without: Vec<Name>, body: Vec<Stmt> }`
- `Op::EachStart { with: Vec<Name>, without: Vec<Name>, pos: Pos }`: kümeyi `Frame::loops` yığınına koyar
- `Op::EachNext { name: String, end: usize, pos: Pos }`: sıradaki nesneyi bağlar; bittiyse yığından çıkarıp `end`'e gider
- `Frame::loops: Vec<(Rc<[Entity]>, usize)>`; `Usage` küme önbelleği: `EachStart`'ın sırası → `Rc<[Entity]>`

- [ ] **Step 1: Testleri yaz**

`check.rs`:

```rust
#[test]
fn each_blocks_are_checked() {
    for (body, want) in [
        ("rule r for P { each e for Nope { } }", "2:27: unknown component 'Nope'"),
        ("rule r for P { each e for D { P.x = e.P.x } }", "2:39: 'P' is not in the 'for' list of 'e'"),
        ("rule r for P { each e for D { } P.t = e }", "2:39: unknown name 'e'"),
        ("fiber f for P { each e for D { wait until true } }", "2:32: 'wait' is not available inside 'with' or 'each'"),
    ] {
        assert_eq!(errors(&format!("{REFS}{body}")), [want], "{body}");
    }
    let valid = "rule r for P { each e for P without D { each f for P { if e != f { e.P.x = f.P.x } } } }";
    assert_eq!(errors(&format!("{REFS}{valid}")), [""; 0]);
}
```

`code.rs` (`list`: `each`, `next -> N`):

```rust
#[test]
fn lowers_each_to_a_loop() {
    assert_eq!(
        list("rule r for A { each e for A { let b = e } despawn }"),
        ["each", "next -> 5", "let", "keep 0", "goto 1", "despawn"]
    );
}
```

`tests/references.rs`:

```rust
#[test]
fn each_visits_matches_in_id_order_including_self() {
    let (mut w, mut s) = load(
        "component A { digit = 0, sum = 0 } component Sum {} component Skip {}
         rule r for A, Sum { each e for A without Skip { A.sum = A.sum * 10 + e.A.digit } }",
    );
    let es = [1, 2, 3, 4].map(|digit| {
        let e = spawn(&mut w, &["A"]);
        w.set_field(e, id(&w, "A"), "digit", Value::Int(digit)).unwrap();
        e
    });
    w.add(es[1], id(&w, "Sum")).unwrap();
    w.add(es[2], id(&w, "Skip")).unwrap();
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(es[1], id(&w, "A"), "sum"), Ok(Value::Int(124)));
}

#[test]
fn nested_each_visits_every_pair() {
    let (mut w, mut s) = load(
        "component A { n = 0 } component Go {}
         rule r for A, Go { each a for A { each b for A { A.n += 1 } } }",
    );
    let e = spawn(&mut w, &["A", "Go"]);
    spawn(&mut w, &["A"]);
    spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(e, id(&w, "A"), "n"), Ok(Value::Int(9)));
}

#[test]
fn a_long_each_is_not_an_endless_loop() {
    let (mut w, mut s) = load(
        "component N { n = 0 } component B {} rule r for N { each e for B { N.n += 1 } }",
    );
    let e = spawn(&mut w, &["N"]);
    for _ in 0..20_000 {
        spawn(&mut w, &["B"]);
    }
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(e, id(&w, "N"), "n"), Ok(Value::Int(20_000)));
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn an_endless_loop_around_each_is_stopped() {
    for others in [0, 3] {
        let (mut w, mut s) = load(
            "component A {} component B {} fiber f for A { while true { each e for B { } } }",
        );
        spawn(&mut w, &["A"]);
        for _ in 0..others {
            spawn(&mut w, &["B"]);
        }
        s.step(&mut w, 0.1);
        s.step(&mut w, 0.1);
        let kind = if others == 0 {
            RuntimeErrorKind::TooManySteps
        } else {
            RuntimeErrorKind::TooManyFrameSteps
        };
        assert_eq!(only_error(&w), ("f".into(), kind, 1));
    }
}

#[test]
fn hitting_two_targets_at_once_is_safe() {
    let (mut w, mut s) = load(
        "component Bullet {} component H { hp = 3 } event hit {}
         rule collide for Bullet { each e for H { emit hit to e despawn } }
         on hit for H { H.hp -= 1 }",
    );
    let bullet = spawn(&mut w, &["Bullet"]);
    let hs = [spawn(&mut w, &["H"]), spawn(&mut w, &["H"])];
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    assert!(!w.is_alive(bullet));
    assert_eq!(hs.map(|e| w.get_field(e, id(&w, "H"), "hp").unwrap()), [Value::Int(2), Value::Int(2)]);
    assert!(runtime_errors(&w).is_empty());
}
```

- [ ] **Step 2:** `cargo test -p engine-script` → yeni testler FAIL
- [ ] **Step 3:** Uygula. Küme önbelleği sistem karesinin sonunda `Usage` ile birlikte düşer
- [ ] **Step 4:** Test → PASS
- [ ] **Step 5:** Commit: `feat: visit entities with 'each'`

### Task 5: Uçtan uca senaryo, dayanıklılık ve belge

**Files:** Create `crates/engine-script/tests/homing.script`; Modify `crates/engine-script/tests/game.rs`, `docs/architecture.md`

- [ ] **Step 1: Testleri yaz**
  - `homing_scenario`: "Dil Ekleri" örneği birebir `homing.script` dosyasındadır. Nesneler: atıcı (`Position` x = 0, `Health`), yakın düşman (`Position` x = 3, `Enemy`, `Health` 1), uzak düşman (`Position` x = -8, `Enemy`, `Health` 1), atıcının sahibi olduğu mermi (`Position` x = 0, `Bullet`, `Homing`). `dt = 1.0 / 60.0`, 60 kare. Sonuç: yalnız yakın düşmanda `Dead` vardır; mermi ölmüştür; atıcının ve uzak düşmanın `Health` değeri değişmemiştir; `runtime_errors` boştur. İki çalıştırmanın her 10 karede alınan `dump()` çıktıları eşittir
  - `token_soup_never_panics`: sözcük listesine 6 yeni ayrılmış sözcük; metinlerdeki `A` bileşenine `t = none`, `e` olayına `by = none` alanı eklenir. Deyimler: `A.t = self`, `emit e { by = A.t } to A.t`, `with A.t as u for A { u.A.n -= 1 } else { A.t = self }`, `each v for A without B { v.A.t = self A.t = v }`
  - `deepest_scripts_fit_a_small_stack`: `n` derinlikte iç içe `with self as t{i} for A { ` ve `each t{i} for A { ` şekilleri (adlar `i` ile ayrışır)
- [ ] **Step 2:** `cargo test -p engine-script --test game` → PASS beklenir. Başarısızlık önceki görevlerde bir hatadır; önce onu yeniden üreten küçük test yazılır
- [ ] **Step 3:** Testin hatayı yakaladığını doğrula: `homing.script` içindeki `e != Bullet.owner and ` parçasını geçici olarak sil → `homing_scenario` FAIL; geri al ve dosyaya `touch` uygula → PASS
- [ ] **Step 4:** `docs/architecture.md` güncelle (İngilizce): alan türlerine `Entity`; script bölümüne `self`, `none`, `with`, `each`, `emit ... to` için kısa bir alt bölüm ve bir örnek; "Not supported yet" listesinden nesneye başvuru maddesini çıkar, yerine uzamsal dizin olmadığını ve `each`'in ikili karşılaştırmada karesel maliyetini yaz. Belgedeki örnekleri derleyerek doğrula
- [ ] **Step 5:** Hepsi hatasız: `cargo test --workspace`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo fmt --all --check`; `cargo build -p engine-script --target wasm32-unknown-unknown`
- [ ] **Step 6:** Commit: `test: homing scenario and entity reference docs`

## Sonraki Faza Devredilenler

- Faz 4 (MCP köprüsü): nesne değerleri dışarıya `dump` ile aynı biçimde (`{"id","gen"}`) verilir ve alınır.
- Karar bekleyen: uzamsal dizin. `each` içinde `each` veya her nesne için `each`, ölçüme göre 300 × 300 ile 400 × 400 nesne arasında `MAX_FRAME_STEPS` sınırını aşar (güdümlü mermi örneği).
