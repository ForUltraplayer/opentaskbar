# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — dok za Windows, kao onaj na macOS-u." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar na radnoj površini" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="Lebdeći dok" width="100%" />

</div>

OpenTaskbar menja Windows traku zadataka lebdećim nizom ikona aplikacija. Pređite mišem preko ikone i ona raste; kliknite na nju i aplikacija se otvara. Radi na Windows 10 i 11. Preuzmite ga iz [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8), koristite MSI instalaciju da ga smestite u koju god fasciklu želite ili jednostavno pokrenite prenosivu EXE datoteku — nijedna opcija ne zahteva administratorska prava.

## Šta možete da radite s njim

- **Vidite šta je otvoreno.** Pređite mišem preko ikone aplikacije da vidite njene otvorene prozore. Kliknite na prozor da pređete na njega ili koristite × na njegovom pregledu da ga zatvorite.
- **Držite aplikacije pri ruci.** Prevucite aplikaciju na dok da je prikujete. Pomerajte ikone, stavite povezane aplikacije u grupu ili napravite skup foldera. Prevucite ikonu sa doka da je otkujete.
- **Dostignite Windows kontrole.** Start, Pretraga, Prikaz zadataka i Korpa za otpatke imaju sopstvene dugmiće. Dajte ikonama Start, Pretraga i Prikaz zadataka sopstvene boje ili ih ostavite da prate vašu temu. Korpa za otpatke je iste veličine kao ikone vaših aplikacija i uvećava se i animira kao one. Kliknite desnim tasterom miša na aplikaciju da vidite njen Windows Jump List (prikovane zadatke i nedavne datoteke).
- **Sakrijte ga kada želite.** Izaberite da uvek bude vidljiv, da se sakrije kada ga prozor prekrije ili da se sakrije dok ne pomerite miš na njegovu ivicu. Takođe se sklanja radi igara i video snimaka na celom ekranu.
- **Učinite ga svojim.** Pomerite ga na dno, levu ili desnu stranu ekrana; promenite veličinu, uglove i providan izgled; izaberite jednu od dvanaest tema boja ili dodajte svoju. Učinite dok mnogo manjim ili većim, posebno podesite veličinu njegovih ikona i približite ih jedne drugima — pogledajte [Prilagodite svoj dok](#prilagodite-svoj-dok). Možete čak i da promenite ikone aplikacija — pogledajte [Teme](docs/guides/themes.md).
- **Animirajte svoje ikone.** Podesite koliko se ikone uvećavaju i izaberite šta se dešava kada pokažete na aplikaciju, otvorite je, vratite ili zatvorite, ili kada aplikacija zahteva pažnju.
- **Vidite korisne stvari na prvi pogled.** 62 ugrađena vidžeta pojavljuju se u katalogu (ukupno 65, uključujući pomoćnike samo za dok Skupovi foldera i Grupe aplikacija, kao i shell akciju Prikaži radnu površinu), uključujući sat i datum, vreme, napredak dana, štopericu, odbrojavanje, sistemsku statistiku, brzinu mreže, bateriju, Bluetooth bateriju, skladište, devet provajdera AI kvota, medije, zvuk, brza podešavanja, raspored tastature, fokus, vreme ispred ekrana, režim napajanja i snimak ekrana. Možete i da [dodate prilagođene vidžete](docs/guides/custom-widgets.md), koji se učitavaju dinamički. Uključite **Kompaktnu AI potrošnju** da biste svaku AI kvotu smanjili na njen logo i ono što je ostalo od petočasovnog ograničenja; pokažite na nju da je proširite. **Kompaktni mediji** rade isto za vidžet medija: smanjuje se na omot albuma i zvučni talas koji se kreće sa muzikom, a otvara se na naslov, izvođača i preostalo vreme.
- **Iskoristite ceo ekran.** Kada je dok na dnu, maksimizirani prozori se završavaju tačno na njegovom vrhu, čak i kada je dok niži od Windows trake zadataka, i prate ga kada promenite veličinu.
- **Iskoristite svaki ekran.** Imajte dok na svakom monitoru ili koristite opcionu traku na vrhu ekrana.
- **Dodir i olovka takođe rade.** Dodirnite da otvorite, držite pritisnuto za kontekstni meni, prevucite da promenite redosled, pomerajte sa dva prsta i prevlačite da skrolujete po doku, Dynamic Island-u i iskačućim panelima. Olovke deluju kao precizni kontakti, uključujući prelazak. Prozor podešavanja zadržava klasično ponašanje dodira kao miša.
- **Nikada ne izgubite traku zadataka.** Ako se OpenTaskbar zatvori ili sruši, normalna Windows traka zadataka se sama vraća. Možete je i ručno vratiti u bilo kom trenutku pomoću `OpenTaskbar.exe --restore`.

<div align="center">

| Podešavanja doka | Teme |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Podešavanja doka" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Galerija tema" width="460" /> |

</div>

## Prilagodite svoj dok

Promene se primenjuju dok je dok pokrenut.

| Podešavanje | Gde | Šta možete da izaberete |
| :--- | :--- | :--- |
| **Veličina doka** | Podešavanja → Dok | Vrlo mala, Mala, Kompaktna, Srednja, Velika ili Vrlo velika |
| **Razmera trake zadataka** | Podešavanja → Dok | 50% do 150% izabrane veličine, u koracima od 1%. Dokovi tanji od standardnog smanjuju i vidžete, razmake i indikatore |
| **Veličina ikona** | Podešavanja → Dok | 70% do 120%, bez promene veličine doka |
| **Razmak ikona** | Podešavanja → Dok | Sve do -16 px, što približava ikone bez da se dodiruju |
| **Kompaktna AI potrošnja** | Podešavanja → Dok | Skuplja vidžete AI kvota dok ne pokažete na njih. Podrazumevano isključeno |
| **Kompaktni mediji** | Podešavanja → Dok | Skuplja vidžet medija na omot albuma i zvučni talas koji prati ono što se reprodukuje. Pokažite na njega da vidite naslov, izvođača i preostalo vreme, kao i dugmiće za reprodukciju. Podrazumevano isključeno |
| **Boje za Start, Pretraga i Prikaz zadataka** | Podešavanja → Dok, pod **Dugme Start i miš** | Bilo koja boja. **×** ili **Resetuj** vraća na **Automatski**, što prati vašu temu |
| **Uvećanje pri prelasku** | Podešavanja → Animacije | Uvećana veličina (do 200%), širenje na obližnje ikone, brzina i podizanje |
| **Pritisak pri kliku** | Podešavanja → Animacije | Koliko se ikona utiskuje, ili uopšte ne |
| **Efekti prelaska mišem, pokretanja, vraćanja prozora i privlačenja pažnje** | Podešavanja → Animacije | Nijedan, skok, odskok, puls, zamah, okretanje, žele, tresenje ili treptanje, svaki sa jačinom, trajanjem i ponavljanjem. Efekat prelaska mišem može se ponavljati dok držite miš iznad |
| **Efekti novih ikona i ikona koje se zatvaraju** | Podešavanja → Animacije | Nove ikone mogu da rastu i podižu se, da se pojave postepeno, iskoče ili se okreću; ikone koje se zatvaraju mogu da se smanje i nestanu, nestanu, padnu ili se okreću. Oba mogu da se isključe |
| **Genie prelaz prozora** | Podešavanja → Animacije | Opciona animacija prozora pri minimiziranju sa doka. Nedavno Genie minimiziranje može i da animira isti prozor nazad. Windows obavlja radnju normalno kada nema upotrebljivog kadra |

Sam prozor podešavanja ima ravan, neutralan izgled: mali uglovi, sive boje fokusa i selekcije i teme prikazane sa uzorcima svojih boja.

## Prečice mišem

| Uradite ovo | To radi |
| :--- | :--- |
| `Shift + mouse wheel` preko doka | Skrolujte bočno kroz ikone |
| `Ctrl + mouse wheel` preko doka | Skrolujte bočno, preciznije |
| `Middle mouse button + drag` | Pomerajte se kroz ikone koje ne staju |
| `Alt + F4` | Zatvorite pregled prozora |
| `Esc` | Zatvorite otvoreni meni ili iskačući prozor |

## Pokrenite ga

### Microsoft Store

[Instalirajte OpenTaskbar iz Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8).

### GitHub Releases

1. Idite na [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) i preuzmite MSI instalaciju: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (većina računara) ili [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (32-bitni Windows).
2. Dvaput kliknite na nju i izaberite koju god fasciklu želite na stranici **Odredišna fascikla**. Instalira se samo za vašeg korisnika, dodaje prečicu u meni Start i može se ukloniti iz Podešavanja → Aplikacije. Nisu potrebna administratorska prava ni dodatni softver.

Radije ne biste ništa instalirali? Preuzmite umesto toga [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (ili x86 verziju) i dvaput kliknite na nju — radi iz bilo kog foldera u koji je stavite. Prenosiva verzija sama proverava da li ima novih verzija. Izdanja uključuju i prenosivi ZIP, MSIX paket spreman za Store i `checksums.txt` (SHA-256) za proveru.

Potreban vam je Windows 10 (verzija 2004 ili noviji) ili Windows 11. Pogledajte [Instalacija](docs/guides/installing.md) za transformacije jezika, tihu instalaciju i napomene o menadžerima paketa, i [Distribucija](docs/guides/distribution.md) za sve zvanične kanale (Microsoft Store, GitHub Releases, WinGet izvori) i status kataloga trećih strana.

Da promenite jezik ili izgled, otvorite **Podešavanja → Izgled**. Postoji 25 jezika, uključujući tradicionalni kineski (Tajvan); pogledajte [Jezici](docs/guides/localization.md).

Ako imate problema sa vraćanjem prozora koji rade kao administrator, MSI i prenosiva verzija nude opcionu prijavu. U **Podešavanja → Opcije** uključite **Pokreni sa Windows-om**, a zatim **Zatraži administratorska prava pri prijavi**. Windows traži odobrenje pri svakoj prijavi. Odbijte da biste se pokrenuli sa standardnim dozvolama. Ostavite ovo isključeno osim ako je potrebno, jer aplikacije pokrenute sa dokom sa povišenim pravima mogu da naslede njegova prava. Ručna pokretanja se ne menjaju.

## Privatnost i licenca

OpenTaskbar ne prikuplja ništa o vama. Prenosiva verzija podrazumevano proverava ažuriranja; isključite to u podešavanjima ako ne želite proveru. U suprotnom odlazi na internet samo kada uključite funkciju koja to zahteva, kao što je vreme, a vaši kredencijali ostaju na vašem računaru. Pogledajte [PRIVACY.md](PRIVACY.md). Besplatan je pod MIT licencom — pogledajte [LICENSE](LICENSE).

<details>
<summary><strong>Tehnički detalji (za programere)</strong></summary>

Verzija **v0.3.8-stable** (stabilni kanal; razvojna izdanja koriste `vX.Y.Z-<8-character Git HEAD SHA>`). Koren repozitorijuma je Cargo radni prostor; pokrenite sve komande ispod iz njega.

### Izgradite i proverite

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

Izgradnja zahteva Rust 1.100+ (izdanje 2024, MSVC na Windows-u) i WiX 5.0.2 / Windows SDK za instalacije. Generisane datoteke izgradnje i pakovanja čuvaju se u `artifacts/`: Cargo međudatoteke u `artifacts/cargo/`, prenosive i verzionisane datoteke izdanja u `artifacts/release/`, MSI paketi u `artifacts/msi-rust/` i MSIX radne datoteke i paketi u `artifacts/msix-rust/`.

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

Razvojna izdanja automatski koriste `vX.Y.Z-<8-character Git HEAD SHA>` (na primer `v0.3.5-0123abcd`); stabilna izdanja zadržavaju `vX.Y.Z-stable`. Radni prostor koristi `X.Y.Z-dev` ili `X.Y.Z-stable`; starije `dev.N` oznake ostaju prihvaćene radi kompatibilnosti. Release radni tok prihvata prazan unos oznake. Eksplicitne oznake moraju se poklapati sa numeričkom verzijom radnog prostora, kanalom, MSIX identitetom i, za oznake commit-a, Git HEAD-om. Nijedna izvorna verzija se ne povećava automatski. Isporučena aplikacija ugrađuje oznaku izdanja i upoređuje razvojna ažuriranja iste osnove po vremenu objavljivanja na GitHub-u, a ne po redosledu SHA. Windows putanje se normalizuju za spoljne alate za pakovanje; UPX radi na relativnom nazivu staging datoteke i verifikuje zapakovanu izvršnu datoteku pre promocije. Izvorni release CLI brzo pada i upisuje izlaze u artifacts/. Svi grade obe arhitekture. MSI uključuje 24 jezičke transformacije (ukupno 25 jezika uključujući en-US) po arhitekturi; MSIX ostaje nepotpisan za slanje u Microsoft Store. Prenosivi EXE-ovi i MSI instalacije su nepotpisani. Generator manifesta izvodi hešove menadžera paketa iz verifikovanih kontrolnih suma izdanja; manifest izdanja i WinGet/Scoop opisi čuvaju se u 90-dnevnom CI tehničkom artefaktu umesto da se objavljuju kao sredstva izdanja (opisi se mogu ponovo generisati iz `checksums.txt` i oznake). Objavljivanje je i dalje operacija GitHub Actions koju odobrava vlasnik; CLI ne objavljuje izdanja. Git se pronalazi automatski iz PATH-a, registra za Git for Windows, standardnih instalacionih direktorijuma i uobičajenih prenosivih lokacija/menadžera paketa (uključujući GitHub Desktop). Za neobičnu instalaciju postavite `OPENTASKBAR_GIT` na apsolutnu putanju izvršne datoteke. `cargo xtask release doctor` prijavljuje pronađenu izvršnu datoteku i verziju. Potrebna je čista Git radna kopija: manifest izdanja beleži izvorni commit, oznaku i SHA-256 svakog artefakta. Pakovanje verifikuje svaki artefakt i promoviše verifikovani staging direktorijum; u slučaju greške prethodni označeni paket izdanja se zadržava. Ne pokrećite paralelne release komande. Ako prekinuto pokretanje ostavi artifacts/release.backup ili artifacts/release.lock, proverite da nijedan release proces nije aktivan pre oporavka rezervne kopije ili uklanjanja zastarele brave. Testirajte ceo tok bez objavljivanja preko Actions → Manual Packaging → full_release na grani koja se pregleda. WinGet validacija koristi instalirani winget klijent; ako nije dostupan na CI-ju, pokrenite validate-manifests lokalno. Stare PowerShell skripte za pakovanje su ukinute.

Testovi pokrivaju determinističku logiku podešavanja/i18n/oporavka ljuske; stvarno ponašanje Windows-a zahteva ručne provere u [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). Beleške o dizajnu: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Radna oblast

Dok na dnu rezerviše samo svoju vidljivu traku i donji razmak, na svakom monitoru na kome se nalazi. Windows neće rezervisati manje od visine izvorne trake zadataka dok je ta traka samo sakrivena, pa OpenTaskbar takođe prebacuje sakrivenu traku zadataka na automatsko skrivanje dok dok radi, uključujući i kada sam dok ostaje vidljiv. Prvobitno stanje se najpre beleži u dnevnik oporavka i vraća ga watchdog ili `--restore`.

### Komandna linija

| Argument | Efekat |
| :--- | :--- |
| *(nema)* | Zauzima bravu za jednu instancu, popravlja dnevnik na čekanju, učitava podešavanja, pokreće dok |
| `--settings` | Otvara samo prozor podešavanja; izlazi kada se zatvori |
| `--restore` | Ponovo pušta dnevnik oporavka trake zadataka/iskačućih panela i izlazi |
| `--extract-icons` | Radnik za izdvajanje ikona vođen preko stdin/stdout |
| `--software-render` | Primorava softversko renderovanje za ovo pokretanje |
| `--uninstall-cleanup` | Uklanja artefakte pokretanja/podataka aplikacije tokom deinstalacije |
| `--read-jumplist` | Pomoćni radnik koji se poziva da pročita Jump List aplikacije |
| `--update*` / `action=update*` | Argumenti za aktivaciju obaveštenja o ažuriranju koje obrađuje ugrađeni alat za ažuriranje |

Ne postoje režimi pokretanja upravljača datotekama ili panela.

### Gde se čuvaju podaci

Sve se nalazi u `%LOCALAPPDATA%\OpenTaskbar\`:

| Putanja | Sadržaj |
| :--- | :--- |
| `settings.json` | Opcije, geometrija doka, prikovane stavke, ID-ovi vidžeta, profili |
| `widget-data.json` | Brze beleške, nacrti beležaka koji se mogu oporaviti, Todo zadaci i reference putanja za spuštanje datoteka |
| `log.txt` | Dijagnostika; rotira se u `log.old.txt` |
| `Themes\` | Instalirani paketi tema |
| `secrets\` | Kredencijali provajdera zaštićeni DPAPI-jem |
| `rust-cache\icon-cache\` | Izdvojene ikone |
| `taskbar-state.txt`, `flyout-positions.txt` | Dnevnici oporavka |
| `OpenTaskbarWatchdog.exe` | Watchdog za vreme rada izdvojen iz EXE datoteke aplikacije radi oporavka od rušenja |

Nepoznati ključevi podešavanja se čuvaju pri upisu, nevažeći JSON dobija rezervnu kopiju pre vraćanja podrazumevanih vrednosti, i nijedna tajna se ne upisuje u dnevnik ili `.otbackup` arhive. Stari raspored sa odvojenim folderima je ukinut; uvezite punu rezervnu kopiju da biste prešli sa njega.

### Katalog vidžeta

Ugrađeni katalog se generiše iz `crates/opentaskbar-widgets-ui/src/registry.rs` i sadrži 62 ugrađena kataloška vidžeta (ukupno 65, uključujući pomoćnike samo za dok Skupovi foldera i Grupe aplikacija, kao i shell akciju Prikaži radnu površinu). Prilagođeni vidžeti rade kao odvojeni lokalni procesi i dinamički se dodaju u katalog.

### Raspored koda

| Crate | Odgovornost |
| :--- | :--- |
| `opentaskbar-core` | Šema podešavanja, i18n (25 OTL4 kataloga), putanje, evidentiranje, deterministička logika |
| `opentaskbar-design` | Dizajn tokeni, palete, paketi tema, tipografija, ikone, Clear Crystal staklo |
| `opentaskbar-shell` | Dnevnik trake zadataka, rezervacija AppBar-a, premeštanje iskačućih panela, watchdog |
| `opentaskbar-platform` | Win32/WinRT platformski pomoćnici, ikone, monitori, alat za ažuriranje, sistemska traka, bežična baterija |
| `opentaskbar-ui` | Zajedničko nativno UI renderovanje, meniji, upiti, iskačući paneli, animacija |
| `opentaskbar-widgets` | Provajderi telemetrije vidžeta, medijske/zvučne/AI/mrežne/razvojne integracije |
| `opentaskbar-widgets-ui` | Registar vidžeta, vreme rada, domaćin za prilagođene vidžete, UI iskačućih panela |
| `opentaskbar-settings` | GPUI UI podešavanja, Studio tema, uređivač grupa, rezervna kopija/oporavak |
| `opentaskbar-app` | DirectComposition dok, Dynamic Island, Alt+Tab, ulazna tačka izvršne datoteke |
| `tools/xtask` | Kapije za izgradnju/jezik/izvor/verziju i nativni CLI za pakovanje izdanja |

Uključeni resursi se nalaze u `resources/fonts/`, `resources/assets/` i `resources/themes/`; koren takođe sadrži `packaging/msix/` i `tools/watchdog/`. Korisnički vodiči su u `docs/guides/`, inženjerske beleške u `docs/development/`. CI se nalazi u `.github/workflows/`: `ci.yml` (fmt, clippy, testovi, debug izgradnja, x86 provera, MSRV, politika zavisnosti, kapije izvora i jezika) i `release.yml` (pakovanje sa SLSA atestacijom i opcionim VirusTotal skeniranjem).

### Zastavice funkcija

Zastavice se čitaju iz `DockSettings.extra`; podrazumevane vrednosti odgovaraju kodu.

| Zastavica | Podrazumevano | Efekat |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | Otkrivanje u registru i traka u sistemskoj traci ostavljaju izvornu sistemsku traku netaknutom |
| `native_flyout_reposition` | `true` | Pozicioniranje Start/Pretraga/Control Center poništeno po generaciji; `false` koristi staro pozicioniranje samo preko dnevnika |
| `enable_vertical_dock` | `true` | Leva/desna ivica omogućena; `false` primorava dno |

Uređivač tema, čitanje baterije proizvođača i AI tokovi prijave su uvek
dostupni; nisu ograničeni zastavicama podešavanja.

</details>
