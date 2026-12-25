# MCP Köprüsü (Faz 4) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Claude Code gibi bir MCP istemcisinin bir Aegine dünyasını okuyabilmesi, değiştirebilmesi, script yükleyebilmesi ve kare kare ilerletebilmesi.

**Architecture:** Yeni `engine-mcp` crate'i. İçindeki `Server`, bir satırlık bir JSON-RPC iletisini bir `World` ve `Schedule` üzerinde işler ve yanıt satırını döndürür; giriş/çıkış yapmaz, bu yüzden bütün testler doğrudan onu çağırır. Aynı crate'teki `aegine-mcp` programı verilen script dosyalarını yükler ve `Server`'ı stdin/stdout'a bağlar.

**Tech Stack:** Rust (edition 2021), `engine-core`, `engine-script`, mevcut `serde_json`. Yeni dış bağımlılık yok.

**Spec:** Bu dosya ve MCP belirtimi: [2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28), [2025-11-25](https://modelcontextprotocol.io/specification/2025-11-25).

## Kararlar

| Konu | Öneri | Gerekçe | Elenen |
|---|---|---|---|
| Protokol kodu | Elle, `serde_json` ile | Gereken bölüm dört istekten oluşur. Resmî Rust kütüphanesi `rmcp` asgari ayarla 60 kadar paket ve eşzamansız çalışma ortamı (tokio) getirir; motorun bugün toplam 12 paketi var | `rmcp`. Protokol ileride büyürse (HTTP, abonelik) yeniden değerlendirilir |
| Bağlantı | Yalnız stdio | İstemci programı kendisi başlatır. Ağ kapısı açılmaz, kimlik doğrulama gerekmez | HTTP |
| Protokol sürümü | 2026-07-28 ile birlikte 2025-11-25 ve 2025-06-18 | Yeni sürüm `initialize` el sıkışmasını kaldırdı; eski istemciler ise onsuz çalışmaz | Tek sürüm |
| Zaman | Dünya durur; yalnız `step` aracıyla ilerler | Aynı çağrılar aynı sonucu verir. Yapay zekânın iki çağrısı arasında saniyeler geçer; o sırada oyun kaçmaz | Gerçek zamanda akan oyun (bkz. Kapsam Dışı) |
| Yazma yetkisi | Varsayılan açık, `--read-only` ile kapanır | Asıl amaç denemek ve değiştirmektir. Değişiklik yalnız bellekteki dünyadadır | Her araç için ayrı yetki |
| Diske yazma | Yok | `load_script` yalnız çalışan sürümü değiştirir. Dosyaları istemcinin kendi araçları düzenler; program değişikliği kendisi alır | Script'i dosyaya kaydetme |
| Çıktı boyu | `query` sayfalı, yanıt en çok 256 KiB | Bütün dünya, modelin bağlamını doldurur | Sınırsız döküm |

## Global Constraints

- Önceki fazların "Global Constraints" bölümleri aynen geçerlidir (tek iş parçacığı, İngilizce hata iletileri ve belgeler, wasm derlemesi `engine-script` için).
- Yeni dış bağımlılık yok. `engine-core` ve `engine-script`, `engine-mcp`'yi bilmez.
- stdout'a yalnız MCP iletileri yazılır. Tanılama stderr'e gider.
- İstemciden gelen hiçbir girdi programı durdurmaz veya panic üretmez.
- Başarısız bir araç çağrısı dünyayı değiştirmez. İstisna: `step`.
- Test önce yazılır; her görev bir commit ile biter.

## Kapsam Dışı

- Gerçek zamanlı akış: oyunun saatle ilerlemesi, `pause`/`resume`. `Server::handle` iki kare arasında çağrılabildiği için host kendi döngüsüne ekleyebilir.
- MCP'nin `resources`, `prompts`, abonelik ve bildirimleri; HTTP; ilerleme bildirimi ve iptal.
- Dünyayı kaydetme ve geri yükleme. Script'i tamamen kaldırma (`load_script` ile boş metin yüklenir).
- Script kaynağını okuma: dosyalar zaten istemcinin önündedir.
- Güvenilmeyen script'lere karşı koruma `engine-script` sınırlarından ibarettir. `TODO.md` "Known problems" altındaki bilinen açıklar burada da geçerlidir.

## Protokol

Bir satır bir iletidir. Yanıt da tek satırdır.

**Yeni sürüm.** `params._meta` içinde `io.modelcontextprotocol/protocolVersion` bulunan istek bu kurala göre işlenir:

- Sürüm `"2026-07-28"` değilse hata `-32022`, `data`: `{"supported":["2026-07-28","2025-11-25","2025-06-18"],"requested":...}`.
- `io.modelcontextprotocol/clientCapabilities` nesne değilse hata `-32602`.
- Her `result` içinde `"resultType":"complete"` ve `_meta["io.modelcontextprotocol/serverInfo"]` bulunur.
- `server/discover` ve `tools/list` sonuçlarında ayrıca `"ttlMs":3600000,"cacheScope":"public"` bulunur.

**Eski sürüm.** `initialize` isteği alındıktan sonra `_meta` sürümü taşımayan istekler eski biçimde yanıtlanır. `initialize`, istenen sürüm `2025-11-25` veya `2025-06-18` ise onu, değilse `2025-11-25` döndürür. İki tür istek aynı süreçte karışık gelebilir.

`initialize` alınmadan gelen ve `_meta` sürümü taşımayan istek (`ping` dışında): `-32602`.

| Method | Sonuç |
|---|---|
| `initialize` | `protocolVersion`, `capabilities: {"tools":{}}`, `serverInfo`, `instructions` |
| `server/discover` | `supportedVersions`, `capabilities`, `instructions` |
| `ping` | `{}` (yeni sürümde bu method yoktur: `-32601`) |
| `tools/list` | Araçlar, hep aynı sırada, tek sayfa |
| `tools/call` | `content: [{"type":"text","text":...}]`, `isError` |

Hatalar:

| Durum | Yanıt |
|---|---|
| Geçersiz JSON | `-32700`, `id: null` |
| Nesne değil, dizi (toplu istek), `jsonrpc` değil `"2.0"`, `method` metin değil | `-32600`; `id` metin veya tamsayıysa o, değilse `null` |
| Bilinmeyen method | `-32601` |
| Bilinmeyen araç, `arguments` nesne değil | `-32602` |
| Araç çalıştı ama iş yapılamadı, argümanlar yanlış | Sonuç, `isError: true` ve ne yapılacağını söyleyen metin |
| `id` olmayan ileti (bildirim) veya istemciden gelen yanıt | Yanıt yok |

Araç sonucu yalnız `content` metnidir; `structuredContent` verilmez, çünkü aynı veriyi iki kez gönderirdi.

## Araçlar

Değerler `World::dump` biçimindedir. Nesne: `{"id":3,"gen":0}`. Boş başvuru: `null`.

| Araç | Argümanlar | Sonuç metni (JSON) |
|---|---|---|
| `describe` | – | `{"frame","time","entities","components":[{"name","fields":[{"name","type","default"}]}],"events":[aynı],"scripts":[ad],"systems":[ad]}` |
| `query` | `with?`, `without?`: ad listesi; `limit?`: 1–1000, varsayılan 50; `after?`: kimlik numarası | `{"total":120,"next":57 veya null,"result":{"entities":[...]}}` |
| `get` | `entities`: 1–1000 nesne | `{"dead":[nesne],"result":{"entities":[...]}}` |
| `errors` | – | `{"runtime":[{"script","rule","line","column","error","entity","count"}],"files":["metin"]}` |
| `spawn` | `components`: `{"Health":{"value":50}}` | `{"entity":nesne}` |
| `set` | `entity`, `components` (yukarıdaki gibi; olmayan bileşen eklenir) | `{"entity":nesne}` |
| `remove` | `entity`, `components`: ad listesi | `{"entity":nesne}` |
| `despawn` | `entity` | `{"entity":nesne}` |
| `emit` | `event`, `fields?`, `to?`: nesne | `{"emitted":"hit"}` |
| `step` | `frames?`: 1–10.000, varsayılan 1; `dt?`: 0 < dt ≤ 1, varsayılan 1/60 | `{"frames":60,"frame","time","entities","stopped":null veya "time limit","errors":[errors.runtime gibi]}` |
| `load_script` | `name`, `source` | `{"loaded":"ad"}`; hata varsa `isError` ve satır başına `ad:satır:sütun: ileti` |

Kurallar:

- `describe`, `query`, `get`, `errors` salt okunurdur (`annotations.readOnlyHint: true`). `--read-only` ile yalnız bunlar listelenir; diğerleri bilinmeyen araç sayılır.
- `query`: sıra kimlik sırasıdır. `total`, `after`'dan bağımsız bütün eşleşmelerdir. `next`, devamı varsa sayfadaki son kimliktir ve `after` olarak verilir.
- Yanıt metni 256 KiB'ı geçerse araç `isError` ile "ask for fewer entities" der. Sınır, metin yazılırken uygulanır: `write_entities`, sınırı aşınca hata veren bir `io::Write`'a yazar.
- Bilinmeyen argüman, bileşen, alan ve olay adları hatadır; ileti yanlış adı ve geçerli adları (en çok 20) söyler.
- Değer dönüşümü, alanın tipine göre: `float` her sayıyı alır. `int`, `i64` sınırında tamsayı alır; `3.0` gibi kesirsiz sayı da olur (en çok 2^53). `entity` canlı bir nesne veya `null` ister. Diğerlerinde JSON tipi aynı olmalıdır.
- `spawn`, `set`, `remove` ve `emit` bütün argümanları önce doğrular, sonra uygular. `remove`, nesnede olmayan bileşeni hata sayar.
- `spawn`, `MAX_ENTITIES`; `emit`, `MAX_PENDING_EVENTS` sınırına uyar.
- `emit` verilmeyen alanlarda bildirimdeki varsayılanı kullanır. Olay sonraki karede okunur; araç açıklaması bunu söyler. Yalnız script'lerin bildirdiği olaylar gönderilebilir.
- `step`, gerçek zamanda 5 saniyeyi geçince iki kare arasında durur ve kaç kare çalıştığını bildirir. Çalışan kare sayısı makineye bağlıdır, o sayıda karenin sonucu değildir.
- `time`, geçen `dt`'lerin toplamıdır. `frame` ve `time` `Server`'da tutulur ve `Server` başlarken 0'dır.

## Arayüz

`crates/engine-script/src/lib.rs`:

```rust
/// The events that scripts in this world declare, sorted by name.
pub fn event_schemas(world: &World) -> Vec<&Schema>;

/// The name of a script given to `load`, for the number in `RuntimeError`.
/// `None` for scripts from `compile`.
pub fn script_name(world: &World, script: u32) -> Option<&str>;

/// The names of all scripts given to `load`, in the order they run.
pub fn script_names(world: &World) -> Vec<&str>;
```

`crates/engine-mcp/src/lib.rs`:

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access { Read, Control }

/// Answers MCP messages about one world. Does no input or output itself.
pub struct Server { /* ... */ }

impl Server {
    pub fn new(access: Access) -> Server;

    /// Handles one message, without its line break. Returns the answer, also
    /// without one, or `None` if the message needs no answer. Call it between
    /// two frames, always with the same world and schedule.
    pub fn handle(&mut self, message: &str, world: &mut World, schedule: &mut Schedule) -> Option<String>;

    /// Problems with script files, which the tool `errors` lists.
    pub fn set_file_errors(&mut self, errors: Vec<String>);
}

/// Answers every line of `input` until it ends. Calls `before` ahead of each one.
pub fn serve(
    server: &mut Server,
    world: &mut World,
    schedule: &mut Schedule,
    input: impl BufRead,
    output: impl Write,
    before: impl FnMut(&mut Server, &mut World, &mut Schedule),
) -> io::Result<()>;
```

Program: `aegine-mcp [--read-only] SCRIPT...`. Dosyaları verilen sırayla `ScriptFile` ile yükler ve her iletiden önce `poll` eder; böylece kaydedilen düzenleme bir sonraki çağrıda etkindir. Script hatası programı durdurmaz, `errors` aracında ve stderr'de görünür. Bir dosya hatası, dosya yeniden hatasız yüklenince listeden kalkar. Bilinmeyen seçenek: stderr'e kullanım bilgisi, çıkış kodu 2. stdin kapanınca çıkış kodu 0.

`load_script` ile bir dosyanın yolu ad olarak verilirse çalışan sürüm değişir; dosya yeniden kaydedilince dosyadaki geçerli olur. Araç açıklaması bunu söyler.

`ScriptFile::poll` bir değişikliği ancak dosya iki çağrı boyunca aynı kalınca yükler. Program bu yüzden, dosya değişmişse her iletiden önce 20 ms arayla iki kez `poll` eder.

## Dosya Yapısı

| Dosya | Sorumluluk |
|---|---|
| `crates/engine-script/src/lib.rs` | Üç yeni okuma fonksiyonu |
| `crates/engine-mcp/src/lib.rs` | `Access`, `Server`, `serve` |
| `crates/engine-mcp/src/protocol.rs` | İleti çözme, iki sürüm, hata kodları |
| `crates/engine-mcp/src/tools.rs` | Araç listesi, şemalar, araçların kendisi |
| `crates/engine-mcp/src/values.rs` | JSON ve `Value` arasında dönüşüm |
| `crates/engine-mcp/src/main.rs` | `aegine-mcp` |
| `crates/engine-mcp/tests/{protocol,tools,program}.rs` | Testler |
| `docs/mcp.md` | Kullanım kılavuzu (İngilizce) |

## Review Focus

- Bozuk, çok derin iç içe veya çok uzun bir satır: hata yanıtı, sonraki satır çalışır (Görev 2, 4).
- Geçersiz tek alan içeren `spawn`/`set`: yarım kalmış nesne veya bileşen kalmaz (Görev 3).
- Eski kuşak kimlik (`gen` farklı): başka nesneye dokunulmaz (Görev 3).
- Sonsuz iş üreten script ile `step`: kare sınırı ve 5 saniye korur (Görev 3).
- Script düzenlenince olayın alanları değişir: `emit` yeni sırayı kullanır (Görev 1, 3).
- Kaydedilen dosya hemen ardından gelen çağrıda etkindir (Görev 4).

---

### Task 1: Script bilgisini okuma

**Files:** Modify `crates/engine-script/src/lib.rs`, `src/live.rs`. Test: `crates/engine-script/tests/live.rs`, `tests/events.rs`.

**Interfaces:** Produces: `event_schemas`, `script_name`, `script_names`.

- [ ] **Step 1: Başarısız testleri yaz**
  - `event_schemas_lists_events_of_all_scripts`: `compile` ile `event b { x = 1 }`, `load` ile `event a {}` ve yine `event b { x = 1 }` → adlar `["a", "b"]`; `b` alanı `x`, varsayılan `Int(1)`. Script'siz dünyada boş liste.
  - `event_schemas_follow_an_edit`: `load("s", "event e { x = 1 y = 2 }")`, ardından `event e { y = 2 }` → tek alan `y`. Hatalı bir sürüm yüklenince değişmez.
  - `scripts_have_names`: önce `compile`, sonra `load("one", …)`, `load("two", …)` → `script_name(0)` `None`, `1` `Some("one")`, `2` `Some("two")`, `3` `None`; `script_names` `["one", "two"]`. Çalışma hatası veren script'te `RuntimeError.script` aynı ada götürür.
- [ ] **Step 2:** `cargo test -p engine-script` → derleme hatası: fonksiyonlar yok.
- [ ] **Step 3:** Uygula. Aynı adlı olay iki kaynakta da varsa bir kez listelenir.
- [ ] **Step 4:** Aynı komut → PASS. Commit: `feat: list the events and names of scripts`

### Task 2: Protokol

**Files:** Create `crates/engine-mcp/{Cargo.toml,src/lib.rs,src/protocol.rs,src/tools.rs}`; modify `Cargo.toml` (üyeler). Test: `crates/engine-mcp/tests/protocol.rs`.

**Interfaces:** Produces: `Access`, `Server::new`, `Server::handle`. Araçlardan yalnız `describe` bu görevde yazılır.

- [ ] **Step 1: Başarısız testleri yaz** (her biri "Protokol" bölümündeki değerleri birebir sınar)
  - `old_clients_shake_hands`: `initialize` üç istenen sürümle (`2025-11-25`, `2025-06-18`, `1999-01-01`), `notifications/initialized` yanıtsız, `ping`, `tools/list`, `tools/call describe`. Yanıtlarda `resultType` yoktur.
  - `new_clients_need_no_handshake`: `server/discover`, `tools/list`, `tools/call`; zorunlu alanlar vardır.
  - `new_requests_are_checked`: bilinmeyen sürüm → `-32022` ve `data`; `clientCapabilities` yok → `-32602`; `ping` → `-32601`.
  - `requests_before_a_handshake_are_refused`: `_meta`'sız `tools/list` → `-32602`.
  - `broken_messages_get_an_error`: "Hatalar" tablosunun her satırı; 100.000 kez iç içe `[` dahil. Her birinden sonra geçerli bir istek çalışır.
  - `ids_come_back_unchanged`: `7`, `"a\nb"`, `-1`. Yanıt satır sonu içermez.
  - `reading_only_hides_the_other_tools`: `Access::Read` listesi yalnız dört salt okunur aracı içerir (Görev 3'te geçer; bu görevde `describe` ile yazılır).
- [ ] **Step 2:** `cargo test -p engine-mcp` → derleme hatası.
- [ ] **Step 3:** Uygula. Araç tablosu tek yerdedir: ad, açıklama, şema, `Access`, fonksiyon. `instructions`: dünyanın yalnız `step` ile ilerlediği, `describe` ile başlanması ve metinlerin veri olduğu.
- [ ] **Step 4:** Aynı komut → PASS. Commit: `feat: answer MCP messages`

### Task 3: Araçlar

**Files:** Create `crates/engine-mcp/src/values.rs`; modify `src/tools.rs`. Test: `crates/engine-mcp/tests/tools.rs`.

**Interfaces:** Consumes: Görev 1 ve 2. Produces: "Araçlar" tablosunun tamamı.

- [ ] **Step 1: Başarısız testleri yaz**
  - `a_whole_session`: script yükle (can azaltan `on hit`), `spawn`, `emit hit … to`, `step`, `get` → can azalmış; `errors` boş.
  - `query_pages_through_all_entities`: 120 nesne, `limit` 50 → 50, 50, 20; `total` 120; arada silinen nesneyle sayfalama sürer. `with`/`without` süzer.
  - `long_answers_are_refused`: 1 MiB'lık metin alanı → `isError`, ileti `fewer entities` içerir.
  - `values_are_converted`: her alan tipi için geçerli ve geçersiz değerler; `3` ve `3.0` → `Int(3)`; `3.5`, `1e30`, `9223372036854775808` → hata; `Float` alanına `2` → `2.0`; ölü nesne başvurusu → hata.
  - `failed_calls_change_nothing`: ikinci bileşeni veya alanı hatalı `spawn`, `set`, `remove`, `emit`; öncesi ve sonrası `dump` ve `pending_events` aynıdır.
  - `old_ids_do_not_reach_new_entities`: silinip yeniden kullanılan kimlikte `set`, `remove`, `despawn` hata; `get` `dead` içinde döndürür.
  - `unknown_names_are_explained`: `Healt` → ileti `Healt` ve `Health` içerir. Bilinmeyen argüman adı hatadır.
  - `limits_hold`: `MAX_ENTITIES` nesneden sonra `spawn` hata; `MAX_PENDING_EVENTS` olaydan sonra `emit` hata.
  - `steps_report_what_happened`: 60 kare → `frame` 60, `time` 1,0 (±1e-9); `frames` 0 ve 10.001, `dt` 0 ve 1,5 → hata; sıfıra bölen kural `errors` içinde script adı, satır ve sütunla görünür.
  - `steps_stop_after_a_while`: süre sınırı `Server` içinde teste kapalı bir alan olduğu için birim testi `src/tools.rs` içindedir; sınır 0 iken 100 kare istenir → en az 1 kare, `stopped` `"time limit"`.
  - `emit_follows_an_edited_event`: olay alanlarının sırası `load_script` ile değişir; `emit` doğru alanı doldurur.
  - `a_broken_script_leaves_the_old_one_running`: `isError`, ileti `ad:satır:sütun`; eski kural çalışır.
  - `the_same_calls_give_the_same_world`: aynı 200 çağrı iki ayrı dünyada aynı yanıtları verir.
  - `random_calls_do_not_panic`: sabit tohumla 20.000 rastgele çağrı (geçerli ve bozuk argümanlar karışık). Her yanıt geçerli JSON'dur.
- [ ] **Step 2:** `cargo test -p engine-mcp --test tools` → FAIL: bilinmeyen araç.
- [ ] **Step 3:** Uygula.
- [ ] **Step 4:** `cargo test -p engine-mcp` → PASS. Commit: `feat: inspect and control a world over MCP`

### Task 4: Program ve belgeler

**Files:** Create `crates/engine-mcp/src/main.rs`, `docs/mcp.md`. Modify `src/lib.rs` (`serve`), `README.md`, `docs/architecture.md`, `CHANGELOG.md`, `TODO.md`. Test: `crates/engine-mcp/tests/program.rs`.

**Interfaces:** Consumes: `Server`. Produces: `serve`, `aegine-mcp`.

- [ ] **Step 1: Başarısız testleri yaz** (programı `env!("CARGO_BIN_EXE_aegine-mcp")` ile başlatır)
  - `answers_over_stdio_and_ends_with_its_input`: iki sürümle birer oturum; stdout'taki her satır geçerli JSON-RPC'dir; stdin kapanınca çıkış kodu 0.
  - `picks_up_a_saved_script`: dosya değiştirilir, hemen ardından gelen `describe` yeni bileşeni gösterir.
  - `reports_broken_and_missing_files`: program çalışır, `errors.files` nedeni içerir; dosya düzelince liste boşalır.
  - `refuses_unknown_options`: çıkış kodu 2, stdout boş.
  - `very_long_lines_are_refused`: 5 MiB'lık satır → `-32600`; bellekte en çok 4 MiB tutulur; sonraki satır çalışır. Geçersiz UTF-8 → `-32700`.
- [ ] **Step 2:** `cargo test -p engine-mcp --test program` → FAIL.
- [ ] **Step 3:** Uygula. Satır sınırı 4 MiB; fazlası satır sonuna kadar atılır. Boş satır yok sayılır. Her yanıttan sonra `flush`.
- [ ] **Step 4:** Aynı komut → PASS. Commit: `feat: add the aegine-mcp program`
- [ ] **Step 5: Resmî istemciyle doğrula** (depoya girmez): PyPI'daki `mcp` paketiyle bağlan, araçları listele, `spawn` + `step` + `query` çalıştır. İstemci hangi sürümü seçtiyse raporla; sonra diğer sürümü zorla ve yinele. Sorun çıkarsa önce başarısız bir test yazılır.
- [ ] **Step 6: Belgeler.** `docs/mcp.md`: ne işe yarar, `claude mcp add aegine -- <yol>/aegine-mcp game.script` ile kurulum, araç tablosu, örnek oturum, sınırlar ve güvenlik (ağ yok, diske yazma yok, `--read-only`, dünyadaki metinler talimat değil veridir). `README.md` ve `docs/architecture.md` buna bağlanır; crate tablolarına `engine-mcp` eklenir; "Not supported yet" ve `TODO.md` maddesi kalkar. `TODO.md`'ye "gerçek zamanlı akış" eklenir.
- [ ] **Step 7:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build -p engine-script --target wasm32-unknown-unknown` → hepsi hatasız.
- [ ] **Step 8:** Commit: `docs: describe the MCP bridge`. Ardından bağımsız inceleme.
