# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Een dock voor Windows, zoals op macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar op het bureaublad" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="Het zwevende dock" width="100%" />

</div>

OpenTaskbar vervangt de Windows-taakbalk door een zwevende rij app-pictogrammen. Beweeg over een pictogram en het groeit; klik erop en de app opent. Het werkt op Windows 10 en 11. Gebruik het MSI-installatieprogramma om het in elke gewenste map te zetten, of voer gewoon de draagbare EXE uit — geen van beide opties heeft beheerdersrechten nodig.

## Wat je ermee kunt doen

- **Zien wat open is.** Beweeg over een app-pictogram om de open vensters te zien. Klik op een venster om ernaar over te schakelen, of gebruik de × in de voorbeeldweergave om het te sluiten.
- **Je apps binnen handbereik houden.** Sleep een app naar het dock om vast te pinnen. Verplaats pictogrammen, groepeer gerelateerde apps of maak een mapstapel. Sleep een pictogram van het dock om het los te maken.
- **Windows-bedieningselementen bereiken.** Start, Zoeken, Taakweergave en de Prullenbak hebben eigen knoppen. Geef de pictogrammen voor Start, Zoeken en Taakweergave eigen kleuren, of laat ze bij je thema passen. De Prullenbak is even groot als je app-pictogrammen en vergroot en animeert zoals zij. Klik met de rechtermuisknop op een app om de Windows-spronglijst te zien (vastgepinde taken en recente bestanden).
- **Verbergen wanneer je wilt.** Kies om het altijd zichtbaar te houden, te verbergen wanneer een venster het bedekt, of te verbergen tot je de muis naar de rand beweegt. Het maakt ook plaats voor fullscreen games en video's.
- **Maak het van jou.** Verplaats het naar de onderkant, linkerkant of rechterkant van je scherm; wijzig grootte, hoeken en doorzichtigheid; kies een van zes kleurthema's of voeg je eigen toe. Maak het dock veel kleiner of groter, dimensioneer de pictogrammen apart en breng ze dichter bij elkaar — zie [Pas je dock aan](#pas-je-dock-aan). Je kunt zelfs de app-pictogrammen veranderen — zie [Thema's](docs/guides/themes.md).
- **Animeer je pictogrammen.** Stem af hoeveel pictogrammen vergroten, en kies wat er gebeurt als je naar een app wijst, opent, herstelt of sluit, of als een app aandacht nodig heeft.
- **Zie nuttige dingen in één oogopslag.** 25 ingebouwde widgets verschijnen in de catalogus, waaronder klok en datum, weer, dagvoortgang, stopwatch, afteller, systeemstatistieken, netsnelheid, batterij, Bluetooth-batterij, opslag, negen AI-quotumproviders, media, audio, snelle instellingen, toetsenbordindeling, focus en screenshot. Folder Stacks en App Groups zijn dock-only helpers; Bureaublad tonen is een shellactie. Je kunt ook [aangepaste widgets](docs/guides/custom-widgets.md) toevoegen, die dynamisch worden geladen. Zet **Compact AI-gebruik** aan om elk AI-quotum te verkleinen tot zijn logo en wat er over is van de 5-uurslimiet; wijs erop om uit te klappen. **Compacte media** doet hetzelfde voor de media-widget: hij krimpt tot de albumhoes en een geluidsgolf die meebeweegt met de muziek, en opent naar titel, artiest en resterende tijd.
- **Gebruik je hele scherm.** Met het dock onderaan eindigen gemaximaliseerde vensters pal aan de bovenkant ervan, zelfs als het dock korter is dan de Windows-taakbalk, en volgen het als je het formaat wijzigt.
- **Gebruik elk scherm.** Heb een dock op elke monitor, of gebruik de optionele strook bovenaan het scherm.
- **Aanraking en pen werken ook.** Tik om te openen, lang drukken voor het contextmenu, slepen om opnieuw te ordenen, tweevingerpan en flick om te scrollen op het dock, de Dynamic Island en de flyouts. Pennen gedragen zich als precieze contacten, inclusief hover. Het Instellingenvenster behoudt het klassieke aanraking-als-muis-gedrag.
- **Verlies nooit je taakbalk.** Als OpenTaskbar sluit of crasht, komt de normale Windows-taakbalk vanzelf terug. Je kunt hem ook altijd herstellen met `OpenTaskbar.exe --restore`.

<div align="center">

| Dockinstellingen | Thema's |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Dockinstellingen" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Themagalerij" width="460" /> |

</div>

## Pas je dock aan

Wijzigingen worden toegepast terwijl het dock draait.

| Instelling | Waar | Wat je kunt kiezen |
| :--- | :--- | :--- |
| **Dockgrootte** | Instellingen → Dock | Extra klein, Klein, Compact, Middel, Groot of Extra groot |
| **Taakbalkschaal** | Instellingen → Dock | 50% tot 150% van de gekozen grootte, in stappen van 1%. Docks dunner dan het standaarddock verkleinen widgets, tussenruimte en indicatoren mee |
| **Pictogramgrootte** | Instellingen → Dock | 70% tot 120%, zonder de dockgrootte te veranderen |
| **Pictogramafstand** | Instellingen → Dock | Tot −16 px, wat pictogrammen dichter bij elkaar brengt zonder ze te laten raken |
| **Compact AI-gebruik** | Instellingen → Dock | Klapt AI-quotumwidgets in tot je erop wijst. Standaard uit |
| **Compacte media** | Instellingen → Dock | Klapt de media-widget in tot zijn albumhoes en een geluidsgolf die volgt wat er speelt. Wijs erop om titel, artiest, resterende tijd en afspeelknoppen te zien. Standaard uit |
| **Kleuren van Start, Zoeken en Taakweergave** | Instellingen → Dock, onder **Startknop en muis** | Elke kleur. **×** of **Resetten** gaat terug naar **Auto**, dat je thema volgt |
| **Hover-vergroting** | Instellingen → Animations | Vergrote grootte (tot 200%), verspreiding naar naburige pictogrammen, snelheid en lift |
| **Klikdruk** | Instellingen → Animations | Hoe ver een pictogram indrukt, of helemaal niet |
| **Effecten voor muis-over, starten, vensterherstel en aandacht** | Instellingen → Animations | Geen, hop, stuiter, puls, swing, spin, jelly, schudden of knipperen, elk met sterkte, duur en herhaling. Een muis-over-effect kan herhalen terwijl je erover hangt |
| **Effecten voor nieuwe en sluitende pictogrammen** | Instellingen → Animations | Nieuwe pictogrammen kunnen groeien en stijgen, vervagen, poppen of tollen; sluitende kunnen krimpen en vervagen, vervagen, vallen of tollen. Beide kunnen worden uitgeschakeld |
| **Genie-venstertransitie** | Instellingen → Animations | Optionele vensteranimatie bij minimaliseren vanuit het dock. Een recente Genie-minimalisatie kan ook hetzelfde venster terug animeren. Windows handelt de actie normaal af als er geen bruikbaar frame is |

Het Instellingenvenster zelf heeft een vlakke, neutrale uitstraling: kleine hoeken, grijze focus- en selectiekleuren, en thema's vermeld met voorbeelden van hun kleuren.

## Muissnelkoppelingen

| Doe dit | Wat het doet |
| :--- | :--- |
| `Shift + muiswiel` over het dock | Zijwaarts scrollen door pictogrammen |
| `Ctrl + muiswiel` over het dock | Zijwaarts scrollen, preciezer |
| `Middelen muisknop + slepen` | Bewegen door pictogrammen die niet passen |
| `Alt + F4` | Een venstervoorbeeld sluiten |
| `Esc` | Een geopend menu of popup sluiten |

## Aan de slag

1. Ga naar [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) en download het MSI-installatieprogramma: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (de meeste pc's) of [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (32-bits Windows).
2. Dubbelklik erop en kies een map naar keuze op de pagina **Destination Folder**. Het installeert alleen voor je gebruiker, voegt een snelkoppeling in het Startmenu toe en kan worden verwijderd via Instellingen → Apps. Geen beheerdersrechten of extra software nodig.

Liever niets installeren? Download [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (of de x86-build) en dubbelklik erop — hij draait vanaf waar je hem neerzet. De draagbare build controleert zelf op nieuwe versies. Releases bevatten ook een draagbare ZIP, een Store-klaar MSIX-pakket en `checksums.txt` (SHA-256) ter verificatie.

Je hebt Windows 10 (versie 2004 of nieuwer) of Windows 11 nodig. Zie [Installeren](docs/guides/installing.md) voor taaltransforms, stille implementatie en pakketbeheerdernotities.

Om de taal of het uiterlijk te wijzigen, open **Instellingen → Uiterlijk**. Er zijn 25 talen, waaronder Traditioneel Chinees (Taiwan); zie [Talen](docs/guides/localization.md).

## Privacy en licentie

OpenTaskbar verzamelt niets over jou. De draagbare build controleert standaard op updates; zet dat uit in Instellingen als je de controle niet wilt. Anders gaat hij alleen online wanneer je een functie aanzet die dat nodig heeft, zoals weer, en je inloggegevens blijven op je computer. Zie [PRIVACY.md](PRIVACY.md). Het is gratis onder de MIT-licentie — zie [LICENSE](LICENSE).

<details>
<summary><strong>Technische details (voor ontwikkelaars)</strong></summary>

Versie **v0.3.6-stable** (ontwikkelkanaal; stabiele releases worden verzonden als `vX.Y.Z-stable`). De repositoryroot is een Cargo-workspace; voer alle onderstaande commando's daarvandaan uit.

### Bouwen en controleren

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # het dock starten
cargo run --bin OpenTaskBar -- --settings   # alleen Instellingen openen

# Dev- en testbuilds bewaren alleen regeltabellen voor workspace-crates en
# geen debug-info voor afhankelijkheden (zie `[profile.dev]`). Voor een
# volledige debugsessie gebruik je:
cargo build --profile debugging              # uitvoer: artifacts/cargo/debugging/

# Dezelfde gates als CI
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

Bouwen vereist Rust 1.100+ (edition 2024, MSVC op Windows) en WiX 5.0.2 / Windows SDK voor installers. Gegenereerde build- en pakketbestanden staan onder `artifacts/`: Cargo-tussenproducten in `artifacts/cargo/`, draagbare en geversioneerde releasebestanden in `artifacts/release/`, MSI-pakketten in `artifacts/msi-rust/`, en MSIX-werk en -pakketten in `artifacts/msix-rust/`.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# Individuele bewerkingen (bouw de draagbare payload vóór MSI/MSIX).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # verwijdert release-outputs, niet de Cargo-cache

# Cargo-doelgrootte en opschoning van verouderde profielen (standaard dry-run; --yes zonder).
cargo xtask target status
cargo xtask target clean --dry-run
```

Ontwikkelreleases gebruiken automatisch `vX.Y.Z-<8-tekens Git HEAD SHA>` (bijv. `v0.3.5-0123abcd`); stabiele releases behouden `vX.Y.Z-stable`. De workspace gebruikt `X.Y.Z-dev` of `X.Y.Z-stable`; oudere `dev.N`-tags blijven geaccepteerd voor compatibiliteit. De Release-workflow accepteert een lege taginvoer. Expliciete tags moeten overeenkomen met de numerieke workspaceversie, het kanaal, de MSIX-identiteit en, voor committags, Git HEAD. Geen bronversie wordt automatisch verhoogd. De verzonden app embedt de releasetag en vergelijkt ontwikkelupdates met dezelfde basis op GitHub-publicatietijd, niet op SHA-volgorde. Windows-paden worden genormaliseerd voor externe packagingtools; UPX werkt op een relatieve staging-bestandsnaam en verifieert de gepackte EXE vóór promotie. De native release-CLI faalt snel en schrijft outputs onder `artifacts/`. `all` bouwt beide architecturen. MSI bevat 24 taaltransforms per architectuur; MSIX blijft ongetekend voor indiening bij de Microsoft Store. Draagbare EXE's en MSI-installers zijn ongetekend. De manifestgenerator leidt pakketbeheerder-hashes af van geverifieerde releasechecksums; het releasemanifest en de WinGet/Scoop-descriptors worden bewaard in een technisch CI-artefact van 90 dagen in plaats van als releaseassets gepubliceerd (de descriptors zijn regenereerbaar uit `checksums.txt` en de tag). Publicatie blijft een door de eigenaar geautoriseerde GitHub Actions-operatie; de CLI publiceert niet. Git wordt automatisch gevonden uit PATH, het Git for Windows-register, standaard installatiedirectories en gebruikelijke draagbare/pakketbeheerderlocaties (inclusief GitHub Desktop). Stel `OPENTASKBAR_GIT` in op het absolute uitvoerbare pad voor een ongebruikelijke installatie. `cargo xtask release doctor` meldt het opgeloste pad en de versie. Een schone Git-checkout is vereist: het releasemanifest legt de broncommit, tag en de SHA-256 van elk artefact vast. Packaging verifieert elk artefact en promoveert een geverifieerde staging-directory; bij mislukking blijft de vorige getagde releasebundel behouden. Voer geen gelijktijdige releasecommando's uit. Als een onderbroken run `artifacts/release.backup` of `artifacts/release.lock` achterlaat, verifieer dat er geen releaseproces actief is voordat je de backup herstelt of het verouderde slot verwijdert. Test de volledige pijplijn zonder te publiceren via Actions → Manual Packaging → full_release op de te beoordelen branch. WinGet-validatie gebruikt de geïnstalleerde winget-client; is hij niet beschikbaar in CI, voer validate-manifests dan lokaal uit. De oude PowerShell-packagingscripts zijn met pensioen.

Tests dekken deterministische instellingen-/i18n-/shellherstellogica; echt Windows-gedrag heeft de handmatige controles in [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md) nodig. Ontwerpnotities: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Werkgebied

Een onderdock reserveert alleen zijn zichtbare balk en onderste opening, op elke monitor waarop het staat. Windows reserveert niet minder dan de hoogte van de native taakbalk terwijl die taakbalk alleen verborgen is, dus schakelt OpenTaskbar de verborgen taakbalk ook over naar automatisch verbergen terwijl het dock draait, ook als het dock zelf zichtbaar blijft. De originele staat wordt eerst vastgelegd in het hersteljournal en wordt hersteld door de watchdog of `--restore`.

### Opdrachtregel

| Argument | Effect |
| :--- | :--- |
| *(geen)* | Enkelvoudige-instantieslot verwerven, hangend journal repareren, instellingen laden, het dock uitvoeren |
| `--settings` | Alleen het Instellingenvenster openen; afsluiten bij sluiten ervan |
| `--restore` | Het taakbalk-/flyouthersteljournal afspelen en afsluiten |
| `--extract-icons` | Pictogramextractie-worker aangestuurd via stdin/stdout |
| `--software-render` | Software-rendering afdwingen voor deze start |
| `--update*` / `action=update*` | Update-toast-activeringsargumenten afgehandeld door de in-app updater |

Er zijn geen bestandsbeheer- of paneellaanceermodi.

### Waar gegevens worden opgeslagen

Alles leeft in `%LOCALAPPDATA%\OpenTaskbar\`:

| Pad | Inhoud |
| :--- | :--- |
| `settings.json` | Voorkeuren, dockgeometrie, vastgepinde items, widget-ID's, profielen |
| `widget-data.json` | Quick Notes, herstelbare notitieconcepten, Todo-taken en File Drop-padverwijzingen |
| `log.txt` | Diagnostiek; geroteerd naar `log.old.txt` |
| `Themes\` | Geïnstalleerde themapakketten |
| `secrets\` | DPAPI-beveiligde providergegevens |
| `rust-cache\icon-cache\` | Geëxtraheerde pictogrammen |
| `taskbar-state.txt`, `flyout-positions.txt` | Hersteljournals |
| `OpenTaskbarWatchdog.exe` | Runtime-watchdog geëxtraheerd uit de app-EXE voor crashherstel |

Onbekende instellingssleutels blijven behouden bij opslaan, ongeldige JSON wordt geback-upt voordat standaarden worden hersteld, en geen geheim wordt naar het log of naar `.otbackup`-archieven geschreven. De oude aparte-mappenlayout is met pensioen; importeer een volledige back-up om daarvan te migreren.

### Widgetcatalogus

De ingebouwde catalogus wordt gegenereerd uit `crates/opentaskbar-app/src/widgets/registry.rs` en bevat 43 kaarten: Tijd en Weer (Klok en Datum, Prayer, Weer, Dagvoortgang, Stopwatch, Afteller), Systeem en Hardware (Systeemstatistieken, Netsnelheid, Batterij, Bluetooth-batterij, Opslag), AI-Quota's (Claude, Codex, OpenCode, Copilot, DeepSeek, Ollama, Kimi, OpenRouter, Cursor), Media en Besturing (Media, Audio, Snelle instellingen, Toetsenbordindeling), Productiviteit (Focus, Screenshot, Quick Notes, Todo, File Drop, Klembordgeschiedenis, Email), Financiën (Valuta's, Crypto, Beurs) en Ontwikkelaar (Git Status, GitHub Activity, Resend, Linear, Supabase, GitHub Notifications, GitHub Activity, GitHub Overview, LeetCode). Folder Stacks en App Groups zijn dock-only helpers, geen cataloguskaarten; Bureaublad tonen is een shellactie zonder dockchip. Aangepaste widgets draaien als afzonderlijke lokale processen en worden dynamisch aan de catalogus toegevoegd.

### Code-indeling

| Crate | Verantwoordelijkheid |
| :--- | :--- |
| `opentaskbar-core` | Instellingenschema, i18n (15 catalogi), paden, logging, deterministische logica |
| `opentaskbar-shell` | Taakbalkjournal, AppBar-reservering, flyoutherpositionering, watchdog |
| `opentaskbar-app` | DirectComposition-dock en GPUI-Instellingen-UI, widgetcatalogus, Win32-platformlaag |

Gebundelde bronnen leven in `resources/fonts/`, `resources/assets/` en `resources/themes/`; de root bevat ook `packaging/msix/`, en `tools/watchdog/`. Gebruikershandleidingen staan in `docs/guides/`, engineeringnotities in `docs/development/`. CI leeft in `.github/workflows/`: `ci.yml` (fmt, clippy, tests, debugbuild, x86-controle, MSRV, afhankelijkheidsbeleid, bron- en localegates) en `release.yml` (packaging met SLSA-attestatie en optionele VirusTotal-scan).

### Featureflags

Flags worden gelezen uit `DockSettings.extra`; standaarden komen overeen met de code.

| Flag | Standaard | Effect |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | Registerontdekking en tray-strook laten de native tray ongemoeid |
| `native_flyout_reposition` | `true` | Generatie-geannuleerde Start-/Zoek-/Meldingscentrum-positionering; `false` gebruikt legacy positionering alleen met journal |
| `enable_vertical_dock` | `true` | Linker-/rechterranden ingeschakeld; `false` forceert Onder |

De thema-editor, leveranciersacculezing en AI-inlogflows zijn altijd beschikbaar; ze worden niet gegated door instellingsflags.

</details>
