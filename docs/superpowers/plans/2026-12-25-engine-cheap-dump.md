# Ucuz Dünya Dökümü Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Dünyanın durumunu, bellekte JSON ağacı kurmadan, doğrudan metin olarak yazmak.

**Architecture:** `engine-core`'a iki yazma fonksiyonu eklenir: biri bütün dünyayı, diğeri seçilen nesneleri yazar. Bileşen ve alan adları her çağrıda bir kez JSON'a çevrilir ve her nesnede yeniden kullanılır. Mevcut `World::dump` aynen kalır; testlerde ve küçük dünyalarda kullanışlıdır, yeni kodun doğruluğu da onunla ölçülür.

**Tech Stack:** Rust (edition 2021), mevcut `serde_json`. Yeni bağımlılık yok.

**Spec:** Bu dosya. `dump` biçiminin mevcut tanımı: `crates/engine-core/tests/inspect.rs`.

## Neden

10.000 nesneli `core/dump` ölçümü: 48 ms, 310.005 bellek ayırma, en çok 50 MiB. Metnin kendisi 1 MiB'tan küçüktür. MCP köprüsü dünyayı bu yolla okuyacak.

Depoya girmeyen bir deneme sürümü, 10.000 nesnede (iki bileşen, sayılar ve nesne başvuruları) aynı makinede ölçüldü:

| Yol | Ortanca |
|---|--:|
| `dump()` | 49,1 ms |
| `dump().to_string()` | 54,8 ms |
| Doğrudan yazma | 1,8 ms |

İki metin bayt bayt aynıydı.

## Kararlar

| Konu | Öneri | Gerekçe | Elenen |
|---|---|---|---|
| Mevcut `dump()` | Kalır, davranışı değişmez | Kullanan kod bozulmaz; yeni kod için bağımsız bir karşılaştırma ölçütüdür | Kaldırmak veya dönüş türünü değiştirmek |
| Çıktı | `&mut impl io::Write` | Dosya, ağ ve `Vec<u8>` aynı kodla çalışır; bütün metni bellekte tutmak gerekmez | Yalnız `String` döndürmek |
| Biçim | `dump().to_string()` ile bayt bayt aynı | Var olan okuyucular çalışır; doğruluk kolay sınanır | Yeni, daha kısa bir biçim |
| Seçme | Nesne listesi alan ikinci fonksiyon | `query` sonucu doğrudan verilebilir; süzgeç dili gerekmez | Bileşen ve alan süzgeci: MCP planında, gerçek gereksinimle kararlaştırılır |

## Global Constraints

- Önceki fazların "Global Constraints" bölümleri aynen geçerlidir (tek iş parçacığı, determinizm, wasm, İngilizce hata iletileri ve belgeler).
- Yeni dış bağımlılık yok. Test önce yazılır; her görev bir commit ile biter.
- `World::dump` çıktısı değişmez.

## Kapsam Dışı

- MCP köprüsü, bileşen veya alan süzgeci, sayfalama.
- JSON'dan dünyayı geri yükleme.
- Yalnız değişenleri yazma.
- `Column` trait'inin değişmesi. Metin alanları okunurken kopyalanmaya devam eder: her metin değeri bir bellek ayırmadır.

## Arayüz

`crates/engine-core/src/inspect.rs`:

```rust
impl World {
    /// Writes what `dump` returns as compact JSON text, without building it in
    /// memory first. Fails only if `out` does.
    pub fn write_json(&self, out: &mut impl io::Write) -> io::Result<()>;

    /// Like `write_json`, but only for these entities, in this order. Leaves out
    /// dead ones.
    pub fn write_entities(&self, entities: &[Entity], out: &mut impl io::Write) -> io::Result<()>;
}
```

`write_json`, `write_entities(&self.query(&[], &[]), out)` çağrısıdır.

### Biçim

`{"entities":[{"components":{"Health":{"value":3}},"gen":0,"id":0}]}`

- Boşluk yoktur. Bileşenler ve alanlar ada göre sıralıdır (`str` sırası). `dump()` da böyledir, çünkü `serde_json::Map` varsayılan olarak sıralıdır.
- Host, `serde_json`'ın `preserve_order` özelliğini açarsa `dump()` sırası değişir, `write_json` sırası değişmez.
- Sayılar ve metinler `serde_json::to_writer` ile yazılır. NaN ve sonsuz `null` olur. Boş başvuru `null`, dolu başvuru `{"gen":0,"id":0}` olur.
- Okunamayan alan (`Reflect` bir değer vermezse) yazılmaz.
- Listede iki kez geçen nesne iki kez yazılır.

## Tasarım

- `struct Labels`: bir bileşenin adı ve sıralı alanları (`Vec<(usize, Vec<u8>)>`: şemadaki sıra ve `"ad":` metni). `BTreeMap<ComponentId, Labels>` içinde, bileşen ilk görüldüğünde kurulur.
- Bileşenlerin ada göre sırası, art arda gelen nesnelerin bileşenleri (`components_of`) aynı olduğu sürece yeniden kullanılır.
- Metin bir `Vec<u8>` tamponunda birikir. Tampon 8 KiB'ı geçtiğinde ve sonda `out.write_all` çağrılır. Böylece host'un `BufWriter` kullanması gerekmez ve bellek kullanımı dünya boyutuyla büyümez.
- Yazma hatasında fonksiyon hemen döner; dünya zaten yalnız okunur.

## Dosya Yapısı

| Dosya | Değişiklik |
|---|---|
| `crates/engine-core/src/inspect.rs` | İki fonksiyon, `Labels` |
| `crates/engine-core/tests/inspect.rs` | Yeni testler |
| `crates/engine-bench/src/scenarios.rs` | `core/write` senaryosu |
| `docs/architecture.md`, `README.md`, `docs/benchmarks.md`, `CHANGELOG.md`, `TODO.md` | Belgeler |

## Review Focus

- Ad ve metinlerde tırnak, ters bölü, satır sonu ve ASCII dışı karakter: geçerli ve aynı JSON (Görev 1).
- Alanı olmayan bileşen, bileşeni olmayan nesne, boş dünya: virgüller doğru yerde (Görev 1).
- `redefine` sonrası alan sırası ve adları: eski sıra kullanılmamalı (Görev 1).
- Yarıda hata veren çıktı: hata döner, çökme olmaz (Görev 1).
- Büyük dünya: bellek kullanımı nesne sayısının metniyle büyümemeli (Görev 2).

---

### Task 1: Doğrudan yazma

**Files:** Modify `crates/engine-core/src/inspect.rs`. Test: `crates/engine-core/tests/inspect.rs`.

**Interfaces:** Produces: "Arayüz"deki iki fonksiyon.

- [ ] **Step 1: Başarısız testleri yaz**
  - `write_json_equals_dump`: sabit tohumlu üreteçle 200 dünya. Her birinde 0–40 nesne; 6 bileşenden rastgele kümeler (biri Rust bileşeni, biri alansız, birinin alan adları ters alfabetik); silinmiş ve yeniden kullanılmış kimlikler. Değerler: `0.1`, `-0.0`, `1e300`, `5e-324`, NaN, sonsuz, `i64::MIN`, `i64::MAX`, `"a \"b\" \\ ü\n\u{1}"`, boş metin, ölü nesneye başvuru, `none`. Metin `dump().to_string()` ile bayt bayt aynıdır.
  - `write_json_writes_an_empty_world`: tam olarak `{"entities":[]}`.
  - `names_are_escaped`: adı `A "q"` ve alanı `ü\n` olan dinamik bileşen; `serde_json::from_slice` sonucu `dump()` ile eşittir.
  - `write_entities_keeps_the_order_and_skips_the_dead`: `[c, ölü, a, c]` listesi için kimlikler `c, a, c`.
  - `write_json_follows_a_redefinition`: `redefine` ile alan sırası ve adı değişir; önce ve sonra `dump().to_string()` ile aynıdır.
  - `write_errors_are_returned`: 10.000 bayttan sonra `ErrorKind::StorageFull` veren bir `io::Write` ve 2.000 nesne; aynı hata döner.
- [ ] **Step 2:** `cargo test -p engine-core --test inspect` → derleme hatası: `write_json` yok.
- [ ] **Step 3:** "Tasarım"a göre uygula.
- [ ] **Step 4:** Aynı komut → PASS. Commit: `feat: write the world as JSON text`

### Task 2: Ölçüm ve belgeler

**Files:** Modify "Dosya Yapısı"ndaki diğer dosyalar.

**Interfaces:** Consumes: `World::write_json`.

- [ ] **Step 1:** `core/write` senaryosu: `core/dump` ile aynı dünya, `io::sink()` içine yazar. `measure.rs` içine test: `writing_the_world_takes_little_memory`: `core/write` çağrı başına 100'den az bellek ayırır ve `core/dump` ortancasının beşte birinden kısadır. Testin, `write_json` geçici olarak `dump()` üzerinden yazıldığında başarısız olduğu görülür.
- [ ] **Step 2:** Ölç. Hedef: `core/write` ortancası `core/dump` ortancasından en az 15 kat kısa. Tutmazsa Callgrind profiliyle nedeni bulunur ve raporlanır.
- [ ] **Step 3:** `docs/architecture.md` ve `README.md`: örneklerde `dump` kalır, büyük dünyalar için `write_json` anılır. `CHANGELOG.md`: "Added" altına iki fonksiyon. `TODO.md`: "Make `World::dump` cheaper" kalkar. `docs/benchmarks.md` yenilenir.
- [ ] **Step 4:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build -p engine-script --target wasm32-unknown-unknown` → hepsi hatasız.
- [ ] **Step 5:** Commit: `docs: describe writing the world as JSON`. Ardından bağımsız inceleme.
