# Script'te Fonksiyonlar ve Rastgele Sayılar Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Script yazarı tekrar eden hesapları `function` ile bir kez yazar ve `random(low, high)` ile rastgele sayı alır. Aynı tohum ve aynı girdi yine aynı oyunu verir.

**Architecture:** Fonksiyon yalnız hesap yapar: parametrelerinden bir değer üretir, dünyayı görmez ve değiştirmez. Denetleyici her fonksiyonun sonuç tipini, en yüksek maliyetini ve derinliğini yükleme anında bulur; böylece çalışırken yeni bir sınıra gerek kalmaz. Rastgele sayı üretecinin durumu dünyada bir kaynaktır (resource).

**Tech Stack:** Rust (edition 2021), `engine-script`, `examples/arena`. Yeni dış bağımlılık yok, `engine-core` değişmez.

**Spec:** Bu dosya.

## Dil

```aegine
component Position { x = 0.0, y = 0.0 }
component Player {}
component Enemy { speed = 2.0 }

function length(x: Float, y: Float) {
    return sqrt(x * x + y * y)
}

function clamp(value: Float, low: Float, high: Float) {
    if value < low { return low }
    if value > high { return high }
    return value
}

rule chase for Enemy, Position {
    nearest p for Player, Position by Position.x, Position.y {
        let dx = p.Position.x - Position.x
        let dy = p.Position.y - Position.y
        let far = clamp(length(dx, dy), 0.001, 1000.0)
        Position.x += dx / far * Enemy.speed * dt
        Position.y += dy / far * Enemy.speed * dt
    }
}

fiber wander for Enemy, Position {
    while true {
        wait random(0.5, 2.0)
        Position.x += random(-1.0, 1.0)
    }
}
```

**Fonksiyon:**

- `function <ad>(<parametre>: <tip>, ...) { ... }`. Tipler: `Int`, `Float`, `Bool`, `Str`, `Entity`. Parametresiz de olabilir.
- Gövde: `let`, `if` / `else if` / `else` ve `return <değer>`. Her yol `return` ile biter; bunu ayrıştırıcı garanti eder. Sonuç tipi `return` değerlerinden bulunur ve hepsinde aynıdır.
- Gövde yalnız parametrelerini ve kendi `let` adlarını bilir. Bileşen alanı, `event`, `has`, `self` ve `dt` kullanamaz; gerekiyorsa parametre olarak verilir.
- Kurallar her fonksiyonu çağırabilir. Bir fonksiyon yalnız kendinden **yukarıda** yazılanları çağırabilir; bu yüzden özyineleme olamaz.
- Fonksiyon yazıldığı script'e aittir. Başka script'te aynı adlı bir fonksiyon olabilir.

**Rastgele sayı:**

- `random(1, 6)`: `Int`, iki uç dahil. `random(0.0, 2.0)`: `Float`, alt uç dahil, üst uç hariç. Uçların tipi aynı olmalı.
- Uçlar ters yazılırsa aynı aralık kullanılır. Uçlar eşitse sonuç o sayıdır.

**Rust:** `engine_script::set_random_seed(world: &mut World, seed: u64)`. Çağrılmazsa tohum 0'dır.

## Kararlar

| Konu | Öneri | Gerekçe | Elenen |
|---|---|---|---|
| Fonksiyonun yetkisi | Yalnız hesap | Yan etkisi olmadığı için sıra, `wait` ve canlı yenileme kuralları değişmez | Alan değiştiren veya `spawn` yapan fonksiyonlar: `for` listesi denetimi ve bekleyen fiber'lar karmaşıklaşır |
| Parametre tipi | `x: Float` | Hata iletilerindeki adlarla aynı. Okuyan tipi hemen görür | `x = 0.0`: isteğe bağlı parametre sanılır. Tipin çağrıdan bulunması: hata yanlış yerde görünür |
| Sonuç tipi | Yazılmaz, bulunur | Bileşen alanları ve `let` de böyle | `-> Float` |
| Çağrı sırası | Yalnız yukarıdakiler | Özyineleme olanaksız, hata iletisi basit | Döngü arama veya çalışırken derinlik sınırı |
| Çalıştırma | Çağrı anında gövde bir kez hesaplanır | Script boyu büyümez | Gövdeyi çağrı yerine kopyalamak: iç içe çağrılarda metin katlanarak büyür |
| Aşırı iş | Yükleme anında hata: bir deyimin çağrılarının toplam maliyeti en çok 10.000 adım (`MAX_STEPS`) | 40 fonksiyonun her biri bir öncekini iki kez çağırırsa 2⁴⁰ işlem çıkar | Çalışırken saymak: her çağrıya yük bindirir |
| Script'ler arası paylaşım | Yok | Canlı yenilemede script'ler arası bağımlılığı büyütür. İhtiyaç görülünce eklenir | Bileşenler gibi ortak |
| Rastgele sayının biçimi | Tek ad, iki sınır | Zar, süre ve konum aynı kalıpla yazılır | `random()`: her kullanım çarpma ve çevirme ister |
| Üretecin durumu | Dünya başına bir sıra (SplitMix64) | Birkaç satır, her platformda aynı sonuç, iki dünya birbirini etkilemez | Nesne başına sıra: daha çok bellek, kaydetmesi zor |
| Varsayılan tohum | Sabit (0) | Tohum verilmeyen oyun ve testler tekrarlanabilir kalır. Oyun isterse saatten tohum verir | İşletim sisteminden tohum: determinizm bozulur |

**Bilinen sonuç:** Sıra ortaktır. `random` kullanan bir kural eklenince diğer kuralların aldığı sayılar da değişir.

## Global Constraints

- Yeni dış bağımlılık yok. `engine-script` `wasm32-unknown-unknown` için derlenir.
- `function`, `return` ve `random` ayrılmış sözcük olur (43 sözcük). Bu uyumsuz bir değişikliktir; `CHANGELOG.md`'de yazılır. Alan adı olarak kullanılabilirler.
- Hiçbir script motoru donduramaz veya çökertemez. İfade derinliği, çağrılan fonksiyonların derinliği dahil en çok 64 (`MAX_DEPTH`).
- Denetleyici bütün hataları satır ve sütunuyla birlikte verir; bir hata başka yanıltıcı hatalar doğurmaz.
- Kod, yorumlar ve belgeler İngilizce, sade dille. Test önce yazılır ve başarısız olduğu görülür; her görev commit ile biter. `checks.yml` geçer.

## Kapsam Dışı

Birden çok değer döndürme, liste, fonksiyonda `while` / `each` / `spawn`, `min` / `max` / `abs` gibi hazır fonksiyonlar (script'te yazılabilir), rastgele durumun `World::dump` ile kaydı, MCP köprüsüne tohum aracı.

## Review Focus

1. **Katlanan veya çok derin çağrılar:** birbirini iki kez çağıran 40 fonksiyon, 10.000 fonksiyonluk zincir, çok parametreli çağrılar. Yükleme hızla hata verir; donma ve yığın taşması olmaz. (Görev 2)
2. **Fiber beklerken fonksiyonu değiştirmek:** `let a = f(1.0) wait 5.0` sırasında `f` başka tip döndürmeye başlarsa eski tipte değer kalmaz, fiber baştan başlar. Yalnız hesap değişirse fiber sürer ve yeni hesap kullanılır. (Görev 3)
3. **`random` uçları:** ters ve eşit uçlar, en küçük ve en büyük `Int`, sonsuz ve sayı olmayan `Float`. Çökme yok, aralık dışına çıkma yok. (Görev 1)
4. **Determinizm:** aynı tohumla aynı sıra; hatalı script yüklemek, `check_script` ve başka dünyalar sırayı değiştirmez. (Görev 1 ve 3)
5. **Fonksiyon içindeki çalışma hatası:** sıfıra bölme fonksiyondaki satırı ve çağıran kuralın adını gösterir; aynı fonksiyonu kullanan iki kural ayrı ayrı görünür. (Görev 2)

---

### Task 1: `random`

**Files:** Create `crates/engine-script/src/random.rs`, `tests/random.rs`. Modify `src/{ast,parser,check,code,run,lib}.rs`, `LANGUAGE.md`, `CHANGELOG.md`.

**Interfaces — Produces:**
- `pub fn set_random_seed(world: &mut World, seed: u64)`
- `random.rs`: `Random` (dünya kaynağı, `Cell<u64>` durum), `Random::next(&self) -> u64`, `int(&self, low: i64, high: i64) -> i64`, `float(&self, low: f64, high: f64) -> f64`
- `ExprKind::Random(Box<Expr>, Box<Expr>)` (`ast` ve `code`), maliyeti 1 + uçlar

- [ ] **Birim testleri** (`random.rs`): tohum 0 için ilk üç `next` değeri SplitMix64'ün bilinen çıktısı: `0xE220A8397B1DCDAF`, `0x6E789E6AA1B965F4`, `0x06C45D188009454F`. `int(1, 6)` 6.000 çağrıda altı sayının her birini 800–1.200 kez verir. `int(i64::MIN, i64::MAX)` ve `int(5, 5) == 5` çalışır, `int(6, 1)` 1–6 verir. `float(1.0, next_up(1.0))` hep `1.0`; `float(2.0, 1.0)` 1–2 arasında; sonsuz ve NaN uçlar paniklemez.
- [ ] **Script testleri** (`tests/random.rs`): aynı tohum aynı alan değerlerini, başka tohum başka değerleri verir; tohum verilmeyen iki dünya aynıdır; hatalı `load` ve `check_script` sonraki sayıyı değiştirmez; `on`, `on end`, `fiber` ve `wait until` içinde çalışır.
- [ ] **Hata testleri:** `random(1, 2.0)` → `expected Int, found Float; use int(...)`; `random(true, false)` → `expected a number, found Bool`; `random(1)` → `expected ',', found ')'`; `component random {}` → `'random' is a reserved word`.
- [ ] Testlerin başarısız olduğunu gör: `cargo test -p engine-script random`.
- [ ] Uygula. `int`: aralık genişliği `u128`, `(next * genişlik) >> 64`. `float`: 53 bitlik `[0, 1)` sayısı ile `low + (high - low) * u`; sonuç yuvarlanıp `high` olursa bir önceki `Float`. Kaynak yoksa `RuleSystem::step` başında tohum 0 ile eklenir.
- [ ] `LANGUAGE.md` ("random numbers" yok diyen cümle dahil), CHANGELOG. Bütün testler, Clippy, WebAssembly derlemesi.
- [ ] Commit: `feat: add random numbers to scripts`

### Task 2: Fonksiyonlar

**Files:** Create `crates/engine-script/tests/functions.rs`. Modify `src/{lexer,ast,parser,check,code,run,lib,live}.rs`, `LANGUAGE.md`, `CHANGELOG.md`.

**Interfaces — Produces:**
- `ast::Function { name: Name, params: Vec<(Name, FieldType)>, body: Vec<Step> }`, `Script::functions: Vec<Function>`
- `ast::Step`: `Let(Name, Expr)`, `If(Expr, Vec<Step>)`, `Return(Expr)`. `if`'in gövdesi hep `return` ile bittiğinden `else` gövdesi, `If`'ten sonraki adımlar olarak saklanır.
- `ExprKind::Call(Name, Vec<Expr>)`; `code::ExprKind::Call(Rc<code::Function>, Vec<Expr>)`
- `code::Function { body: Vec<Step>, cost: usize }`; bir çağrının maliyeti 1 + argümanlar + `cost`
- `Body::eval_with(&self, e: &Expr, locals: &[Value])`; `eval` bunu `frame.locals` ile çağırır

- [ ] **Davranış testleri:** yukarıdaki örnek script çalışır; `clamp` üç yolu da verir; beş tip parametre ve sonuç olabilir; parametresiz fonksiyon; fonksiyondan fonksiyon; `let far = far(1.0)` geçerlidir (fonksiyon adı ile `let` adı çakışmaz); kural, fonksiyondan önce yazılabilir; `wait f()`, `within f()`, `emit ... to f(e)` ve `if f() {` çalışır; fonksiyonda `random` çalışır.
- [ ] **Hata testleri,** ileti ve konumla:

  | Script | İleti |
  |---|---|
  | bilinmeyen `f(1)` | `unknown function 'f'` |
  | aşağıdaki `g` çağrılır | `'g' is declared further down; a function can only call those above it` |
  | kendisi çağrılır | `a function cannot call itself` |
  | eksik argüman | `'f' takes 2 values, found 1` |
  | yanlış tip | `expected Float, found Int; use float(...)` |
  | gövdede `Position.x`, `self`, `dt`, `event.a`, `has A` | `a function only knows its parameters; pass the value to it` |
  | `return`'ler farklı tipte | `expected Float, found Int; use float(...)` |
  | `return`'süz biten gövde | `expected 'return', found '}'` |
  | `return`'den sonra deyim | `expected '}', found 'let'` |
  | kuralda `return` | `'return' is only available in functions` |
  | deyim olarak `f(1)` | `a function only gives a value; use it in an expression` |
  | `x: Number` | `unknown type 'Number'; use Int, Float, Bool, Str or Entity` |
  | iki `f`, iki `x` | `duplicate function 'f'`, `'x' is already defined` |

  Gövdesi hatalı bir fonksiyonu çağırmak ek hata doğurmaz.
- [ ] **Sınır testleri** (Review Focus 1), her biri 1 saniyenin altında: her biri öncekini iki kez çağıran 40 fonksiyon → çağıran deyimde `this calls too many functions`; 10.000 fonksiyonluk zincir → `nesting is too deep`; 64 derinliğe tam uyan zincir çalışır; art arda 1.000 `if` olan gövde çalışır.
- [ ] **Çalışma hatası testleri** (Review Focus 5): `RuntimeError.pos` fonksiyondaki bölmedir, `rule` çağıran kuraldır; aynı fonksiyonda hata veren iki kural iki kayıt olur.
- [ ] Testlerin başarısız olduğunu gör: `cargo test -p engine-script --test functions`.
- [ ] Uygula. Denetleyici fonksiyonları yazılış sırasıyla denetler ve her biri için imza (parametre tipleri, sonuç), maliyet ve yükseklik saklar; maliyet `saturating_add` ile toplanır. `report` kayıtları `rule` adına göre de ayırır. `at_item` listesine `function` eklenir.
- [ ] `LANGUAGE.md`'ye "Functions" bölümü; "You cannot write functions" cümlesi düzeltilir. CHANGELOG. Bütün denetimler.
- [ ] Commit: `feat: add functions to scripts`

### Task 3: Canlı yenileme ve hız

**Files:** Modify `crates/engine-script/src/live.rs`, `tests/live.rs`; `crates/engine-bench/src/scenarios.rs`; `docs/{architecture,benchmarks}.md`.

**Interfaces:**
- Consumes: Görev 2'deki imzalar. `RuleKey::Fiber`'a `results: BTreeMap<String, FieldType>` eklenir: fiber'ın doğrudan çağırdığı fonksiyonların sonuç tipleri.
- Produces: `script/function` ölçümü; `script/rule` ile aynı işi bir fonksiyon üzerinden yapar.

- [ ] **Testler:** yalnız hesabı değişen fonksiyonu kullanan fiber kaldığı yerden sürer ve sonraki satırda yeni sonucu alır; sonuç tipi `Float`'tan `Int`'e değişen fonksiyonu kullanan fiber (`let a = f(1.0) wait 1.0 if a == a { ... }`) baştan başlar ve hata vermez; fonksiyonu silinen script yüklenmez, eski sürüm sürer; iki script'te aynı adlı fonksiyonlar karışmaz; yeniden yükleme rastgele sırayı başa almaz.
- [ ] Başarısız olduklarını gör, uygula, geçtiğini gör.
- [ ] Ölç: `cargo run --release -p engine-bench -- script/rule script/function script/nearest`. Fonksiyon kullanmayan kurallar önceki rapora göre ölçüm oynaması içinde kalır; kalmazsa nedeni bulunup giderilir. Raporu ve mimari belgesini güncelle.
- [ ] Commit: `feat: keep fibers running when a function changes`

### Task 4: Arena'da kullanım

**Files:** Modify `examples/arena/{arena.script,src/lib.rs,tests/host.rs,tests/rules.rs}`, `TODO.md`, `CHANGELOG.md`.

**Interfaces:** Consumes: `set_random_seed`. `Arena::new(script, seed)` aynı kalır ve tohumu dünyaya verir; `Game.seed` kaldırılır.

- [ ] Testleri uyarla: `Game` artık `score`, `wave`, `over`. Aynı tohum aynı oyunu, farklı tohum farklı oyunu verir (var olan test).
- [ ] `arena.script`: `length` fonksiyonu dört `sqrt(dx * dx + dy * dy)` yerine; doğma yeri `random` ile. `Waves`'ten `seed`, `side`, `along` ve `roll` kuralı çıkar.
- [ ] Var olan oyun testleri değişmeden geçer (duran oyuncu 15–180 saniyede kaybeder, dikkatli oyuncu en az 3. dalgaya ulaşır).
- [ ] `TODO.md`'den iki madde silinir. Sayfayı derle, geçici klasördeki tarayıcı denetimlerini yinele, gönder, CI sonucunu gör, `index.html` dosyasını kullanıcıya ver.
- [ ] Commit: `feat: use functions and random numbers in the arena`

Ardından bir alt ajanla bağımsız inceleme (Review Focus ile), bulguların önce testle düzeltilmesi.
