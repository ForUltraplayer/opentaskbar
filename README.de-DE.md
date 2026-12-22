# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Ein Dock für Windows, wie auf macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar auf dem Desktop" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="Das schwebende Dock" width="100%" />

</div>

OpenTaskbar ersetzt die Windows-Taskleiste durch eine schwebende Reihe von App-Symbolen. Fahren Sie mit dem Mauszeiger über ein Symbol, es wächst; klicken Sie darauf, die App öffnet sich. Es läuft auf Windows 10 und 11. Nutzen Sie den MSI-Installer, um es in einen beliebigen Ordner zu legen, oder starten Sie einfach die portable EXE — beide Varianten brauchen keine Administratorrechte.

## Was Sie damit tun können

- **Sehen, was offen ist.** Fahren Sie über ein App-Symbol, um seine offenen Fenster zu sehen. Klicken Sie auf ein Fenster, um dorthin zu wechseln, oder schließen Sie es über das × in seiner Vorschau.
- **Ihre Apps griffbereit halten.** Ziehen Sie eine App auf das Dock, um sie anzuheften. Verschieben Sie Symbole, fassen Sie verwandte Apps in einer Gruppe zusammen oder machen Sie einen Ordnerstapel. Ziehen Sie ein Symbol vom Dock, um es zu lösen.
- **Windows-Steuerelemente erreichen.** Start, Suche, Taskansicht und Papierkorb haben eigene Schaltflächen. Geben Sie den Symbolen für Start, Suche und Taskansicht eigene Farben oder lassen Sie sie Ihrem Design folgen. Der Papierkorb ist gleich groß wie Ihre App-Symbole und vergrößert und animiert sich wie diese. Klicken Sie mit der rechten Maustaste auf eine App, um ihre Windows-Sprungliste zu sehen (angeheftete Aufgaben und zuletzt verwendete Dateien).
- **Ausblenden, wann Sie wollen.** Wählen Sie, ob es immer sichtbar bleibt, ausgeblendet wird, wenn ein Fenster es verdeckt, oder erst erscheint, wenn Sie den Mauszeiger an seinen Rand bewegen. Es macht auch Platz für Vollbildspiele und -videos.
- **Machen Sie es zu Ihrem.** Verschieben Sie es an den unteren, linken oder rechten Bildschirmrand; ändern Sie Größe, Ecken und Transparenz; wählen Sie eines von sechs Farbdesigns oder fügen Sie Ihr eigenes hinzu. Machen Sie das Dock viel kleiner oder größer, skalieren Sie seine Symbole separat und rücken Sie sie näher zusammen — siehe [Passen Sie Ihr Dock an](#passen-sie-ihr-dock-an). Sie können sogar die App-Symbole ändern — siehe [Designs](docs/guides/themes.md).
- **Animieren Sie Ihre Symbole.** Stellen Sie ein, wie stark sich Symbole vergrößern, und wählen Sie, was passiert, wenn Sie auf eine App zeigen, sie öffnen, wiederherstellen oder schließen oder wenn sie Aufmerksamkeit braucht.
- **Nützliches auf einen Blick sehen.** Im Katalog erscheinen 25 integrierte Widgets, darunter Uhr und Datum, Wetter, Tagesfortschritt, Stoppuhr, Countdown, Systemstatus, Netzgeschwindigkeit, Akku, Bluetooth-Akku, Speicher, neun Anbieter für KI-Kontingente, Medien, Audio, Schnelleinstellungen, Tastaturlayout, Fokus und Screenshot. Ordnerstapel und App-Gruppen sind reine Dock-Hilfen; „Desktop anzeigen“ ist eine Shell-Aktion. Sie können auch [eigene Widgets](docs/guides/custom-widgets.md) hinzufügen, die dynamisch geladen werden. Schalten Sie **Kompakte KI-Nutzung** ein, um jedes KI-Kontingent auf sein Logo und den verbleibenden Teil des 5-Stunden-Limits zu schrumpfen; zeigen Sie darauf, um es zu erweitern. **Kompakte Medien** tut dasselbe für das Medien-Widget: Es schrumpft auf das Albumcover und eine Schallwelle, die sich zur Musik bewegt, und öffnet sich zu Titel, Künstler und Restzeit.
- **Ihren ganzen Bildschirm nutzen.** Mit dem Dock unten enden maximierte Fenster direkt an seiner Oberkante, selbst wenn das Dock kürzer ist als die Windows-Taskleiste, und folgen ihm beim Ändern seiner Größe.
- **Jeden Bildschirm nutzen.** Haben Sie ein Dock auf jedem Monitor oder nutzen Sie den optionalen Streifen am oberen Bildschirmrand.
- **Touch und Stift funktionieren auch.** Tippen zum Öffnen, lang drücken für das Kontextmenü, ziehen zum Neuordnen, Zwei-Finger-Pan und Wischen zum Scrollen auf Dock, Dynamic Island und Flyouts. Stifte verhalten sich wie präzise Kontakte, inklusive Hover. Das Einstellungsfenster behält das klassische Touch-als-Maus-Verhalten.
- **Verlieren Sie nie Ihre Taskleiste.** Wenn OpenTaskbar sich schließt oder abstürzt, kommt die normale Windows-Taskleiste von selbst zurück. Sie können sie jederzeit mit `OpenTaskbar.exe --restore` wiederherstellen.

<div align="center">

| Dock-Einstellungen | Designs |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Dock-Einstellungen" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Design-Galerie" width="460" /> |

</div>

## Passen Sie Ihr Dock an

Änderungen gelten, während das Dock läuft.

| Einstellung | Wo | Was Sie wählen können |
| :--- | :--- | :--- |
| **Dock-Größe** | Einstellungen → Dock | Extra klein, Klein, Kompakt, Mittel, Groß oder Extra groß |
| **Taskleisten-Skalierung** | Einstellungen → Dock | 50 % bis 150 % der gewählten Größe, in 1-%-Schritten. Dünnere Docks als das Standard-Dock verkleinern Widgets, Abstände und Indikatoren mit |
| **Symbolgröße** | Einstellungen → Dock | 70 % bis 120 %, ohne die Dock-Größe zu ändern |
| **Symbolabstand** | Einstellungen → Dock | Bis hinunter zu −16 px, was Symbole näher zusammenbringt, ohne dass sie sich berühren |
| **Kompakte KI-Nutzung** | Einstellungen → Dock | Klappt KI-Kontingent-Widgets ein, bis Sie darauf zeigen. Standardmäßig aus |
| **Kompakte Medien** | Einstellungen → Dock | Klappt das Medien-Widget auf sein Albumcover und eine Schallwelle ein, die dem Spielenden folgt. Zeigen Sie darauf, um Titel, Künstler, Restzeit und Wiedergabeschaltflächen zu sehen. Standardmäßig aus |
| **Farben für Start, Suche und Taskansicht** | Einstellungen → Dock, unter **Start-Schaltfläche und Maus** | Jede Farbe. **×** oder **Zurücksetzen** geht zurück zu **Auto**, das Ihrem Design folgt |
| **Hover-Vergrößerung** | Einstellungen → Animations | Vergrößerte Größe (bis 200 %), Ausbreitung auf benachbarte Symbole, Geschwindigkeit und Anhebung |
| **Klick-Druck** | Einstellungen → Animations | Wie weit ein Symbol eingedrückt wird — oder gar nicht |
| **Mouse-over-, Start-, Fenster-Wiederherstellungs- und Aufmerksamkeits-Effekte** | Einstellungen → Animations | Keiner, Hop, Bounce, Puls, Swing, Spin, Jelly, Shake oder Blink, jeweils mit Stärke, Dauer und Wiederholung. Ein Mouse-over-Effekt kann sich beim Darüberfahren wiederholen |
| **Effekte für neue und schließende Symbole** | Einstellungen → Animations | Neue Symbole können wachsen und steigen, ausblenden, poppen oder drehen; schließende Symbole können schrumpfen und ausblenden, ausblenden, fallen oder drehen. Beide können ausgeschaltet werden |
| **Genie-Fensterübergang** | Einstellungen → Animations | Optionale Fensteranimation beim Minimieren aus dem Dock. Ein aktuelles Genie-Minimieren kann dasselbe Fenster auch zurück animieren. Windows führt die Aktion normal aus, wenn kein nutzbarer Frame vorhanden ist |

Das Einstellungsfenster selbst hat ein flaches, neutrales Aussehen: kleine Ecken, graue Fokus- und Auswahlfarben und Designs mit Farbproben.

## Maus-Kürzel

| Tun Sie dies | Das passiert |
| :--- | :--- |
| `Shift + Mausrad` über dem Dock | Seitwärts durch Symbole scrollen |
| `Strg + Mausrad` über dem Dock | Seitwärts scrollen, präziser |
| `Mittlere Maustaste + Ziehen` | Durch Symbole bewegen, die nicht passen |
| `Alt + F4` | Eine Fenstervorschau schließen |
| `Esc` | Ein geöffnetes Menü oder Popup schließen |

## In Betrieb nehmen

1. Gehen Sie zu [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) und laden Sie den MSI-Installer herunter: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (die meisten PCs) oder [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (32-Bit-Windows).
2. Doppelklicken Sie darauf und wählen Sie auf der Seite **Destination Folder** einen beliebigen Ordner. Es installiert nur für Ihren Benutzer, fügt eine Startmenü-Verknüpfung hinzu und lässt sich unter Einstellungen → Apps entfernen. Keine Administratorrechte oder zusätzliche Software nötig.

Installieren Sie lieber nichts? Laden Sie stattdessen [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (oder die x86-Version) herunter und doppelklicken Sie darauf — sie läuft von überall, wo Sie sie ablegen. Der portable Build prüft selbst auf neue Versionen. Releases enthalten außerdem ein portables ZIP, ein Store-fertiges MSIX-Paket und `checksums.txt` (SHA-256) zur Überprüfung.

Sie brauchen Windows 10 (Version 2004 oder neuer) oder Windows 11. Siehe [Installieren](docs/guides/installing.md) für Sprachtransforms, stille Bereitstellung und Paketmanager-Hinweise.

Um Sprache oder Aussehen zu ändern, öffnen Sie **Einstellungen → Erscheinungsbild**. Es gibt 25 Sprachen, darunter Traditionelles Chinesisch (Taiwan); siehe [Sprachen](docs/guides/localization.md).

## Datenschutz und Lizenz

OpenTaskbar sammelt nichts über Sie. Der portable Build prüft standardmäßig auf Updates; schalten Sie das in den Einstellungen aus, wenn Sie die Prüfung nicht wollen. Ansonsten geht er nur online, wenn Sie eine Funktion einschalten, die es braucht, etwa Wetter, und Ihre Zugangsdaten bleiben auf Ihrem Computer. Siehe [PRIVACY.md](PRIVACY.md). Es ist kostenlos unter der MIT-Lizenz — siehe [LICENSE](LICENSE).

<details>
<summary><strong>Technische Details (für Entwickler)</strong></summary>

Version **v0.3.6-stable** (Entwicklungskanal; stabile Releases werden als `vX.Y.Z-stable` ausgeliefert). Die Repository-Wurzel ist ein Cargo-Workspace; führen Sie alle folgenden Befehle von dort aus.

### Bauen und prüfen

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # Dock starten
cargo run --bin OpenTaskBar -- --settings   # nur Einstellungen öffnen

# Dev- und Test-Builds behalten nur Zeilentabellen für Workspace-Crates und
# keine Debug-Infos für Abhängigkeiten (siehe `[profile.dev]`). Für eine
# vollständige Debug-Sitzung verwenden Sie:
cargo build --profile debugging              # Ausgabe: artifacts/cargo/debugging/

# Gleiche Gates wie CI
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

Zum Bauen werden Rust 1.100+ (Edition 2024, MSVC auf Windows) und für Installer WiX 5.0.2 / Windows SDK benötigt. Erzeugte Build- und Paketdateien liegen unter `artifacts/`: Cargo-Zwischenprodukte in `artifacts/cargo/`, portable und versionierte Release-Dateien in `artifacts/release/`, MSI-Pakete in `artifacts/msi-rust/` und MSIX-Arbeit und -Pakete in `artifacts/msix-rust/`.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# Einzeloperationen (portable Payload vor MSI/MSIX bauen).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # entfernt Release-Ausgaben, nicht den Cargo-Cache

# Cargo-Zielgröße und Bereinigung veralteter Profile (standardmäßig Dry-Run; --yes ohne).
cargo xtask target status
cargo xtask target clean --dry-run
```

Entwicklungs-Releases verwenden automatisch `vX.Y.Z-<8-stelliges Git-HEAD-SHA>` (z. B. `v0.3.5-0123abcd`); stabile Releases behalten `vX.Y.Z-stable`. Der Workspace verwendet `X.Y.Z-dev` oder `X.Y.Z-stable`; ältere `dev.N`-Tags bleiben aus Kompatibilitätsgründen akzeptiert. Der Release-Workflow akzeptiert eine leere Tag-Eingabe. Explizite Tags müssen zur numerischen Workspace-Version, zum Kanal, zur MSIX-Identität und bei Commit-Tags zum Git-HEAD passen. Keine Quellversion wird automatisch erhöht. Die ausgelieferte App bettet das Release-Tag ein und vergleicht Updates mit gleicher Basis nach GitHub-Veröffentlichungszeit, nicht nach SHA-Reihenfolge. Windows-Pfade werden für externe Packaging-Tools normalisiert; UPX arbeitet mit einem relativen Staging-Dateinamen und verifiziert die gepackte EXE vor der Beförderung. Die native Release-CLI schlägt schnell fehl und schreibt Ausgaben unter `artifacts/`. `all` baut beide Architekturen. MSI enthält 24 Sprachtransforms pro Architektur; MSIX bleibt für die Einreichung beim Microsoft Store unsigniert. Portable EXEs und MSI-Installer sind unsigniert. Der Manifest-Generator leitet Paketmanager-Hashes aus verifizierten Release-Checksums ab; Release-Manifest und WinGet/Scoop-Deskriptoren werden in einem 90-Tage-CI-Artefakt aufbewahrt statt als Release-Assets veröffentlicht (die Deskriptoren lassen sich aus `checksums.txt` und dem Tag neu erzeugen). Veröffentlichung ist weiterhin ein vom Eigentümer autorisierter GitHub-Actions-Vorgang; die CLI veröffentlicht nicht. Git wird automatisch aus PATH, der Git-for-Windows-Registry, Standardinstallationsverzeichnissen und üblichen portablen/Paketmanager-Orten (einschließlich GitHub Desktop) gefunden. Für eine ungewöhnliche Installation setzen Sie `OPENTASKBAR_GIT` auf den absoluten ausführbaren Pfad. `cargo xtask release doctor` meldet den aufgelösten Pfad und die Version. Ein sauberer Git-Checkout ist erforderlich: Das Release-Manifest zeichnet Source-Commit, Tag und die SHA-256 jedes Artefakts auf. Packaging verifiziert jedes Artefakt und befördert ein verifiziertes Staging-Verzeichnis; im Fehlerfall bleibt das vorherige getaggte Release-Bündel erhalten. Starten Sie keine gleichzeitigen Release-Befehle. Hinterlässt ein abgebrochener Lauf `artifacts/release.backup` oder `artifacts/release.lock`, prüfen Sie, dass kein Release-Prozess aktiv ist, bevor Sie das Backup wiederherstellen oder das veraltete Schloss entfernen. Testen Sie die volle Pipeline ohne Veröffentlichung über Actions → Manual Packaging → full_release auf dem zu prüfenden Branch. WinGet-Validierung nutzt den installierten winget-Client; steht er auf CI nicht zur Verfügung, führen Sie validate-manifests lokal aus. Die alten PowerShell-Packaging-Skripte wurden stillgelegt.

Tests decken deterministische Einstellungs-/i18n-/Shell-Wiederherstellungslogik ab; echtes Windows-Verhalten braucht die manuellen Prüfungen in [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). Designnotizen: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Arbeitsbereich

Ein unteres Dock reserviert nur seine sichtbare Leiste und den unteren Abstand, auf jedem Monitor, auf dem es ist. Windows reserviert nicht weniger als die Höhe der nativen Taskleiste, solange diese nur ausgeblendet ist; daher schaltet OpenTaskbar die ausgeblendete Taskleiste auch in den Auto-Hide-Modus, während das Dock läuft — auch wenn das Dock selbst sichtbar bleibt. Der Originalzustand wird zuerst im Wiederherstellungs-Journal festgehalten und vom Watchdog oder `--restore` wiederhergestellt.

### Befehlszeile

| Argument | Wirkung |
| :--- | :--- |
| *(keins)* | Einzelinstanz-Sperre erwerben, ausstehendes Journal reparieren, Einstellungen laden, Dock ausführen |
| `--settings` | Nur das Einstellungsfenster öffnen; beim Schließen beenden |
| `--restore` | Taskleisten-/Flyout-Wiederherstellungs-Journal abspielen und beenden |
| `--extract-icons` | Über stdin/stdout gesteuerter Icon-Extraktor-Worker |
| `--software-render` | Software-Rendering für diesen Start erzwingen |
| `--update*` / `action=update*` | Update-Toast-Aktivierungsargumente der In-App-Updater |

Es gibt keine Dateimanager- oder Panel-Startmodi.

### Wo Daten gespeichert sind

Alles liegt in `%LOCALAPPDATA%\OpenTaskbar\`:

| Pfad | Inhalt |
| :--- | :--- |
| `settings.json` | Präferenzen, Dock-Geometrie, angeheftete Elemente, Widget-IDs, Profile |
| `widget-data.json` | Quick Notes, wiederherstellbare Notizenentwürfe, Todo-Aufgaben und File-Drop-Pfadverweise |
| `log.txt` | Diagnosen; wird zu `log.old.txt` rotiert |
| `Themes\` | Installierte Design-Pakete |
| `secrets\` | DPAPI-geschützte Anbieter-Zugangsdaten |
| `rust-cache\icon-cache\` | Extrahierte Symbole |
| `taskbar-state.txt`, `flyout-positions.txt` | Wiederherstellungs-Journale |
| `OpenTaskbarWatchdog.exe` | Zur Absturz-Wiederherstellung aus der App-EXE extrahierter Laufzeit-Watchdog |

Unbekannte Einstellungs-Schlüssel bleiben beim Speichern erhalten, ungültiges JSON wird gesichert, bevor Defaults wiederhergestellt werden, und kein Geheimnis wird in Log oder `.otbackup`-Archive geschrieben. Das alte Layout mit getrennten Ordnern ist stillgelegt; importieren Sie ein vollständiges Backup, um davon zu migrieren.

### Widget-Katalog

Der integrierte Katalog wird aus `crates/opentaskbar-app/src/widgets/registry.rs` erzeugt und enthält 43 Karten: Zeit und Wetter (Uhr und Datum, Prayer, Wetter, Tagesfortschritt, Stoppuhr, Countdown), System und Hardware (Systemstatus, Netzgeschwindigkeit, Akku, Bluetooth-Akku, Speicher), KI-Kontingente (Claude, Codex, OpenCode, Copilot, DeepSeek, Ollama, Kimi, OpenRouter, Cursor), Medien und Steuerung (Medien, Audio, Schnelleinstellungen, Tastaturlayout), Produktivität (Fokus, Screenshot, Quick Notes, Todo, File Drop, Clipboard History, Email), Finanzen (Währung, Krypto, Börse) und Entwickler (Git Status, GitHub Activity, Resend, Linear, Supabase, GitHub Notifications, GitHub Activity, GitHub Overview, LeetCode). Ordnerstapel und App-Gruppen sind reine Dock-Hilfen, keine Katalogkarten; „Desktop anzeigen“ ist eine Shell-Aktion ohne Dock-Chip. Eigene Widgets laufen als separate lokale Prozesse und werden dynamisch zum Katalog hinzugefügt.

### Code-Layout

| Crate | Verantwortung |
| :--- | :--- |
| `opentaskbar-core` | Einstellungsschema, i18n (15 Kataloge), Pfade, Logging, deterministische Logik |
| `opentaskbar-shell` | Taskleisten-Journal, AppBar-Reservierung, Flyout-Neupositionierung, Watchdog |
| `opentaskbar-app` | DirectComposition-Dock und GPUI-Einstellungs-UI, Widget-Katalog, Win32-Plattformschicht |

Mitgelieferte Ressourcen liegen in `resources/fonts/`, `resources/assets/` und `resources/themes/`; in der Wurzel liegen außerdem `packaging/msix/`, und `tools/watchdog/`. Benutzerhandbücher sind in `docs/guides/`, Engineering-Notizen in `docs/development/`. CI liegt in `.github/workflows/`: `ci.yml` (fmt, clippy, Tests, Debug-Build, x86-Prüfung, MSRV, Dependency-Policy, Source- und Locale-Gates) und `release.yml` (Packaging mit SLSA-Attestierung und optionalem VirusTotal-Scan).

### Feature-Flags

Flags werden aus `DockSettings.extra` gelesen; Defaults entsprechen dem Code.

| Flag | Default | Wirkung |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | Registry-Erkennung und Tray-Streifen lassen die native Taskleiste unberührt |
| `native_flyout_reposition` | `true` | Generationen-abgebrochene Start-/Suche-/Systemsteuerungs-Positionierung; `false` nutzt Journal-only Legacy-Positionierung |
| `enable_vertical_dock` | `true` | Linke/rechte Ränder aktiviert; `false` erzwingt Unten |

Der Theme-Editor, das Lesen von Hersteller-Akkus und die KI-Anmelde-Abläufe sind immer verfügbar; sie werden nicht durch Einstellungs-Flags gegated.

</details>
