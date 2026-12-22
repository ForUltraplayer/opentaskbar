# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Un dock pour Windows, comme celui de macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar sur le bureau" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="Le dock flottant" width="100%" />

</div>

OpenTaskbar remplace la barre des tâches Windows par une rangée flottante d’icônes d’applications. Survolez une icône, elle grandit ; cliquez, l’application s’ouvre. Il fonctionne sur Windows 10 et 11. Utilisez le programme d’installation MSI pour le placer dans le dossier de votre choix, ou lancez simplement l’EXE portable — aucune option n’exige de droits administrateur.

## Ce que vous pouvez faire avec

- **Voyez ce qui est ouvert.** Survolez l’icône d’une application pour voir ses fenêtres ouvertes. Cliquez sur une fenêtre pour y passer, ou utilisez le × de son aperçu pour la fermer.
- **Gardez vos applications à portée de main.** Glissez une application sur le dock pour l’épingler. Déplacez les icônes, groupez les applications liées ou créez une pile de dossiers. Glissez une icône hors du dock pour la désépingler.
- **Accédez aux contrôles Windows.** Démarrer, Rechercher, Vue des tâches et la Corbeille ont leurs propres boutons. Donnez leurs propres couleurs aux icônes Démarrer, Rechercher et Vue des tâches, ou laissez-les suivre votre thème. La Corbeille a la même taille que vos icônes d’applications et grossit et s’anime comme elles. Cliquez avec le bouton droit sur une application pour voir sa Jump List Windows (tâches épinglées et fichiers récents).
- **Masquez-le quand vous voulez.** Choisissez de le garder toujours visible, de le masquer quand une fenêtre le couvre, ou de le masquer jusqu’à ce que la souris atteigne son bord. Il s’efface aussi devant les jeux et vidéos plein écran.
- **Faites-le à votre image.** Déplacez-le en bas, à gauche ou à droite de votre écran ; changez sa taille, ses coins et sa transparence ; choisissez l’un des six thèmes de couleur ou ajoutez le vôtre. Rendez le dock bien plus petit ou plus grand, dimensionnez ses icônes séparément et rapprochez-les — voir [Personnalisez votre dock](#personnalisez-votre-dock). Vous pouvez même changer les icônes des applications — voir [Thèmes](docs/guides/themes.md).
- **Animez vos icônes.** Réglez l’ampleur de l’agrandissement des icônes et choisissez ce qui se passe quand vous pointez, ouvrez, restaurez ou fermez une application, ou quand elle demande votre attention.
- **Voyez ce qui compte d’un coup d’œil.** 25 widgets intégrés figurent au catalogue, dont l’horloge et la date, la météo, la progression du jour, le chronomètre, le compte à rebours, les statistiques système, la vitesse réseau, la batterie, la batterie Bluetooth, le stockage, neuf fournisseurs de quotas IA, les médias, l’audio, les réglages rapides, la disposition du clavier, la concentration et la capture d’écran. Folder Stacks et App Groups sont des aides réservées au dock ; Afficher le bureau est une action du shell. Vous pouvez aussi [ajouter des widgets personnalisés](docs/guides/custom-widgets.md), chargés dynamiquement. Activez **Utilisation IA compacte** pour réduire chaque quota IA à son logo et au reste de la limite de 5 heures ; pointez dessus pour l’étendre. **Média compact** fait de même pour le widget média : il se réduit à la pochette et à une onde sonore qui suit la musique, et s’ouvre sur le titre, l’artiste et le temps restant.
- **Utilisez tout votre écran.** Avec le dock en bas, les fenêtres maximisées s’arrêtent juste au-dessus de lui, même s’il est plus court que la barre des tâches Windows, et le suivent quand vous le redimensionnez.
- **Utilisez chaque écran.** Ayez un dock sur chaque moniteur, ou utilisez la bande optionnelle en haut de l’écran.
- **Le tactile et le stylet fonctionnent aussi.** Touchez pour ouvrir, appui long pour le menu contextuel, glissez pour réordonner, défilement à deux doigts et balayage sur le dock, Dynamic Island et les volets. Les stylets agissent comme des contacts précis, survol inclus. La fenêtre Paramètres conserve le comportement tactile classique en souris.
- **Ne perdez jamais votre barre des tâches.** Si OpenTaskbar se ferme ou plante, la barre des tâches Windows normale revient d’elle-même. Vous pouvez aussi la restaurer à tout moment avec `OpenTaskbar.exe --restore`.

<div align="center">

| Paramètres du dock | Thèmes |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Paramètres du dock" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Galerie de thèmes" width="460" /> |

</div>

## Personnalisez votre dock

Les changements s’appliquent pendant que le dock fonctionne.

| Réglage | Où | Ce que vous pouvez choisir |
| :--- | :--- | :--- |
| **Taille du dock** | Paramètres → Dock | Extra petit, Petit, Compact, Moyen, Grand ou Extra grand |
| **Échelle de la barre des tâches** | Paramètres → Dock | De 50 % à 150 % de la taille choisie, par pas de 1 %. Les docks plus fins que le standard réduisent avec lui les widgets, espacements et indicateurs |
| **Taille des icônes** | Paramètres → Dock | De 70 % à 120 %, sans changer la taille du dock |
| **Espacement des icônes** | Paramètres → Dock | Jusqu’à −16 px, ce qui rapproche les icônes sans les toucher |
| **Utilisation IA compacte** | Paramètres → Dock | Réduit les widgets de quotas IA jusqu’à ce que vous les pointez. Désactivé par défaut |
| **Média compact** | Paramètres → Dock | Réduit le widget média à sa pochette et à une onde sonore qui suit ce qui joue. Pointez dessus pour voir titre, artiste, temps restant et boutons de lecture. Désactivé par défaut |
| **Couleurs Démarrer, Rechercher et Vue des tâches** | Paramètres → Dock, sous **Bouton Démarrer et souris** | N’importe quelle couleur. **×** ou **Réinitialiser** revient à **Auto**, qui suit votre thème |
| **Grossissement au survol** | Paramètres → Animations | Taille grossie (jusqu’à 200 %), propagation aux icônes voisines, vitesse et soulèvement |
| **Enfoncement au clic** | Paramètres → Animations | De combien une icône s’enfonce, ou pas du tout |
| **Effets de survol, lancement, restauration de fenêtre et attention** | Paramètres → Animations | Aucun, saut, rebond, pulsation, balancement, rotation, gelée, secousse ou clignotement, chacun avec intensité, durée et répétition. Un effet de survol peut se répéter tant que vous le survolez |
| **Effets des icônes nouvelles et fermantes** | Paramètres → Animations | Les nouvelles icônes peuvent grandir et monter, fondu, pop ou tourbillonner ; les fermantes peuvent rétrécir et fondre, fondre, tomber ou tourbillonner. Les deux peuvent être désactivés |
| **Transition de fenêtre Genie** | Paramètres → Animations | Animation de fenêtre optionnelle lors de la réduction depuis le dock. Une réduction Genie récente peut aussi animer le retour de la même fenêtre. Windows effectue normalement l’action quand aucune image utilisable n’est disponible |

La fenêtre Paramètres elle-même a un aspect plat et neutre : petits coins, couleurs de focus et de sélection grises, et thèmes listés avec des échantillons de leurs couleurs.

## Raccourcis de souris

| Faites ceci | Résultat |
| :--- | :--- |
| `Shift + molette` sur le dock | Défiler latéralement parmi les icônes |
| `Ctrl + molette` sur le dock | Défiler latéralement, plus précisément |
| `Bouton du milieu + glisser` | Avancer parmi les icônes qui ne tiennent pas |
| `Alt + F4` | Fermer un aperçu de fenêtre |
| `Esc` | Fermer un menu ou une fenêtre contextuelle ouvert |

## Mise en route

1. Allez sur [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) et téléchargez le programme d’installation MSI : [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (la plupart des PC) ou [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (Windows 32 bits).
2. Double-cliquez dessus et choisissez le dossier voulu sur la page **Destination Folder**. Il s’installe pour votre seul utilisateur, ajoute un raccourci au menu Démarrer et se désinstalle depuis Paramètres → Applications. Aucun droit administrateur ni logiciel supplémentaire n’est requis.

Vous préférez ne rien installer ? Téléchargez plutôt [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (ou la version x86) et double-cliquez dessus — il s’exécute depuis l’endroit où vous le placez. Le build portable vérifie lui-même les nouvelles versions. Les versions incluent aussi un ZIP portable, un package MSIX prêt pour le Store et `checksums.txt` (SHA-256) pour la vérification.

Il vous faut Windows 10 (version 2004 ou plus récente) ou Windows 11. Voir [Installation](docs/guides/installing.md) pour les transformations de langue, le déploiement silencieux et les notes des gestionnaires de paquets.

Pour changer la langue ou l’apparence, ouvrez **Paramètres → Apparence**. Il y a 25 langues, dont le chinois traditionnel (Taïwan) ; voir [Langues](docs/guides/localization.md).

## Confidentialité et licence

OpenTaskbar ne collecte rien sur vous. Le build portable vérifie les mises à jour par défaut ; désactivez cette vérification dans les Paramètres si vous ne la voulez pas. Sinon, il ne se connecte que lorsque vous activez une fonction qui l’exige, comme la météo, et vos identifiants restent sur votre ordinateur. Voir [PRIVACY.md](PRIVACY.md). C’est gratuit sous licence MIT — voir [LICENSE](LICENSE).

<details>
<summary><strong>Détails techniques (pour les développeurs)</strong></summary>

Version **v0.3.6-stable** (canal de développement ; les versions stables sont publiées sous `vX.Y.Z-stable`). La racine du dépôt est un workspace Cargo ; exécutez toutes les commandes ci-dessous depuis là.

### Compiler et vérifier

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # démarrer le dock
cargo run --bin OpenTaskBar -- --settings   # ouvrir uniquement Paramètres

# Les builds dev et test ne conservent que les tables de lignes pour les
# crates du workspace et aucune info de débogage pour les dépendances
# (voir `[profile.dev]`). Pour une session de débogage complète, utilisez :
cargo build --profile debugging              # sortie : artifacts/cargo/debugging/

# Mêmes portes que la CI
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

La compilation exige Rust 1.100+ (édition 2024, MSVC sous Windows) et WiX 5.0.2 / Windows SDK pour les programmes d’installation. Les fichiers de build et de package générés sont conservés sous `artifacts/` : intermédiaires Cargo dans `artifacts/cargo/`, fichiers portables et de release versionnés dans `artifacts/release/`, packages MSI dans `artifacts/msi-rust/`, et travail et packages MSIX dans `artifacts/msix-rust/`.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# Opérations individuelles (construire la charge portable avant MSI/MSIX).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # supprime les sorties de release, pas le cache Cargo

# Taille de la cible Cargo et nettoyage des profils obsolètes (dry-run par défaut ; --yes sans).
cargo xtask target status
cargo xtask target clean --dry-run
```

Les releases de développement utilisent automatiquement `vX.Y.Z-<SHA Git HEAD sur 8 caractères>` (par exemple `v0.3.5-0123abcd`) ; les releases stables conservent `vX.Y.Z-stable`. Le workspace utilise `X.Y.Z-dev` ou `X.Y.Z-stable` ; les anciens tags `dev.N` restent acceptés par compatibilité. Le workflow Release accepte une entrée de tag vide. Les tags explicites doivent correspondre à la version numérique du workspace, au canal, à l’identité MSIX et, pour les tags de commit, au Git HEAD. Aucune version source n’est incrémentée automatiquement. L’application livrée embarque le tag de release et compare les mises à jour de développement de même base selon l’heure de publication GitHub, et non l’ordre des SHA. Les chemins Windows sont normalisés pour les outils de packaging externes ; UPX opère sur un nom de fichier de staging relatif et vérifie l’EXE packé avant promotion. La CLI de release native échoue rapidement et écrit les sorties sous `artifacts/`. `all` construit les deux architectures. MSI inclut 24 transformations de langue par architecture ; MSIX reste non signé pour la soumission au Microsoft Store. Les EXE portables et les programmes d’installation MSI sont non signés. Le générateur de manifestes dérive les hash des gestionnaires de paquets depuis les checksums de release vérifiés ; le manifest de release et les descripteurs WinGet/Scoop sont conservés dans un artefact technique CI de 90 jours plutôt que publiés comme assets (les descripteurs sont régénérables depuis `checksums.txt` et le tag). La publication reste une opération GitHub Actions autorisée par le propriétaire ; la CLI ne publie pas. Git est localisé automatiquement depuis le PATH, le registre Git for Windows, les répertoires d’installation standard et les emplacements portables/gestionnaires courants (GitHub Desktop inclus). Pour une installation inhabituelle, définissez `OPENTASKBAR_GIT` sur le chemin absolu de l’exécutable. `cargo xtask release doctor` rapporte le chemin résolu et la version. Un checkout Git propre est requis : le manifest de release enregistre le commit source, le tag et le SHA-256 de chaque artefact. Le packaging vérifie chaque artefact et promeut un répertoire de staging vérifié ; en cas d’échec, le bundle de release tagué précédent est conservé. Ne lancez pas de commandes de release concurrentes. Si un run interrompu laisse `artifacts/release.backup` ou `artifacts/release.lock`, vérifiez qu’aucun processus de release n’est actif avant de restaurer le backup ou de supprimer le verrou obsolète. Testez le pipeline complet sans publier via Actions → Manual Packaging → full_release sur la branche examinée. La validation WinGet utilise le client winget installé ; s’il est indisponible en CI, lancez validate-manifests en local. Les anciens scripts de packaging PowerShell ont été retirés.

Les tests couvrent la logique déterministe des paramètres/i18n/récupération shell ; le comportement réel sous Windows exige les vérifications manuelles dans [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). Notes de conception : [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Zone de travail

Un dock inférieur ne réserve que sa barre visible et l’espace inférieur, sur chaque moniteur où il se trouve. Windows ne réserve pas moins que la hauteur de la barre des tâches native tant que cette barre est simplement masquée ; OpenTaskbar passe donc aussi la barre des tâches masquée en masquage automatique pendant que le dock fonctionne, y compris quand le dock lui-même reste visible. L’état d’origine est d’abord enregistré dans le journal de récupération et restauré par le watchdog ou `--restore`.

### Ligne de commande

| Argument | Effet |
| :--- | :--- |
| *(aucun)* | Acquérir le verrou mono-instance, réparer un journal en attente, charger les paramètres, exécuter le dock |
| `--settings` | Ouvrir uniquement la fenêtre Paramètres ; quitter à sa fermeture |
| `--restore` | Rejouer le journal de récupération barre des tâches/volets et quitter |
| `--extract-icons` | Worker d’extraction d’icônes piloté via stdin/stdout |
| `--software-render` | Forcer le rendu logiciel pour ce lancement |
| `--update*` / `action=update*` | Arguments d’activation du toast de mise à jour gérés par le programme de mise à jour intégré |

Il n’y a aucun mode de lancement de gestionnaire de fichiers ou de panneau.

### Où sont stockées les données

Tout vit dans `%LOCALAPPDATA%\OpenTaskbar\` :

| Chemin | Contenu |
| :--- | :--- |
| `settings.json` | Préférences, géométrie du dock, éléments épinglés, IDs de widgets, profils |
| `widget-data.json` | Quick Notes, brouillons de notes récupérables, tâches Todo et références de chemins File Drop |
| `log.txt` | Diagnostics ; tourné en `log.old.txt` |
| `Themes\` | Packs de thèmes installés |
| `secrets\` | Identifiants de fournisseurs protégés par DPAPI |
| `rust-cache\icon-cache\` | Icônes extraites |
| `taskbar-state.txt`, `flyout-positions.txt` | Journaux de récupération |
| `OpenTaskbarWatchdog.exe` | Watchdog d’exécution extrait de l’EXE de l’application pour la récupération après plantage |

Les clés de paramètres inconnues sont conservées à l’enregistrement, le JSON invalide est sauvegardé avant la restauration des valeurs par défaut, et aucun secret n’est écrit dans le log ni dans les archives `.otbackup`. L’ancien aménagement en dossiers séparés est retiré ; importez un backup complet pour migrer depuis lui.

### Catalogue de widgets

Le catalogue intégré est généré depuis `crates/opentaskbar-app/src/widgets/registry.rs` et contient 43 cartes : Temps et Météo (Horloge et date, Prayer, Météo, Progression du jour, Chronomètre, Compte à rebours), Système et Matériel (Statistiques système, Vitesse réseau, Batterie, Batterie Bluetooth, Stockage), Quotas IA (Claude, Codex, OpenCode, Copilot, DeepSeek, Ollama, Kimi, OpenRouter, Cursor), Média et Contrôles (Médias, Audio, Réglages rapides, Disposition du clavier), Productivité (Concentration, Capture d’écran, Quick Notes, Todo, File Drop, Historique du presse-papiers, Email), Finance (Devises, Crypto, Bourse) et Développeur (Git Status, GitHub Activity, Resend, Linear, Supabase, GitHub Notifications, GitHub Activity, GitHub Overview, LeetCode). Folder Stacks et App Groups sont des aides réservées au dock, pas des cartes du catalogue ; Afficher le bureau est une action du shell sans chip de dock. Les widgets personnalisés s’exécutent comme des processus locaux séparés et sont ajoutés dynamiquement au catalogue.

### Structure du code

| Crate | Responsabilité |
| :--- | :--- |
| `opentaskbar-core` | Schéma des paramètres, i18n (15 catalogues), chemins, journalisation, logique déterministe |
| `opentaskbar-shell` | Journal de la barre des tâches, réservation AppBar, repositionnement des volets, watchdog |
| `opentaskbar-app` | Dock DirectComposition et UI Paramètres GPUI, catalogue de widgets, couche plateforme Win32 |

Les ressources embarquées vivent dans `resources/fonts/`, `resources/assets/` et `resources/themes/` ; la racine contient aussi `packaging/msix/`, et `tools/watchdog/`. Les guides utilisateur sont dans `docs/guides/`, les notes d’ingénierie dans `docs/development/`. La CI vit dans `.github/workflows/` : `ci.yml` (fmt, clippy, tests, build debug, vérification x86, MSRV, politique de dépendances, portes source et locale) et `release.yml` (packaging avec attestation SLSA et scan VirusTotal optionnel).

### Flags de fonctionnalités

Les flags sont lus depuis `DockSettings.extra` ; les valeurs par défaut correspondent au code.

| Flag | Défaut | Effet |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | La découverte par registre et la bande de tray laissent la tray native intacte |
| `native_flyout_reposition` | `true` | Positionnement Démarrer/Rechercher/Centre de contrôle annulable par génération ; `false` utilise l’ancien positionnement par journal uniquement |
| `enable_vertical_dock` | `true` | Bords gauche/droit activés ; `false` force le bas |

L’éditeur de thèmes, la lecture de batterie du fournisseur et les flux de connexion IA sont toujours disponibles ; ils ne sont pas gated par des flags de paramètres.

</details>
