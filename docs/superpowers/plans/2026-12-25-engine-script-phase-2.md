# Oyun Dili (Faz 2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Metin dosyasından bileşen, olay ve kural tanımlayıp motor çekirdeğinde çalıştıran, tür denetimli küçük bir dil.

**Architecture:** Yeni `engine-script` crate'i kaynak metni AST'ye çevirir, `World` şemalarına göre denetler, sonra her kuralı `Schedule`'a bir sistem olarak ekler. AST doğrudan yorumlanır; ara kod yoktur. Çekirdek dili tanımaz, yalnızca `Schedule` closure kabul edecek şekilde genişler.

**Tech Stack:** Rust (edition 2021), `engine-core`. Yeni dış bağımlılık yok.

**Spec:** Ayrı tasarım belgesi yok. Kararlar "Global Constraints" ve "Dil Tanımı" bölümlerindedir.

## Global Constraints

- Renderer, ses, girdi, pencere kodu yok.
- Test önce yazılır; her görev bir commit ile biter.
- Tek iş parçacığı. Aynı girdi aynı sonucu verir. Sistem saati okunmaz.
- `engine-core` ve `engine-script`, `wasm32-unknown-unknown` hedefinde derlenir.
- `engine-core`, `engine-script`'e bağımlı olmaz.
- Tür yazımı yok: türler varsayılan değerden ve ifadeden çıkarılır.
- Yedek script dili yok.
- Hatalı script veya çalışma anı hatası motoru çökertmez.
- Hata iletileri İngilizce, çekirdekteki `EcsError` iletileriyle aynı üslupta.

## Kapsam Dışı

- `fiber`, `wait`, davranış paketleri ve davranış sözdizimi (Faz 3).
- Script içinden nesne oluşturma. Nesneleri şimdilik Rust tarafı oluşturur.
- Başka nesnenin alanlarına erişim. `Value` içinde nesne kimliği türü yok.
- Çalışırken yeniden yükleme, birden çok dosya, fonksiyon, döngü, metin birleştirme.

## Dil Tanımı

```
component Position { x = 0.0 }
component Velocity { x = 0.0 }
component Health { value = 100 }
component Dead {}

event hit { amount = 1 }
event died {}

rule movement for Position, Velocity without Dead {
    Position.x += Velocity.x * dt
}

on hit for Health without Dead {
    let left = Health.value - event.amount
    Health.value = left
    if left <= 0 {
        emit died
        add Dead
    }
}
```

### Gramer

```
script    = { component | event | rule | handler }
component = "component" NAME fields
event     = "event" NAME fields
fields    = "{" [ FIELD "=" literal { "," FIELD "=" literal } [ "," ] ] "}"
rule      = "rule" NAME filter block
handler   = "on" NAME filter block
filter    = "for" NAME { "," NAME } [ "without" NAME { "," NAME } ]
block     = "{" { stmt } "}"
stmt      = "let" NAME "=" expr
          | NAME "." FIELD ( "=" | "+=" | "-=" | "*=" | "/=" ) expr
          | "if" expr block [ "else" ( block | if-stmt ) ]
          | ( "emit" | "broadcast" ) NAME [ "{" [ FIELD "=" expr { "," FIELD "=" expr } [ "," ] ] "}" ]
          | ( "add" | "remove" ) NAME
          | "despawn"
primary   = literal | "dt" | NAME | NAME "." FIELD | "event" "." FIELD
          | "has" NAME | ( "int" | "float" ) "(" expr ")" | "(" expr ")"
literal   = [ "-" ] INT | [ "-" ] FLOAT | STRING | "true" | "false"
```

- Öncelik, düşükten yükseğe: `or`; `and`; `not`; `== != < <= > >=` (zincirlenmez); `+ -`; `* / %`; tekli `-`; primary. İkili işleçler sola bağlıdır.
- Satır sonu anlamsızdır; deyimler ayraç gerektirmez. Yorum: `//` satır sonuna kadar.
- Ad: harf (Unicode) veya `_` ile başlar, harf, rakam, `_` ile sürer.
- Ayrılmış sözcükler: `component event rule on for without let if else emit broadcast add remove despawn has dt int float and or not true false`. `NAME` olamazlar; `FIELD` olabilirler.
- INT: yalnız rakam, en çok `i64::MAX`. FLOAT: `rakam.rakam`, sonlu olmalı. `1.`, `.5`, `1e5`, `1abc` geçersizdir.
- STRING: çift tırnak; kaçışlar `\"`, `\\`, `\n`. Dize içinde satır sonu geçersizdir.
- En çok derinlik: `MAX_DEPTH = 64`. Özyinelemeli çözümlemeye, ifade ağacına ve iç içe bloklara (`else if` dahil) uygulanır.

### Tür kuralları

- Türler: Float, Int, Bool, Str. Örtük dönüşüm yok. `1` Int, `1.0` Float.
- `+ - * / %` ve `< <= > >=`: iki yan aynı sayı türü. `== !=`: aynı tür. `and or not`: Bool. Tekli `-`: sayı.
- `float(Int)`, `int(Float)`. `int` sıfıra doğru keser, sınırda doyar, NaN için 0 verir (Rust `as`).
- `dt` Float'tır. `let` değişmezdir; görünür bir adı yeniden tanımlayamaz; bloğunda yaşar.
- `Bileşen.alan` yalnız `for` listesindeki bileşenlerde kullanılır. Böylece çalışma anında bileşen eksik olmaz.
- `has`, `add`, `remove`, `for`, `without`: bilinen her bileşen. Bilinen: script'te tanımlı veya `World`'e önceden kayıtlı (Rust bileşenleri dahil).
- Aynı bileşen hem `for` hem `without` içinde olamaz.
- `event.alan` yalnız `on` içinde ve salt okunurdur.
- Yinelenen bileşen, olay, kural adı, alan ve `emit` alanı hatadır. Bileşen ve olay adları ayrı ad alanlarıdır. Aynı olaya birden çok `on` yazılabilir.
- Rust'tan gönderilen olaylar da script'te `event` ile tanımlanmalıdır.

### Çalışma kuralları

- Her `rule` ve `on` bir sistemdir; tanım sırasıyla çalışır. Sistem adı: `movement`, `on hit`.
- Kural, başlangıçta eşleşen nesneleri kimlik sırasıyla işler. Alan yazımı anında görünür. `add`, `remove`, `despawn` kural bitince uygulanır; `despawn` gövdeyi durdurmaz.
- Olay bir sonraki karede işlenir (`World::events`). Olaylar gönderim sırasıyla ele alınır.
- `source: Some(e)`: yalnız `e`, yaşıyor ve filtreye uyuyorsa. `source: None`: filtreye uyan tüm nesneler.
- `emit`: `source` geçerli nesnedir. `broadcast`: `source` `None`'dır. Yazılmayan alanlar varsayılan değeri alır. `args` sırası olay tanımındaki alan sırasıdır.
- Bir sonraki kareyi bekleyen olay sayısı `MAX_PENDING_EVENTS = 10_000` olduğunda `emit` ve `broadcast`, `TooManyEvents` hatası verir. Rust tarafının `World::emit` çağrısı sınırlanmaz.
- `emit died despawn`: nesne bir sonraki karede ölü olduğundan `on died` onun için çalışmaz.
- Aynı `World`'de derlenen script'ler ortak bir olayı aynı alanlar ve sırayla tanımlamalıdır; varsayılanlar farklı olabilir. Çalışma anı hataları script sıra numarası (`script`) taşır.
- Int taşması ve Int sıfıra bölme çalışma anı hatasıdır. Float IEEE kurallarına uyar.
- Çalışma anı hatası, gövdeyi yalnız o nesne için durdurur. Önceki yazımlar ve kuyruktaki komutlar korunur.

## Review Focus

1. Bir nesnede sıfıra bölme: çökme yok, diğer nesneler işlenir, hata kaydedilir. (Task 6)
2. Float alana `1` yazımı: anlaşılır, `1.0` öneren derleme hatası. (Task 5)
3. Rust'tan yanlış sayıda veya türde olay argümanı: gövde çalışmaz, hata kaydedilir. (Task 7)
4. Başarısız derleme `World`'ü değiştirmez; düzeltilmiş script aynı `World`'de derlenir. (Task 6)
5. Aşırı iç içe ifade veya blok: yığın taşması yerine derleme hatası. (Task 3, 4)

## Dosya Yapısı

```
crates/engine-core/src/schedule.rs   closure destekli sistemler
crates/engine-script/
  Cargo.toml
  src/lib.rs          genel API: compile, Program, Diagnostic, hatalar
  src/diagnostic.rs   Pos, Diagnostic
  src/lexer.rs        metin → Token
  src/ast.rs          AST tipleri
  src/parser.rs       Token → Script
  src/check.rs        ad ve tür denetimi
  src/run.rs          yorumlayıcı, Program::install, çalışma anı hataları
  tests/              yalnız genel API testleri: rules.rs, events.rs, game.rs
```

`lexer`, `ast`, `parser`, `check` crate'e özeldir (`pub(crate)`); testleri kendi dosyalarındaki `#[cfg(test)] mod tests` içindedir.

---

### Task 1: Closure destekli Schedule

**Files:** Modify `crates/engine-core/src/schedule.rs`; Test `crates/engine-core/tests/schedule.rs`

**Interfaces — Produces:**
- `pub type System = Box<dyn FnMut(&mut World, &mut Commands, f64)>;`
- `Schedule::add(&mut self, name: &str, s: impl FnMut(&mut World, &mut Commands, f64) + 'static)`
- `names` ve `step` imzaları değişmez. Mevcut `fn` sistemleri değişmeden çalışır.

- [ ] **Step 1: Başarısız testi yaz**

```rust
#[test]
fn closure_systems_keep_their_state() {
    let mut w = World::new();
    w.insert_resource(0_i32);
    let mut calls = 0;
    let mut s = Schedule::default();
    s.add("count", move |w: &mut World, _: &mut Commands, _: f64| {
        calls += 1;
        *w.resource_mut::<i32>().unwrap() = calls;
    });
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    assert_eq!(w.resource::<i32>(), Some(&2));
}
```

- [ ] **Step 2:** `cargo test -p engine-core --test schedule` → FAIL (closure `fn` işaretçisine dönüşmez)
- [ ] **Step 3:** Tür adını ve `add` imzasını değiştir; `step` sistemleri `&mut` ile dolaşır
- [ ] **Step 4:** `cargo test -p engine-core` → tümü PASS
- [ ] **Step 5:** Commit: `feat: closure systems`

### Task 2: Crate ve lexer

**Files:** Modify `Cargo.toml` (members); Create `crates/engine-script/{Cargo.toml,src/lib.rs,src/diagnostic.rs,src/lexer.rs}`

**Interfaces — Produces:**
- `#[derive(Clone, Copy, PartialEq, Eq, Debug)] pub struct Pos { pub line: u32, pub column: u32 }` (1 tabanlı; sütun karakter sayar)
- `#[derive(Clone, PartialEq, Eq, Debug)] pub struct Diagnostic { pub pos: Pos, pub message: String }`; `Display`: `3:5: message`; `std::error::Error`
- `enum TokenKind { Ident(String), Int(i64), Float(f64), Str(String), Symbol(&'static str), Eof }` — ayrılmış sözcükler de `Ident`'tir
- `struct Token { kind: TokenKind, pos: Pos }`
- `fn lex(src: &str) -> Result<Vec<Token>, Diagnostic>` — sonuç her zaman `Eof` ile biter

Semboller: `{ } ( ) , . = += -= *= /= == != < <= > >= + - * / %` (en uzun eşleşme).

- [ ] **Step 1: Testleri yaz**

```rust
fn kinds(src: &str) -> Vec<TokenKind> {
    lex(src).unwrap().into_iter().map(|t| t.kind).collect()
}

#[test]
fn lexes_every_token_kind() {
    use TokenKind::*;
    assert_eq!(
        kinds("Can_1.x += 12 1.5 \"a\\\"\\n\" // yorum\n<="),
        [
            Ident("Can_1".into()), Symbol("."), Ident("x".into()), Symbol("+="),
            Int(12), Float(1.5), Str("a\"\n".into()), Symbol("<="), Eof,
        ]
    );
}

#[test]
fn positions_count_characters() {
    let t = lex("Sağlık x\n  y").unwrap();
    assert_eq!(t[0].kind, TokenKind::Ident("Sağlık".into()));
    assert_eq!(t[1].pos, Pos { line: 1, column: 8 });
    assert_eq!(t[2].pos, Pos { line: 2, column: 3 });
}

#[test]
fn malformed_tokens_are_errors() {
    let huge_float = format!("{}.0", "9".repeat(400));
    for src in ["1.", "1abc", "1e5", "9223372036854775808", &huge_float,
                "\"open", "\"a\nb\"", "\"\\q\"", "@", "!"] {
        assert!(lex(src).is_err(), "{src}");
    }
    assert_eq!(lex("a\n @").unwrap_err().to_string(), "2:2: unexpected character '@'");
}
```

- [ ] **Step 2:** `cargo test -p engine-script lexer` → FAIL (`lex` tanımsız)
- [ ] **Step 3:** `diagnostic.rs` ve `lexer.rs` yaz; `lib.rs` `Pos` ve `Diagnostic`'i dışa açar
- [ ] **Step 4:** Aynı komut → PASS
- [ ] **Step 5:** Commit: `feat: script lexer`

### Task 3: AST ve ifade ayrıştırma

**Files:** Create `src/ast.rs`, `src/parser.rs` (`crates/engine-script` altında; sonraki görevlerde de)

**Interfaces — Consumes:** `lex`, `Token`, `Pos`, `Diagnostic`; `engine_core::{Value, FieldType}`
**Produces:** (`ast.rs`; hepsi `Clone, PartialEq, Debug`)

```rust
pub struct Name { pub text: String, pub pos: Pos }

pub struct Expr { pub kind: ExprKind, pub pos: Pos }
pub enum ExprKind {
    Literal(Value),
    Dt,
    Local(String),
    Field { component: Name, field: Name },
    EventField(Name),
    Has(Name),
    Convert(FieldType, Box<Expr>), // hedef tür: Int veya Float
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
}
pub enum UnaryOp { Neg, Not }
pub enum BinaryOp { Or, And, Eq, Ne, Lt, Le, Gt, Ge, Add, Sub, Mul, Div, Rem }

pub struct Stmt { pub kind: StmtKind, pub pos: Pos }
pub enum StmtKind {
    Let { name: Name, value: Expr },
    Assign { component: Name, field: Name, op: Option<BinaryOp>, value: Expr },
    If { condition: Expr, then: Vec<Stmt>, otherwise: Vec<Stmt> },
    Emit { event: Name, fields: Vec<(Name, Expr)>, broadcast: bool },
    Add(Name),
    Remove(Name),
    Despawn,
}

pub struct Declaration { pub name: Name, pub fields: Vec<(Name, Value)> }
pub enum Trigger { Frame, Event(Name) }
pub struct Rule {
    pub name: Name, // `on hit` için "on hit"
    pub trigger: Trigger,
    pub with: Vec<Name>,
    pub without: Vec<Name>,
    pub body: Vec<Stmt>,
}
pub struct Script {
    pub components: Vec<Declaration>,
    pub events: Vec<Declaration>,
    pub rules: Vec<Rule>,
}
```

- `parser.rs`: `struct Parser { tokens: Vec<Token>, at: usize }`, `Parser::expr(&mut self) -> Result<Expr, Diagnostic>`, `const MAX_DEPTH: usize = 64`
- İkili ifadenin konumu işlecin, diğerlerinin konumu ilk belirtecin konumudur.
- Sayı sabitinin hemen önündeki tekli `-` sabite katlanır: `-1` → `Literal(Int(-1))`.

- [ ] **Step 1: Testleri yaz.** Test modülünde `parse_expr(src) -> Result<Expr, Diagnostic>` (tüm metni tüketir) ve ifadeyi parantezli yazan `show(&Expr) -> String` yardımcıları bulunur.

```rust
#[test]
fn precedence_and_associativity() {
    for (src, want) in [
        ("1 + 2 * 3", "(1 + (2 * 3))"),
        ("a - b - c", "((a - b) - c)"),
        ("(a + b) * c", "((a + b) * c)"),
        ("not a == b and c or d", "(((not (a == b)) and c) or d)"),
        ("-a * -2", "((neg a) * -2)"),
        ("a-1", "(a - 1)"),
        ("has Dead or event.amount > int(P.x)", "((has Dead) or (event.amount > int(P.x)))"),
        ("P.event", "P.event"),
    ] {
        assert_eq!(show(&parse_expr(src).unwrap()), want, "{src}");
    }
}

#[test]
fn bad_expressions_are_errors() {
    for src in ["", "1 +", "(1", "a < b < c", "rule", "event", "int 1", "has 1"] {
        assert!(parse_expr(src).is_err(), "{src}");
    }
}

#[test]
fn deep_expressions_are_rejected() {
    for src in [
        format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000)),
        format!("{}a", "-".repeat(100_000)),
        format!("1{}", " + 1".repeat(100_000)),
    ] {
        let e = parse_expr(&src).unwrap_err();
        assert_eq!(e.message, "nesting is too deep");
    }
    assert!(parse_expr(&format!("1{}", " + 1".repeat(50))).is_ok());
}
```

- [ ] **Step 2:** `cargo test -p engine-script parser` → FAIL
- [ ] **Step 3:** AST'yi ve özyinelemeli inişli ayrıştırıcıyı yaz. Derinlik iki yerde sayılır: `expr` / tekli işleç özyinelemesinde ve sola bağlı zincirde eklenen her ikili düğümde
- [ ] **Step 4:** Test → PASS
- [ ] **Step 5:** Commit: `feat: script expressions`

### Task 4: Tanım, kural ve deyim ayrıştırma

**Files:** Modify `src/parser.rs`

**Interfaces — Consumes:** Task 3 AST ve `Parser::expr`
**Produces:** `fn parse(src: &str) -> Result<Script, Diagnostic>` (ilk hatada durur)

- [ ] **Step 1: Testleri yaz**

```rust
#[test]
fn parses_the_language_sample() {
    let s = parse(SAMPLE).unwrap(); // "Dil Tanımı" bölümündeki örnek, birebir
    assert_eq!(s.components.len(), 4);
    assert_eq!(s.events.len(), 2);
    assert_eq!(s.components[2].fields[0].1, Value::Int(100));
    let names: Vec<_> = s.rules.iter().map(|r| r.name.text.as_str()).collect();
    assert_eq!(names, ["movement", "on hit"]);
    assert_eq!(s.rules[0].with.len(), 2);
    assert_eq!(s.rules[0].without[0].text, "Dead");
    assert_eq!(s.rules[1].body.len(), 3);
}

#[test]
fn else_if_nests_in_otherwise() {
    let s = parse("rule r for A { if a { } else if b { despawn } else { remove A } }").unwrap();
    let StmtKind::If { otherwise, .. } = &s.rules[0].body[0].kind else { panic!() };
    let StmtKind::If { then, otherwise, .. } = &otherwise[0].kind else { panic!() };
    assert_eq!(then[0].kind, StmtKind::Despawn);
    assert!(matches!(&otherwise[0].kind, StmtKind::Remove(n) if n.text == "A"));
}

#[test]
fn syntax_errors_report_position_and_expectation() {
    for (src, want) in [
        ("rule r { }", "1:8: expected 'for', found '{'"),
        ("component if {}", "1:11: 'if' is a reserved word"),
        ("component A { x = 1 + 2 }", "1:21: expected '}', found '+'"),
        ("on e for A { event.x = 1 }", "1:14: event fields are read-only"),
        ("rule r for A {", "1:15: expected '}', found end of file"),
    ] {
        assert_eq!(parse(src).unwrap_err().to_string(), want, "{src}");
    }
}

#[test]
fn deep_blocks_are_rejected() {
    let nested = format!("rule r for A {{ {} {}", "if a {".repeat(100_000), "}".repeat(100_001));
    let chain = format!("rule r for A {{ if a {{}} {} }}", "else if a {}".repeat(100_000));
    for src in [nested, chain] {
        assert_eq!(parse(&src).unwrap_err().message, "nesting is too deep");
    }
}
```

- [ ] **Step 2:** `cargo test -p engine-script parser` → FAIL (`parse` tanımsız)
- [ ] **Step 3:** Gramerin kalanını uygula. Virgülle ayrılan `fields` ve `emit` alanları aynı liste yardımcısını kullanır
- [ ] **Step 4:** Test → PASS
- [ ] **Step 5:** Commit: `feat: script parser`

### Task 5: Ad ve tür denetimi

**Files:** Create `src/check.rs`

**Interfaces — Consumes:** `Script`; `engine_core::{Registry, Schema, FieldDef, FieldType}`
**Produces:** `fn check(script: &Script, registry: &Registry) -> Vec<Diagnostic>` — kayıt yapmaz; bulunan tüm hataları kaynak konumuna göre sıralı döndürür, boşsa geçerlidir

Bir ifadenin türü bulunamadıysa hata bir kez bildirilir; onu içeren ifadeler ek hata üretmez.

- [ ] **Step 1: Testleri yaz.** `errors(src) -> Vec<String>` yardımcısı `parse` + `check` çalıştırır; kayıtta Rust bileşeni yerine `register_dynamic` ile eklenen `Host { hp: Int(1) }` vardır.

```rust
const DECLS: &str = "component P { x = 0.0, n = 0 } component D {} event hit { amount = 1 }\n";

#[test]
fn valid_scripts_have_no_errors() {
    for body in [
        "rule r for P, Host without D { let a = P.x * 2.0 P.x = a + dt Host.hp -= 1 }",
        "rule r for P { if has D and not (P.n % 2 == 0) { P.x = float(P.n) } }",
        "rule r for P { if true { let a = 1 } else { let a = 2 } let a = 3 }",
        "on hit for P { P.n += event.amount emit hit { amount = 2 } broadcast hit add D despawn }",
        "on hit for P {} on hit for P {}",
    ] {
        assert_eq!(errors(&format!("{DECLS}{body}")), [""; 0], "{body}");
    }
}

#[test]
fn invalid_scripts_report_messages() {
    for (body, want) in [
        ("rule r for P { P.x = 1 }", "2:22: expected Float, found Int; write 1.0"),
        ("rule r for P { P.x *= 2 }", "2:23: expected Float, found Int; write 2.0"),
        ("rule r for P { P.x = P.n }", "2:22: expected Float, found Int; use float(...)"),
        ("rule r for P { P.n = P.x }", "2:22: expected Int, found Float; use int(...)"),
        ("rule r for P { P.x = P.x * P.n }", "2:28: expected Float, found Int; use float(...)"),
        ("rule r for P { if P.n { } }", "2:19: expected Bool, found Int"),
        ("rule r for P { P.y = 1 }", "2:18: component 'P' has no field 'y'"),
        ("rule r for P { D.x = 1 }", "2:16: 'D' is not in this rule's 'for' list"),
        ("rule r for Nope { }", "2:12: unknown component 'Nope'"),
        ("rule r for P without P { }", "2:22: 'P' is both required and excluded"),
        ("rule r for P { emit nope }", "2:21: unknown event 'nope'"),
        ("rule r for P { emit hit { x = 1 } }", "2:27: event 'hit' has no field 'x'"),
        ("rule r for P { emit hit { amount = 1, amount = 2 } }", "2:39: duplicate field 'amount'"),
        ("rule r for P { P.n = event.amount }", "2:22: 'event' is only available in 'on' rules"),
        ("rule r for P { P.n = a }", "2:22: unknown name 'a'"),
        ("rule r for P { let a = 1 let a = 2 }", "2:30: 'a' is already defined"),
        ("rule r for P { if true { let a = 1 } P.n = a }", "2:44: unknown name 'a'"),
        ("rule r for P { } rule r for P { }", "2:23: duplicate rule 'r'"),
        ("component P { }", "2:11: duplicate component 'P'"),
        ("component Host { }", "2:11: duplicate component 'Host'"),
        ("component Q { a = 1, a = 2 }", "2:22: duplicate field 'a'"),
        ("event hit { }", "2:7: duplicate event 'hit'"),
    ] {
        assert_eq!(errors(&format!("{DECLS}{body}")), [want], "{body}");
    }
}

#[test]
fn all_errors_are_reported_in_order() {
    let e = errors(&format!("{DECLS}rule r for P {{ P.x = 1 P.n = b + 1 }}"));
    assert_eq!(e, ["2:22: expected Float, found Int; write 1.0", "2:30: unknown name 'b'"]);
}
```

- [ ] **Step 2:** `cargo test -p engine-script check` → FAIL
- [ ] **Step 3:** Denetleyiciyi yaz. Sayı işleçlerinde sol yanın türü beklenen türdür, uyuşmazlık sağ yanda bildirilir. Öneri eki: bulunan Int sabitse `; write N.0`, başka Int → Float `; use float(...)`, Float → Int `; use int(...)`, diğerlerinde yok
- [ ] **Step 4:** Test → PASS
- [ ] **Step 5:** Commit: `feat: script type checker`

### Task 6: Derleme ve kare kuralları

**Files:** Create `src/run.rs`; Modify `src/lib.rs`; Test `tests/rules.rs`

**Interfaces — Consumes:** `parse`, `check`; `Schedule::add` (Task 1); `World`, `Commands`
**Produces:** (genel API)
- `pub fn compile(src: &str, world: &mut World) -> Result<Program, Vec<Diagnostic>>` — bileşenleri yalnız hata yoksa kaydeder
- `Program::install(self, schedule: &mut Schedule)` — `schedule` yalnız derlemede kullanılan `World` ile çalıştırılır (belge yorumunda belirtilir)
- `pub enum RuntimeErrorKind { IntOverflow, DivisionByZero, BadEventArgs, Ecs(EcsError) }` (`Clone, Copy, PartialEq, Eq, Debug`)
- `pub struct RuntimeError { pub rule: String, pub pos: Pos, pub kind: RuntimeErrorKind, pub entity: Option<Entity>, pub count: u64 }` (`Clone, PartialEq, Debug`)
- `pub fn runtime_errors(world: &World) -> &[RuntimeError]`

Hatalar `World` içinde özel bir resource'ta durur. Aynı `(rule, pos, kind)` tek kayıttır: `count` artar, `entity` son nesneyi gösterir. Böylece her karede yinelenen hata belleği büyütmez. Bu görevde `on` kuralları, `emit` ve `broadcast` için `install` içinde `todo!()` bırakılmaz: Task 7'ye kadar `compile` bunlara `"events are not supported yet"` hatası verir.

- [ ] **Step 1: Testleri yaz**

```rust
use engine_core::{ComponentId, Entity, Schedule, Value, World};
use engine_script::{compile, runtime_errors, RuntimeErrorKind};

fn load(src: &str) -> (World, Schedule) {
    let (mut w, mut s) = (World::new(), Schedule::default());
    compile(src, &mut w).unwrap().install(&mut s);
    (w, s)
}

fn spawn(w: &mut World, components: &[&str]) -> Entity {
    let e = w.spawn();
    for c in components {
        let c = w.registry.id(c).unwrap();
        w.add(e, c).unwrap();
    }
    e
}

fn id(w: &World, name: &str) -> ComponentId {
    w.registry.id(name).unwrap()
}

#[test]
fn movement_rule_respects_filters_and_dt() {
    let (mut w, mut s) = load(
        "component P { x = 0.0 } component V { x = 60.0 } component Dead {}
         rule movement for P, V without Dead { P.x += V.x * dt }",
    );
    let (a, b) = (spawn(&mut w, &["P", "V"]), spawn(&mut w, &["P", "V", "Dead"]));
    s.step(&mut w, 0.5);
    assert_eq!(w.get_field(a, id(&w, "P"), "x"), Ok(Value::Float(30.0)));
    assert_eq!(w.get_field(b, id(&w, "P"), "x"), Ok(Value::Float(0.0)));
    assert_eq!(s.names().collect::<Vec<_>>(), ["movement"]);
}

#[test]
fn structural_changes_apply_after_the_rule() {
    let (mut w, mut s) = load(
        "component A { n = 0 } component B {} component C {}
         rule one for A { add B remove C if has B { A.n = -1 } else { A.n = 1 } }
         rule two for A, B without C { A.n += 10 }",
    );
    let e = spawn(&mut w, &["A", "C"]);
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(e, id(&w, "A"), "n"), Ok(Value::Int(11)));
    assert!(w.has(e, id(&w, "B")) && !w.has(e, id(&w, "C")));
}

#[test]
fn despawn_does_not_stop_the_body() {
    let (mut w, mut s) = load(
        "component A { n = 0 } component Log {}
         rule r for A { despawn add Log A.n = 1 / A.n }",
    );
    let e = spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    assert!(!w.is_alive(e));
    assert_eq!(runtime_errors(&w).len(), 1); // `despawn` sonrasındaki deyim çalıştı
}

#[test]
fn and_or_short_circuit() {
    let (mut w, mut s) = load(
        "component A { n = 0, ok = false }
         rule r for A { A.ok = A.n == 0 or 1 / A.n > 0 if A.n != 0 and 1 / A.n > 0 { A.ok = false } }",
    );
    let e = spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(e, id(&w, "A"), "ok"), Ok(Value::Bool(true)));
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn runtime_error_stops_only_that_entity() {
    let (mut w, mut s) = load(
        "component A { d = 0, out = 0 }
         rule r for A { A.out = 1 A.out = 10 / A.d A.out += 1 }",
    );
    let (bad, good) = (spawn(&mut w, &["A"]), spawn(&mut w, &["A"]));
    let a = id(&w, "A");
    w.set_field(good, a, "d", Value::Int(2)).unwrap();
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(bad, a, "out"), Ok(Value::Int(1)));
    assert_eq!(w.get_field(good, a, "out"), Ok(Value::Int(6)));
    let [e] = runtime_errors(&w) else { panic!() };
    assert_eq!((e.rule.as_str(), e.kind, e.entity, e.count),
               ("r", RuntimeErrorKind::DivisionByZero, Some(bad), 2));
}

#[test]
fn int_overflow_is_an_error() {
    for expr in ["A.max + 1", "-A.max - 2", "A.max * 2", "(-A.max - 1) / -1", "(-A.max - 1) % -1", "-(-A.max - 1)"] {
        let (mut w, mut s) = load(&format!(
            "component A {{ max = 9223372036854775807, out = 7 }} rule r for A {{ A.out = {expr} }}"
        ));
        let e = spawn(&mut w, &["A"]);
        s.step(&mut w, 0.1);
        assert_eq!(w.get_field(e, id(&w, "A"), "out"), Ok(Value::Int(7)), "{expr}");
        assert_eq!(runtime_errors(&w)[0].kind, RuntimeErrorKind::IntOverflow, "{expr}");
    }
}

#[test]
fn failed_compile_leaves_the_world_unchanged() {
    let mut w = World::new();
    let errors = compile("component A { x = 0.0 } rule r for A { A.x = 1 }", &mut w).err().unwrap();
    assert_eq!(errors[0].to_string(), "1:46: expected Float, found Int; write 1.0");
    assert_eq!(w.registry.id("A"), None);
    assert!(compile("component A { x = 0.0 } rule r for A { A.x = 1.0 }", &mut w).is_ok());
}

#[test]
fn scripts_drive_rust_components() {
    #[derive(engine_core::Reflect, Default)]
    struct Health { value: i64 }
    let (mut w, mut s) = (World::new(), Schedule::default());
    w.registry.register::<Health>().unwrap();
    compile("rule heal for Health { Health.value += 5 }", &mut w).unwrap().install(&mut s);
    let e = spawn(&mut w, &["Health"]);
    s.step(&mut w, 0.1);
    assert_eq!(w.get::<Health>(e).unwrap().value, 5);
}
```

- [ ] **Step 2:** `cargo test -p engine-script --test rules` → FAIL (`compile` tanımsız)
- [ ] **Step 3:** `Program`, kuralları ve bileşen adı → `ComponentId` haritasını tutar; `install` her kural için bu veriyi `Rc` ile paylaşan bir closure ekler. Int işlemleri `checked_*` kullanır; sıfıra bölme önce denetlenir. Bileşik atamada hata konumu deyimin, diğerlerinde işlecin konumudur
- [ ] **Step 4:** `cargo test -p engine-script` → tümü PASS
- [ ] **Step 5:** Commit: `feat: compile and run script rules`

### Task 7: Olaylar

**Files:** Modify `src/run.rs`, `src/lib.rs`; Test `tests/events.rs`

**Interfaces — Consumes:** Task 6 API'si; `World::{emit, events, query, is_alive, has}`, `Event`
**Produces:** `on`, `emit`, `broadcast` davranışı; Task 6'daki geçici derleme hatası kaldırılır. Yeni genel ad yok.

- [ ] **Step 1: Testleri yaz.** `load`, `spawn`, `id` yardımcıları `tests/common/mod.rs` dosyasına taşınır ve `rules.rs` ile paylaşılır.

```rust
const SRC: &str = "component H { hp = 10 } component Dead {}
    event hit { amount = 1, crit = false } event died {}
    on hit for H without Dead {
        if event.crit { H.hp -= event.amount * 2 } else { H.hp -= event.amount }
        if H.hp <= 0 { emit died }
    }
    on died for H { add Dead }";

fn hit(amount: i64, source: Option<Entity>) -> Event {
    Event { name: "hit".into(), args: vec![Value::Int(amount), Value::Bool(false)], source }
}

#[test]
fn event_reaches_only_its_source() {
    let (mut w, mut s) = load(SRC);
    let (a, b) = (spawn(&mut w, &["H"]), spawn(&mut w, &["H"]));
    w.emit(hit(3, Some(a)));
    w.emit(hit(4, Some(a)));
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    let h = id(&w, "H");
    assert_eq!(w.get_field(a, h, "hp"), Ok(Value::Int(3)));
    assert_eq!(w.get_field(b, h, "hp"), Ok(Value::Int(10)));
}

#[test]
fn event_without_source_reaches_every_match() {
    let (mut w, mut s) = load(SRC);
    let es = [spawn(&mut w, &["H"]), spawn(&mut w, &["H"]), spawn(&mut w, &["H", "Dead"])];
    w.emit(hit(1, None));
    s.step(&mut w, 0.1);
    let h = id(&w, "H");
    assert_eq!(es.map(|e| w.get_field(e, h, "hp").unwrap()),
               [Value::Int(9), Value::Int(9), Value::Int(10)]);
}

#[test]
fn emitted_events_are_handled_next_frame() {
    let (mut w, mut s) = load(SRC);
    let e = spawn(&mut w, &["H"]);
    let dead = id(&w, "Dead");
    w.emit(hit(10, Some(e)));
    s.step(&mut w, 0.1);
    assert!(!w.has(e, dead));
    s.step(&mut w, 0.1);
    assert!(w.has(e, dead));
}

#[test]
fn emit_fills_defaults_in_declaration_order() {
    let (mut w, mut s) = load(
        "component A {} event e { a = 1, b = true, c = \"z\" }
         rule r for A { emit e { c = \"y\", a = 5 } broadcast e }",
    );
    let a = spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    w.swap_events();
    let got: Vec<_> = w.events("e").into_iter().map(|e| (e.args.clone(), e.source)).collect();
    assert_eq!(got, [
        (vec![Value::Int(5), Value::Bool(true), Value::Str("y".into())], Some(a)),
        (vec![Value::Int(1), Value::Bool(true), Value::Str("z".into())], None),
    ]);
}

#[test]
fn malformed_host_events_are_reported_and_skipped() {
    let (mut w, mut s) = load(SRC);
    let e = spawn(&mut w, &["H"]);
    for args in [vec![], vec![Value::Float(1.0), Value::Bool(false)]] {
        w.emit(Event { name: "hit".into(), args, source: Some(e) });
    }
    w.emit(hit(1, Some(e)));
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(e, id(&w, "H"), "hp"), Ok(Value::Int(9)));
    let [err] = runtime_errors(&w) else { panic!() };
    assert_eq!((err.rule.as_str(), err.kind, err.count), ("on hit", RuntimeErrorKind::BadEventArgs, 2));
}

#[test]
fn events_from_dead_entities_are_ignored() {
    let (mut w, mut s) = load(SRC);
    let old = spawn(&mut w, &["H"]);
    w.emit(hit(5, Some(old)));
    w.despawn(old).unwrap();
    let new = spawn(&mut w, &["H"]);
    s.step(&mut w, 0.1);
    assert_eq!(old.index, new.index);
    assert_eq!(w.get_field(new, id(&w, "H"), "hp"), Ok(Value::Int(10)));
    assert!(runtime_errors(&w).is_empty());
}
```

- [ ] **Step 2:** `cargo test -p engine-script --test events` → FAIL (`events are not supported yet`)
- [ ] **Step 3:** Olay işleyicisini yaz. Sistem başında olayları klonla; argümanları olay başına bir kez şemaya göre denetle. `BadEventArgs` konumu `on` kuralının konumu, `entity` olayın `source` değeridir. `emit` alan ifadelerinden biri hata verirse olay gönderilmez
- [ ] **Step 4:** `cargo test -p engine-script` → tümü PASS
- [ ] **Step 5:** Commit: `feat: script events`

### Task 8: Uçtan uca senaryo ve dayanıklılık

**Files:** Create `tests/game.rs`

**Interfaces — Consumes:** genel API; `World::dump`

- [ ] **Step 1: Testleri yaz**
  - `sample_game_is_deterministic`: "Dil Tanımı" örneğini yükler; 3 nesne (`Position`, `Velocity`, `Health`), `Velocity.x` = 1.0, 2.0, 3.0; 120 kare, `dt = 1.0 / 60.0`; her 30 karede bir ikinci nesneye `hit { amount = 40 }`. İki bağımsız çalıştırmanın `dump()` çıktıları eşittir; yalnız ikinci nesnede `Dead` vardır; `runtime_errors` boştur
  - `token_soup_never_panics`: sabit tohumlu LCG (`x = x * 6364136223846793005 + 1442695040888963407`, `wrapping`, üst 32 bit) ile dilin sözcük ve sembollerinden 1–40 belirteçli 20.000 metin üretir; `compile` her biri için panik olmadan döner. Derlenenler, tüm bileşenleri taşıyan bir nesneyle 2 kare çalıştırılır
- [ ] **Step 2:** `cargo test -p engine-script --test game` → PASS beklenir. Yeni davranış eklenmez; başarısızlık önceki görevlerde bir hatadır ve önce onu yeniden üreten küçük test yazılarak düzeltilir
- [ ] **Step 3:** Testin hatayı yakaladığını doğrula: örnekte `add Dead` satırını geçici olarak sil → `sample_game_is_deterministic` FAIL; geri al → PASS
- [ ] **Step 4:** Aynı anda çalıştır, hepsi hatasız: `cargo test --workspace`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo fmt --all --check`; `cargo build -p engine-script --target wasm32-unknown-unknown`
- [ ] **Step 5:** Commit: `test: end-to-end script scenario`

## Sonraki Fazlara Devredilenler

- Faz 3: davranış sözdizimi, `fiber` / `wait`, script'ten nesne oluşturma (`Commands::spawn` gerektirir).
- Karar bekleyen: başka nesneye erişim için `Value`'ya kimlik türü eklenmesi.
