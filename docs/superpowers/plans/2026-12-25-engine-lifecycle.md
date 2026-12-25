# Yaşam Döngüsü (Bitiş Tepkisi ve Uyanma Sırası) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Bir nesne süzgeçten çıktığında script'in tepki vermesi ve bekleyen fiber'ların her kare işlem harcamaması.

**Architecture:** `World`, bir süzgece giren ve süzgeçten çıkan nesneleri izleyen kayıtlar tutar ("izleyici"). `on end` kuralı çıkanları, son değerleriyle birlikte kendi sırasında işler. Fiber'lar aynı izleyiciyle nesne giriş çıkışını öğrenir ve yalnız süresi dolanları uyandırır; her kare bütün nesneleri sorgulamaz.

**Tech Stack:** Rust (edition 2021), mevcut crate'ler. Yeni dış bağımlılık yok.

**Spec:** Mevcut dil: aynı klasördeki Faz 2 "Dil Tanımı", Faz 3 "Dil Ekleri" ve ara faz "Dil Ekleri" bölümleri. Bu fazın ekleri aşağıdadır; çelişkide bu dosya geçerlidir. Canlı yükleme davranışı: `docs/architecture.md` "Reloading scripts".

**Ön koşul:** Hot reload incelemesinin düzeltmeleri bu plandan önce biter. Görev 4 aynı dosyaya (`live.rs`) dokunur.

## Alınan Kararlar

| Konu | Karar | Gerekçe |
|---|---|---|
| Bitiş neye bağlı? | Süzgeçten çıkmaya. Bileşenin kalkması, nesnenin silinmesi ve dışlanan bir bileşenin eklenmesi dahildir | Fiber'ın başlama ve durma kuralının aynısı; tek kavram |
| Son değerler okunur mu? | Evet | Ganimeti ölüm yerinde doğurmak, geçici etkiyi geri almak |
| Bitiş iptal edilir mi? | Hayır. Kural, bitişten sonra çalışır | Silinme kesin kalır |
| Kare sayısıyla bekleme? | Eklenmez. `wait` saniye alır, `wait 0.0` bir kare bekler | Kare hızı değişince oyun hızı değişmesin |
| Genel `update`? | Eklenmez. `rule` zaten isteğe bağlıdır | Gereksiz iş yapılmasın |

## Global Constraints

- Önceki fazların "Global Constraints" bölümleri aynen geçerlidir (tek iş parçacığı, determinizm, wasm, script motoru çökertmez, İngilizce hata iletileri).
- Test önce yazılır; her görev bir commit ile biter.
- Mevcut testlerin beklentileri değişmez. Fiber'ların gözlenen davranışı (hangi karede, hangi sırada, hangi hata) aynı kalır.
- İzleyici yokken yapısal değişikliklerin maliyeti artmaz.

## Kapsam Dışı

- Kare sayısıyla bekleme, bekleyişleri karelere dağıtma, `wait until` koşullarını olayla uyandırma (her kare denetlenmeye devam eder).
- Program kapanırken veya `World` bırakılırken bitiş çalıştırma.
- Fiber ilerlemesini kaydetme.

## Dil Ekleri

```
component Position { x = 0.0 }
component Speed { value = 4.0 }
component Enemy {}
component Loot {}

behavior Slow { factor = 0.5 } for Speed {
    fiber run {
        Speed.value *= Slow.factor
        wait 3.0
        remove Slow
    }
    on end { Speed.value /= Slow.factor }
}

on end for Enemy, Position {
    spawn { Loot, Position { x = Position.x } }
}
```

### Gramer

```
rule = ... | "on" "end" [ filter ] block
```

- `filter` diğer kurallardaki gibidir: `behavior` dışında `for` zorunludur.
- Yeni ayrılmış sözcük: `end`. Adı `end` olan bileşen, olay, kural ve değişkenler artık derlenmez. Alan adı olarak kalabilir.
- Kuralın raporlardaki adı `on end`, davranış içinde `Slow.on end`.
- `wait`, `wait until` ve `event.x` kullanılamaz; mevcut hata iletileri geçerlidir. Diğer bütün deyimler kullanılabilir.

### Ne zaman çalışır

- Kural, sırası geldiğinde şu nesneler için çalışır: önceki sırasında süzgece uyan, şimdi uymayan. Nesneler kimlik sırasıyla işlenir.
- Değişikliği kimin yaptığı fark etmez: aynı script, başka script veya Rust kodu.
- Değişiklik kuraldan önceki bir sistemde olduysa aynı karede, sonrakinde olduysa sonraki karede çalışır.
- Kuralın iki sırası arasında süzgece girip çıkan nesne için çalışmaz: kural onu hiç görmemiştir. İki sıra arasında çıkıp geri giren nesne için de çalışmaz. Fiber aynı durumlarda başlamaz ve kesilmez.
- Her kural kendi sırasına göre bakar. Bir nesne, fiber ile `on end` sıralarının arasında çıkıp sonra geri girerse biri değişikliği görür, diğeri görmeyebilir. Belgede uyarı olarak yazılır (Görev 6).
- Kuralın ilk karesinden önce silinen nesne için çalışmaz.

### Gövdede değerler

- Nesnenin süzgeçten çıkarken kaybettiği bileşenin alanları son değerlerini verir.
- Kalan bileşenler canlıdır: okuma ve yazma gerçek nesneye gider. Bitişi geri alma (`Slow` örneği) buna dayanır. Nesne kural çalışmadan öldüyse çıkış anındaki değerler okunur.
- Kaybedilen bileşene yazma, yalnız gövdenin geri kalanında görünür ve sonra atılır. Hata değildir.
- `has X` gerçek durumu söyler. Ölen nesnede hep `false`'tur. `for` listesindeki bir bileşenle iki bitiş ayrılır: `if has Speed { ... }` nesne yaşıyor demektir.
- `self` çıkan nesnedir ve ölmüş olabilir. Ölü nesneye `add`, `remove`, `despawn` ve `emit` etkisizdir; `with self as ...` `else` dalına gider. `spawn`, `broadcast` ve `emit ... to` çalışır.

### Sınırlar

- `on end`, `MAX_FRAME_STEPS` veya `MAX_FRAME_COMMANDS` sınırına ulaşınca o kare durur. Kalan nesneler sonraki kareye kalır. Beklerken süzgece geri giren nesnenin bitişi düşer. Sınırı aşan gövdenin kendisi hata olarak raporlanır ve yinelenmez.
- Diğer çalışma hatalarında yalnız o nesnenin gövdesi durur ve yinelenmez.
- Bekleyen kayıtlar kendiliğinden sınırlıdır: yalnız kuralın gördüğü nesneler için ve nesne başına bir kayıt tutulur.

### Canlı yükleme

- Script değişince, aynı süzgeçli `on end` kuralı izleyicisini korur: gövdesi düzenlense de işlenmemiş bitişler yeni gövdeyle çalışır.
- Süzgeci değişen kural yeni sayılır. Bekleyen eski bitişler düşer.
- Bekleyen son değerler, `World::redefine` ile alanlar gibi dönüşür.

### Rust karşılığı

- Oyun bir sahneyi toplu silerken bitişlerin çalışmasını istemeyebilir (her düşmandan ganimet doğar). `World::forget_ended()` işlenmemiş bitişleri düşürür. Fiber'ları etkilemez.

## Çekirdek Tasarımı

`engine-core/src/watch.rs`:

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WatchId(/* private */);

/// An entity that left a filter.
pub struct Left {
    pub entity: Entity,
    /// One for each component of the filter's `with`, in that order. Empty if the
    /// watch does not keep values.
    pub components: Vec<LastValues>,
}

pub struct LastValues {
    /// Whether the entity lost this component when it left.
    pub lost: bool,
    /// By index of the field.
    pub values: Vec<Value>,
}

impl World {
    /// Entities that match already count as entered.
    pub fn watch(&mut self, with: &[ComponentId], without: &[ComponentId], keep_values: bool) -> WatchId;
    pub fn unwatch(&mut self, id: WatchId);
    /// In id order. Empties the list.
    pub fn take_entered(&mut self, id: WatchId) -> Vec<Entity>;
    /// The one with the lowest id. `None` once all are taken.
    pub fn pop_left(&mut self, id: WatchId) -> Option<Left>;
    pub fn forget_ended(&mut self);
}
```

Her izleyici iki liste tutar: `entered: BTreeSet<Entity>` ve `left: BTreeMap<Entity, Vec<LastValues>>`.

- Nesne süzgece girince: `left` içindeyse oradan silinir, değilse `entered`'a eklenir.
- Nesne süzgeçten çıkınca: `entered` içindeyse oradan silinir, değilse değerleriyle `left`'e eklenir.

Böylece arada girip çıkan veya çıkıp giren nesne hiç kayıt bırakmaz ve listeler büyümez. Bileşenlerin tek tek eklendiği `spawn { A, B }` de `for A without B` kuralında sahte bitiş üretmez.

Her arketip, kendisine uyan izleyicilerin sıralı listesini taşır. Liste arketip kurulurken ve `watch` / `unwatch` çağrılırken hesaplanır. `move_entity` ve `despawn` yalnız iki listenin farkına bakar. Değerler satır taşınmadan önce okunur. `forget_ended`, yalnız `keep_values` izleyicilerinin `left` listesini boşaltır.

Bilinmeyen `WatchId`: `take_entered` boş liste, `pop_left` `None` verir, `unwatch` bir şey yapmaz. Kimlikler yeniden kullanılmaz.

## Dosya Yapısı

| Dosya | Değişiklik |
|---|---|
| `engine-core/src/watch.rs` | Yeni: izleyici listeleri |
| `engine-core/src/world.rs`, `storage.rs` | Arketipte izleyici listesi; taşıma, silme ve `redefine` bildirimi |
| `engine-core/tests/watch.rs` | Yeni |
| `engine-script/src/ast.rs`, `parser.rs`, `check.rs` | `Trigger::End` |
| `engine-script/src/run.rs` | `Start::End`, son değerlerden okuma |
| `engine-script/src/fiber.rs` | Uyanma sırası |
| `engine-script/src/live.rs` | İzleyicilerin korunması ve bırakılması |
| `engine-script/tests/lifecycle.rs` | Yeni |
| `engine-bench/src/scenarios.rs` | `script/end` senaryosu |

## Review Focus

- Aynı kare içinde silinen nesnenin yuvası yeniden kullanılır: eski nesnenin bitişi yeni nesnenin değerlerini okumamalı (Görev 1).
- `on end` gövdesi, kendisini yeniden tetikleyen bir nesne doğurur ve siler: aynı kare içinde sonsuz döngü olmamalı (Görev 3).
- Uzun süren oyunda saat büyür: kısa beklemeler yuvarlama yüzünden bir kare uzamamalı (Görev 5).
- Aşırı yükte çok sayıda bitiş birikir: hiçbiri kaybolmamalı, iki kez çalışmamalı (Görev 4).
- Script defalarca yeniden yüklenir: bırakılmayan izleyiciler birikmemeli (Görev 4).

---

### Task 1: Çekirdekte izleyici

**Files:** Create `crates/engine-core/src/watch.rs`, `crates/engine-core/tests/watch.rs`. Modify `world.rs`, `storage.rs`, `lib.rs`.

**Interfaces:** Produces: "Çekirdek Tasarımı"ndaki bütün imzalar.

- [ ] **Step 1: Başarısız testleri yaz** (`tests/watch.rs`, bileşenler `register_dynamic` ile `A { n = 0 }`, `B {}`)
  - `existing_entities_count_as_entered`: iki uyan nesne, `watch`, `take_entered == [a, b]`, ikinci çağrı boş.
  - `leaving_keeps_the_last_values`: `A.n = 7`, `take_entered`, sonra (1) `remove A`, (2) `despawn`, (3) `without` listesindeki B'yi `add`. Her durumda tek `Left`; `values == [Int(7)]`; `lost` sırasıyla `true, true, false`. `keep_values = false` ise `components` boş.
  - `entities_that_only_pass_through_leave_no_trace`: `take_entered` sonrası doğan, uyan ve silinen nesne; ayrıca çıkıp geri giren nesne. İki liste de boş.
  - `a_reused_slot_is_a_different_entity`: `a` görülür, `n = 1`, silinir; aynı yuvada `b` doğar, `n = 2`. `pop_left` `a` ve `1` verir, `take_entered == [b]`.
  - `archetypes_created_later_are_watched`: izleyiciden sonra ilk kez oluşan bileşen birleşimleri ve 64'ten çok arketiple temizlenme sonrasında kayıtlar doğru.
  - `unwatch_and_forget`: `unwatch` sonrası kayıt yok, kimlik yeniden kullanılmaz; `forget_ended` yalnız değer tutan izleyicinin `left` listesini boşaltır.
- [ ] **Step 2:** `cargo test -p engine-core --test watch` → derleme hatası: `watch` yok.
- [ ] **Step 3:** "Çekirdek Tasarımı"nı uygula. `Reflect` bir alan için `None` verirse şemadaki varsayılan kullanılır.
- [ ] **Step 4:** Aynı komut → PASS. `cargo test --workspace` → PASS.
- [ ] **Step 5:** Commit: `feat: watch entities enter and leave a filter`

### Task 2: Yeniden tanımlamada son değerler

**Files:** Modify `crates/engine-core/src/storage.rs`, `world.rs`. Test: `tests/watch.rs`.

**Interfaces:** Consumes: Görev 1. Produces: `World::redefine`'ın bekleyen `Left` değerlerini de dönüştürmesi.

- [ ] **Step 1: Başarısız test:** `redefining_updates_values_that_wait`: `A { n = 0, m = 5 }`, `n = 7` iken `A` kaldırılır, `A { extra = true, m = 6, n = 0 }` tanımlanır. `pop_left` değerleri `[Bool(true), Int(6), Int(7)]`.
- [ ] **Step 2:** Çalıştır → FAIL: eski sıra `[Int(7), Int(5)]`.
- [ ] **Step 3:** `DynColumn::redefine` içindeki satır dönüşümünü ortak bir fonksiyona çıkar ve iki yerde kullan.
- [ ] **Step 4:** Çalıştır → PASS. Commit: `feat: redefine values of components that were removed`

### Task 3: `on end`

**Files:** Modify `ast.rs`, `parser.rs`, `check.rs`, `run.rs`. Test: `crates/engine-script/tests/lifecycle.rs`.

**Interfaces:**
- Consumes: Görev 1.
- Produces: `Trigger::End`, `Start::End`. Kural, izleyicisini `Rc<Cell<Option<WatchId>>>` içinde tutar ve ilk karesinde kurar. `Body` alanı: `last: Option<&mut Left>`.

- [ ] **Step 1: Başarısız testleri yaz**
  - `removing_a_component_undoes_its_effect`: yukarıdaki `Slow` örneği. 3 saniye sonra `Speed.value == 4.0`, `Slow` yok, hata yok.
  - `the_last_position_survives_death`: `Enemy` `x = 7.5` konumunda ölür; `Loot` `7.5` konumundadır. Nesneyi (1) başka bir kural, (2) Rust'tan `World::despawn` siler.
  - `end_runs_in_the_same_or_the_next_frame`: silen kural `on end`'den önceyse aynı karede, sonraysa sonraki karede; her durumda bir kez.
  - `adding_an_excluded_component_ends_the_match`: `on end for Enemy without Dead` `add Dead` ile bir kez çalışır, sonraki `despawn` ile çalışmaz.
  - `writes_to_a_lost_component_are_dropped`: gövde `A.n += 1` sonrası `A.n`'i başka bir bileşene yazar; okunan değer artmıştır, hata yoktur.
  - `has_tells_death_from_removal`: aynı kural, bileşen kalkınca ve nesne ölünce farklı dala gider.
  - `an_entity_that_was_never_seen_does_not_end`: `spawn { A, B }` ve `on end for A without B` → çalışmaz. İki sıra arasında doğup ölen nesne → çalışmaz.
  - `end_cannot_loop_within_a_frame`: `on end for A { spawn { A } }` ve her karede A'yı silen kural. 10 karede ölçülen bitiş sayısı en çok 10.
  - `end_is_reserved`: `component end {}` reddedilir; `component A { end = 1 }` derlenir. `on end for A { wait 1.0 }` → `'wait' is only available in fibers`.
- [ ] **Step 2:** `cargo test -p engine-script --test lifecycle` → FAIL: `unknown event 'end'`.
- [ ] **Step 3:** Uygula. Alan erişimi, `Field.on == None` ve `last` varken: bileşen `lost` ise son değer; değilse canlı nesne, o da yoksa son değer. `Field.component`'in sırası `filter.with` içinden bulunur. Kural sırası: `take_entered` (yalnız boşaltmak için), sonra `pop_left` döngüsü. Gövdenin komutları sistem bitince uygulandığından döngü kendi kendini besleyemez.
- [ ] **Step 4:** Aynı komut ve `cargo test --workspace` → PASS. Commit: `feat: rules that run when an entity leaves their filter`

### Task 4: Sınırlar ve canlı yükleme

**Files:** Modify `run.rs`, `live.rs`. Test: `lifecycle.rs`, `live.rs` (tests).

**Interfaces:** Consumes: Görev 2 ve 3.

- [ ] **Step 1: Başarısız testleri yaz**
  - `overload_delays_ends_but_loses_none`: 1.000 nesne, gövde yaklaşık 9.000 adım, hepsi aynı karede silinir. `TooManyFrameSteps` raporlanır; birkaç kare sonra kalıcı bir sayaç nesnesine ulaşan toplam tam 1.000. Aynısı `MAX_FRAME_COMMANDS` için: kare sınırına ulaşan gövde sayısı kadar eksik, fazlası değil.
  - `an_edited_end_rule_handles_what_waits`: bitiş beklerken gövde ve bileşenin alan sırası değişir; yeni gövde doğru değerleri okur.
  - `a_new_filter_starts_over`: süzgeç değişince eski bitişler çalışmaz.
  - `reloading_does_not_collect_watches`: 1.000 yükleme sonrası etkin izleyici sayısı ilk yüklemeyle aynı (`World` üzerinde `#[doc(hidden)] pub fn watch_count`).
- [ ] **Step 2:** Çalıştır → FAIL.
- [ ] **Step 3:** Uygula. `check_steps`, `pop_left`'ten önce çağrılır; `TooManyCommands` hatası bu kuralda kareyi bitirir. `Compiled::replace`, süzgeci eşit olan eski `on end`'in izleyicisini devralır, kalanları `unwatch` eder.
- [ ] **Step 4:** Çalıştır → PASS. Commit: `feat: keep pending ends across limits and reloads`

### Task 5: Uyanma sırası

**Files:** Modify `crates/engine-script/src/fiber.rs`, `run.rs`, `live.rs`. Test: `fiber.rs` içi birim testleri, `engine-bench`.

**Interfaces:** Consumes: Görev 1 (`keep_values = false`). Produces: `Fibers` kendi `WatchId`'sini ve saatini taşır.

Tasarım:

- `Fibers.now: f64`, her kare `dt` kadar ilerler. Toplama Kahan yöntemiyle yapılır. Sonlu olmayan `dt` saate eklenmez.
- `Wait::Seconds { due, total }`. `timers: BTreeSet<(Due, Entity)>`; `Due`, `f64::total_cmp` ile sıralanır. Taşma payı `now - due` olur; `tolerance(total)` aynen kullanılır.
- `polling: BTreeSet<Entity>`: `wait until` koşulları ve süresi sıfır olan beklemeler; her kare bakılır.
- Her kare çalışacaklar: yeni girenler + süresi dolanlar + `polling`; kimlik sırasıyla.
- Çıkan nesnenin durumu ve zamanlayıcı kaydı silinir. Biten fiber'ın durumu `None` olarak kalır: nesne yeniden girene kadar başlamaz.
- `MAX_FRAME_STEPS` dolunca çalışamayanların kaydı yerinde kalır, sonraki kare önce onlar denenir (yine kimlik sırasıyla). Zaman hepsi için ilerler.

- [ ] **Step 1: Davranış ölçütünü kur:** değişiklikten önceki motorla 2.000'er rastgele script'in durum özetini kaydet (fiber, `wait 0.0`, iç içe bekleme, silme, yeniden ekleme, `wait until` ve değişken `dt` içersin). Mevcut fiber testleri de ölçüttür.
- [ ] **Step 2: Başarısız testleri yaz**
  - `waiting_fibers_cost_nothing` (`engine-bench`): `script/waiting` senaryosunun ortanca süresi `script/waking`'in %5'inden az ve karede bellek ayırma yok.
  - `short_waits_stay_exact_after_a_long_time`: saat 10.000.000 saniyeden başlatılır; `dt = 1/60` ile `wait 0.5` döngüsü 1.000 turda tam 30.000 kare sürer.
- [ ] **Step 3:** Çalıştır → FAIL.
- [ ] **Step 4:** Uygula.
- [ ] **Step 5:** Testler → PASS. Step 1 özetleri birebir aynı. `script/waking`, eski ve yeni sürüm dönüşümlü ölçülünce en çok %10 yavaş; aşarsa sıfır süreli beklemeleri ayrı bir listede tut ve yeniden ölç.
- [ ] **Step 6:** Commit: `perf: check only the fibers that are due`

### Task 6: Senaryo, rapor ve belgeler

**Files:** Modify `crates/engine-script/tests/game.rs`, `engine-bench/src/scenarios.rs`, `README.md` (gerekirse), `docs/architecture.md`, `docs/benchmarks.md`, `CHANGELOG.md`, `TODO.md`.

- [ ] **Step 1:** `game.rs`: düşman ölür, ganimet ölüm yerinde doğar, yavaşlatma biter ve hız eski değerine döner. İki çalıştırmanın `dump` çıktısı aynı.
- [ ] **Step 2:** `script/end`: karede 1.000 nesne doğar, silinir ve `on end` çalışır.
- [ ] **Step 3:** `docs/architecture.md`: "Lifecycle" bölümü: başlangıç (`fiber`), her kare (`rule`), olay (`on`), bitiş (`on end`) tablosu; bitişte hangi değerin okunduğu; ne zaman olay, ne zaman alan kullanılacağı; sahne silerken `forget_ended`; aynı karede çıkarıp geri ekleme uyarısı. "Life of a fiber" ve "Reloading scripts" güncellenir.
- [ ] **Step 4:** Raporu yenile: `cargo run --release -p engine-bench -- --out docs/benchmarks.md`. `CHANGELOG.md`: Added (`on end`, `World::watch`), Changed (`end` ayrıldı, bekleyen fiber'lar hızlandı).
- [ ] **Step 5:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build -p engine-script --target wasm32-unknown-unknown` → hepsi hatasız.
- [ ] **Step 6:** Commit: `docs: describe the lifecycle of entities`. Ardından bütün dalın bağımsız incelemesi.
