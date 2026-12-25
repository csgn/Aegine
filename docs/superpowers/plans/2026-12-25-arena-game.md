# Tarayıcıda Arena Oyunu Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Çift tıklayınca tarayıcıda açılan tek bir `index.html`: hayatta kalma arenası, yanında oyun sürerken düzenlenebilen kural metni.

**Architecture:** Yeni `examples/arena` crate'i. Oyunun bütün kuralları `arena.script` içindedir. Rust tarafı (`lib.rs`) motoru WebAssembly'ye açar: tuş yönünü alır, kareyi ilerletir, çizilecekleri bir sayı dizisi olarak verir. `page.html` çizimi, tuşları ve düzenleyiciyi içerir. `page` programı hepsini tek dosyada birleştirir.

**Tech Stack:** Rust (edition 2021), `engine-core`, `engine-script`, WebAssembly, düz JavaScript ve Canvas 2D. Yeni dış bağımlılık yok.

**Spec:** Bu dosya.

## Ön deneme

Geçici bir projede motor WebAssembly'ye derlenip Node ile çalıştırıldı:

- Dosya 360 KB, metin olarak gömülünce 480 KB. Tarayıcıdan istediği işlev yok.
- Script yükleme, hata bildirme, `spawn` ve `nearest` çalışıyor.
- 1.500'den fazla nesnenin hepsi her karede en yakınını ararken kare başına 4 ms.
- Rastgele sayı script'te tamsayı işlemiyle üretilebiliyor.

## Oyun

| Öğe | Davranış |
|---|---|
| Oyuncu | WASD, ok tuşları veya parmakla sürükleme. Arenadan çıkamaz. 5 can. Vurulunca 1 saniye hasar almaz |
| Ateş | Otomatik: menzildeki en yakın düşmana saniyede 4 mermi |
| Düşmanlar | Arenanın kenarında doğar, oyuncuya yürür. Normal; hızlı ve zayıf; yavaş ve dayanıklı |
| Dalgalar | Her dalga öncekinden kalabalık. Hızlılar 2., dayanıklılar 4. dalgada başlar. Dalgadaki son düşman ölünce 2 saniye ara |
| Kristal | Ölen düşman bırakır. Yakındaki oyuncuya doğru çekilir, 1 puan verir. 10 saniyede kaybolur |
| Bitiş | Can bitince oyun durur; puan, dalga ve "Play again" görünür |

Düzenleyicide değişen kural oyun sürerken geçerli olur. Hatalı metinde hata satırıyla gösterilir, önceki kurallar sürer.

## Kararlar

| Konu | Öneri | Gerekçe | Elenen |
|---|---|---|---|
| Çıktı | WebAssembly'si gömülü tek `index.html` | Sunucu istemez. Ayrı bir `.wasm` dosyası `file://` ile açılan sayfada yüklenemez | Birkaç dosya ve yerel sunucu |
| Köprü | Elle yazılmış birkaç işlev | Yalnız sayılar ve bir metin geçiyor | `wasm-bindgen`: yeni paketler ve ek kurulum |
| Kurallar | Tamamı script'te | Örneğin amacı dili göstermek. Eksikler böyle görünür | Bir kısmı Rust'ta |
| Sayfanın kullandığı bileşenler | Rust'ta `derive(Reflect)` ile | Script düzenlenince sayfanın okuduğu alanlar kaybolamaz | Hepsi script'te |
| Dile ek | `sqrt(x)` | Düşmanın oyuncuya eşit hızla yürümesi uzaklığı gerektirir, dilde yolu yok. Karekök her platformda aynı sonucu verir | `sin`/`cos`: sonucu platforma göre değişebilir, gerek yok |
| Rastgelelik | Script'te, başlangıç sayısı sayfadan | Aynı sayı ve aynı tuşlar aynı oyunu verir | Dile `random` eklemek |
| Zaman | Sabit 1/60 saniyelik kareler. Sayfa gecikirse en çok 5 kare telafi, gizli sekmede durur | Oyun hızı ekrana bağlı değil | Ekran hızıyla değişen `dt` |
| Sayfanın dili | İngilizce | Depodaki belgeler ve script ile aynı | Türkçe |
| Üretilen `index.html` | Depoya girmez, `target/arena/index.html` | Her değişiklikte yarım MB eklenirdi | Depoya eklemek |

## Global Constraints

- Yeni dış bağımlılık yok. `engine-core` ve `engine-script`, `arena`'yı bilmez; `engine-script` WebAssembly'ye derlenmeye devam eder.
- Sayfa ağa istek göndermez, hiçbir şey saklamaz.
- Düzenleyiciye yazılan hiçbir metin sayfayı durdurmaz. Metin ve hata iletileri sayfaya yalnız `textContent` ile yazılır.
- Kod, yorumlar, belgeler ve sayfa İngilizce.
- Test önce yazılır; her görev bir commit ile biter. Bütün denetimler (`checks.yml`) geçer.

## Kapsam Dışı

Ses, resim dosyaları, seviye atlama ve silah seçimi, kayıt ve skor tablosu, çok oyunculu, sayfayı internete koyma (GitHub Pages).

## Review Focus

1. **Düzenleyicide sonsuz döngü veya her karede binlerce `spawn`:** sayfa yanıt vermeye devam eder, hata görünür, kural düzeltilince oyun toparlanır. (Görev 2 ve 4)
2. **Script'ten oyuncunun, `Game` nesnesinin veya tüm kuralların silinmesi:** çizim boş kalabilir, sayfa çökmez, "Restart" çalışır. (Görev 2)
3. **Sonsuz veya sayı olmayan konumlar:** çizim atlar, sonraki kareler etkilenmez. (Görev 2 ve 4)
4. **Tuş basılıyken pencere odağı kaybolur, sekme gizlenir veya düzenleyiciye geçilir:** oyuncu kendi kendine yürümez, düzenleyicide yazılan harfler oyuncuyu oynatmaz, dönüşte oyun hızlanmaz. (Görev 4)
5. **Küçük telefon ekranı, dokunma, yüksek çözünürlük:** arena bütünüyle görünür, sürükleme sayfayı kaydırmaz. (Görev 4)

---

### Task 1: `sqrt`

**Files:** Modify `crates/engine-script/src/{parser,ast,check,code,run}.rs`, `LANGUAGE.md`, `tests/language.rs`; `CHANGELOG.md`.

**Interfaces — Produces:** ifade `sqrt(e)`: `Float` alır, `Float` verir. Negatif sayıda "not a number". `sqrt` ayrılmış sözcük olur.

- [ ] Testler: `sqrt(9.0)` 3.0 eder; `sqrt(9)` "expected Float, found Int; write 9.0" hatası verir; `sqrt(-1.0)` kendine eşit değildir; `component sqrt {}` hatadır; öncelik testi `-sqrt(a) * 2.0`. Çalıştır, düştüğünü gör.
- [ ] Uygula. Kılavuza ekle; "There are no functions" cümlesini düzelt.
- [ ] Bütün testler. Commit: `feat: add sqrt to scripts`.

### Task 2: Oyunun Rust tarafı

**Files:** Create `examples/arena/Cargo.toml` (`crate-type = ["cdylib", "rlib"]`), `examples/arena/src/lib.rs` (`Arena`), `examples/arena/src/web.rs` (dışa açılan işlevler), `examples/arena/tests/arena.rs`. Modify kök `Cargo.toml`.

**Interfaces — Produces:**

- Bileşenler: `Position { x, y }`, `Body { kind: Int, radius }`, `Health { value: Int, max: Int }`, `Player { move_x, move_y }`, `Game { seed: Int, score: Int, wave: Int, over: Bool }`. Türü yazılmayanlar `Float`.
- `Body.kind`: 0 oyuncu, 1 normal, 2 hızlı, 3 dayanıklı, 4 mermi, 5 kristal.
- `Arena::new(script: &str, seed: u32) -> Result<Arena, String>`: tek `Game` nesnesi oluşturur; gerisini script yapar.
- `Arena::load(&mut self, script: &str) -> Result<(), String>`: hatada önceki sürüm sürer.
- `Arena::step(&mut self, move_x: f64, move_y: f64)`: 1/60 saniye. Uzunluğu 1'i aşan yön kısaltılır.
- `Arena::draw(&self, out: &mut Vec<f32>)`: her nesne için `kind, x, y, radius, health / max`. Sonlu olmayan değerli nesneler atlanır.
- `Arena::errors(&self) -> String`: çalışma hataları, satır başına bir.
- `web.rs`: `text(len) -> *mut u8` (JavaScript'in yazacağı alan), `restart(seed)`, `load()`, `step(x, y)`, `draw()`/`draw_len()`, `message()`/`message_len()`, `score()`, `wave()`, `over()`. `unsafe` yok: dönen adresler motorun tuttuğu `Vec`'lere aittir ve bir sonraki çağrıya kadar geçerlidir.

- [ ] Testler, kısa script'lerle: yön oyuncuya ulaşır ve kısaltılır; `draw` alan sırası; sonsuz konum atlanır; hatalı `load` eskiyi korur ve satır numarası verir; `Player`'ı yeniden bildiren script hata alır; boş script, `Game`'i silen script ve sonsuz döngü 100 kare boyunca panic üretmez, sonraki doğru `load` ile düzelir.
- [ ] Uygula. `cargo build -p arena --target wasm32-unknown-unknown` geçer.
- [ ] Commit: `feat: run the engine in a browser`.

### Task 3: Oyunun kuralları

**Files:** Create `examples/arena/arena.script`. Modify `examples/arena/tests/arena.rs`.

**Interfaces — Consumes:** Görev 1 ve 2. Arena 40 × 24 birim, merkez (0, 0).

- [ ] Testler, gerçek script'le, `ARENA` sabiti üzerinden:
  - Başta bir oyuncu, 5 can, dalga 1.
  - Sağa 60 kare yürüyen oyuncu sağa gider; 600 kare sonra hâlâ arenanın içindedir.
  - Hareketsiz oyuncu 3 dakika içinde yenilir; sonra puan ve dalga değişmez.
  - Düşmandan kaçan basit bir test oyuncusu 2. dalgaya ulaşır ve puan alır.
  - Çapraz ve düz yürüyen düşman aynı hızdadır (%1).
  - Aynı başlangıç sayısı ve aynı tuşlar aynı `draw` çıktısını verir; başka sayı başkasını.
  - 5 dakikalık oyunda çalışma hatası yok, nesne sayısı 1.000'in altında.
- [ ] Script'i yaz. Her kuralın üstünde bir satır açıklama: metin aynı zamanda sayfadaki ders malzemesidir.
- [ ] Commit: `feat: add the rules of the arena`.

### Task 4: Sayfa

**Files:** Create `examples/arena/page.html`, `examples/arena/src/bin/page.rs`. Modify `.github/workflows/checks.yml`, `README.md`, `CHANGELOG.md`, `docs/architecture.md`.

**Interfaces — Produces:** `cargo run -p arena --bin page` WebAssembly'yi derler, `page.html` içindeki yer tutuculara base64 ve script metnini koyar, `target/arena/index.html` yazar ve yolunu basar. Script metni HTML için kaçışlanır.

Sayfa: üstte puan, dalga, can; ortada arena; yanda (dar ekranda altta, kapalı) düzenleyici, altında hatalar. Düzenleme durduktan 0,4 saniye sonra uygulanır. Düğmeler: Pause, Restart, Reset rules. Çizim yalnız Canvas şekilleri; türler renkle ve şekille ayrılır. Hasar ve ölümde kısa parçacıklar; `prefers-reduced-motion` açıksa yok.

- [ ] Test: `page.rs` birim testleri (base64 bilinen değerler, kaçışlama, `</textarea>` içeren script).
- [ ] Sayfayı ve programı yaz. Tasarım için `frontend-design` becerisi.
- [ ] Playwright ile denetle, geçici klasörde: `file://` ile açılır, konsol temiz; tuşlar oyuncuyu oynatır; kural değişince oyun sürerek değişir; hatalı metin satırıyla görünür ve oyun sürer; sonsuz döngüde sayfa yanıt verir; Review Focus 4 ve 5; 390 × 844 ve 1440 × 900 görüntüleri gözle incelenir; kare süresi ölçülür.
- [ ] CI'daki WebAssembly adımına sayfanın derlenmesini ekle.
- [ ] README'ye "Sample game" bölümü ve ekran görüntüsü yerine kısa çalıştırma komutu; CHANGELOG; architecture dosya tablosu.
- [ ] Commit: `feat: add a page for the arena`. Gönder, CI sonucunu gör, `index.html` dosyasını kullanıcıya ver.

Ardından bir alt ajanla bağımsız inceleme (Review Focus ile), bulguların önce testle düzeltilmesi. Oyun yapılırken görülen motor eksikleri `TODO.md`'ye yazılır; `sqrt` dışında motora ek yapılmadan önce onay istenir.
