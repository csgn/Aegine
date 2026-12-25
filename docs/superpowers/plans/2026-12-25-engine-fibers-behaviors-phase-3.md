# Fiber ve Davranışlar (Faz 3) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Zamana yayılan işleri (`fiber`, `wait`), script'ten nesne oluşturmayı ve yeniden kullanılabilir davranışları (`behavior`) dile eklemek.

**Architecture:** Kural gövdeleri düz bir işlem listesine (`Op`) indirilir; tek yürütücü hem kuralları hem fiber'ları çalıştırır, fiber yalnızca kaldığı yeri saklar. `behavior`, ayrıştırıcıda bir bileşene ve filtresi önceden doldurulmuş kurallara açılır; denetleyici ve yürütücü onu ayrıca tanımaz. Çekirdek, değer taşıyan `add` / `spawn` komutlarıyla genişler.

**Tech Stack:** Rust (edition 2021), `engine-core`, `engine-script`. Yeni dış bağımlılık yok.

**Spec:** Dilin mevcut tanımı: `docs/superpowers/plans/2026-12-25-engine-script-phase-2.md`, "Dil Tanımı". Bu fazın ekleri aşağıdaki "Dil Ekleri" bölümündedir; çelişkide bu dosya geçerlidir.

## Global Constraints

- Faz 2 "Global Constraints" aynen geçerlidir (tek iş parçacığı, determinizm, wasm, tür yazımı yok, script motoru çökertmez, İngilizce hata iletileri).
- Test önce yazılır; her görev bir commit ile biter.
- Mevcut testler değiştirilmeden geçer.
- Sınırlar: `MAX_STEPS = 10_000` (bir gövdenin tek seferde yürüttüğü `Op`), `MAX_ENTITIES = 100_000` (script'in oluşturabileceği üst sınır). İkisi de `engine-script` içinde `pub const`.

## Kapsam Dışı

- Başka nesneye başvuru (`Value` içinde nesne kimliği).
- Olay bekleme (`wait on hit`), elle fiber başlatma / durdurma, fiber'ı kaydedip geri yükleme.
- `rule` ve `on` içinde döngü. Davranış kalıtımı. `import` ve paket dosya biçimi.

## Dil Ekleri

```
component Position { x = 0.0 }
component Bullet { speed = 5.0 }
component Dead {}
event hit { amount = 1 }

behavior Turret { delay = 0.5, ammo = 3 } for Position {
    fiber shoot without Dead {
        while Turret.ammo > 0 {
            wait Turret.delay
            spawn { Position { x = Position.x }, Bullet { speed = 8.0 } }
            Turret.ammo -= 1
        }
    }
    on hit { add Dead }
}

rule fly for Position, Bullet {
    Position.x += Bullet.speed * dt
    if Position.x > 100.0 { despawn }
}
```

### Gramer

```
script   = { component | event | rule | handler | fiber | behavior }
fiber    = "fiber" NAME filter block
behavior = "behavior" NAME fields [ "for" NAME { "," NAME } ] "{" { inner } "}"
inner    = ( "rule" NAME | "on" NAME | "fiber" NAME ) inner-filter block
inner-filter = [ "for" NAME { "," NAME } ] [ "without" NAME { "," NAME } ]
init     = NAME [ "{" [ FIELD "=" expr { "," FIELD "=" expr } [ "," ] ] "}" ]
stmt     = ... Faz 2 deyimleri ...
         | "add" init                      (Faz 2'deki `add NAME` yerine)
         | "spawn" "{" init { "," init } [ "," ] "}"
         | "wait" expr | "wait" "until" expr
         | "while" expr block
```

Yeni ayrılmış sözcükler: `fiber behavior spawn wait until while`.

### Fiber

- Fiber, her nesne için filtreye uymaya başladığı karede, tanım sırasındaki yerinde başlar. `for` / `without` kuralları `rule` ile aynıdır.
- Nesne filtreye uymaz olursa veya ölürse fiber iptal edilir. Yeniden uyarsa baştan başlar. Başlatma ve durdurma bu yüzden `add` / `remove` ile yapılır.
- Denetim, fiber'ın kendi sırası geldiğinde yapılır; aynı karede iki denetim arasında çıkarılıp geri eklenen bileşen fark edilmez.
- Gövde bitince veya hata verince fiber biter; nesne filtreden çıkıp yeniden girene dek başlamaz.
- `let` değerleri `wait` boyunca korunur. `event` kullanılamaz.
- Nesneler kimlik sırasıyla işlenir. Yapısal komutlar, kuralda olduğu gibi, fiber sistemi bitince uygulanır.
- `wait`, `wait until` ve `while` yalnız fiber içinde kullanılır.

### Bekleme

- Her `wait` en az bir kare bekletir. Koşul veya süre ilk kez sonraki karede denetlenir.
- `wait S`: `S` Float saniyedir. Kalan süre her karede `dt` azalır; toleransa (bekleme süresinin `1e-9` katı, `1e-9` ile `1e-3` saniye arasında) veya altına inince fiber o karede sürer.
- Devam ederken kalan süre (sıfır veya eksi) bir sonraki `wait S`'e eklenir: `kalan = max(S + artan, 0.0)`. Böylece döngüdeki beklemeler kaymaz. Tek karede `S`'ten uzun aşım telafi edilmez; uzun bir takılmadan sonra birikmiş tekrarlar peş peşe çalışmaz. Artan, `wait until` ile sıfırlanır.
- NaN ve eksi süre `0.0` sayılır (`f64::max`).
- `wait until K`: `K` Bool'dur, her karede yeniden değerlendirilir.

### Sınırlar ve hatalar

- Bir gövde `wait` veya bitişe ulaşmadan `MAX_STEPS` işlem yürütürse: `RuntimeErrorKind::TooManySteps`; gövde durur.
- Bir kural veya fiber sistemi tek karede, tüm nesneler ve olaylar toplamında `MAX_FRAME_STEPS = 2_000_000` işleme ulaşırsa: `RuntimeErrorKind::TooManyFrameSteps`; sistem o karedeki kalan işini atlar; bekleyen fiber'ların süresi yine de işler. Her deyim ve ifadenin her parçası bir işlemdir. Her gövde çalıştırması bir işlem daha sayılır. (Uygulama sırasında eklendi: çok olay × çok nesne motoru donduruyordu.)
- Bir sistem tek karede `MAX_FRAME_COMMANDS = 1_000_000` birimden çok yapısal değişiklik kuyruğa alırsa: `RuntimeErrorKind::TooManyCommands`; gövde durur. Komut, bileşen ve alan birer birimdir; uzun dizeler daha çok sayılır.
- Rust bileşeni `add` veya `spawn` değerini reddederse deyimin konumunda `RuntimeErrorKind::Ecs` kaydedilir; komutun kalanı atlanır.
- `spawn` anında yaşayan nesneler ile aynı kuyruktaki `spawn`'ların toplamı `MAX_ENTITIES` ise: `RuntimeErrorKind::TooManyEntities`; gövde durur.

### `add` ve `spawn`

- İfadeler deyim yürütülürken, geçerli nesneye göre değerlendirilir. Yazılmayan alanlar varsayılanı alır.
- `add C { x = 1.0 }`: bileşen zaten varsa yalnız yazılan alanlar değişir.
- Yeni nesne, sistem bitince oluşur; sonraki sistemler onu aynı karede görür.
- Bir `spawn` içinde aynı bileşen iki kez yazılamaz.

### Davranış

`behavior B { alanlar } for X { ... }` şuna açılır:

- `component B { alanlar }`.
- Her iç öğe için: `with = [B, X..., öğenin kendi for listesi...]`, `without` öğeninkidir.
- Adlar: `B.shoot` (`rule` ve `fiber`), `B.on hit` (`on`). Konum, öğenin Faz 2'deki konumudur.
- Bağlama: `add B` veya `spawn { B { ... } }`. `for X` yalnız filtredir; `X` kendiliğinden eklenmez.
- Paket, aynı `World`'de daha önce derlenen bir script'tir. Sonraki script onun davranışlarını bileşen adıyla kullanır; ayrı bir paket düzeneği yoktur.
- `rule` ve `fiber` adları ortak ad alanındadır.

## Review Focus

1. `while true { }`: donma yok, `TooManySteps` bir kez kaydedilir. (Task 4)
2. `wait` döngüsü uzun sürede kaymaz; `0.5` saniye `1/60` adımla tam 30 karedir. (Task 4)
3. Bekleyen fiber'ın nesnesi ölür, yuvası yeniden kullanılır: eski fiber yeni nesnede sürmez. (Task 4)
4. Hata veren fiber her karede yeniden başlamaz. (Task 4)
5. Kendini çoğaltan `spawn`: bellek tükenmez, `TooManyEntities` kaydedilir. (Task 5)

## Dosya Yapısı

```
crates/engine-core/src/command.rs     add_with, spawn, pending_spawns
crates/engine-core/src/{entity,world}.rs   entity_count
crates/engine-script/src/
  code.rs    (yeni) Op ve deyimlerin düz listeye indirilmesi
  fiber.rs   (yeni) fiber durumu ve kare başına ilerletme
  run.rs     tek yürütücü, kural ve olay sistemleri
  ast.rs  parser.rs  check.rs  lib.rs
crates/engine-script/tests/fibers.rs  spawn.rs  behaviors.rs  (yeni)
```

Tüm script testleri `tests/common/mod.rs` içindeki `load`, `spawn`, `id` yardımcılarını kullanır. Bu görevler ortak bir yardımcı ekler:

```rust
/// The only runtime error, as (rule, kind, count).
pub fn only_error(w: &World) -> (String, RuntimeErrorKind, u64) {
    let [e] = runtime_errors(w) else { panic!("{:?}", runtime_errors(w)) };
    (e.rule.clone(), e.kind, e.count)
}
```

---

### Task 1: Değer taşıyan komutlar

**Files:** Modify `crates/engine-core/src/{command,entity,world}.rs`, `lib.rs`; Test `crates/engine-core/tests/schedule.rs`

**Interfaces — Produces:**
- `pub type ComponentInit = (ComponentId, Vec<(String, Value)>);`
- `Commands::add_with(&mut self, e: Entity, c: ComponentId, fields: Vec<(String, Value)>)`
- `Commands::spawn(&mut self, components: Vec<ComponentInit>)`
- `Commands::pending_spawns(&self) -> usize` — kuyruktaki `spawn` sayısı; `apply` sonrası 0
- `World::entity_count(&self) -> usize` — yaşayan nesneler, sabit sürede

`apply` kuralı değişmez: `DeadEntity` ve `MissingComponent` yok sayılır; diğer hatalar (`UnknownField`, `TypeMismatch`, `UnknownComponent`) çağıranın hatasıdır ve panikler. `add` mevcut haliyle kalır.

- [ ] **Step 1: Başarısız testleri yaz**

```rust
#[test]
fn spawn_and_add_with_set_fields() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let vel = w.registry.register::<Velocity>().unwrap();
    let e = w.spawn();
    let x = |v| vec![("x".to_string(), Value::Float(v))];
    let mut c = Commands::default();
    c.add_with(e, pos, x(1.0));
    c.spawn(vec![(pos, x(2.0)), (vel, vec![])]);
    assert_eq!((c.pending_spawns(), w.entity_count()), (1, 1));
    c.apply(&mut w);
    assert_eq!((c.pending_spawns(), w.entity_count()), (0, 2));
    assert_eq!(w.get_field(e, pos, "x"), Ok(Value::Float(1.0)));
    let new = w.query(&[pos, vel], &[]);
    assert_eq!(new.len(), 1);
    assert_eq!(w.get_field(new[0], pos, "x"), Ok(Value::Float(2.0)));
}

#[test]
fn add_with_overwrites_only_given_fields_and_ignores_the_dead() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let (a, b) = (w.spawn(), w.spawn());
    w.add(a, pos).unwrap();
    w.set_field(a, pos, "x", Value::Float(5.0)).unwrap();
    let mut c = Commands::default();
    c.add_with(a, pos, vec![]);
    c.despawn(b);
    c.add_with(b, pos, vec![("x".into(), Value::Float(1.0))]);
    c.apply(&mut w);
    assert_eq!(w.get_field(a, pos, "x"), Ok(Value::Float(5.0)));
    assert_eq!(w.entity_count(), 1);
}
```

- [ ] **Step 2:** `cargo test -p engine-core --test schedule` → FAIL (yöntemler tanımsız)
- [ ] **Step 3:** Arayüzü yaz. `Entities` canlı sayısını `alloc` / `free` içinde tutar
- [ ] **Step 4:** `cargo test -p engine-core` → tümü PASS
- [ ] **Step 5:** Commit: `feat: spawn and add commands with field values`

### Task 2: Düz işlem listesi

Davranış değişmez; yürütücü, askıya alınabilir hale gelir.

**Files:** Create `crates/engine-script/src/code.rs`; Modify `src/run.rs`, `src/lib.rs`

**Interfaces — Consumes:** `ast::{Stmt, StmtKind, Expr}`
**Produces:**

```rust
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Op {
    /// Any statement except `If` (and, later, `While` and the waits).
    Do(Stmt),
    /// Continues at the index if the condition is false.
    JumpIfNot(Expr, usize),
    Jump(usize),
    /// Ends a block: keeps only the first n locals.
    KeepLocals(usize),
}
pub(crate) fn lower(body: &[Stmt]) -> Vec<Op>
```

- `run.rs`: `struct Frame { at: usize, locals: Vec<(String, Value)> }` (`Default`) — bir gövdenin kaldığı yer. `Body::run(&mut self, code: &[Op], frame: &mut Frame) -> Result<(), Failure>` listeyi sonuna dek yürütür
- `KeepLocals` yalnız `let` içeren blokların sonunda üretilir. `else`'i olmayan `if` için `Jump` üretilmez.
- `Program` kural başına bir kez indirilmiş kodu saklar.

- [ ] **Step 1: Testi yaz** (`code.rs` içindeki test modülü). `list(src) -> Vec<String>` yardımcısı ilk kuralın gövdesini indirir ve şöyle yazar: `Do` için `let`, `assign`, `emit`, `add`, `remove`, `despawn`; diğerleri için `unless -> N`, `goto N`, `keep N`.

```rust
#[test]
fn lowers_branches_to_jumps() {
    assert_eq!(
        list("rule r for A { let a = true if a { let b = 1 despawn } else { remove A } add A }"),
        ["let", "unless -> 6", "let", "despawn", "keep 1", "goto 7", "remove", "add"]
    );
    assert_eq!(list("rule r for A { if true { despawn } add A }"), ["unless -> 2", "despawn", "add"]);
}
```

- [ ] **Step 2:** `cargo test -p engine-script code` → FAIL
- [ ] **Step 3:** `lower`'ı yaz; `Body::block` ve `Body::stmt` içindeki `If` dalını `Body::run` ile değiştir
- [ ] **Step 4:** `cargo test -p engine-script` → tümü PASS (mevcut testler değişmeden)
- [ ] **Step 5:** Commit: `refactor: run rules from a flat instruction list`

### Task 3: `fiber`, `wait`, `while` ön ucu

**Files:** Modify `src/{ast,parser,check,code,lib}.rs`

**Interfaces — Produces:**
- `StmtKind::Wait(Expr)`, `StmtKind::WaitUntil(Expr)`, `StmtKind::While { condition: Expr, body: Vec<Stmt> }`
- `Trigger::Fiber`; fiber'lar `Script::rules` içinde, kaynak sırasıyla durur
- `Op::Wait(Expr)`, `Op::WaitUntil(Expr)`; `While`: `JumpIfNot` + gövde + başa `Jump`
- Fiber içeren script'e `compile`, Task 4'e kadar fiber adının konumunda `"fibers are not supported yet"` hatası verir.
- `Parser::at_item` yeni üst düzey sözcükleri (`fiber`, `behavior`) de tanır; `behavior` Task 6'ya dek yalnız ayrılmış sözcüktür.

- [ ] **Step 1: Testleri yaz**

`check.rs` (`DECLS` Faz 2'dekiyle aynı):

```rust
#[test]
fn fiber_statements_are_checked() {
    for (body, want) in [
        ("rule r for P { wait 1.0 }", "2:16: 'wait' is only available in fibers"),
        ("on hit for P { wait until true }", "2:16: 'wait' is only available in fibers"),
        ("rule r for P { while true { } }", "2:16: 'while' is only available in fibers"),
        ("fiber f for P { wait 1 }", "2:22: expected Float, found Int; write 1.0"),
        ("fiber f for P { wait until P.n }", "2:28: expected Bool, found Int"),
        ("fiber f for P { while P.n { } }", "2:23: expected Bool, found Int"),
        ("fiber f for P { P.n = event.amount }", "2:23: 'event' is only available in 'on' rules"),
        ("fiber f for P { while true { let a = 1 } P.n = a }", "2:48: unknown name 'a'"),
        ("rule r for P { } fiber r for P { }", "2:24: duplicate fiber 'r'"),
        ("fiber r for P { } rule r for P { }", "2:24: duplicate rule 'r'"),
    ] {
        assert_eq!(errors(&format!("{DECLS}{body}")), [want], "{body}");
    }
    let valid = "fiber f for P without D { let a = 1.0 while P.n < 3 { wait a * 2.0 wait until has D } }";
    assert_eq!(errors(&format!("{DECLS}{valid}")), [""; 0]);
}
```

`code.rs` (`list` şunları da yazar: `wait`, `until`):

```rust
#[test]
fn lowers_loops_and_waits() {
    assert_eq!(
        list("fiber f for A { while true { let a = 1.0 wait a } wait until true }"),
        ["unless -> 5", "let", "wait", "keep 0", "goto 0", "until"]
    );
}
```

- [ ] **Step 2:** `cargo test -p engine-script --lib` → iki yeni test FAIL
- [ ] **Step 3:** Gramer, denetim ve indirmeyi ekle. `while` gövdesi `block()` üzerinden derinlik sınırına girer
- [ ] **Step 4:** Test → PASS
- [ ] **Step 5:** Commit: `feat: parse and check fibers`

### Task 4: Fiber yürütme

**Files:** Create `src/fiber.rs`; Modify `src/run.rs`, `src/lib.rs`; Test `tests/fibers.rs`

**Interfaces — Consumes:** `Frame`, `Body::run`, `Op`
**Produces:**
- `pub const MAX_STEPS: usize = 10_000;`, `RuntimeErrorKind::TooManySteps`
- `Body::run(...) -> Result<Outcome, Failure>`; `enum Outcome { Finished, Seconds(f64), Until(usize) }` (`Until`, koşulu taşıyan `Op`'un sırası). `wait` anında `frame.at` sonraki işlemi gösterir. `TooManySteps` konumu, sınırda yürütülecek işlemin konumudur (`Jump` / `KeepLocals` için son yürütülen konumlu işleminki)
- Fiber durumu sistemin closure'ında tutulur: `BTreeMap<Entity, FiberState>`; Task 3'teki geçici hata kaldırılır

Bir karede fiber sistemi: (1) `query` ile eşleşenleri bul; (2) eşleşmeyenlerin durumunu sil; (3) kimlik sırasıyla: durumu olmayanı baştan başlat, biteni atla, bekleyeni "Bekleme" kurallarına göre denetle ve gerekiyorsa sürdür.

- [ ] **Step 1: Testleri yaz**

```rust
const DT: f64 = 1.0 / 60.0;

fn steps(w: &mut World, s: &mut Schedule, n: usize, dt: f64) {
    for _ in 0..n {
        s.step(w, dt);
    }
}

fn n(w: &World, e: Entity) -> Value {
    w.get_field(e, id(w, "A"), "n").unwrap()
}

#[test]
fn waits_do_not_drift() {
    let (mut w, mut s) = load(
        "component A { n = 0 } fiber f for A { while true { A.n += 1 wait 0.5 } }",
    );
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 30, DT);
    assert_eq!(n(&w, e), Value::Int(1));
    steps(&mut w, &mut s, 1, DT);
    assert_eq!(n(&w, e), Value::Int(2));
    steps(&mut w, &mut s, 36_000 - 31, DT); // 10 dakika
    assert_eq!(n(&w, e), Value::Int(1200));
}

#[test]
fn overshoot_shortens_the_next_wait() {
    let (mut w, mut s) = load(
        "component A { n = 0 } fiber f for A { while true { A.n += 1 wait 0.1 } }",
    );
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 1001, 0.07); // 70 saniye
    assert_eq!(n(&w, e), Value::Int(701));
}

#[test]
fn every_wait_takes_at_least_one_frame() {
    let (mut w, mut s) = load(
        "component A { n = 0 }
         fiber f for A { A.n = 1 wait 0.0 A.n = 2 wait -5.0 A.n = 3 wait until true A.n = 4 wait 0.0 / 0.0 A.n = 5 }",
    );
    let e = spawn(&mut w, &["A"]);
    for want in [1, 2, 3, 4, 5, 5] {
        s.step(&mut w, DT);
        assert_eq!(n(&w, e), Value::Int(want));
    }
}

#[test]
fn locals_survive_waits_and_until_is_reevaluated() {
    let (mut w, mut s) = load(
        "component A { n = 7 } component Go {}
         fiber f for A { let old = A.n A.n = 0 wait until has Go A.n = old + 1 }",
    );
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 5, DT);
    assert_eq!(n(&w, e), Value::Int(0));
    w.add(e, id(&w, "Go")).unwrap();
    s.step(&mut w, DT);
    assert_eq!(n(&w, e), Value::Int(8));
}

#[test]
fn leaving_the_filter_cancels_and_reentering_restarts() {
    let (mut w, mut s) = load(
        "component A { n = 0 } component Stun {}
         fiber f for A without Stun { A.n += 1 wait 0.0 A.n += 10 wait 100.0 }",
    );
    let e = spawn(&mut w, &["A"]);
    let stun = id(&w, "Stun");
    s.step(&mut w, DT);
    w.add(e, stun).unwrap();
    steps(&mut w, &mut s, 3, DT);
    assert_eq!(n(&w, e), Value::Int(1));
    w.remove(e, stun).unwrap();
    steps(&mut w, &mut s, 2, DT);
    assert_eq!(n(&w, e), Value::Int(12));
}

#[test]
fn a_reused_slot_starts_its_own_fiber() {
    let (mut w, mut s) = load("component A { n = 0 } fiber f for A { A.n += 1 wait 0.0 A.n += 10 }");
    let old = spawn(&mut w, &["A"]);
    s.step(&mut w, DT);
    w.despawn(old).unwrap();
    let new = spawn(&mut w, &["A"]);
    assert_eq!(old.index, new.index);
    s.step(&mut w, DT);
    assert_eq!(n(&w, new), Value::Int(1));
}

#[test]
fn a_loop_without_wait_is_stopped_once() {
    let (mut w, mut s) = load("component A { n = 0 } fiber f for A { while true { } }");
    spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 5, DT);
    assert_eq!(only_error(&w), ("f".into(), RuntimeErrorKind::TooManySteps, 1));
}

#[test]
fn a_failed_fiber_does_not_restart() {
    let (mut w, mut s) = load("component A { n = 0 } fiber f for A { A.n += 1 wait 0.0 A.n = 1 / 0 }");
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 5, DT);
    assert_eq!(n(&w, e), Value::Int(1));
    assert_eq!(only_error(&w), ("f".into(), RuntimeErrorKind::DivisionByZero, 1));
}
```

- [ ] **Step 2:** `cargo test -p engine-script --test fibers` → FAIL (`fibers are not supported yet`)
- [ ] **Step 3:** Yürütmeyi yaz
- [ ] **Step 4:** `cargo test -p engine-script` → tümü PASS
- [ ] **Step 5:** Commit: `feat: run fibers`

### Task 5: `spawn` ve alanlı `add`

**Files:** Modify `src/{ast,parser,check,run,lib}.rs`; Test `tests/spawn.rs`

**Interfaces — Consumes:** Task 1 komutları
**Produces:**
- `pub(crate) struct Init { pub(crate) component: Name, pub(crate) fields: Vec<(Name, Expr)> }`
- `StmtKind::Add(Init)` (eskisi `Add(Name)`), `StmtKind::Spawn(Vec<Init>)`
- `pub const MAX_ENTITIES: usize = 100_000;`, `RuntimeErrorKind::TooManyEntities` (konum: `spawn` deyimi)

- [ ] **Step 1: Testleri yaz**

`check.rs`:

```rust
#[test]
fn component_inits_are_checked() {
    for (body, want) in [
        ("rule r for P { spawn { Nope } }", "2:24: unknown component 'Nope'"),
        ("rule r for P { spawn { P, P } }", "2:27: duplicate component 'P'"),
        ("rule r for P { spawn { P { y = 1 } } }", "2:28: component 'P' has no field 'y'"),
        ("rule r for P { add P { x = 1 } }", "2:28: expected Float, found Int; write 1.0"),
        ("rule r for P { add P { n = 1, n = 2 } }", "2:31: duplicate field 'n'"),
    ] {
        assert_eq!(errors(&format!("{DECLS}{body}")), [want], "{body}");
    }
    let valid = "rule r for P { spawn { P { x = P.x }, D, } add Host { hp = P.n } add D }";
    assert_eq!(errors(&format!("{DECLS}{valid}")), [""; 0]);
}
```

`parser.rs`, `syntax_errors_report_position_and_expectation` listesine: `("rule r for A { spawn { } }", "1:24: expected a name, found '}'")`.

`tests/spawn.rs`:

```rust
#[test]
fn spawned_entities_get_values_from_the_spawner() {
    let (mut w, mut s) = load(
        "component Gun { x = 3.0 } component Bullet { x = 0.0, power = 2 } component Seen {}
         rule fire for Gun { spawn { Bullet { x = Gun.x + 1.0 } } despawn }
         rule see for Bullet { add Seen }",
    );
    spawn(&mut w, &["Gun"]);
    s.step(&mut w, 0.1);
    let (bullet, seen) = (id(&w, "Bullet"), id(&w, "Seen"));
    assert_eq!(w.entity_count(), 1);
    let e = w.query(&[bullet, seen], &[])[0]; // aynı karede sonraki kural gördü
    assert_eq!(w.get_field(e, bullet, "x"), Ok(Value::Float(4.0)));
    assert_eq!(w.get_field(e, bullet, "power"), Ok(Value::Int(2)));
}

#[test]
fn add_with_fields_updates_an_existing_component() {
    let (mut w, mut s) = load(
        "component A { n = 1, m = 1 } rule r for A { A.m = 5 add A { n = A.n + 1 } }",
    );
    let e = spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    let a = id(&w, "A");
    assert_eq!(w.get_field(e, a, "n"), Ok(Value::Int(2)));
    assert_eq!(w.get_field(e, a, "m"), Ok(Value::Int(5)));
}

#[test]
fn runaway_spawning_is_limited() {
    let (mut w, mut s) = load("component A {} rule r for A { spawn { A } spawn { A } }");
    spawn(&mut w, &["A"]);
    for _ in 0..13 {
        s.step(&mut w, 0.1);
    }
    assert_eq!(w.entity_count(), MAX_ENTITIES);
    assert_eq!(runtime_errors(&w)[0].kind, RuntimeErrorKind::TooManyEntities);
}
```

- [ ] **Step 2:** `cargo test -p engine-script` → yeni testler FAIL
- [ ] **Step 3:** `add` ve `spawn` ortak `init` ayrıştırma, denetim ve değerlendirme yardımcısını kullanır. `add` alansızken `Commands::add` çağrılır
- [ ] **Step 4:** Test → PASS
- [ ] **Step 5:** Commit: `feat: spawn entities from scripts`

### Task 6: `behavior`

**Files:** Modify `src/parser.rs`; Test `tests/behaviors.rs`

**Interfaces — Consumes:** `Declaration`, `Rule`, `Trigger`
**Produces:** "Davranış" bölümündeki açılım. AST'ye, denetleyiciye ve yürütücüye yeni tür eklenmez.

- [ ] **Step 1: Testleri yaz**

`parser.rs`:

```rust
#[test]
fn behaviors_expand_to_a_component_and_rules() {
    let s = parse(
        "behavior B { n = 1 } for X { rule a for Y without Z { } on hit { } fiber c { } }
         behavior Empty { } { }",
    )
    .unwrap();
    let names: Vec<_> = s.components.iter().map(|c| c.name.text.as_str()).collect();
    assert_eq!(names, ["B", "Empty"]);
    let texts = |names: &[Name]| names.iter().map(|n| n.text.clone()).collect::<Vec<_>>().join(",");
    let rules: Vec<_> = s.rules.iter()
        .map(|r| (r.name.text.as_str(), texts(&r.with), texts(&r.without)))
        .collect();
    assert_eq!(rules, [
        ("B.a", "B,X,Y".into(), "Z".into()),
        ("B.on hit", "B,X".into(), "".into()),
        ("B.c", "B,X".into(), "".into()),
    ]);
}
```

`syntax_errors_report_position_and_expectation` listesine: `("behavior B { } { despawn }", "1:18: expected '}', found 'despawn'")`.

`tests/behaviors.rs`:

```rust
#[test]
fn a_behavior_acts_only_while_attached() {
    let (mut w, mut s) = load(
        "component P { x = 0.0 }
         behavior Move { speed = 1.0 } for P { rule go { P.x += Move.speed * dt } }",
    );
    let (a, b) = (spawn(&mut w, &["P", "Move"]), spawn(&mut w, &["P"]));
    let p = id(&w, "P");
    s.step(&mut w, 0.5);
    w.remove(a, id(&w, "Move")).unwrap();
    s.step(&mut w, 0.5);
    assert_eq!(w.get_field(a, p, "x"), Ok(Value::Float(0.5)));
    assert_eq!(w.get_field(b, p, "x"), Ok(Value::Float(0.0)));
    assert_eq!(s.names().collect::<Vec<_>>(), ["Move.go"]);
}

#[test]
fn a_package_is_an_earlier_script() {
    let (mut w, mut s) = load(
        "component P { x = 0.0 }
         behavior Move { speed = 1.0 } for P { rule go { P.x += Move.speed * dt } }",
    );
    compile("component Start {} rule start for Start { add P add Move { speed = 4.0 } remove Start }", &mut w)
        .unwrap()
        .install(&mut s);
    let e = spawn(&mut w, &["Start"]);
    s.step(&mut w, 0.5); // paket kuralı, onu ekleyen kuraldan önce çalışır
    s.step(&mut w, 0.5);
    assert_eq!(w.get_field(e, id(&w, "P"), "x"), Ok(Value::Float(2.0)));
}
```

- [ ] **Step 2:** `cargo test -p engine-script` → yeni testler FAIL
- [ ] **Step 3:** Açılımı ayrıştırıcıda yap. `rule` / `on` / `fiber` ayrıştırması üst düzeyle ortaktır; filtre `for` zorunluluğunu parametre alır
- [ ] **Step 4:** Test → PASS
- [ ] **Step 5:** Commit: `feat: behaviors`

### Task 7: Uçtan uca senaryo ve dayanıklılık

**Files:** Create `tests/turret.script`; Modify `tests/game.rs`

- [ ] **Step 1: Testleri yaz**
  - `turret_scenario`: "Dil Ekleri" örneği birebir `turret.script` dosyasındadır. Bir nesne (`Position`, `Turret`), `dt = 1.0 / 60.0`. 91 kare sonunda `ammo` 0 ve 3 `Bullet` vardır (4 nesne); 91 + 900 kare sonunda mermiler silinmiştir (1 nesne). İki bağımsız çalıştırmada her 100 karede alınan `dump()` çıktıları eşittir; `runtime_errors` boştur
  - `a_dead_turret_stops_shooting`: 31. kareden sonra `hit` (`source`: taret) gönderilir; 200 kare sonra `ammo` 2'dir
  - `token_soup_never_panics`: sözcük listesine 6 yeni ayrılmış sözcük; deyim listesine `spawn { A { n = A.n } }`, `add A { x = A.x }`, `spawn { A, B }`; her üçüncü metne `fiber f for A { ... }` ve `behavior C { n = 1 } for A { rule q { ... } fiber g { ... } }` eklenir. Fiber deyimleri: `wait 0.0`, `wait A.x`, `wait until has B`, `while A.n > 0 { A.n -= 1 }`, `while true { wait 0.05 emit e }`. Her script 4 kare çalışır
  - `deepest_scripts_fit_a_small_stack`: `fiber` içinde iç içe `while true { ` şekli eklenir; en içte `wait 1.0` vardır
- [ ] **Step 2:** `cargo test -p engine-script --test game` → PASS beklenir. Başarısızlık önceki görevlerde bir hatadır; önce onu yeniden üreten küçük test yazılır
- [ ] **Step 3:** Testin hatayı yakaladığını doğrula: `turret.script` içinde `Turret.ammo -= 1` satırını geçici olarak sil → `turret_scenario` FAIL; geri al → PASS. (`include_str!` önbelleği için geri alınca dosyaya `touch` uygula)
- [ ] **Step 4:** Hepsi hatasız: `cargo test --workspace`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo fmt --all --check`; `cargo build -p engine-script --target wasm32-unknown-unknown`
- [ ] **Step 5:** Commit: `test: fiber and behavior scenario`

## Sonraki Faza Devredilenler

- Karar bekleyen: `Value`'ya nesne kimliği türü. Hedefli etkiler (çarpışma, takip, sahiplik) bunu gerektirir. Öneri: Faz 4'ten önce kısa bir ara faz; MCP köprüsü de `Value` biçimine bağlanacaktır.
- Faz 4: MCP köprüsü. Fiber durumunun dışarıdan görülmesi gerekiyorsa durum closure'dan `World` resource'una taşınır.
