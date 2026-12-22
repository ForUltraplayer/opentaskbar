# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Dok dla Windows, jak na macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar na pulpicie" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="Pływający dok" width="100%" />

</div>

OpenTaskbar zastępuje pasek zadań Windows pływającym rzędem ikon aplikacji. Najedź na ikonę, a urośnie; kliknij, a aplikacja się otworzy. Działa w Windows 10 i 11. Użyj instalatora MSI, aby umieścić go w dowolnym folderze, albo po prostu uruchom przenośny EXE — żadna z opcji nie wymaga uprawnień administratora.

## Co z nim możesz robić

- **Zobacz, co jest otwarte.** Najedź na ikonę aplikacji, aby zobaczyć jej otwarte okna. Kliknij okno, aby do niego przełączyć, lub użyj × w jego podglądzie, aby je zamknąć.
- **Trzymaj aplikacje pod ręką.** Przeciągnij aplikację na dok, aby ją przypiąć. Przesuwaj ikony, łącz powiązane aplikacje w grupę lub utwórz stos folderów. Przeciągnij ikonę z doku, aby ją odczepić.
- **Sięgaj po elementy sterowania Windows.** Start, Szukaj, Widok zadań i Kosz mają własne przyciski. Daj ikonom Start, Szukaj i Widok zadań własne kolory lub zostaw je dopasowane do motywu. Kosz ma ten sam rozmiar co ikony aplikacji i powiększa się oraz animuje jak one. Kliknij aplikację prawym przyciskiem, aby zobaczyć jej listę szybkiego dostępu Windows (przypięte zadania i ostatnie pliki).
- **Ukrywaj, kiedy chcesz.** Wybierz, czy ma być zawsze widoczny, ukrywać się, gdy okno go zakrywa, czy pojawiać się dopiero po przesunięciu myszy do jego krawędzi. Ustępuje też miejscom pełnoekranowych gier i filmów.
- **Zrób go swoim.** Przenieś go na dół, lewą lub prawą krawędź ekranu; zmień rozmiar, narożniki i przezroczystość; wybierz jeden z sześciu motywów kolorystycznych lub dodaj własny. Zrób dok znacznie mniejszy lub większy, wymiaruj jego ikony osobno i zbliż je do siebie — zobacz [Dostosuj swój dok](#dostosuj-swój-dok). Możesz nawet zmienić ikony aplikacji — zobacz [Motywy](docs/guides/themes.md).
- **Animuj ikony.** Dostosuj skalę powiększenia ikon i wybierz, co się dzieje przy wskazaniu, otwarciu, przywracaniu lub zamykaniu aplikacji albo gdy aplikacja wymaga uwagi.
- **Zobacz przydatne rzeczy jednym spojrzeniem.** W katalogu występuje 25 wbudowanych widżetów, w tym zegar i data, pogoda, postęp dnia, stoper, odliczanie, statystyki systemu, prędkość sieci, bateria, bateria Bluetooth, pamięć, dziewięciu dostawców limitów AI, multimedia, dźwięk, szybkie ustawienia, układ klawiatury, skupienie i zrzut ekranu. Folder Stacks i App Groups to pomocnicy tylko dla doku; Pokaż pulpit to akcja powłoki. Możesz też [dodać własne widżety](docs/guides/custom-widgets.md) ładowane dynamicznie. Włącz **Kompaktowe użycie AI**, aby każdy limit AI skurczył się do logo i tego, co zostało z limitu 5 godzin; wskaż go, aby rozwinąć. **Kompaktowe multimedia** robi to samo dla widżetu multimediów: kurczy się do okładki albumu i fali dźwiękowej podążającej za muzyką, a otwiera się do tytułu, wykonawcy i pozostałego czasu.
- **Wykorzystaj cały ekran.** Z dokiem na dole zmaksymalizowane okna kończą się tuż u jego góry, nawet gdy dok jest krótszy niż pasek zadań Windows, i podążają za nim przy zmianie rozmiaru.
- **Użyj każdego ekranu.** Mieć dok na każdym monitorze albo użyj opcjonalnego paska u góry ekranu.
- **Dotyk i pióro też działają.** Stuknij, aby otworzyć, przytrzymaj długo, aby otworzyć menu kontekstowe, przeciągnij, aby zmienić kolejność, dwupalczaste przesuwanie i flick na doku, Dynamic Island i wyskakujących oknach. Pióra działają jak precyzyjne kontakty, łącznie z najechaniem. Okno Ustawień zachowuje klasyczne zachowanie dotyku jak myszy.
- **Nigdy nie strać paska zadań.** Jeśli OpenTaskbar się zamknie lub ulegnie awarii, zwykły pasek zadań Windows wróci sam. Możesz go też przywrócić w dowolnym momencie poleceniem `OpenTaskbar.exe --restore`.

<div align="center">

| Ustawienia doku | Motywy |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Ustawienia doku" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Galeria motywów" width="460" /> |

</div>

## Dostosuj swój dok

Zmiany są stosowane, gdy dok działa.

| Ustawienie | Gdzie | Co możesz wybrać |
| :--- | :--- | :--- |
| **Rozmiar doku** | Ustawienia → Dok | Ekstra mały, Mały, Kompaktowy, Średni, Duży lub Ekstra duży |
| **Skala paska zadań** | Ustawienia → Dok | Od 50% do 150% wybranego rozmiaru, co 1%. Węższe od standardowego doki zmniejszają wraz z grubością widżety, odstępy i wskaźniki |
| **Rozmiar ikon** | Ustawienia → Dok | Od 70% do 120%, bez zmiany rozmiaru doku |
| **Odstęp ikon** | Ustawienia → Dok | Do −16 px, co zbliża ikony bez ich stykania się |
| **Kompaktowe użycie AI** | Ustawienia → Dok | Zwija widżety limitów AI, aż na nie wskażesz. Domyślnie wyłączone |
| **Kompaktowe multimedia** | Ustawienia → Dok | Zwija widżet multimediów do okładki albumu i fali dźwiękowej podążającej za odtwarzanym. Wskaż, aby zobaczyć tytuł, wykonawcę, pozostały czas i przyciski odtwarzania. Domyślnie wyłączone |
| **Kolory Start, Szukaj i Widok zadań** | Ustawienia → Dok, w sekcji **Przycisk Start i mysz** | Dowolny kolor. **×** lub **Resetuj** wraca do **Automatyczny**, który podąża za motywem |
| **Powiększenie przy najechaniu** | Ustawienia → Animations | Rozmiar powiększony (do 200%), rozchodzenie się na sąsiednie ikony, prędkość i uniesienie |
| **Wciśnięcie przy kliknięciu** | Ustawienia → Animations | Jak mocno ikona się wciska albo wcale |
| **Efekty najechania myszą, uruchomienia, przywracania okna i uwagi** | Ustawienia → Animations | Brak, podskok, odbicie, puls, huśtanie, obrót, galaretka, potrząsanie lub miganie, każdy z siłą, czasem i powtarzaniem. Efekt najechania może się powtarzać, gdy nad nim pozostajesz |
| **Efekty nowych i zamykanych ikon** | Ustawienia → Animations | Nowe ikony mogą rosnąć i wzrastać, zanikać, wyskakiwać lub wirować; zamykane mogą kurczyć się i zanikać, zanikać, upadać lub wirować. Oba można wyłączyć |
| **Przejście okna Genie** | Ustawienia → Animations | Opcjonalna animacja okna przy minimalizacji z doku. Niedawna minimalizacja Genie może też animować powrót tego samego okna. Windows wykonuje akcję normalnie, gdy nie ma użytecznej klatki |

Samo okno Ustawień ma płaski, neutralny wygląd: małe narożniki, szare kolory fokusu i zaznaczenia oraz motywy wymienione z próbkami ich kolorów.

## Skróty myszy

| Zrób to | Co się dzieje |
| :--- | :--- |
| `Shift + kółko myszy` nad dokiem | Przewijaj bocznie po ikonach |
| `Ctrl + kółko myszy` nad dokiem | Przewijaj bocznie, precyzyjniej |
| `Środkowy przycisk myszy + przeciąganie` | Przesuwaj się po ikonach, które się nie mieszczą |
| `Alt + F4` | Zamknij podgląd okna |
| `Esc` | Zamknij otwarte menu lub wyskakujące okno |

## Uruchomienie

1. Przejdź na [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) i pobierz instalator MSI: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (większość PC) lub [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (Windows 32-bitowy).
2. Kliknij dwukrotnie i wybierz dowolny folder na stronie **Destination Folder**. Instaluje się tylko dla Twojego użytkownika, dodaje skrót w menu Start i można go usunąć z Ustawienia → Aplikacje. Nie wymaga uprawnień administratora ani dodatkowego oprogramowania.

Wolisz nic nie instalować? Pobierz [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (lub wersję x86) i kliknij dwukrotnie — działa tam, gdzie go umieścisz. Wersja przenośna sama sprawdza nowe wersje. Wydania zawierają też przenośny ZIP, gotowy do Store pakiet MSIX oraz `checksums.txt` (SHA-256) do weryfikacji.

Potrzebujesz Windows 10 (wersja 2004 lub nowsza) albo Windows 11. Zobacz [Instalacja](docs/guides/installing.md), aby poznać transformacje językowe, ciche wdrażanie i uwagi dotyczące menedżerów pakietów.

Aby zmienić język lub wygląd, otwórz **Ustawienia → Wygląd**. Dostępnych jest 25 języków, w tym chiński tradycyjny (Tajwan); zobacz [Języki](docs/guides/localization.md).

## Prywatność i licencja

OpenTaskbar nie zbiera o Tobie żadnych informacji. Wersja przenośna domyślnie sprawdza aktualizacje; wyłącz to w Ustawieniach, jeśli nie chcesz sprawdzania. W przeciwnym razie łączy się z internetem tylko, gdy włączysz funkcję, która tego wymaga, np. pogodę, a Twoje dane uwierzytelniające pozostają na Twoim komputerze. Zobacz [PRIVACY.md](PRIVACY.md). Jest darmowy na licencji MIT — zobacz [LICENSE](LICENSE).

<details>
<summary><strong>Szczegóły techniczne (dla programistów)</strong></summary>

Wersja **v0.3.6-stable** (kanał deweloperski; stabilne wydania są publikowane jako `vX.Y.Z-stable`). Korzeń repozytorium jest workspace'em Cargo; wszystkie poniższe polecenia uruchamiaj z niego.

### Budowanie i sprawdzanie

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # uruchom dok
cargo run --bin OpenTaskBar -- --settings   # otwórz tylko Ustawienia

# Kompilacje dev i testowe przechowują tylko tabele linii dla crate'ów
# workspace'u i brak informacji debug dla zależności (zobacz `[profile.dev]`).
# Dla pełnej sesji debugowania użyj:
cargo build --profile debugging              # wynik: artifacts/cargo/debugging/

# Te same bramki co CI
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

Budowanie wymaga Rust 1.100+ (edycja 2024, MSVC w Windows) oraz WiX 5.0.2 / Windows SDK dla instalatorów. Wygenerowane pliki budowania i pakowania znajdują się w `artifacts/`: produkty pośrednie Cargo w `artifacts/cargo/`, przenośne i wersji plików wydań w `artifacts/release/`, pakiety MSI w `artifacts/msi-rust/`, a prace i pakiety MSIX w `artifacts/msix-rust/`.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# Operacje pojedyncze (zbuduj ładunek przenośny przed MSI/MSIX).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # usuwa wyniki wydań, nie pamięć podręczną Cargo

# Rozmiar celu Cargo i czyszczenie nieaktualnych profili (domyślnie dry-run; --yes bez niego).
cargo xtask target status
cargo xtask target clean --dry-run
```

Wydania deweloperskie automatycznie używają `vX.Y.Z-<8-znakowy SHA Git HEAD>` (np. `v0.3.5-0123abcd`); stabilne zachowują `vX.Y.Z-stable`. Workspace używa `X.Y.Z-dev` lub `X.Y.Z-stable`; starsze tagi `dev.N` nadal są akceptowane dla zgodności. Przepływ Release akceptuje puste wejście tagu. Jawne tagi muszą odpowiadać numerycznej wersji workspace'u, kanałowi, tożsamości MSIX oraz, dla tagów commitów, Git HEAD. Żadna wersja źródłowa nie jest automatycznie zwiększana. Dostarczana aplikacja osadza tag wydania i porównuje aktualizacje deweloperskie o tej samej podstawie według czasu publikacji na GitHub, a nie kolejności SHA. Ścieżki Windows są normalizowane dla zewnętrznych narzędzi pakujących; UPX działa na względnej nazwie pliku staging i weryfikuje spakowany EXE przed promocją. Natywna CLI wydań szybko zawodzi i zapisuje wyniki pod `artifacts/`. `all` buduje obie architektury. MSI zawiera 24 transformacji językowych na architekturę; MSIX pozostaje niepodpisany dla Microsoft Store. Przenośne EXE i instalatory MSI są niepodpisane. Generator manifestów wyprowadza hasze menedżerów pakietów z zweryfikowanych sum kontrolnych wydania; manifest wydania i deskryptory WinGet/Scoop są przechowywane w 90-dniowym technicznym artefakcie CI zamiast publikowanych jako zasoby (deskryptory można regenerować z `checksums.txt` i tagu). Publikacja nadal jest operacją GitHub Actions autoryzowaną przez właściciela; CLI nie publikuje. Git jest lokalizowany automatycznie z PATH, rejestru Git for Windows, standardowych katalogów instalacji oraz typowych lokalizacji przenośnych/menedżerów pakietów (w tym GitHub Desktop). Dla nietypowej instalacji ustaw `OPENTASKBAR_GIT` na bezwzględną ścieżkę wykonywalną. `cargo xtask release doctor` zgłasza rozwiązaną ścieżkę i wersję. Wymagany jest czysty checkout Git: manifest wydania zapisuje commit źródłowy, tag oraz SHA-256 każdego artefaktu. Pakowanie weryfikuje każdy artefakt i promuje zweryfikowany katalog staging; w razie niepowodzenia zachowywany jest poprzedni oznaczony pakiet wydania. Nie uruchamiaj równoległych poleceń wydań. Jeśli przerwany przebieg pozostawi `artifacts/release.backup` lub `artifacts/release.lock`, zweryfikuj, czy żaden proces wydania nie jest aktywny, zanim odzyskasz kopię lub usuniesz nieaktualną blokadę. Przetestuj pełny potok bez publikacji przez Actions → Manual Packaging → full_release na recenzowanej gałęzi. Walidacja WinGet używa zainstalowanego klienta winget; jeśli jest niedostępny w CI, uruchom validate-manifests lokalnie. Stare skrypty pakujące PowerShell zostały wycofane.

Testy obejmują deterministyczną logikę ustawień/i18n/odzyskiwania powłoki; rzeczywiste zachowanie w Windows wymaga ręcznych kontroli w [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). Notatki projektowe: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Obszar roboczy

Dolny dok rezerwuje tylko widoczny pasek i dolny odstęp, na każdym monitorze, na którym się znajduje. Windows nie zarezerwuje mniej niż wysokość natywnego paska zadań, gdy ten pasek jest jedynie ukryty, więc OpenTaskbar przełącza też ukryty pasek zadań na autoukrywanie, gdy dok działa, w tym gdy sam dok pozostaje widoczny. Pierwotny stan jest najpierw zapisywany w dzienniku odzyskiwania i przywracany przez watchdog lub `--restore`.

### Wiersz poleceń

| Argument | Efekt |
| :--- | :--- |
| *(brak)* | Nabycie blokady jednej instancji, naprawa oczekującego dziennika, wczytanie ustawień, uruchomienie doku |
| `--settings` | Otwórz tylko okno Ustawień; zakończ po jego zamknięciu |
| `--restore` | Odtwórz dziennik odzyskiwania paska zadań/flyoutów i zakończ |
| `--extract-icons` | Worker wyodrębniania ikon sterowany przez stdin/stdout |
| `--software-render` | Wymuś renderowanie programowe dla tego uruchomienia |
| `--update*` / `action=update*` | Argumenty aktywacji powiadomień o aktualizacjach obsługiwane przez wbudowany updater |

Nie ma trybów uruchamiania menedżera plików ani panelu.

### Gdzie przechowywane są dane

Wszystko znajduje się w `%LOCALAPPDATA%\OpenTaskbar\`:

| Ścieżka | Zawartość |
| :--- | :--- |
| `settings.json` | Preferencje, geometria doku, przypięte elementy, ID widżetów, profile |
| `widget-data.json` | Quick Notes, odzyskiwalne szkice notatek, zadania Todo i odwołania ścieżek File Drop |
| `log.txt` | Diagnostyka; rotowane do `log.old.txt` |
| `Themes\` | Zainstalowane pakiety motywów |
| `secrets\` | Poświadczenia dostawców chronione DPAPI |
| `rust-cache\icon-cache\` | Wyodrębnione ikony |
| `taskbar-state.txt`, `flyout-positions.txt` | Dzienniki odzyskiwania |
| `OpenTaskbarWatchdog.exe` | Watchdog runtime wyodrębniony z EXE aplikacji na potrzeby odzyskiwania po awarii |

Nieznane klucze ustawień są zachowywane przy zapisie, nieprawidłowy JSON jest kopiowany zapasowo przed przywróceniem domyślnych, a żaden sekret nie jest zapisywany do logu ani archiwów `.otbackup`. Stary układ oddzielnych folderów został wycofany; zaimportuj pełną kopię zapasową, aby z niego migrować.

### Katalog widżetów

Wbudowany katalog jest generowany z `crates/opentaskbar-app/src/widgets/registry.rs` i zawiera 43 karty: Czas i Pogoda (Zegar i Data, Prayer, Pogoda, Postęp dnia, Stoper, Odliczanie), System i Sprzęt (Statystyki systemu, Prędkość sieci, Bateria, Bateria Bluetooth, Pamięć), Limity AI (Claude, Codex, OpenCode, Copilot, DeepSeek, Ollama, Kimi, OpenRouter, Cursor), Multimedia i Sterowanie (Multimedia, Dźwięk, Szybkie ustawienia, Układ klawiatury), Produktywność (Skupienie, Zrzut ekranu, Quick Notes, Todo, File Drop, Historia schowka, Email), Finanse (Waluty, Krypto, Giełda) i Deweloper (Git Status, GitHub Activity, Resend, Linear, Supabase, GitHub Notifications, GitHub Activity, GitHub Overview, LeetCode). Folder Stacks i App Groups to pomocnicy tylko dla doku, a nie karty katalogu; Pokaż pulpit to akcja powłoki bez chipa doku. Własne widżety działają jako osobne procesy lokalne i są dodawane do katalogu dynamicznie.

### Układ kodu

| Crate | Odpowiedzialność |
| :--- | :--- |
| `opentaskbar-core` | Schemat ustawień, i18n (15 katalogów), ścieżki, logowanie, logika deterministyczna |
| `opentaskbar-shell` | Dziennik paska zadań, rezerwacja AppBar, repozycjonowanie flyoutów, watchdog |
| `opentaskbar-app` | Dok DirectComposition i UI Ustawień GPUI, katalog widżetów, warstwa platformy Win32 |

Dołączone zasoby znajdują się w `resources/fonts/`, `resources/assets/` i `resources/themes/`; korzeń zawiera także `packaging/msix/`, i `tools/watchdog/`. Przewodniki użytkownika znajdują się w `docs/guides/`, notatki inżynieryjne w `docs/development/`. CI znajduje się w `.github/workflows/`: `ci.yml` (fmt, clippy, testy, kompilacja debug, kontrola x86, MSRV, polityka zależności, bramki źródłowe i locale) i `release.yml` (pakowanie z atestacją SLSA i opcjonalnym skanowaniem VirusTotal).

### Flagi funkcji

Flagi są odczytywane z `DockSettings.extra`; wartości domyślne odpowiadają kodowi.

| Flaga | Domyślnie | Efekt |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | Wykrywanie rejestru i pasek zasobnika pozostawiają natywny zasobnik nietknięty |
| `native_flyout_reposition` | `true` | Pozycjonowanie Start/Szukaj/Centrum akcji anulowane generacją; `false` używa starszego pozycjonowania tylko z dziennikiem |
| `enable_vertical_dock` | `true` | Włączone lewe/prawe krawędzie; `false` wymusza Dół |

Edytor motywów, odczyt baterii producenta i przepływy logowania AI są zawsze dostępne; nie są bramkowane flagami ustawień.

</details>
