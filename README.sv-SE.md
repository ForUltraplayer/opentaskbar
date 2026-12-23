# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — en dock för Windows, som den i macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar på skrivbordet" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="Den flytande dockan" width="100%" />

</div>

OpenTaskbar ersätter aktivitetsfältet i Windows med en flytande rad av appikoner. Håll muspekaren över en ikon och den växer; klicka på den och appen öppnas. Det fungerar på Windows 10 och 11. Hämta det från [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8), använd MSI-installationsprogrammet för att lägga det i vilken mapp du vill, eller kör bara den portabla EXE-filen — inget av alternativen kräver administratörsbehörighet.

## Vad du kan göra med den

- **Se vad som är öppet.** Håll muspekaren över en appikon för att se dess öppna fönster. Klicka på ett fönster för att växla till det, eller använd × på dess förhandsgranskning för att stänga det.
- **Håll dina appar nära till hands.** Dra en app till dockan för att fästa den. Flytta runt ikoner, lägg relaterade appar i en grupp eller skapa en mappstapel. Dra en ikon från dockan för att lossa den.
- **Nå Windows-kontroller.** Start, Sök, Aktivitetsvy och Papperskorgen har egna knappar. Ge ikonerna för Start, Sök och Aktivitetsvy egna färger, eller låt dem följa ditt tema. Papperskorgen har samma storlek som dina appikoner och förstoras och animeras på samma sätt. Högerklicka på en app för att se dess hopplista i Windows (fästa uppgifter och senaste filer).
- **Dölj det när du vill.** Välj att ha det alltid synligt, dölja det när ett fönster täcker det, eller dölja det tills du flyttar musen till dess kant. Det flyttar också undan för spel och videor i helskärm.
- **Gör den till din egen.** Flytta den till skärmens nedre kant, vänster eller höger; ändra storlek, hörn och genomskinlighet; välj ett av tolv färgteman eller lägg till ditt eget. Gör dockan mycket mindre eller större, ändra storlek på dess ikoner separat och dra dem närmare varandra — se [Anpassa din dock](#anpassa-din-dock). Du kan till och med byta appikonerna — se [Teman](docs/guides/themes.md).
- **Animera dina ikoner.** Justera hur mycket ikonerna förstoras och välj vad som händer när du pekar på, öppnar, återställer eller stänger en app, eller när en app behöver uppmärksamhet.
- **Se användbara saker direkt.** 62 inbyggda widgetar visas i katalogen (65 totalt inklusive dock-endast hjälparna Mappstaplar och Appgrupper samt skalåtgärden Visa skrivbordet), bland annat klocka och datum, väder, dagens framsteg, stoppur, nedräkning, systemstatistik, nätverkshastighet, batteri, Bluetooth-batteri, lagring, nio AI-kvotleverantörer, media, ljud, snabba inställningar, tangentbordslayout, fokus, skärmtid, energiläge och skärmbild. Du kan också [lägga till egna widgetar](docs/guides/custom-widgets.md), som laddas dynamiskt. Slå på **Kompakt AI-användning** för att krympa varje AI-kvot till dess logotyp och det som återstår av 5-timmarsgränsen; peka på en för att expandera den. **Kompakt media** gör samma sak för mediewidgeten: den krymper till omslagsbilden och en ljudvåg som rör sig med musiken och öppnas till titel, artist och återstående tid.
- **Använd hela skärmen.** Med dockan längst ner slutar maximerade fönster precis vid dess överkant, även när dockan är kortare än Windows-aktivitetsfältet, och följer med när du ändrar storlek.
- **Använd varje skärm.** Ha en docka på varje bildskärm, eller använd den valfria listen högst upp på skärmen.
- **Pekskärm och penna fungerar också.** Tryck för att öppna, håll nedtryckt för snabbmenyn, dra för att ändra ordning, panorera med två fingrar och svep för att rulla på dockan, Dynamic Island och utfällningarna. Pennor fungerar som precisa kontakter, inklusive hovring. Inställningsfönstret behåller det klassiska beteendet där touch fungerar som mus.
- **Mista aldrig aktivitetsfältet.** Om OpenTaskbar stängs eller kraschar kommer det vanliga Windows-aktivitetsfältet tillbaka av sig självt. Du kan också återställa det när som helst med `OpenTaskbar.exe --restore`.

<div align="center">

| Dockinställningar | Teman |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Dockinställningar" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Temagalleri" width="460" /> |

</div>

## Anpassa din dock

Ändringar tillämpas medan dockan körs.

| Inställning | Var | Vad du kan välja |
| :--- | :--- | :--- |
| **Dockstorlek** | Inställningar → Dock | Extra liten, Liten, Kompakt, Medel, Stor eller Extra stor |
| **Aktivitetsfältets skala** | Inställningar → Dock | 50 % till 150 % av vald storlek, i steg om 1 %. Dockor som är tunnare än standarddockan krymper även widgetar, avstånd och indikatorer |
| **Ikonstorlek** | Inställningar → Dock | 70 % till 120 %, utan att ändra dockans storlek |
| **Ikonavstånd** | Inställningar → Dock | Ned till -16 px, vilket för ikonerna närmare varandra utan att de vidrör varandra |
| **Kompakt AI-användning** | Inställningar → Dock | Fäller ihop AI-kvotwidgetar tills du pekar på dem. Av som standard |
| **Kompakt media** | Inställningar → Dock | Fäller ihop mediewidgeten till omslagsbilden och en ljudvåg som följer det som spelas. Peka på den för att se titel, artist och återstående tid samt uppspelningsknapparna. Av som standard |
| **Färger för Start, Sök och Aktivitetsvy** | Inställningar → Dock, under **Startknapp och mus** | Valfri färg. **×** eller **Återställ** går tillbaka till **Auto**, som följer ditt tema |
| **Förstoring vid hovring** | Inställningar → Animationer | Förstorad storlek (upp till 200 %), spridning till närliggande ikoner, hastighet och lyft |
| **Tryck vid klick** | Inställningar → Animationer | Hur långt en ikon trycks in, eller inte alls |
| **Effekter för hovring, start, fönsteråterställning och uppmärksamhet** | Inställningar → Animationer | Ingen, hopp, studs, puls, sväng, snurr, gelé, skakning eller blink, var och en med styrka, varaktighet och upprepning. En hovringseffekt kan också upprepas medan du hovrar |
| **Effekter för nya och stängda ikoner** | Inställningar → Animationer | Nya ikoner kan växa och stiga, tona in, poppa eller snurra; stängda ikoner kan krympa och tona ut, tona ut, falla eller snurra. Båda kan stängas av |
| **Genie-fönsterövergång** | Inställningar → Animationer | Valfri fönsteranimation när du minimerar från dockan. En nyligen gjord Genie-minimering kan också animera samma fönster tillbaka. Windows utför åtgärden normalt när det inte finns någon användbar bildruta |

Själva inställningsfönstret har ett platt, neutralt utseende: små hörn, grå fokus- och markeringsfärger och teman listade med prover på sina färger.

## Musgenvägar

| Gör så här | Det gör |
| :--- | :--- |
| `Shift + mouse wheel` över dockan | Rulla i sidled genom ikonerna |
| `Ctrl + mouse wheel` över dockan | Rulla i sidled, mer exakt |
| `Middle mouse button + drag` | Flytta genom ikoner som inte får plats |
| `Alt + F4` | Stäng en fönsterförhandsgranskning |
| `Esc` | Stäng en öppen meny eller popup |

## Kom igång

### Microsoft Store

[Installera OpenTaskbar från Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8).

### GitHub Releases

1. Gå till [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) och ladda ner MSI-installationsprogrammet: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (de flesta datorer) eller [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (32-bitars Windows).
2. Dubbelklicka på den och välj vilken mapp du vill på sidan **Målmapp**. Den installeras endast för din användare, lägger till en genväg i Startmenyn och kan tas bort från Inställningar → Appar. Inga administratörsrättigheter eller extra programvara behövs.

Föredrar du att inte installera något? Ladda ner [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (eller x86-versionen) i stället och dubbelklicka på den — den körs från var du än lägger den. Den portabla versionen söker själv efter nya versioner. Utgåvorna innehåller även en portabel ZIP, ett MSIX-paket redo för Store och `checksums.txt` (SHA-256) för verifiering.

Du behöver Windows 10 (version 2004 eller senare) eller Windows 11. Se [Installation](docs/guides/installing.md) för språktransformationer, tyst distribution och anteckningar om pakethanterare, och [Distribution](docs/guides/distribution.md) för alla officiella kanaler (Microsoft Store, GitHub Releases, WinGet-källor) och status för tredjepartskataloger.

För att ändra språk eller utseende, öppna **Inställningar → Utseende**. Det finns 25 språk, inklusive traditionell kinesiska (Taiwan); se [Språk](docs/guides/localization.md).

Om du har problem med att återställa fönster som körs som administratör erbjuder MSI- och den portabla versionen en valfri inloggningsuppmaning. I **Inställningar → Preferenser** aktiverar du **Starta med Windows** och sedan **Begär administratörsbehörighet vid inloggning**. Windows frågar efter godkännande vid varje inloggning. Välj Neka för att starta med standardbehörigheter. Låt detta vara av om det inte behövs, eftersom appar som startas av en docka med förhöjd behörighet kan ärva dess behörigheter. Manuella starter påverkas inte.

## Integritet och licens

OpenTaskbar samlar inte in något om dig. Den portabla versionen söker efter uppdateringar som standard; stäng av det i Inställningar om du inte vill ha sökningen. Annars ansluter det bara till nätet när du slår på en funktion som behöver det, som väder, och dina inloggningsuppgifter stannar på din dator. Se [PRIVACY.md](PRIVACY.md). Det är gratis under MIT-licensen — se [LICENSE](LICENSE).

<details>
<summary><strong>Tekniska detaljer (för utvecklare)</strong></summary>

Version **v0.3.6-stable** (stabil kanal; utvecklingsversioner använder `vX.Y.Z-<8-character Git HEAD SHA>`). Förrådets rot är en Cargo-arbetsyta; kör alla kommandon nedan därifrån.

### Bygg och kontrollera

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

Bygget kräver Rust 1.100+ (edition 2024, MSVC på Windows) och WiX 5.0.2 / Windows SDK för installationsprogram. Genererade bygg- och paketfiler sparas under `artifacts/`: Cargo-mellanfiler i `artifacts/cargo/`, portabla och versionsnumrerade utgivningsfiler i `artifacts/release/`, MSI-paket i `artifacts/msi-rust/` och MSIX-arbetsfiler och -paket i `artifacts/msix-rust/`.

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

Utvecklingsversioner använder automatiskt `vX.Y.Z-<8-character Git HEAD SHA>` (till exempel `v0.3.5-0123abcd`); stabila versioner behåller `vX.Y.Z-stable`. Arbetsytan använder `X.Y.Z-dev` eller `X.Y.Z-stable`; äldre `dev.N`-taggar accepteras fortfarande för kompatibilitet. Release-arbetsflödet accepterar en tom tagg som indata. Uttryckliga taggar måste matcha den numeriska arbetsyteversionen, kanalen, MSIX-identiteten och, för commit-taggar, Git HEAD. Ingen källversion ökas automatiskt. Den levererade appen bäddar in utgivningstaggen och jämför utvecklingsuppdateringar med samma bas efter GitHubs publiceringstid, inte efter SHA-ordning. Windows-sökvägar normaliseras för externa paketeringsverktyg; UPX arbetar på ett relativt staging-filnamn och verifierar den packade körbara filen före befordran. Det inbyggda release-CLI:t misslyckas snabbt och skriver utdata under artifacts/. Alla bygger båda arkitekturerna. MSI innehåller 24 språktransformationer (25 språk totalt inklusive en-US) per arkitektur; MSIX förblir osignerat för inlämning till Microsoft Store. Portabla EXE-filer och MSI-installationsprogram är osignerade. Manifestgeneratorn härleder pakethanterarhashar från verifierade utgivningskontrollsummor; utgivningsmanifestet och WinGet/Scoop-beskrivningarna sparas i en 90 dagars CI-teknisk artefakt i stället för att publiceras som utgivningstillgångar (beskrivningarna kan återskapas från `checksums.txt` och taggen). Publicering är fortfarande en ägarauktoriserad GitHub Actions-åtgärd; CLI:t publicerar inte utgåvor. Git hittas automatiskt från PATH, registret för Git for Windows, standardinstallationskataloger och vanliga portabla/pakethanterarplatser (inklusive GitHub Desktop). För en ovanlig installation, ange `OPENTASKBAR_GIT` till den absoluta sökvägen till den körbara filen. `cargo xtask release doctor` rapporterar den hittade körbara filen och versionen. En ren Git-utcheckning krävs: utgivningsmanifestet registrerar källcommiten, taggen och varje artefakts SHA-256. Paketeringen verifierar varje artefakt och befordrar en verifierad staging-katalog; vid fel behålls föregående taggade utgivningspaket. Kör inte samtidiga release-kommandon. Om en avbruten körning lämnar artifacts/release.backup eller artifacts/release.lock, verifiera att ingen release-process är aktiv innan du återställer säkerhetskopian eller tar bort det föråldrade låset. Testa hela flödet utan att publicera via Actions → Manual Packaging → full_release på grenen som granskas. WinGet-validering använder den installerade winget-klienten; om den inte är tillgänglig i CI, kör validate-manifests lokalt. De gamla PowerShell-paketeringsskripten har tagits ur bruk.

Testerna täcker deterministisk logik för inställningar/i18n/skalåterställning; verkligt Windows-beteende kräver de manuella kontrollerna i [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). Designanteckningar: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Arbetsyta

En docka längst ner reserverar bara sin synliga rad och sitt nedre mellanrum, på varje bildskärm den finns på. Windows reserverar inte mindre än det inbyggda aktivitetsfältets höjd medan det aktivitetsfältet bara är dolt, så OpenTaskbar växlar också det dolda aktivitetsfältet till automatiskt döljande medan dockan körs, även när själva dockan förblir synlig. Det ursprungliga tillståndet registreras först i återställningsjournalen och återställs av watchdog-processen eller `--restore`.

### Kommandorad

| Argument | Effekt |
| :--- | :--- |
| *(ingen)* | Tar enkelinstanslåset, reparerar en väntande journal, läser in inställningar, kör dockan |
| `--settings` | Öppna bara inställningsfönstret; avsluta när det stängs |
| `--restore` | Spela upp återställningsjournalen för aktivitetsfältet/utfällningarna och avsluta |
| `--extract-icons` | Arbetare för ikonutvinning som styrs via stdin/stdout |
| `--software-render` | Tvinga mjukvarurendering för den här starten |
| `--uninstall-cleanup` | Ta bort appens start-/dataartefakter vid avinstallation |
| `--read-jumplist` | Hjälparbetare som anropas för att läsa en apps hopplista |
| `--update*` / `action=update*` | Aktiveringsargument för uppdateringsavisering som hanteras av den inbyggda uppdateraren |

Det finns inga startlägen för filhanterare eller paneler.

### Var data lagras

Allt ligger i `%LOCALAPPDATA%\OpenTaskbar\`:

| Sökväg | Innehåll |
| :--- | :--- |
| `settings.json` | Inställningar, dockans geometri, fästa objekt, widget-ID:n, profiler |
| `widget-data.json` | Snabba anteckningar, återställbara anteckningsutkast, att-göra-uppgifter och sökvägsreferenser för fildropp |
| `log.txt` | Diagnostik; roteras till `log.old.txt` |
| `Themes\` | Installerade temapaket |
| `secrets\` | Leverantörsuppgifter skyddade med DPAPI |
| `rust-cache\icon-cache\` | Extraherade ikoner |
| `taskbar-state.txt`, `flyout-positions.txt` | Återställningsjournaler |
| `OpenTaskbarWatchdog.exe` | Körtids-watchdog som extraheras från appens EXE för kraschåterställning |

Okända inställningsnycklar bevaras vid sparning, ogiltig JSON säkerhetskopieras innan standardvärden återställs och inga hemligheter skrivs till loggen eller till `.otbackup`-arkiv. Den gamla layouten med separata mappar har tagits ur bruk; importera en fullständig säkerhetskopia för att migrera från den.

### Widgetkatalog

Den inbyggda katalogen genereras från `crates/opentaskbar-widgets-ui/src/registry.rs` och innehåller 62 inbyggda katalogwidgetar (65 totalt inklusive dock-endast hjälparna Mappstaplar och Appgrupper samt skalåtgärden Visa skrivbordet). Egna widgetar körs som separata lokala processer och läggs till i katalogen dynamiskt.

### Kodstruktur

| Crate | Ansvar |
| :--- | :--- |
| `opentaskbar-core` | Inställningsschema, i18n (25 OTL4-kataloger), sökvägar, loggning, deterministisk logik |
| `opentaskbar-design` | Designtokens, paletter, temapaket, typografi, ikoner, Clear Crystal-glas |
| `opentaskbar-shell` | Aktivitetsfältsjournal, AppBar-reservering, omplacering av utfällningar, watchdog |
| `opentaskbar-platform` | Plattformshjälpare för Win32/WinRT, ikoner, bildskärmar, uppdaterare, systemfält, trådlöst batteri |
| `opentaskbar-ui` | Delad inbyggd UI-rendering, menyer, frågor, utfällningar, rörelse |
| `opentaskbar-widgets` | Telemetrileverantörer för widgetar, media/ljud/AI/nätverk/utvecklarintegrationer |
| `opentaskbar-widgets-ui` | Widgetregister, körtid, värd för egna widget-sidecar, utfällnings-UI |
| `opentaskbar-settings` | GPUI-inställnings-UI, temastudio, gruppredigerare, säkerhetskopiering/återställning |
| `opentaskbar-app` | DirectComposition-docka, Dynamic Island, Alt+Tab, körbar ingångspunkt |
| `tools/xtask` | Bygg-, språk-/käll-/versionsgrindar och inbyggt CLI för utgivningspaketering |

Medföljande resurser ligger i `resources/fonts/`, `resources/assets/` och `resources/themes/`; roten innehåller också `packaging/msix/` och `tools/watchdog/`. Användarguider finns i `docs/guides/`, tekniska anteckningar i `docs/development/`. CI finns i `.github/workflows/`: `ci.yml` (fmt, clippy, tester, felsökningsbygge, x86-kontroll, MSRV, beroendepolicy, käll- och språk grindar) och `release.yml` (paketering med SLSA-attestering och en valfri VirusTotal-skanning).

### Funktionsflaggor

Flaggor läses från `DockSettings.extra`; standardvärdena matchar koden.

| Flagga | Standard | Effekt |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | Registeridentifiering och systemfältsremsan lämnar det inbyggda systemfältet orört |
| `native_flyout_reposition` | `true` | Generationsavbruten placering av Start/Sök/Control Center; `false` använder äldre placering endast via journal |
| `enable_vertical_dock` | `true` | Vänster/höger kant aktiverad; `false` tvingar botten |

Temaredigeraren, läsning av leverantörsbatteri och AI-inloggningsflöden är alltid
tillgängliga; de styrs inte av inställningsflaggor.

</details>
