# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Dock untuk Windows, seperti yang ada di macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar di desktop" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="Dock mengambang" width="100%" />

</div>

OpenTaskbar menggantikan taskbar Windows dengan deretan ikon aplikasi yang mengambang. Arahkan kursor ke sebuah ikon dan ikon itu membesar; klik dan aplikasinya terbuka. Ini berjalan di Windows 10 dan 11. Dapatkan dari [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8), gunakan penginstal MSI untuk menaruhnya di folder mana pun yang Anda inginkan, atau langsung jalankan EXE portabelnya — kedua opsi tidak memerlukan hak administrator.

## Apa yang bisa Anda lakukan dengannya

- **Lihat apa yang sedang terbuka.** Arahkan kursor ke ikon aplikasi untuk melihat jendela-jendelanya yang terbuka. Klik sebuah jendela untuk beralih ke sana, atau gunakan × pada pratinjaunya untuk menutupnya.
- **Simpan aplikasi Anda di dekat tangan.** Seret aplikasi ke dock untuk menyematkannya. Pindahkan ikon, letakkan aplikasi terkait dalam satu grup, atau buat tumpukan folder. Seret ikon keluar dari dock untuk melepas sematannya.
- **Jangkau kontrol Windows.** Start, Search, Task View dan Recycle Bin punya tombolnya sendiri. Beri ikon Start, Search dan Task View warna sendiri, atau biarkan mengikuti tema Anda. Recycle Bin berukuran sama dengan ikon aplikasi Anda dan membesar serta beranimasi seperti ikon-ikon itu. Klik kanan aplikasi untuk melihat Jump List Windows-nya (tugas yang disematkan dan file terbaru).
- **Sembunyikan saat Anda mau.** Pilih agar selalu terlihat, sembunyikan saat ada jendela yang menutupinya, atau sembunyikan sampai Anda menggerakkan mouse ke tepinya. Dock juga menyingkir untuk game dan video layar penuh.
- **Buat tampilannya seperti milik Anda.** Pindahkan ke bawah, kiri atau kanan layar; ubah ukuran, sudut dan tampilan tembus pandangnya; pilih salah satu dari dua belas tema warna atau tambahkan tema Anda sendiri. Buat dock jauh lebih kecil atau lebih besar, atur ukuran ikonnya secara terpisah dan rapatkan ikon-ikonnya — lihat [Sesuaikan dock Anda](#sesuaikan-dock-anda). Anda bahkan bisa mengganti ikon aplikasi — lihat [Tema](docs/guides/themes.md).
- **Animasikan ikon Anda.** Atur seberapa besar ikon membesar, dan pilih apa yang terjadi saat Anda menunjuk, membuka, memulihkan atau menutup aplikasi, atau saat aplikasi membutuhkan perhatian.
- **Lihat hal-hal berguna sekilas.** 62 widget bawaan muncul di katalog (65 total termasuk pembantu khusus dock Folder Stacks dan App Groups, serta aksi shell Show Desktop), termasuk jam & tanggal, cuaca, kemajuan hari, stopwatch, hitung mundur, statistik sistem, kecepatan jaringan, baterai, baterai Bluetooth, penyimpanan, sembilan penyedia kuota AI, media, audio, pengaturan cepat, tata letak keyboard, fokus, waktu layar, mode daya, dan tangkapan layar. Anda juga bisa [menambahkan widget kustom](docs/guides/custom-widgets.md), yang dimuat secara dinamis. Aktifkan **Penggunaan AI ringkas** untuk mengecilkan setiap kuota AI menjadi logonya dan sisa batas 5 jam; arahkan kursor ke salah satunya untuk memperluasnya. **Media ringkas** melakukan hal yang sama untuk widget media: mengecil menjadi sampul album dan gelombang suara yang bergerak mengikuti musik, dan terbuka menampilkan judul, artis dan sisa waktu.
- **Gunakan seluruh layar Anda.** Dengan dock di bawah, jendela yang dimaksimalkan berakhir tepat di atasnya, bahkan ketika dock lebih pendek dari taskbar Windows, dan mengikutinya saat Anda mengubah ukurannya.
- **Gunakan setiap layar.** Pasang dock di setiap monitor, atau gunakan strip opsional di bagian atas layar.
- **Sentuh dan pena juga berfungsi.** Ketuk untuk membuka, tekan lama untuk menu konteks, seret untuk menyusun ulang, geser dua jari dan ayunkan untuk menggulir pada dock, Dynamic Island dan flyout. Pena berfungsi sebagai kontak presisi, termasuk hover. Jendela Pengaturan tetap mempertahankan perilaku sentuh-sebagai-mouse yang klasik.
- **Jangan pernah kehilangan taskbar Anda.** Jika OpenTaskbar ditutup atau crash, taskbar Windows yang normal kembali dengan sendirinya. Anda juga dapat memulihkannya kapan saja dengan `OpenTaskbar.exe --restore`.

<div align="center">

| Pengaturan dock | Tema |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Pengaturan dock" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Galeri tema" width="460" /> |

</div>

## Sesuaikan dock Anda

Perubahan berlaku saat dock berjalan.

| Pengaturan | Di mana | Apa yang bisa Anda pilih |
| :--- | :--- | :--- |
| **Ukuran dock** | Pengaturan → Dock | Sangat kecil, Kecil, Kompak, Sedang, Besar atau Sangat besar |
| **Skala taskbar** | Pengaturan → Dock | 50% hingga 150% dari ukuran yang dipilih, dalam langkah 1%. Dock yang lebih tipis dari yang standar ikut mengecilkan widget, jarak dan indikator |
| **Ukuran ikon** | Pengaturan → Dock | 70% hingga 120%, tanpa mengubah ukuran dock |
| **Jarak ikon** | Pengaturan → Dock | Hingga -16 px, yang mendekatkan ikon tanpa membiarkannya bersentuhan |
| **Penggunaan AI ringkas** | Pengaturan → Dock | Menyusutkan widget kuota AI sampai Anda mengarahkannya. Nonaktif secara default |
| **Media ringkas** | Pengaturan → Dock | Menyusutkan widget media menjadi sampul album dan gelombang suara yang mengikuti apa yang diputar. Arahkan ke sana untuk melihat judul, artis dan sisa waktu, serta tombol pemutaran. Nonaktif secara default |
| **Warna Start, Search dan Task View** | Pengaturan → Dock, di bawah **Start Button & Mouse** | Warna apa pun. **×** atau **Reset** kembali ke **Auto**, yang mengikuti tema Anda |
| **Pembesaran hover** | Pengaturan → Animasi | Ukuran yang diperbesar (hingga 200%), sebaran ke ikon terdekat, kecepatan dan pengangkatan |
| **Tekanan klik** | Pengaturan → Animasi | Seberapa dalam ikon tertekan, atau tidak sama sekali |
| **Efek mouse-over, peluncuran, pemulihan jendela dan perhatian** | Pengaturan → Animasi | Tidak ada, lompat, mantul, denyut, ayun, putar, jelly, kocok atau kedip, masing-masing dengan kekuatan, durasi dan pengulangan. Efek mouse-over juga bisa berulang selama Anda mengarahkan kursor |
| **Efek ikon baru dan menutup** | Pengaturan → Animasi | Ikon baru dapat tumbuh dan naik, memudar, muncul, atau berputar; ikon yang menutup dapat menyusut dan memudar, memudar, jatuh, atau berputar. Keduanya dapat dimatikan |
| **Transisi jendela Genie** | Pengaturan → Animasi | Animasi jendela opsional saat meminimalkan dari dock. Minimalkan Genie yang baru saja terjadi juga dapat menganimasikan jendela yang sama kembali. Windows menangani aksinya seperti biasa bila tidak ada frame yang dapat digunakan |

Jendela Pengaturan itu sendiri tampil datar dan netral: sudut kecil, warna fokus dan pilihan abu-abu, serta tema yang didaftar dengan contoh warnanya.

## Pintasan mouse

| Lakukan ini | Ini yang terjadi |
| :--- | :--- |
| `Shift + mouse wheel` di atas dock | Menggulir ke samping melalui ikon |
| `Ctrl + mouse wheel` di atas dock | Menggulir ke samping, lebih presisi |
| `Middle mouse button + drag` | Bergerak melalui ikon yang tidak muat |
| `Alt + F4` | Menutup pratinjau jendela |
| `Esc` | Menutup menu atau popup yang terbuka |

## Menjalankannya

### Microsoft Store

[Pasang OpenTaskbar dari Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8).

### GitHub Releases

1. Buka [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) dan unduh penginstal MSI: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (sebagian besar PC) atau [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (Windows 32-bit).
2. Klik dua kali dan pilih folder mana pun yang Anda suka di halaman **Destination Folder**. Ini terpasang hanya untuk pengguna Anda, menambahkan pintasan Start Menu, dan dapat dihapus dari Pengaturan → Aplikasi. Tidak perlu hak admin atau perangkat lunak tambahan.

Lebih suka tidak memasang apa pun? Unduh saja [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (atau build x86) lalu klik dua kali — ini berjalan dari tempat Anda meletakkannya. Build portabel memeriksa versi baru sendiri. Rilis juga menyertakan ZIP portabel, paket MSIX yang siap Store dan `checksums.txt` (SHA-256) untuk verifikasi.

Anda memerlukan Windows 10 (versi 2004 atau lebih baru) atau Windows 11. Lihat [Memasang](docs/guides/installing.md) untuk transformasi bahasa, penerapan senyap dan catatan manajer paket, serta [Distribusi](docs/guides/distribution.md) untuk setiap saluran resmi (Microsoft Store, GitHub Releases, sumber WinGet) dan status katalog pihak ketiga.

Untuk mengubah bahasa atau tampilan, buka **Pengaturan → Tampilan**. Ada 25 bahasa, termasuk Tionghoa Tradisional (Taiwan); lihat [Bahasa](docs/guides/localization.md).

Jika Anda mengalami kesulitan memulihkan jendela yang berjalan sebagai administrator, build MSI dan portabel menawarkan prompt masuk opsional. Di **Pengaturan → Preferensi**, aktifkan **Mulai bersama Windows**, lalu **Minta hak administrator saat masuk**. Windows meminta persetujuan pada setiap kali masuk. Tolak untuk memulai dengan izin standar. Biarkan ini nonaktif kecuali diperlukan, karena aplikasi yang diluncurkan oleh dock yang berjalan dengan hak lebih tinggi dapat mewarisi hak tersebut. Peluncuran manual tidak berubah.

## Privasi dan lisensi

OpenTaskbar tidak mengumpulkan apa pun tentang Anda. Build portabel memeriksa pembaruan secara default; matikan di Pengaturan jika Anda tidak ingin pemeriksaan itu. Selain itu, ia hanya online saat Anda mengaktifkan fitur yang membutuhkannya, seperti cuaca, dan kredensial Anda tetap di komputer Anda. Lihat [PRIVACY.md](PRIVACY.md). Gratis di bawah lisensi MIT — lihat [LICENSE](LICENSE).

<details>
<summary><strong>Detail teknis (untuk pengembang)</strong></summary>

Versi **v0.3.8-stable** (saluran stabil; rilis pengembangan menggunakan `vX.Y.Z-<8-character Git HEAD SHA>`). Akar repositori adalah workspace Cargo; jalankan semua perintah di bawah dari sana.

### Membangun dan memeriksanya

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # start the dock
cargo run --bin OpenTaskBar -- --settings   # open Settings only

# Dev and test builds omit debug info (`debug = 0`, see `[profile.dev]`). For a full debugger session use:
cargo build --profile debugging              # output: artifacts/cargo/debugging/

# Same gates as CI
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

Membangun memerlukan Rust 1.100+ (edition 2024, MSVC di Windows) dan WiX 5.0.2 / Windows SDK untuk installer. File build dan paket yang dihasilkan disimpan di bawah `artifacts/`: perantara Cargo di `artifacts/cargo/`, file rilis portabel dan berversi di `artifacts/release/`, paket MSI di `artifacts/msi-rust/`, serta pekerjaan dan paket MSIX di `artifacts/msix-rust/`.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# Individual operations (build the portable payload before MSI/MSIX).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # removes release outputs, not Cargo cache

# Cargo target size and stale-profile cleanup (dry-run unless --yes).
cargo xtask target status
cargo xtask target clean --dry-run
```

Rilis pengembangan otomatis menggunakan `vX.Y.Z-<8-character Git HEAD SHA>` (misalnya `v0.3.5-0123abcd`); rilis stabil mempertahankan `vX.Y.Z-stable`. Workspace menggunakan `X.Y.Z-dev` atau `X.Y.Z-stable`; tag `dev.N` lama tetap diterima untuk kompatibilitas. Alur kerja Release menerima input tag kosong. Tag eksplisit harus cocok dengan versi numerik workspace, saluran, identitas MSIX dan, untuk tag commit, Git HEAD. Tidak ada versi sumber yang dinaikkan secara otomatis. Aplikasi yang dikirim menyematkan tag rilis dan membandingkan pembaruan pengembangan dengan basis yang sama berdasarkan waktu publikasi GitHub, bukan urutan SHA. Path Windows dinormalisasi untuk alat pengemasan eksternal; UPX beroperasi pada nama file staging relatif dan memverifikasi executable yang dipaket sebelum dipromosikan. CLI rilis native gagal cepat dan menulis output di bawah artifacts/. Kedua arsitektur dibangun oleh semua. MSI menyertakan 24 transform bahasa (25 bahasa total termasuk en-US) per arsitektur; MSIX tetap tidak ditandatangani untuk pengiriman ke Microsoft Store. EXE portabel dan penginstal MSI tidak ditandatangani. Generator manifest memperoleh hash manajer paket dari checksum rilis yang terverifikasi; manifest rilis dan deskriptor WinGet/Scoop disimpan dalam artefak teknis CI 90 hari alih-alih diterbitkan sebagai aset rilis (deskriptor dapat dibuat ulang dari `checksums.txt` dan tag). Publikasi tetap merupakan operasi GitHub Actions yang diotorisasi pemilik; CLI tidak menerbitkan rilis. Git ditemukan secara otomatis dari PATH, registri Git for Windows, direktori instalasi standar dan lokasi portabel/manajer paket umum (termasuk GitHub Desktop). Untuk instalasi yang tidak biasa, setel `OPENTASKBAR_GIT` ke path executable absolut. `cargo xtask release doctor` melaporkan executable dan versi yang ditemukan. Checkout Git yang bersih diperlukan: manifest rilis mencatat commit sumber, tag dan SHA-256 setiap artefak. Pengemasan memverifikasi setiap artefak dan mempromosikan direktori staging yang terverifikasi; jika gagal, bundel rilis bertag sebelumnya dipertahankan. Jangan menjalankan perintah rilis secara bersamaan. Jika proses yang terhenti meninggalkan artifacts/release.backup atau artifacts/release.lock, pastikan tidak ada proses rilis yang aktif sebelum memulihkan cadangan atau menghapus lock yang usang. Uji seluruh pipeline tanpa menerbitkan melalui Actions → Manual Packaging → full_release pada branch yang sedang ditinjau. Validasi WinGet menggunakan klien winget yang terpasang; jika tidak tersedia di CI, jalankan validate-manifests secara lokal. Skrip pengemasan PowerShell lama telah dihentikan.

Tes mencakup logika pengaturan/i18n/pemulihan shell yang deterministik; perilaku Windows yang sesungguhnya memerlukan pemeriksaan manual di [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). Catatan desain: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Area kerja

Dock di bawah hanya mencadangkan bilahnya yang terlihat dan celah di bawahnya, di setiap monitor tempat ia berada. Windows tidak akan mencadangkan kurang dari tinggi taskbar native selama taskbar itu sekadar disembunyikan, jadi OpenTaskbar juga mengalihkan taskbar tersembunyi ke mode sembunyikan otomatis selama dock berjalan, termasuk ketika dock itu sendiri tetap terlihat. Keadaan aslinya dicatat lebih dulu di jurnal pemulihan, lalu dipulihkan oleh watchdog atau `--restore`.

### Baris perintah

| Argumen | Efek |
| :--- | :--- |
| *(tidak ada)* | Ambil lock satu instans, perbaiki jurnal tertunda, muat pengaturan, jalankan dock |
| `--settings` | Buka hanya jendela Pengaturan; keluar saat ditutup |
| `--restore` | Putar ulang jurnal pemulihan taskbar/flyout dan keluar |
| `--extract-icons` | Pekerja ekstraktor ikon yang dikendalikan melalui stdin/stdout |
| `--software-render` | Paksa rendering perangkat lunak untuk peluncuran ini |
| `--uninstall-cleanup` | Hapus artefak startup/data aplikasi selama uninstalasi |
| `--read-jumplist` | Pekerja pembantu yang dipanggil untuk membaca Jump List aplikasi |
| `--update*` / `action=update*` | Argumen aktivasi toast pembaruan yang ditangani oleh pembaru dalam aplikasi |

Tidak ada mode peluncuran file manager atau panel.

### Di mana data disimpan

Semuanya berada di `%LOCALAPPDATA%\OpenTaskbar\`:

| Path | Isi |
| :--- | :--- |
| `settings.json` | Preferensi, geometri dock, pin, ID widget, profil |
| `widget-data.json` | Quick Notes, draf catatan yang dapat dipulihkan, tugas Todo dan referensi path File Drop |
| `log.txt` | Diagnostik; diputar ke `log.old.txt` |
| `Themes\` | Paket tema yang terpasang |
| `secrets\` | Kredensial penyedia yang dilindungi DPAPI |
| `rust-cache\icon-cache\` | Ikon yang diekstrak |
| `taskbar-state.txt`, `flyout-positions.txt` | Jurnal pemulihan |
| `OpenTaskbarWatchdog.exe` | Watchdog runtime yang diekstrak dari EXE aplikasi untuk pemulihan crash |

Kunci pengaturan yang tidak dikenal dipertahankan saat menyimpan, JSON yang tidak valid dicadangkan sebelum default dipulihkan, dan tidak ada rahasia yang ditulis ke log atau ke arsip `.otbackup`. Tata letak folder terpisah yang lama sudah dihentikan; impor cadangan lengkap untuk bermigrasi darinya.

### Katalog widget

Katalog bawaan dihasilkan dari `crates/opentaskbar-widgets-ui/src/registry.rs` dan berisi 62 widget katalog bawaan (65 total termasuk pembantu khusus dock Folder Stacks dan App Groups, serta aksi shell Show Desktop). Widget kustom berjalan sebagai proses lokal terpisah dan ditambahkan ke katalog secara dinamis.

### Tata letak kode

| Crate | Tanggung jawab |
| :--- | :--- |
| `opentaskbar-core` | Skema pengaturan, i18n (25 katalog OTL4), path, logging, logika deterministik |
| `opentaskbar-design` | Token desain, palet, paket tema, tipografi, ikon, kaca Clear Crystal |
| `opentaskbar-shell` | Jurnal taskbar, reservasi AppBar, reposisi flyout, watchdog |
| `opentaskbar-platform` | Pembantu platform Win32/WinRT, ikon, monitor, pembaru, tray, baterai nirkabel |
| `opentaskbar-ui` | Rendering UI native bersama, menu, prompt, flyout, gerakan |
| `opentaskbar-widgets` | Penyedia telemetri widget, integrasi media/audio/AI/jaringan/pengembang |
| `opentaskbar-widgets-ui` | Registri widget, runtime, host sidecar widget kustom, UI flyout |
| `opentaskbar-settings` | UI Pengaturan GPUI, Theme Studio, editor grup, cadangan/pemulihan |
| `opentaskbar-app` | Dock DirectComposition, Dynamic Island, Alt+Tab, titik masuk executable |
| `tools/xtask` | Build, gate locale/source/version, dan CLI pengemasan rilis native |

Sumber daya yang dibundel berada di `resources/fonts/`, `resources/assets/` dan `resources/themes/`; akar repositori juga berisi `packaging/msix/`, dan `tools/watchdog/`. Panduan pengguna ada di `docs/guides/`, catatan teknik di `docs/development/`. CI berada di `.github/workflows/`: `ci.yml` (fmt, clippy, tes, build debug, pemeriksaan x86, MSRV, kebijakan dependensi, gate source dan locale) dan `release.yml` (pengemasan dengan atestasi SLSA dan pemindaian VirusTotal opsional).

### Flag fitur

Flag dibaca dari `DockSettings.extra`; defaultnya sesuai dengan kode.

| Flag | Default | Efek |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | Penemuan registri dan strip tray membiarkan tray native tidak tersentuh |
| `native_flyout_reposition` | `true` | Posisi Start/Search/Control Center yang dibatalkan per generasi; `false` menggunakan posisi lama berbasis jurnal saja |
| `enable_vertical_dock` | `true` | Tepi kiri/kanan diaktifkan; `false` memaksa Bawah |

Editor tema, pembacaan baterai vendor dan alur masuk AI selalu
tersedia; semuanya tidak dibatasi oleh flag pengaturan.

</details>
