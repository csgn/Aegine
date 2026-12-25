# Mesafeye Göre Arama Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Bir kuralın yakındaki nesneleri veya en yakın nesneyi, bütün nesneleri tek tek dolaşmadan bulması.

**Architecture:** Dile `each` için `by ... within ...` eki ve `nearest` bloğu eklenir. Kural bir karede ilk kez arama yaptığında, süzgece uyan nesnelerin konumlarından bir k-d ağacı kurulur ve o kuralın o karedeki bütün aramaları bunu kullanır. Ağaç kareler arasında saklanmaz; çekirdek (`engine-core`) değişmez.

**Tech Stack:** Rust (edition 2021), mevcut crate'ler. Yeni dış bağımlılık yok.

**Spec:** Mevcut dil: aynı klasördeki önceki fazların "Dil Tanımı" ve "Dil Ekleri" bölümleri. Bu fazın ekleri aşağıdadır; çelişkide bu dosya geçerlidir.

**Ön koşul:** Yaşam döngüsü incelemesinin düzeltmeleri bu plandan önce biter.

## Neden

`game` senaryosunda sürenin %93'ü `Turret.aim` kuralıdır: 50 taret her karede 2.000 düşmanın hepsine bakar (karede 100.000 karşılaştırma, 14,7 ms). Script'te iki kümenin karşılaştırılması ayrıca 300 × 300 ile 400 × 400 nesne arasında `MAX_FRAME_STEPS` sınırına takılır.

## Kararlar

| Konu | Öneri | Gerekçe | Elenen |
|---|---|---|---|
| Konum nedir? | Arama yazılırken alanlar söylenir: `by Position.x, Position.y` | Motor hiçbir bileşeni özel saymaz; Rust ve script bileşenleri aynı çalışır | Sabit bir `Position` bileşeni |
| Boyut | 1, 2 veya 3 `Float` alan | Aynı kod üçünü de karşılar | Yalnız 2B |
| Merkez | Kuralın çalıştığı nesnenin aynı alanları | En sık gereken durum; yazımı kısa | Serbest nokta (kapsam dışı) |
| Veri yapısı | Her kuralda yeniden kurulan k-d ağacı | Hücre boyu ayarı istemez, sınırsız "en yakın"ı da çözer, eskiyen kayıt kalmaz | Izgara: hücre boyu kullanıcıya kalır. Kalıcı dizin: her alan yazımını izlemek gerekir |
| Kural sırasında hareket | Hedeflerin yeri, kuralın o karedeki ilk aramasında okunur ve sabit kalır | Sonuç, nesnelerin işlenme sırasına bağlı olmaz; `each` kümesi de böyledir | Her yazımda ağacı güncellemek |

## Global Constraints

- Önceki fazların "Global Constraints" bölümleri aynen geçerlidir (tek iş parçacığı, determinizm, wasm, script motoru çökertmez, İngilizce hata iletileri).
- Test önce yazılır; her görev bir commit ile biter.
- `by` kullanmayan script'lerin davranışı ve adım sayısı değişmez.

## Kapsam Dışı

- Serbest merkez (`event.x` çevresi, başka nesnenin çevresi). Çevresinde aranacak yer için konumu olan bir nesne doğurulur.
- En yakın N nesne, görüş açısı, engel denetimi, kutu ve dikdörtgen araması.
- Kurallar veya kareler arasında paylaşılan dizin.

## Dil Ekleri

```
component Position { x = 0.0, y = 0.0 }
component Enemy {}
component Dead {}
component Health { value = 3 }
component Bomb { radius = 5.0 }
event hit { amount = 1 }

behavior Turret { target = none, range = 20.0 } for Position {
    rule aim {
        nearest e for Enemy, Position without Dead by Position.x, Position.y within Turret.range {
            Turret.target = e
        } else {
            Turret.target = none
        }
    }
}

rule explode for Bomb, Position {
    each e for Health, Position by Position.x, Position.y within Bomb.radius {
        emit hit { amount = 2 } to e
    }
    despawn
}
```

### Gramer

```
near = "by" NAME "." FIELD { "," NAME "." FIELD }
stmt = ...
     | "each" NAME filter near "within" expr block
     | "nearest" NAME filter near [ "within" expr ] block [ "else" block ]
```

- Yeni ayrılmış sözcükler: `nearest by within`. Alan adı olarak kalabilirler (`event.by` geçerlidir).
- `each` içinde `by` varsa `within` zorunludur. `nearest` içinde `by` zorunlu, `within` isteğe bağlıdır.

### Denetim

- `by` 1 ile 3 alan alır: `expected at most 3 fields after 'by'`.
- Her alan `Float` olmalıdır. Bileşeni hem bloğun hem kuralın `for` listesinde olmalıdır; mevcut iki hata iletisi kullanılır (`'P' is not in this rule's 'for' list`, `'P' is not in the 'for' list of 'e'`).
- `within` ifadesi `Float` olmalıdır.
- `nearest` bloğunun adı ve kuralları `with` ile, `each ... by` bloğununkiler `each` ile aynıdır. `wait` ikisinin içinde de yasaktır; `nearest`'ın `else` bloğunda, `with`'teki gibi kullanılabilir.

### Çalışma kuralları

- Mesafe düz çizgidir: alan farklarının karelerinin toplamı `within` değerinin karesinden büyük değilse nesne içeridedir. Sınır dahildir.
- `each ... by` nesneleri kimlik sırasıyla dolaşır, mesafe sırasıyla değil. `each` gibi, uyuyorsa gövdenin kendi nesnesini de verir.
- `nearest` gövdenin kendi nesnesini vermez. Eşit uzaklıkta küçük kimlik seçilir. Uygun nesne yoksa varsa `else` çalışır.
- Hedeflerin yeri, bu deyimin o kural ve karedeki ilk çalışmasında okunur. Aynı kuralın sonraki yazımları aramayı etkilemez; blok içinde `e.Position.x` ise canlı değerdir.
- Merkez, arama anındaki canlı değerdir. `on end` içinde kaybedilen bileşenin son değeri kullanılır.
- Negatif veya NaN yarıçap hiçbir nesne bulmaz. Sonsuz yarıçap, konumu sonlu bütün nesneleri bulur. NaN veya sonsuz konumlu nesne bulunmaz; merkez böyleyse hiçbir nesne bulunmaz.

### Sınırlar

- Ağacı kuran ilk arama, `MAX_FRAME_STEPS` hesabına nesne başına 1 adım ekler. Her arama, baktığı ağaç düğümü başına 1 adım ekler. Bu adımlar `MAX_STEPS` hesabına girmez: kendiliğinden sonludur ve tek bir aramayla bir gövde durmamalıdır.
- `each ... by`, bir nesne verdiğinde `each` gibi `MAX_STEPS` sayacını sıfırlar.

## Tasarım

`engine-script/src/near.rs`:

```rust
/// Finds entities by distance. The positions are those given to `new`.
pub(crate) struct Points { /* private */ }

impl Points {
    /// Leaves out positions that are not finite. Unused dimensions are 0.
    pub(crate) fn new(points: Vec<([f64; 3], Entity)>, dimensions: usize) -> Points;
    pub(crate) fn len(&self) -> usize;
    /// In id order. Adds how many points were looked at to `steps`.
    pub(crate) fn within(&self, center: [f64; 3], radius: f64, steps: &mut usize) -> Vec<Entity>;
    /// Other than `except`. The lowest id wins a tie.
    pub(crate) fn nearest(&self, center: [f64; 3], radius: f64, except: Entity, steps: &mut usize) -> Option<Entity>;
}
```

Ağaç, sırayla boyutlara göre ortancadan bölünen tek bir dizidir: alt aralığın ortancası düğümdür, solu ve sağı alt ağaçlardır. Bölme `select_nth_unstable_by` ile yapılır; karşılaştırma `total_cmp`, eşitlikte kimliktir. Böylece sıra girdiden bağımsız ve kararlıdır. Özyineleme derinliği `log2(n)` kadardır.

`code.rs`:

- `Near { fields: Vec<(ComponentId, usize)>, center: Vec<Field>, radius: Option<Expr> }`
- `Op::EachStart(Filter, Option<Near>, Pos)`: yeni ek varsa döngü listesi `Points::within` sonucudur.
- `Op::Nearest { filter: Filter, near: Near, otherwise: usize, pos: Pos }`: `Op::Bind` gibi bağlar veya `otherwise`'a atlar.
- İkisinin sabit maliyeti: 1 + yarıçap ifadesi + alan sayısı.

`run.rs`: `Usage.points: BTreeMap<usize, Rc<Points>>`, anahtar op sırasıdır (`Usage.matches` gibi). Alan okuma hatası (`Reflect` bir değeri vermezse) nesneyi ağaca almaz.

## Dosya Yapısı

| Dosya | Değişiklik |
|---|---|
| `engine-script/src/near.rs` | Yeni: `Points` |
| `engine-script/src/ast.rs`, `parser.rs`, `check.rs`, `code.rs`, `run.rs` | Yeni sözdizimi ve op'lar |
| `engine-script/tests/near.rs` | Yeni |
| `engine-bench/src/scenarios.rs`, `game.script` | Yeni senaryolar, oyunun yeni aramayı kullanması |

## Review Focus

- Binlerce nesne aynı noktadadır: ağaç dengeli kalmalı, sonuç doğru olmalı (Görev 1).
- Çok büyük koordinatlar (1e200): kare alma taşar; çökme veya yanlış "bulundu" olmamalı (Görev 1).
- Kural, dolaşırken hedefleri hareket ettirir: sonuç nesne sırasına bağlı olmamalı (Görev 3).
- Çok sayıda nesne aynı karede geniş yarıçapla arar: kare sınırı devreye girmeli, motor kilitlenmemeli (Görev 3).
- Canlı düzenlemede alan sırası değişir: arama doğru alanı okumalı (Görev 3).

---

### Task 1: `Points`

**Files:** Create `crates/engine-script/src/near.rs` (testleriyle). Modify `lib.rs` (`mod near;`).

**Interfaces:** Produces: "Tasarım"daki `Points` imzaları.

- [ ] **Step 1: Başarısız testleri yaz**
  - `finds_the_same_as_a_full_search`: sabit tohumlu üreteçle 1, 2 ve 3 boyutta 0–300 nokta, 2.000 arama. `within` ve `nearest`, bütün noktaları dolaşan sade sürümle aynı sonucu verir. Koordinatlar yarısında 0–9 arası tam sayıdır; eşit uzaklık ve aynı nokta bol olur.
  - `strange_numbers`: NaN ve sonsuz konum bulunmaz. Yarıçap `-1.0` ve NaN boş verir. `f64::INFINITY` bütün sonlu noktaları verir. `0.0` yalnız aynı noktadakileri verir. `1e200` ile `-1e200` arasındaki nokta `1.0` yarıçapta bulunmaz.
  - `nearest_skips_itself`: tek nokta kendisiyse `None`.
  - `looks_at_few_points`: 10.000 noktalı 2 boyutlu ızgarada `nearest` 200'den az adım ekler; 10.000 nokta aynı yerdeyken yarıçap dışındaki bir merkez için `within` 200'den az adım ekler.
- [ ] **Step 2:** `cargo test -p engine-script --lib near` → derleme hatası: `Points` yok.
- [ ] **Step 3:** "Tasarım"a göre uygula. Alt ağaç, bölme düzlemine uzaklığın karesi en iyi uzaklıktan büyükse atlanır; eşitse atlanmaz (küçük kimlik kuralı).
- [ ] **Step 4:** Aynı komut → PASS. Commit: `feat: find points by distance`

### Task 2: Sözdizimi ve denetim

**Files:** Modify `ast.rs`, `parser.rs`, `check.rs`. Test: aynı dosyaların birim testleri.

**Interfaces:** Produces: `ast::Near { fields: Vec<(Name, Name)>, radius: Option<Expr> }`; `StmtKind::Each` alanı `near: Option<Near>`; `StmtKind::Nearest { name, with, without, near, then, otherwise }`.

- [ ] **Step 1: Başarısız testleri yaz:** "Dil Ekleri" örneği hatasız denetlenir. Şu girdiler, konumlarıyla birlikte tek hata verir: `by` içinde 4 alan; `Int` alan; bloğun `for` listesinde olmayan bileşen; kuralın `for` listesinde olmayan bileşen; `within 5` (`expected Float, found Int; write 5.0`); `each` için eksik `within`; `nearest` için eksik `by`; blok içinde `wait`. `component within {}` reddedilir, `component A { within = 1, by = 2 }` geçer.
- [ ] **Step 2:** `cargo test -p engine-script --lib` → FAIL.
- [ ] **Step 3:** Uygula. `nearest` sözcüğü deyim başında tanınır.
- [ ] **Step 4:** Çalıştır → PASS. Commit: `feat: syntax for searches by distance`

### Task 3: Çalıştırma ve sınırlar

**Files:** Modify `code.rs`, `run.rs`. Test: `crates/engine-script/tests/near.rs`, `tests/live.rs`.

**Interfaces:** Consumes: Görev 1 ve 2. Produces: `Op::Nearest`, genişletilmiş `Op::EachStart`.

- [ ] **Step 1: Başarısız testleri yaz**
  - `nearest_finds_the_target_or_takes_else`: menzil içinde iki, dışında bir düşman; en yakını seçilir. `Dead` olunca diğeri, sonra `else`.
  - `each_within_visits_in_id_order`: ziyaret sırası bir alanda biriktirilir; kimlik sırasıdır, sınırdaki nesne dahildir, gövdenin nesnesi dahildir.
  - `searches_match_a_full_search`: rastgele 200 nesne; aynı işi `each` ve mesafe hesabıyla yapan kural ile birebir aynı `dump`.
  - `targets_stay_where_the_first_search_saw_them`: her nesne en yakınına doğru ilerler ve arama yapar; nesnelerin doğma sırası ters çevrildiğinde konumların kümesi aynıdır.
  - `works_in_on_end_and_fibers`: ölen nesnenin son konumu çevresinde arama; `wait` sonrası arama güncel konumları görür.
  - `rust_components_work`: `#[derive(Reflect)]` ile tanımlanmış konum.
  - `wide_searches_stop_at_the_frame_limit`: 3.000 nesne, sonsuz yarıçapla birbirini arar: `TooManyFrameSteps`; kare süresi sınırlıdır ve sonraki kare çalışır.
  - `tests/live.rs` içinde `an_edited_component_is_searched_by_the_right_field`: alan sırası değiştirilip yeniden yüklenir.
- [ ] **Step 2:** `cargo test -p engine-script --test near` → FAIL.
- [ ] **Step 3:** Uygula. `check_steps` ile aynı sınır, aramadan sonra gövde içinde de denetlenir (`EachNext`'teki `body_limit` kuralı).
- [ ] **Step 4:** Çalıştır → PASS. `by` kullanmayan 6.000 rastgele script'in durum özeti değişiklikten öncekiyle aynı. Commit: `feat: search by distance`

### Task 4: Oyun, rapor ve belgeler

**Files:** Modify `engine-bench/src/game.script`, `scenarios.rs`, `docs/architecture.md`, `docs/benchmarks.md`, `README.md` (gerekirse), `CHANGELOG.md`, `TODO.md`.

- [ ] **Step 1:** `game.script` içindeki `Turret.aim` `nearest`, `collide` `each ... by` kullanır. Eski ve yeni script'in 300 karelik `dump` çıktıları, `Turret.best` alanı dışında aynıdır. Fark çıkarsa nedeni yazılır; tek beklenen neden sınır karşılaştırmasıdır (`<` yerine `<=`).
- [ ] **Step 2:** Yeni senaryolar: `script/nearest` (2 boyutta 2.000 nesnenin her biri en yakınını bulur) ve `script/within` (aynı küme, ortalama 10 komşu).
- [ ] **Step 3:** Ölç. Hedef, aynı makinede dönüşümlü ölçümle: `Turret.aim` en az 10 kat hızlı, `game` ortancası 5 ms'den az. Tutmazsa Callgrind profiliyle nedeni bulunur ve raporlanır.
- [ ] **Step 4:** `docs/architecture.md`: "Working with other entities" içine iki yeni satır ve kısa bir örnek; "Not supported yet" içindeki uzamsal dizin maddesi yerine serbest merkez sınırı. `TODO.md`'den "Add a spatial index" kalkar, `CHANGELOG.md`'ye `each ... within`, `nearest` ve ayrılan sözcükler eklenir. Rapor yenilenir.
- [ ] **Step 5:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build -p engine-script --target wasm32-unknown-unknown` → hepsi hatasız.
- [ ] **Step 6:** Commit: `docs: describe searching by distance`. Ardından bağımsız inceleme.
