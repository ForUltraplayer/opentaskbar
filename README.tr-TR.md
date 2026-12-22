# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Windows için macOS’taki gibi bir dock." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="Masaüstünde OpenTaskbar" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="Yüzen dock" width="100%" />

</div>

OpenTaskbar, Windows görev çubuğunu uygulama simgelerinden oluşan yüzen bir satırla değiştirir. Bir simgenin üzerine geldiğinizde büyür; tıkladığınızda uygulama açılır. Windows 10 ve 11’de çalışır. Uygulamayı istediğiniz klasöre kurmak için MSI kurulum programını kullanın ya da taşınabilir EXE’yi çalıştırın — iki seçenek de yönetici hakkı gerektirmez.

## Onunla neler yapabilirsiniz

- **Açık olanları görün.** Açık pencerelerini görmek için uygulama simgesinin üzerine gelin. Bir pencereye tıklayarak ona geçin ya da önizlemesindeki × ile kapatın.
- **Uygulamalarınızı elinizin altında tutun.** Sabitlemek için uygulamayı dock’a sürükleyin. Simgeleri dolaştırın, ilgili uygulamaları bir grupta toplayın ya da klasör yığını yapın. Sabiti kaldırmak için simgeyi dock’tan sürükleyip çıkarın.
- **Windows denetimlerine ulaşın.** Başlat, Ara, Görev Görünümü ve Geri Dönüşüm Kutusu’nun kendi düğmeleri var. Başlat, Ara ve Görev Görünümü simgelerine kendi renklerini verin ya da temanızla eşleşen hâlde bırakın. Geri Dönüşüm Kutusu, uygulama simgelerinizle aynı boyuttadır; onlar gibi büyür ve canlanır. Windows Jump List’i (sabitlenmiş görevler ve son dosyalar) görmek için uygulamaya sağ tıklayın.
- **İstediğinizde gizleyin.** Her zaman görünür tutmayı, pencere üstünü kapattığında gizlemeyi ya da fareyi kenarına götürdüğünüzde ortaya çıkmayı seçin. Tam ekran oyun ve videolara da yol verir.
- **Size özel hâle getirin.** Ekranın altına, soluna ya da sağına taşıyın; boyutunu, köşelerini ve saydamlığını değiştirin; altı renk temasından birini seçin ya da kendinizinkini ekleyin. Dock’u çok küçük ya da çok büyük yapın, simgelerini ayrıca boyutlandırın ve birbirine yaklaştırın — bkz. [Dock’unuzu özelleştirin](#dockunuzu-özelleştirin). Hatta uygulama simgelerini bile değiştirebilirsiniz — bkz. [Temalar](docs/guides/themes.md).
- **Simgelerinizi canlandırın.** Simgelerin ne kadar büyüyeceğini ayarlayın; üzerlerine geldiğinizde, açarken, geri yüklerken ya da kapatırken ve uygulama dikkat istediğinde ne olacağını seçin.
- **İşinize yarayan şeyleri bir bakışta görün.** Katalogda 25 yerleşik widget bulunur: saat ve tarih, hava durumu, gün ilerlemesi, kronometre, geri sayım, sistem istatistikleri, ağ hızı, pil, Bluetooth pili, depolama, dokuz AI kota sağlayıcısı, medya, ses, hızlı ayarlar, klavye düzeni, odak, ekran görüntüsü. Folder Stacks ve App Groups yalnızca dock’a özgü yardımcılardır; Show Desktop bir shell eylemidir. Dinamik olarak yüklenen [özel widget’lar](docs/guides/custom-widgets.md) da ekleyebilirsiniz. Her AI kotasını logosuna ve 5 saatlik sınırda kalan miktara küçültmek için **Kompakt AI kullanımı**’nı açın; genişletmek için üzerine gelin. **Kompakt medya** medya widget’ı için aynı şeyi yapar: albüm kapağına ve müzikle hareket eden bir ses dalgasına küçülür; başlığı, sanatçıyı ve kalan süreyi göstermek için açılır.
- **Tüm ekranınızı kullanın.** Dock alttayken en üst düzeye çıkarılmış pencereler, Windows görev çubuğundan kısa olsa bile tam dock’un üstünde biter ve onu yeniden boyutlandırdığınızda birlikte hareket eder.
- **Her ekranı kullanın.** Her monitörde bir dock bulundurun ya da ekranın üstündeki isteğe bağlı şeridi kullanın.
- **Dokunma ve kalem de çalışır.** Açmak için dokunun, bağlam menüsü için uzun basın, yeniden sıralamak için sürükleyin; dock, Dynamic Island ve flyout’larda iki parmakla kaydırın ve sallayarak kaydırın. Kalemler, üzerine gelme dahil hassas temaslar olarak davranır. Settings penceresi klasik dokunma-fare davranışını korur.
- **Görev çubuğunuzu asla kaybetmeyin.** OpenTaskbar kapanırsa ya da çökerse normal Windows görev çubuğu kendiliğinden geri gelir. İstediğiniz zaman `OpenTaskbar.exe --restore` ile de geri yükleyebilirsiniz.

<div align="center">

| Dock ayarları | Temalar |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Dock ayarları" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Tema galerisi" width="460" /> |

</div>

## Dock’unuzu özelleştirin

Değişiklikler, dock çalışırken uygulanır.

| Ayar | Nerede | Seçebilecekleriniz |
| :--- | :--- | :--- |
| **Dock boyutu** | Ayarlar → Dock | Ekstra küçük, Küçük, Kompakt, Orta, Büyük ya da Ekstra büyük |
| **Görev çubuğu ölçeği** | Ayarlar → Dock | Seçilen boyutun %50–150’si, %1’lik adımlarla. Standarttan ince dock’lar; widget’ları, boşlukları ve göstergeleri de kalınlıkla birlikte küçültür |
| **Simge boyutu** | Ayarlar → Dock | %70–120, dock’un boyutu değişmeden |
| **Simge aralığı** | Ayarlar → Dock | −16 px’e kadar; simgeleri birbirine değmeden yaklaştırır |
| **Kompakt AI kullanımı** | Ayarlar → Dock | AI kota widget’larını üzerlerine gelene kadar daraltır. Varsayılan olarak kapalı |
| **Kompakt medya** | Ayarlar → Dock | Medya widget’ını albüm kapağına ve çalınanları izleyen bir ses dalgasına daraltır. Başlığı, sanatçıyı, kalan süreyi ve oynatma düğmelerini görmek için üzerine gelin. Varsayılan olarak kapalı |
| **Başlat, Ara ve Görev Görünümü renkleri** | Ayarlar → Dock, **Başlat Düğmesi ve Fare** altında | Herhangi bir renk. **×** ya da **Sıfırla** temanızı izleyen **Otomatik**’e döndürür |
| **Üzerine gelme büyütmesi** | Ayarlar → Animations | Büyütülmüş boyut (%200’e kadar), yakındaki simgelere yayılma, hız ve kaldırma |
| **Tıklama basışı** | Ayarlar → Animations | Simgenin ne kadar içeri basılacağı ya da hiç basılmaması |
| **Fareyle üzerine gelme, başlatma, pencere geri yükleme ve dikkat efektleri** | Ayarlar → Animations | Yok, zıplama, sekme, nabız, sallanma, dönme, jöle, sarsma ya da yanıp sönme; her birinin şiddeti, süresi ve tekrarı ayarlanabilir. Fareyle üzerine gelme efekti, üzerindeyken tekrarlayabilir |
| **Yeni ve kapanan simge efektleri** | Ayarlar → Animations | Yeni simgeler büyüyüp yükselebilir, solabilir, patlayabilir ya da dönebilir; kapanan simgeler küçülüp solabilir, solabilir, düşebilir ya da dönebilir. İkisi de kapatılabilir |
| **Genie pencere geçişi** | Ayarlar → Animations | Dock’tan küçültürken isteğe bağlı pencere animasyonu. Son bir Genie küçültmesi, aynı pencereyi geri yüklerken de canlandırabilir. Kullanılabilir kare yoksa Windows eylemi normal şekilde gerçekleştirir |

Settings penceresi düz ve nötr bir görünüme sahiptir: küçük köşeler, gri odak ve seçim renkleri ve renk örnekleriyle listelenen temalar.

## Fare kısayolları

| Bunu yapın | Ne olur |
| :--- | :--- |
| Dock’un üzerinde `Shift + fare tekerleği` | Simgeler arasında yana kaydır |
| Dock’un üzerinde `Ctrl + fare tekerleği` | Daha hassas şekilde yana kaydır |
| `Orta fare düğmesi + sürükle` | Sığmayan simgeler arasında ilerle |
| `Alt + F4` | Pencere önizlemesini kapat |
| `Esc` | Açık menüyü ya da açılır pencereyi kapat |

## Çalıştırmak

1. [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) sayfasına gidin ve MSI kurulum programını indirin: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (çoğu PC) ya da [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (32-bit Windows).
2. Çift tıklayın ve **Destination Folder** sayfasında istediğiniz klasörü seçin. Yalnızca kullanıcınıza kurulur, bir Başlat menüsü kısayolu ekler ve Ayarlar → Uygulamalar’dan kaldırılabilir. Yönetici haklarına ya da ek yazılıma gerek yoktur.

Hiçbir şey kurmamayı mı tercih ediyorsunuz? Bunun yerine [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (ya da x86 sürümü) indirin ve çift tıklayın — koyduğunuz yerden çalışır. Taşınabilir sürüm yeni sürümleri kendi kendine denetler. Sürümler ayrıca taşınabilir ZIP, Store’a hazır MSIX paketi ve doğrulama için `checksums.txt` (SHA-256) içerir.

Windows 10 (2004 ya da üzeri) veya Windows 11 gerekir. Dil transformları, sessiz dağıtım ve paket yöneticisi notları için bkz. [Kurulum](docs/guides/installing.md).

Dili ya da görünümü değiştirmek için **Ayarlar → Görünüm**’ü açın. Geleneksel Çince (Tayvan) dahil 25 dil vardır; bkz. [Diller](docs/guides/localization.md).

## Gizlilik ve lisans

OpenTaskbar sizin hakkınızda hiçbir şey toplamaz. Taşınabilir sürüm varsayılan olarak güncellemeleri denetler; istemiyorsanız Ayarlar’da kapatın. Bunun dışında yalnızca ihtiyaç duyan bir özelliği (hava durumu gibi) açtığınızda çevrimiçi olur ve kimlik bilgileriniz bilgisayarınızda kalır. Bkz. [PRIVACY.md](PRIVACY.md). MIT lisansı altında ücretsizdir — bkz. [LICENSE](LICENSE).

<details>
<summary><strong>Teknik ayrıntılar (geliştiriciler için)</strong></summary>

Sürüm **v0.3.6-stable** (geliştirme kanalı; kararlı sürümler `vX.Y.Z-stable` olarak yayımlanır). Depo kökü bir Cargo workspace’idir; aşağıdaki tüm komutları oradan çalıştırın.

### Derleyin ve denetleyin

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # dock’u başlat
cargo run --bin OpenTaskBar -- --settings   # yalnızca Settings’i aç

# Dev ve test derlemeleri, workspace crate’leri için yalnızca satır tabloları tutar;
# bağımlılıklar için hata ayıklama bilgisi yoktur (bkz. `[profile.dev]`). Tam bir
# hata ayıkma oturumu için şunu kullanın:
cargo build --profile debugging              # çıktı: artifacts/cargo/debugging/

# CI ile aynı kapılar
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

Derleme için Rust 1.100+ (edition 2024, Windows’ta MSVC) ve kurulum programları için WiX 5.0.2 / Windows SDK gerekir. Üretilen derleme ve paket dosyaları `artifacts/` altında tutulur: Cargo ara dosyaları `artifacts/cargo/`, taşınabilir ve sürümlü release dosyaları `artifacts/release/`, MSI paketleri `artifacts/msi-rust/`, MSIX çalışması ve paketleri `artifacts/msix-rust/`.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# Tekil işlemler (taşınabilir yükü MSI/MSIX’ten önce derleyin).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # release çıktılarını kaldırır, Cargo önbelleğini değil

# Cargo hedef boyutu ve bayat profil temizliği (varsayılan kuru çalıştırma; --yes olmadan).
cargo xtask target status
cargo xtask target clean --dry-run
```

Geliştirme sürümleri otomatik olarak `vX.Y.Z-<8 karakterlik Git HEAD SHA>` kullanır (ör. `v0.3.5-0123abcd`); kararlı sürümler `vX.Y.Z-stable` kullanmaya devam eder. Workspace `X.Y.Z-dev` ya da `X.Y.Z-stable` kullanır; eski `dev.N` etiketleri uyumluluk için kabul edilmeye devam eder. Release iş akışı boş etiket girdisini kabul eder. Açık etiketler; sayısal workspace sürümü, kanal, MSIX kimliği ve commit etiketleri için Git HEAD ile eşleşmelidir. Kaynak sürümü otomatik olarak artırılmaz. Dağıtılan uygulama release etiketini gömer ve aynı tabanlı geliştirme güncellemelerini SHA sırasına göre değil GitHub yayımlanma zamanına göre karşılaştırır. Windows yolları harici paketleme araçları için normalleştirilir; UPX göreli bir ara dosya adında çalışır ve paketlenen EXE’yi terfi etmeden önce doğrular. Yerel release CLI hızlı başarısız olur ve çıktıları `artifacts/` altına yazar. `all` her iki mimariyi de derler. MSI, mimari başına 24 dil transformu içerir; MSIX Microsoft Store gönderimi için imzasızdır. Taşınabilir EXE’ler ve MSI kurulum programları imzasızdır. Manifest oluşturucu, paket yöneticisi hash’lerini doğrulanmış release checksum’larından türetir; release manifesti ve WinGet/Scoop tanımlayıcıları yayımlanan asset’ler yerine 90 günlük bir CI teknik artifact’inde tutulur (tanımlayıcılar `checksums.txt` ve etiketle yeniden üretilebilir). Yayımlama hâlâ sahibi yetkili bir GitHub Actions işlemidir; CLI yayımlamaz. Git; PATH, Git for Windows kayıt defteri, standart kurulum dizinleri ve yaygın taşınabilir/paket yöneticisi konumlarından (GitHub Desktop dahil) otomatik bulunur. Olağandışı bir kurulum için `OPENTASKBAR_GIT`’i mutlak çalıştırılabilir yola ayarlayın. `cargo xtask release doctor` çözümlenen yolu ve sürümü bildirir. Temiz bir Git checkout’ı gerekir: release manifesti kaynak commit’i, etiketi ve her artifact’ın SHA-256’sını kaydeder. Paketleme her artifact’ı doğrular ve doğrulanmış bir ara dizini terfi ettirir; başarısızlıkta önceki etiketli release paketi korunur. Eşzamanlı release komutları çalıştırmayın. Kesintiye uğramış bir çalıştırma `artifacts/release.backup` ya da `artifacts/release.lock` bırakırsa, yedeği kurtarmadan ya da bayat kilidi kaldırmadan önce etkin bir release süreci olmadığını doğrulayın. Tüm hattı yayımlamadan test etmek için Actions → Manual Packaging → full_release’i incelenen branch’te kullanın. WinGet doğrulaması kurulu winget istemcisini kullanır; CI’da yoksa validate-manifests’i yerelde çalıştırın. Eski PowerShell paketleme betikleri emekliye ayrılmıştır.

Testler, kararlı ayar/i18n/shell kurtarma mantığını kapsar; gerçek Windows davranışı için [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md) içindeki el kontrolleri gerekir. Tasarım notları: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Çalışma alanı

Alt dock, üzerinde bulunduğu her monitörde yalnızca görünür çubuğunu ve alt boşluğunu ayırır. Windows, yerli görev çubuğu yalnızca gizliyken onun yüksekliğinden daha azını ayırmaz; bu yüzden OpenTaskbar, dock çalışırken gizlenen görev çubuğunu da otomatik gizlemeye geçirir — dock’un kendisi görünürken bile. Orijinal durum önce kurtarma günlüğüne kaydedilir ve watchdog ya da `--restore` ile geri yüklenir.

### Komut satırı

| Bağımsız değişken | Etkisi |
| :--- | :--- |
| *(yok)* | Tek örnek kilidini al, bekleyen günlüğü onar, ayarları yükle, dock’u çalıştır |
| `--settings` | Yalnızca Settings penceresini aç; kapatılınca çık |
| `--restore` | Görev çubuğu/flyout kurtarma günlüğünü yeniden oynat ve çık |
| `--extract-icons` | stdin/stdout üzerinden sürülen simge çıkarıcı worker’ı |
| `--software-render` | Bu başlatma için yazılım render’ını zorla |
| `--update*` / `action=update*` | Uygulama içi updater’ın işlediği güncelleme-bildirim başlatma bağımsız değişkenleri |

Dosya yöneticisi ya da panel başlatma modları yoktur.

### Veriler nerede saklanır

Her şey `%LOCALAPPDATA%\OpenTaskbar\` altında yaşar:

| Yol | İçeriği |
| :--- | :--- |
| `settings.json` | Tercihler, dock geometrisi, sabitlenmişler, widget kimlikleri, profiller |
| `widget-data.json` | Quick Notes, kurtarılabilir not taslakları, Todo görevleri ve File Drop yol başvuruları |
| `log.txt` | Tanılamalar; `log.old.txt` olarak döndürülür |
| `Themes\` | Kurulu tema paketleri |
| `secrets\` | DPAPI ile korunan sağlayıcı kimlik bilgileri |
| `rust-cache\icon-cache\` | Çıkarılmış simgeler |
| `taskbar-state.txt`, `flyout-positions.txt` | Kurtarma günlükleri |
| `OpenTaskbarWatchdog.exe` | Çökme kurtarması için app EXE’sinden çıkarılan çalışma zamanı watchdog’u |

Bilinmeyen ayar anahtarları kayıtta korunur, geçersiz JSON varsayılanlar geri yüklenmeden önce yedeklenir ve hiçbir sır loga ya da `.otbackup` arşivlerine yazılmaz. Eski ayrı klasör düzeni emekliye ayrılmıştır; ondan geçiş için tam yedeği içe aktarın.

### Widget kataloğu

Yerleşik katalog `crates/opentaskbar-app/src/widgets/registry.rs`’ten üretilir ve 43 kart içerir: Zaman ve Hava Durumu (Saat ve Tarih, Prayer, Hava Durumu, Gün İlerlemesi, Kronometre, Geri Sayım), Sistem ve Donanım (Sistem İstatistikleri, Ağ Hızı, Pil, Bluetooth Pili, Depolama), AI Kotaları (Claude, Codex, OpenCode, Copilot, DeepSeek, Ollama, Kimi, OpenRouter, Cursor), Medya ve Denetimler (Medya, Ses, Hızlı Ayarlar, Klavye Düzeni), Verimlilik (Odak, Ekran Görüntüsü, Quick Notes, Todo, File Drop, Clipboard History, Email), Finans (Döviz, Kripto, Borsa) ve Geliştirici (Git Status, GitHub Activity, Resend, Linear, Supabase, GitHub Notifications, GitHub Activity, GitHub Overview, LeetCode). Folder Stacks ve App Groups yalnızca dock’a özgü yardımcılardır, katalog kartı değildir; Show Desktop çipi olmayan bir shell eylemidir. Özel widget’lar ayrı yerel süreçler olarak çalışır ve kataloğa dinamik olarak eklenir.

### Kod düzeni

| Crate | Sorumluluk |
| :--- | :--- |
| `opentaskbar-core` | Ayar şeması, i18n (15 katalog), yollar, günlük, kararlı mantık |
| `opentaskbar-shell` | Görev çubuğu günlüğü, AppBar ayrımı, flyout yeniden konumlandırma, watchdog |
| `opentaskbar-app` | DirectComposition dock ve GPUI Settings UI’ı, widget kataloğu, Win32 platform katmanı |

Paketlenmiş kaynaklar `resources/fonts/`, `resources/assets/` ve `resources/themes/` altında yaşar; kökte ayrıca `packaging/msix/`, ve `tools/watchdog/` bulunur. Kullanıcı kılavuzları `docs/guides/`, mühendislik notları `docs/development/` altındadır. CI `.github/workflows/` altındadır: `ci.yml` (fmt, clippy, testler, debug derlemesi, x86 denetimi, MSRV, bağımlılık politikası, kaynak ve locale kapıları) ve `release.yml` (SLSA attestation’lı paketleme ve isteğe bağlı VirusTotal taraması).

### Özellik bayrakları

Bayraklar `DockSettings.extra`’dan okunur; varsayılanlar kodla eşleşir.

| Bayrak | Varsayılan | Etkisi |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | Kayıt defteri keşfi ve tray şeridi, yerli tray’e dokunmaz |
| `native_flyout_reposition` | `true` | Nesil-iptalli Başlat/Ara/Denetime Merkezi konumlandırması; `false` yalnızca-günlük eski konumlandırmayı kullanır |
| `enable_vertical_dock` | `true` | Sol/sağ kenarlar etkin; `false` Alt’ı zorlar |

Tema düzenleyicisi, satıcı pil okuması ve AI oturum açma akışları her zaman kullanılabilir; ayar bayraklarıyla kapılanmaz.

</details>
