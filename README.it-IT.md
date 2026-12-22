# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Un dock per Windows, come quello su macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar sul desktop" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="Il dock flottante" width="100%" />

</div>

OpenTaskbar sostituisce la barra delle applicazioni di Windows con una fila flottante di icone app. Passa il mouse su un’icona e cresce; fai clic e l’app si apre. Funziona su Windows 10 e 11. Usa il programma di installazione MSI per metterlo nella cartella che vuoi, oppure esegui semplicemente l’EXE portatile: nessuna delle due opzioni richiede diritti di amministratore.

## Cosa puoi farci

- **Vedi cosa è aperto.** Passa il mouse sull’icona di un’app per vedere le sue finestre aperte. Fai clic su una finestra per passarci, oppure usa la × nella sua anteprima per chiuderla.
- **Tieni le app a portata di mano.** Trascina un’app sul dock per fissarla. Sposta le icone, raggruppa app correlate o crea una pila di cartelle. Trascina un’icona fuori dal dock per sfissarla.
- **Raggiungi i controlli di Windows.** Start, Cerca, Visualizzazione attività e Cestino hanno pulsanti propri. Dai a Start, Cerca e Visualizzazione attività colori propri, o lasciali abbinati al tema. Il Cestino ha la stessa dimensione delle icone delle app e si ingrandisce e anima come loro. Fai clic destro su un’app per vedere la sua Jump List di Windows (attività fissate e file recenti).
- **Nascondilo quando vuoi.** Scegli di tenerlo sempre visibile, nasconderlo quando una finestra lo copre, o mostrarlo solo quando sposti il mouse sul bordo. Si fa anche da parte per giochi e video a schermo intero.
- **Rendilo tuo.** Spostalo in fondo, a sinistra o a destra dello schermo; cambia dimensione, angoli e trasparenza; scegli uno dei sei temi colore o aggiungi il tuo. Rendi il dock molto più piccolo o più grande, dimensiona le sue icone separatamente e avvicinale — vedi [Personalizza il dock](#personalizza-il-dock). Puoi cambiare anche le icone delle app — vedi [Temi](docs/guides/themes.md).
- **Anima le tue icone.** Regola quanto si ingrandiscono le icone e scegli cosa succede quando punti, apri, ripristini o chiudi un’app, o quando chiede attenzione.
- **Vedi cose utili a colpo d’occhio.** Nel catalogo compaiono 25 widget integrati, tra cui orologio e data, meteo, avanzamento del giorno, cronometro, conto alla rovescia, statistiche di sistema, velocità di rete, batteria, batteria Bluetooth, archiviazione, nove provider di quote IA, media, audio, impostazioni rapide, layout di tastiera, focus e screenshot. Folder Stacks e App Groups sono aiutanti solo per il dock; Mostra desktop è un’azione della shell. Puoi anche [aggiungere widget personalizzati](docs/guides/custom-widgets.md), caricati dinamicamente. Attiva **Uso IA compatto** per ridurre ogni quota IA al suo logo e a quanto resta del limite di 5 ore; puntaci sopra per espanderlo. **Media compatto** fa lo stesso per il widget media: si riduce alla copertina dell’album e a un’onda sonora che si muove con la musica, e si apre a titolo, artista e tempo rimasto.
- **Usa tutto lo schermo.** Con il dock in basso, le finestre massimizzate finiscono proprio sulla sua sommità, anche quando il dock è più corto della barra di Windows, e lo seguono quando lo ridimensioni.
- **Usa ogni schermo.** Avere un dock su ogni monitor, oppure usa la striscia opzionale in alto sullo schermo.
- **Funzionano anche tocco e penna.** Tocca per aprire, pressione lunga per il menu contestuale, trascina per riordinare, panoramica a due dita e scorrimento con flick sul dock, Dynamic Island e flyout. Le penne agiscono come contatti precisi, incluso l’hover. La finestra Impostazioni mantiene il classico comportamento tocco-come-mouse.
- **Non perdere mai la barra delle applicazioni.** Se OpenTaskbar si chiude o si blocca, la normale barra di Windows torna da sola. Puoi anche ripristinarla in qualsiasi momento con `OpenTaskbar.exe --restore`.

<div align="center">

| Impostazioni del dock | Temi |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Impostazioni del dock" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Galleria dei temi" width="460" /> |

</div>

## Personalizza il dock

Le modifiche si applicano mentre il dock è in esecuzione.

| Impostazione | Dove | Cosa puoi scegliere |
| :--- | :--- | :--- |
| **Dimensione del dock** | Impostazioni → Dock | Extra piccola, Piccola, Compatta, Media, Grande o Extra grande |
| **Scala della barra delle applicazioni** | Impostazioni → Dock | Dal 50% al 150% della dimensione scelta, a passi dell’1%. Dock più sottili dello standard riducono con sé widget, spaziature e indicatori |
| **Dimensione icone** | Impostazioni → Dock | Dal 70% al 120%, senza cambiare la dimensione del dock |
| **Spaziatura icone** | Impostazioni → Dock | Fino a −16 px, che avvicina le icone senza farle toccare |
| **Uso IA compatto** | Impostazioni → Dock | Comprime i widget delle quote IA finché non ci punti sopra. Spento per impostazione predefinita |
| **Media compatto** | Impostazioni → Dock | Comprime il widget media sulla copertina e su un’onda sonora che segue ciò che viene riprodotto. Puntaci sopra per vedere titolo, artista, tempo rimasto e pulsanti di riproduzione. Spento per impostazione predefinita |
| **Colori di Start, Cerca e Visualizzazione attività** | Impostazioni → Dock, sotto **Pulsante Start e mouse** | Qualsiasi colore. **×** o **Ripristina** torna a **Automatico**, che segue il tema |
| **Ingrandimento al passaggio del mouse** | Impostazioni → Animations | Dimensione ingrandita (fino al 200%), propagazione alle icone vicine, velocità e sollevamento |
| **Pressione al clic** | Impostazioni → Animations | Quanto un’icona si preme dentro, o per nulla |
| **Effetti di passaggio del mouse, avvio, ripristino finestra e attenzione** | Impostazioni → Animations | Nessuno, salto, rimbalzo, pulsazione, oscillazione, rotazione, gelatina, scuotimento o lampeggio, ciascuno con intensità, durata e ripetizione. Un effetto da passaggio del mouse può ripetersi mentre ci stai sopra |
| **Effetti icone nuove e in chiusura** | Impostazioni → Animations | Le icone nuove possono crescere e salire, dissolvenza, pop o rotazione; quelle in chiusura possono rimpicciolirsi e dissolversi, dissolversi, cadere o ruotare. Entrambi possono essere disattivati |
| **Transizione finestra Genie** | Impostazioni → Animations | Animazione finestra opzionale alla minimizzazione dal dock. Una minimizzazione Genie recente può anche animare il ritorno della stessa finestra. Windows esegue normalmente l’azione quando non c’è un fotogramma utilizzabile |

La finestra Impostazioni stessa ha un aspetto piatto e neutro: angoli piccoli, colori grigi di focus e selezione, e temi elencati con campioni dei loro colori.

## Scorciatoie del mouse

| Fai questo | Cosa succede |
| :--- | :--- |
| `Maiusc + rotella del mouse` sul dock | Scorri lateralmente tra le icone |
| `Ctrl + rotella del mouse` sul dock | Scorri lateralmente, più precisamente |
| `Pulsante centrale del mouse + trascina` | Avanza tra le icone che non ci stanno |
| `Alt + F4` | Chiudi un’anteprima finestra |
| `Esc` | Chiudi un menu o popup aperto |

## Metterlo in funzione

1. Vai su [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) e scarica il programma di installazione MSI: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (la maggior parte dei PC) oppure [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (Windows a 32 bit).
2. Fai doppio clic e scegli qualsiasi cartella nella pagina **Destination Folder**. Si installa solo per il tuo utente, aggiunge un collegamento al menu Start e si può rimuovere da Impostazioni → App. Nessun diritto di amministratore o software aggiuntivo necessario.

Preferisci non installare nulla? Scarica invece [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (o la versione x86) e fai doppio clic: si esegue da ovunque tu lo metta. La build portatile controlla da sola le nuove versioni. Le release includono anche uno ZIP portatile, un pacchetto MSIX pronto per lo Store e `checksums.txt` (SHA-256) per la verifica.

Ti servono Windows 10 (versione 2004 o successiva) o Windows 11. Vedi [Installazione](docs/guides/installing.md) per trasformazioni di lingua, distribuzione silenziosa e note sui gestori di pacchetti.

Per cambiare lingua o aspetto, apri **Impostazioni → Aspetto**. Ci sono 25 lingue, incluso il cinese tradizionale (Taiwan); vedi [Lingue](docs/guides/localization.md).

## Privacy e licenza

OpenTaskbar non raccoglie nulla su di te. La build portatile controlla gli aggiornamenti per impostazione predefinita; disattiva il controllo nelle Impostazioni se non lo vuoi. Altrimenti va online solo quando attivi una funzione che ne ha bisogno, come il meteo, e le tue credenziali restano sul tuo computer. Vedi [PRIVACY.md](PRIVACY.md). È gratuito con licenza MIT — vedi [LICENSE](LICENSE).

<details>
<summary><strong>Dettagli tecnici (per sviluppatori)</strong></summary>

Versione **v0.3.6-stable** (canale di sviluppo; le release stabili vengono pubblicate come `vX.Y.Z-stable`). La radice del repository è un workspace Cargo; esegui tutti i comandi seguenti da lì.

### Compilare e verificare

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # avvia il dock
cargo run --bin OpenTaskBar -- --settings   # apre solo Impostazioni

# Le build dev e di test conservano solo tabelle di righe per i crate del
# workspace e nessuna informazione di debug per le dipendenze (vedi `[profile.dev]`).
# Per una sessione di debug completa usa:
cargo build --profile debugging              # output: artifacts/cargo/debugging/

# Stessi gate della CI
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

La compilazione richiede Rust 1.100+ (edition 2024, MSVC su Windows) e WiX 5.0.2 / Windows SDK per i programmi di installazione. Build generati e file di pacchetto sono conservati sotto `artifacts/`: intermedi Cargo in `artifacts/cargo/`, file portatili e di release versionati in `artifacts/release/`, pacchetti MSI in `artifacts/msi-rust/`, e lavoro e pacchetti MSIX in `artifacts/msix-rust/`.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# Operazioni singole (compila il payload portatile prima di MSI/MSIX).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # rimuove gli output di release, non la cache Cargo

# Dimensione target Cargo e pulizia dei profili obsoleti (dry-run predefinito; --yes senza).
cargo xtask target status
cargo xtask target clean --dry-run
```

Le release di sviluppo usano automaticamente `vX.Y.Z-<SHA Git HEAD a 8 caratteri>` (es. `v0.3.5-0123abcd`); quelle stabili mantengono `vX.Y.Z-stable`. Il workspace usa `X.Y.Z-dev` o `X.Y.Z-stable`; i vecchi tag `dev.N` continuano a essere accettati per compatibilità. Il workflow Release accetta un tag vuoto. I tag espliciti devono corrispondere alla versione numerica del workspace, al canale, all’identità MSIX e, per i tag di commit, al Git HEAD. Nessuna versione sorgente viene incrementata automaticamente. L’app spedita incorpora il tag di release e confronta gli aggiornamenti di sviluppo con la stessa base per tempo di pubblicazione su GitHub, non per ordine SHA. I percorsi Windows sono normalizzati per strumenti di packaging esterni; UPX opera su un nome file di staging relativo e verifica l’EXE impacchettato prima della promozione. La CLI di release nativa fallisce velocemente e scrive gli output sotto `artifacts/`. `all` compila entrambe le architetture. MSI include 24 trasformazioni di lingua per architettura; MSIX resta non firmato per l’invio al Microsoft Store. Gli EXE portatili e i programmi MSI non sono firmati. Il generatore di manifesti deriva gli hash dei gestori di pacchetti dai checksum di release verificati; il manifesto di release e i descrittori WinGet/Scoop sono conservati in un artefatto tecnico CI di 90 giorni invece di essere pubblicati come asset (i descrittori sono rigenerabili da `checksums.txt` e dal tag). La pubblicazione resta un’operazione GitHub Actions autorizzata dal proprietario; la CLI non pubblica. Git viene trovato automaticamente da PATH, registro di Git for Windows, directory di installazione standard e posizioni portatili/comuni dei gestori (incluso GitHub Desktop). Per un’installazione insolita imposta `OPENTASKBAR_GIT` sul percorso assoluto dell’eseguibile. `cargo xtask release doctor` riporta il percorso risolto e la versione. È richiesto un checkout Git pulito: il manifesto di release registra commit sorgente, tag e SHA-256 di ogni artefatto. Il packaging verifica ogni artefatto e promuove una directory di staging verificata; in caso di errore viene conservato il bundle della release precedente. Non eseguire comandi di release concorrenti. Se un’esecuzione interrotta lascia `artifacts/release.backup` o `artifacts/release.lock`, verifica che nessun processo di release sia attivo prima di recuperare il backup o rimuovere il blocco obsoleto. Testa l’intera pipeline senza pubblicare via Actions → Manual Packaging → full_release sul branch in revisione. La validazione WinGet usa il client winget installato; se non disponibile in CI, esegui validate-manifests in locale. I vecchi script di packaging PowerShell sono andati in pensione.

I test coprono la logica deterministica di impostazioni/i18n/recupero shell; il comportamento reale su Windows richiede i controlli manuali in [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). Note di design: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Area di lavoro

Un dock inferiore riserva solo la sua barra visibile e lo spazio inferiore, su ogni monitor in cui si trova. Windows non riserverà meno dell’altezza della barra nativa mentre quella barra è semplicemente nascosta, quindi OpenTaskbar passa anche la barra nascosta a nascondi-auto mentre il dock è in esecuzione, anche quando il dock stesso resta visibile. Lo stato originale viene prima registrato nel journal di recupero ed è ripristinato dal watchdog o da `--restore`.

### Riga di comando

| Argomento | Effetto |
| :--- | :--- |
| *(nessuno)* | Acquisisce il blocco istanza singola, ripara un journal in sospeso, carica le impostazioni, esegue il dock |
| `--settings` | Apre solo la finestra Impostazioni; esce alla chiusura |
| `--restore` | Riproduce il journal di recupero barra/flyout ed esce |
| `--extract-icons` | Worker di estrazione icone guidato via stdin/stdout |
| `--software-render` | Forza il rendering software per questo avvio |
| `--update*` / `action=update*` | Argomenti di attivazione toast aggiornamento gestiti dall’updater integrato |

Non ci sono modalità di avvio di file manager o pannello.

### Dove sono conservati i dati

Tutto vive in `%LOCALAPPDATA%\OpenTaskbar\`:

| Percorso | Contenuto |
| :--- | :--- |
| `settings.json` | Preferenze, geometria del dock, fissati, ID widget, profili |
| `widget-data.json` | Quick Notes, bozze recuperabili, attività Todo e riferimenti percorso File Drop |
| `log.txt` | Diagnostica; ruotato in `log.old.txt` |
| `Themes\` | Pacchetti tema installati |
| `secrets\` | Credenziali provider protette da DPAPI |
| `rust-cache\icon-cache\` | Icone estratte |
| `taskbar-state.txt`, `flyout-positions.txt` | Journal di recupero |
| `OpenTaskbarWatchdog.exe` | Watchdog runtime estratto dall’EXE dell’app per il recupero da crash |

Le chiavi impostazioni sconosciute vengono conservate al salvataggio, il JSON non valido viene salvato prima del ripristino dei valori predefiniti, e nessun segreto viene scritto nel log o negli archivi `.otbackup`. Il vecchio layout a cartelle separate è in pensione; importa un backup completo per migrare da esso.

### Catalogo widget

Il catalogo integrato è generato da `crates/opentaskbar-app/src/widgets/registry.rs` e contiene 43 schede: Tempo e Meteo (Orologio e Data, Prayer, Meteo, Avanzamento giorno, Cronometro, Conto alla rovescia), Sistema e Hardware (Statistiche di sistema, Velocità di rete, Batteria, Batteria Bluetooth, Archiviazione), Quote IA (Claude, Codex, OpenCode, Copilot, DeepSeek, Ollama, Kimi, OpenRouter, Cursor), Media e Controlli (Media, Audio, Impostazioni rapide, Layout tastiera), Produttività (Focus, Screenshot, Quick Notes, Todo, File Drop, Cronologia appunti, Email), Finanza (Valute, Cripto, Borsa) e Sviluppatore (Git Status, GitHub Activity, Resend, Linear, Supabase, GitHub Notifications, GitHub Activity, GitHub Overview, LeetCode). Folder Stacks e App Groups sono aiutanti solo per il dock, non schede di catalogo; Mostra desktop è un’azione shell senza chip nel dock. I widget personalizzati girano come processi locali separati e vengono aggiunti dinamicamente al catalogo.

### Layout del codice

| Crate | Responsabilità |
| :--- | :--- |
| `opentaskbar-core` | Schema impostazioni, i18n (15 cataloghi), percorsi, logging, logica deterministica |
| `opentaskbar-shell` | Journal barra, riserva AppBar, riposizionamento flyout, watchdog |
| `opentaskbar-app` | Dock DirectComposition e UI Impostazioni GPUI, catalogo widget, strato piattaforma Win32 |

Le risorse incluse vivono in `resources/fonts/`, `resources/assets/` e `resources/themes/`; la radice contiene anche `packaging/msix/`, e `tools/watchdog/`. Le guide utente sono in `docs/guides/`, le note di ingegneria in `docs/development/`. La CI vive in `.github/workflows/`: `ci.yml` (fmt, clippy, test, build di debug, controllo x86, MSRV, policy delle dipendenze, gate sorgente e locale) e `release.yml` (packaging con attestazione SLSA e scansione VirusTotal opzionale).

### Flag di funzionalità

I flag si leggono da `DockSettings.extra`; i valori predefiniti corrispondono al codice.

| Flag | Predefinito | Effetto |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | La scoperta da registro e la striscia tray lasciano intatto il tray nativo |
| `native_flyout_reposition` | `true` | Riposizionamento Start/Cerca/Centro notifiche cancellabile per generazione; `false` usa il vecchio posizionamento solo-journal |
| `enable_vertical_dock` | `true` | Bordi sinistro/destro abilitati; `false` forza In basso |

L’editor di temi, la lettura batteria del produttore e i flussi di accesso IA sono sempre disponibili; non sono gated da flag impostazioni.

</details>
