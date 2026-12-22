# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Un dock para Windows, como el de macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar en el escritorio" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="El dock flotante" width="100%" />

</div>

OpenTaskbar reemplaza la barra de tareas de Windows por una fila flotante de iconos de aplicaciones. Pasa el cursor sobre un icono y crece; haz clic y la app se abre. Funciona en Windows 10 y 11. Usa el instalador MSI para ponerlo en la carpeta que quieras o ejecuta directamente el EXE portable: ninguna opción necesita derechos de administrador.

## Qué puedes hacer con él

- **Ver qué está abierto.** Pasa el cursor sobre el icono de una app para ver sus ventanas abiertas. Haz clic en una ventana para cambiar a ella o usa la × de su vista previa para cerrarla.
- **Tener tus apps a mano.** Arrastra una app al dock para fijarla. Mueve iconos, agrupa apps relacionadas o crea una pila de carpetas. Arrastra un icono fuera del dock para desfijarlo.
- **Llegar a los controles de Windows.** Inicio, Buscar, Vista de tareas y la Papelera tienen botones propios. Da a Inicio, Buscar y Vista de tareas colores propios o déjalos ajustados a tu tema. La Papelera tiene el mismo tamaño que los iconos de tus apps y se amplía y anima como ellos. Haz clic derecho en una app para ver su Jump List de Windows (tareas fijadas y archivos recientes).
- **Ocultarlo cuando quieras.** Elige mantenerlo siempre visible, ocultarlo cuando una ventana lo cubra u ocultarlo hasta que muevas el ratón hasta su borde. También se aparta de los juegos y vídeos a pantalla completa.
- **Hazlo tuyo.** Muévelo al borde inferior, izquierdo o derecho; cambia su tamaño, esquinas y transparencia; elige uno de seis temas de color o añade el tuyo. Haz el dock mucho más pequeño o más grande, dimensiona sus iconos por separado y acércalos entre sí: consulta [Personaliza tu dock](#personaliza-tu-dock). Incluso puedes cambiar los iconos de las apps: consulta [Temas](docs/guides/themes.md).
- **Anima tus iconos.** Ajusta cuánto se amplían los iconos y elige qué ocurre al señalar, abrir, restaurar o cerrar una app, o cuando una app necesita atención.
- **Ver cosas útiles de un vistazo.** El catálogo incluye 25 widgets integrados: reloj y fecha, clima, progreso del día, cronómetro, cuenta atrás, estadísticas del sistema, velocidad de red, batería, batería Bluetooth, almacenamiento, nueve proveedores de cuotas de IA, multimedia, audio, ajustes rápidos, diseño de teclado, enfoque y captura de pantalla. Folder Stacks y App Groups son ayudas exclusivas del dock; Mostrar escritorio es una acción del shell. También puedes [añadir widgets personalizados](docs/guides/custom-widgets.md), que se cargan dinámicamente. Activa **Uso compacto de IA** para reducir cada cuota de IA a su logo y lo que queda del límite de 5 horas; señala uno para expandirlo. **Multimedia compacto** hace lo mismo con el widget multimedia: se reduce a la portada del álbum y una onda sonora que se mueve con la música, y se abre al título, el artista y el tiempo restante.
- **Usa toda tu pantalla.** Con el dock abajo, las ventanas maximizadas terminan justo en su parte superior, incluso cuando el dock es más corto que la barra de tareas de Windows, y lo siguen cuando lo redimensionas.
- **Usa cada pantalla.** Ten un dock en cada monitor o usa la franja opcional en la parte superior de la pantalla.
- **El tacto y el lápiz también funcionan.** Toca para abrir, mantén pulsado para el menú contextual, arrastra para reordenar, desplazamiento con dos dedos y deslizamiento en el dock, Dynamic Island y los flyouts. Los lápices actúan como contactos precisos, incluido el hover. La ventana de Ajustes mantiene el comportamiento clásico de tacto como ratón.
- **No pierdas nunca tu barra de tareas.** Si OpenTaskbar se cierra o falla, la barra de tareas normal de Windows vuelve sola. También puedes restaurarla en cualquier momento con `OpenTaskbar.exe --restore`.

<div align="center">

| Ajustes del dock | Temas |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Ajustes del dock" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Galería de temas" width="460" /> |

</div>

## Personaliza tu dock

Los cambios se aplican mientras el dock está en ejecución.

| Ajuste | Dónde | Qué puedes elegir |
| :--- | :--- | :--- |
| **Tamaño del dock** | Ajustes → Dock | Extra pequeño, Pequeño, Compacto, Mediano, Grande o Extra grande |
| **Escala de la barra de tareas** | Ajustes → Dock | Del 50 % al 150 % del tamaño elegido, en pasos del 1 %. Los docks más finos que el estándar reducen widgets, espaciados e indicadores con él |
| **Tamaño de iconos** | Ajustes → Dock | Del 70 % al 120 %, sin cambiar el tamaño del dock |
| **Espaciado de iconos** | Ajustes → Dock | Hasta −16 px, lo que acerca los iconos sin que se toquen |
| **Uso compacto de IA** | Ajustes → Dock | Contrae los widgets de cuotas de IA hasta que los señales. Desactivado por defecto |
| **Multimedia compacto** | Ajustes → Dock | Contrae el widget multimedia a la portada del álbum y una onda sonora que sigue lo que suena. Señálalo para ver título, artista, tiempo restante y botones de reproducción. Desactivado por defecto |
| **Colores de Inicio, Buscar y Vista de tareas** | Ajustes → Dock, en **Botón Inicio y ratón** | Cualquier color. **×** o **Restablecer** vuelve a **Automático**, que sigue tu tema |
| **Ampliación al pasar el cursor** | Ajustes → Animations | Tamaño ampliado (hasta 200 %), propagación a iconos cercanos, velocidad y elevación |
| **Presión al hacer clic** | Ajustes → Animations | Cuánto se hunde un icono al pulsarlo, o nada en absoluto |
| **Efectos de paso del ratón, lanzamiento, restauración de ventana y atención** | Ajustes → Animations | Ninguno, salto, rebote, pulso, balanceo, giro, gelatina, sacudida o parpadeo, cada uno con intensidad, duración y repetición. Un efecto de paso del ratón puede repetirse mientras lo mantienes encima |
| **Efectos de iconos nuevos y que se cierran** | Ajustes → Animations | Los iconos nuevos pueden crecer y subir, desvanecerse, aparecer o girar; los que se cierran pueden encogerse y desvanecerse, desvanecerse, caer o girar. Ambos pueden desactivarse |
| **Transición de ventana Genie** | Ajustes → Animations | Animación de ventana opcional al minimizar desde el dock. Una minimización reciente de Genie también puede animar la misma ventana de vuelta. Windows realiza la acción con normalidad cuando no hay un fotograma utilizable |

La propia ventana de Ajustes tiene un aspecto plano y neutro: esquinas pequeñas, colores gris de foco y selección, y temas enumerados con muestras de sus colores.

## Atajos de ratón

| Haz esto | Qué ocurre |
| :--- | :--- |
| `Shift + rueda del ratón` sobre el dock | Desplaza lateralmente entre iconos |
| `Ctrl + rueda del ratón` sobre el dock | Desplaza lateralmente, con más precisión |
| `Botón central del ratón + arrastrar` | Avanza entre los iconos que no caben |
| `Alt + F4` | Cierra una vista previa de ventana |
| `Esc` | Cierra un menú o emergente abierto |

## Ponlo en marcha

1. Ve a [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) y descarga el instalador MSI: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (la mayoría de los PC) o [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (Windows de 32 bits).
2. Haz doble clic y elige cualquier carpeta en la página **Destination Folder**. Se instala solo para tu usuario, añade un acceso directo en el menú Inicio y se puede eliminar desde Ajustes → Aplicaciones. No necesita derechos de administrador ni software adicional.

¿Prefieres no instalar nada? Descarga [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (o la versión x86) y haz doble clic: se ejecuta desde donde lo pongas. La versión portable busca nuevas versiones por sí misma. Las publicaciones también incluyen un ZIP portable, un paquete MSIX listo para la Store y `checksums.txt` (SHA-256) para verificación.

Necesitas Windows 10 (versión 2004 o posterior) o Windows 11. Consulta [Instalación](docs/guides/installing.md) para transformaciones de idioma, despliegue silencioso y notas de gestores de paquetes.

Para cambiar el idioma o el aspecto, abre **Ajustes → Apariencia**. Hay 25 idiomas, incluido el chino tradicional (Taiwán); consulta [Idiomas](docs/guides/localization.md).

## Privacidad y licencia

OpenTaskbar no recopila nada sobre ti. La versión portable busca actualizaciones por defecto; desactívalo en Ajustes si no quieres la comprobación. En caso contrario, solo se conecta cuando activas una función que lo necesita, como el clima, y tus credenciales permanecen en tu equipo. Consulta [PRIVACY.md](PRIVACY.md). Es gratis bajo la licencia MIT: consulta [LICENSE](LICENSE).

<details>
<summary><strong>Detalles técnicos (para desarrolladores)</strong></summary>

Versión **v0.3.6-stable** (canal de desarrollo; las versiones estables se publican como `vX.Y.Z-stable`). La raíz del repositorio es un workspace de Cargo; ejecuta todos los comandos siguientes desde allí.

### Compilar y comprobar

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # iniciar el dock
cargo run --bin OpenTaskBar -- --settings   # abrir solo Ajustes

# Las compilaciones de desarrollo y prueba conservan solo tablas de líneas
# para los crates del workspace y ninguna información de depuración para
# dependencias (consulta `[profile.dev]`). Para una sesión completa de
# depuración usa:
cargo build --profile debugging              # salida: artifacts/cargo/debugging/

# Mismos gates que CI
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

Compilar requiere Rust 1.100+ (edición 2024, MSVC en Windows) y WiX 5.0.2 / Windows SDK para instaladores. Los archivos generados de compilación y empaquetado se guardan bajo `artifacts/`: intermedios de Cargo en `artifacts/cargo/`, archivos portables y de publicación versionados en `artifacts/release/`, paquetes MSI en `artifacts/msi-rust/`, y trabajo y paquetes MSIX en `artifacts/msix-rust/`.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# Operaciones individuales (compila la carga portable antes que MSI/MSIX).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # elimina salidas de publicación, no la caché de Cargo

# Tamaño del objetivo de Cargo y limpieza de perfiles obsoletos (simulación por defecto; --yes sin ella).
cargo xtask target status
cargo xtask target clean --dry-run
```

Las publicaciones de desarrollo usan automáticamente `vX.Y.Z-<SHA de Git HEAD de 8 caracteres>` (por ejemplo `v0.3.5-0123abcd`); las estables conservan `vX.Y.Z-stable`. El workspace usa `X.Y.Z-dev` o `X.Y.Z-stable`; las etiquetas antiguas `dev.N` siguen aceptándose por compatibilidad. El flujo Release acepta una entrada de etiqueta vacía. Las etiquetas explícitas deben coincidir con la versión numérica del workspace, el canal, la identidad MSIX y, para etiquetas de commit, con Git HEAD. Ninguna versión de origen se incrementa automáticamente. La app enviada incrusta la etiqueta de publicación y compara las actualizaciones de desarrollo con la misma base por tiempo de publicación en GitHub, no por orden de SHA. Las rutas de Windows se normalizan para herramientas externas de empaquetado; UPX opera con un nombre de archivo de preparación relativo y verifica el EXE empaquetado antes de promocionarlo. La CLI de publicación nativa falla rápido y escribe salidas bajo `artifacts/`. `all` compila ambas arquitecturas. MSI incluye 24 transformaciones de idioma por arquitectura; MSIX permanece sin firmar para su envío a Microsoft Store. Los EXE portables y los instaladores MSI no están firmados. El generador de manifiestos deriva los hashes de los gestores de paquetes desde las sumas de verificación verificadas de la publicación; el manifiesto de publicación y los descriptores de WinGet/Scoop se conservan en un artefacto técnico de CI de 90 días en lugar de publicarse como activos (los descriptores son regenerables desde `checksums.txt` y la etiqueta). La publicación sigue siendo una operación de GitHub Actions autorizada por el propietario; la CLI no publica. Git se localiza automáticamente desde PATH, el registro de Git for Windows, directorios de instalación estándar y ubicaciones portables/de gestores comunes (incluido GitHub Desktop). Para una instalación inusual, establece `OPENTASKBAR_GIT` con la ruta absoluta del ejecutable. `cargo xtask release doctor` informa la ruta resuelta y la versión. Se requiere un checkout limpio de Git: el manifiesto de publicación registra el commit de origen, la etiqueta y el SHA-256 de cada artefacto. El empaquetado verifica cada artefacto y promociona un directorio de preparación verificado; si falla, se conserva el paquete de la etiqueta anterior. No ejecutes comandos de publicación concurrentes. Si una ejecución interrumpida deja `artifacts/release.backup` o `artifacts/release.lock`, verifica que no haya ningún proceso de publicación activo antes de recuperar la copia o eliminar el bloqueo obsoleto. Prueba el pipeline completo sin publicar vía Actions → Manual Packaging → full_release en la rama bajo revisión. La validación de WinGet usa el cliente winget instalado; si no está disponible en CI, ejecuta validate-manifests localmente. Los antiguos scripts de empaquetado de PowerShell han sido retirados.

Las pruebas cubren la lógica determinista de ajustes/i18n/recuperación del shell; el comportamiento real en Windows necesita las comprobaciones manuales en [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). Notas de diseño: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Área de trabajo

Un dock inferior reserva solo su barra visible y el hueco inferior, en cada monitor en el que esté. Windows no reservará menos que la altura de la barra de tareas nativa mientras esa barra está simplemente oculta, así que OpenTaskbar también cambia la barra de tareas oculta a ocultarse automáticamente mientras el dock se ejecuta, incluso cuando el propio dock permanece visible. El estado original se registra primero en el diario de recuperación y lo restauran el watchdog o `--restore`.

### Línea de comandos

| Argumento | Efecto |
| :--- | :--- |
| *(ninguno)* | Adquiere el bloqueo de instancia única, repara un diario pendiente, carga ajustes, ejecuta el dock |
| `--settings` | Abre solo la ventana de Ajustes; sale al cerrarla |
| `--restore` | Reproduce el diario de recuperación de barra de tareas/flyouts y sale |
| `--extract-icons` | Worker de extracción de iconos controlado por stdin/stdout |
| `--software-render` | Fuerza renderizado por software para este inicio |
| `--update*` / `action=update*` | Argumentos de activación del toast de actualización gestionados por el actualizador integrado |

No hay modos de lanzamiento de gestor de archivos ni de panel.

### Dónde se almacenan los datos

Todo vive en `%LOCALAPPDATA%\OpenTaskbar\`:

| Ruta | Contenido |
| :--- | :--- |
| `settings.json` | Preferencias, geometría del dock, elementos fijados, IDs de widgets, perfiles |
| `widget-data.json` | Quick Notes, borradores de notas recuperables, tareas de Todo y referencias de rutas de File Drop |
| `log.txt` | Diagnósticos; rotado a `log.old.txt` |
| `Themes\` | Paquetes de temas instalados |
| `secrets\` | Credenciales de proveedores protegidas con DPAPI |
| `rust-cache\icon-cache\` | Iconos extraídos |
| `taskbar-state.txt`, `flyout-positions.txt` | Diarios de recuperación |
| `OpenTaskbarWatchdog.exe` | Watchdog en tiempo de ejecución extraído del EXE de la app para recuperación ante fallos |

Las claves de ajustes desconocidas se conservan al guardar, el JSON no válido se respalda antes de restaurar los valores por defecto y ningún secreto se escribe en el registro ni en archivos `.otbackup`. El antiguo diseño de carpetas separadas está retirado; importa una copia completa para migrar desde él.

### Catálogo de widgets

El catálogo integrado se genera desde `crates/opentaskbar-app/src/widgets/registry.rs` y contiene 43 tarjetas: Hora y clima (Reloj y fecha, Prayer, Clima, Progreso del día, Cronómetro, Cuenta atrás), Sistema y hardware (Estadísticas del sistema, Velocidad de red, Batería, Batería Bluetooth, Almacenamiento), Cuotas de IA (Claude, Codex, OpenCode, Copilot, DeepSeek, Ollama, Kimi, OpenRouter, Cursor), Multimedia y controles (Multimedia, Audio, Ajustes rápidos, Diseño de teclado), Productividad (Enfoque, Captura de pantalla, Quick Notes, Todo, File Drop, Historial del portapapeles, Email), Finanzas (Divisas, Cripto, Bolsa) y Desarrollador (Git Status, GitHub Activity, Resend, Linear, Supabase, GitHub Notifications, GitHub Activity, GitHub Overview, LeetCode). Folder Stacks y App Groups son ayudas exclusivas del dock, no tarjetas del catálogo; Mostrar escritorio es una acción del shell sin chip en el dock. Los widgets personalizados se ejecutan como procesos locales separados y se añaden al catálogo dinámicamente.

### Estructura del código

| Crate | Responsabilidad |
| :--- | :--- |
| `opentaskbar-core` | Esquema de ajustes, i18n (15 catálogos), rutas, registro, lógica determinista |
| `opentaskbar-shell` | Diario de la barra de tareas, reserva AppBar, reposicionamiento de flyouts, watchdog |
| `opentaskbar-app` | Dock DirectComposition y UI de Ajustes GPUI, catálogo de widgets, capa de plataforma Win32 |

Los recursos incluidos viven en `resources/fonts/`, `resources/assets/` y `resources/themes/`; la raíz también contiene `packaging/msix/`, y `tools/watchdog/`. Las guías de usuario están en `docs/guides/`, las notas de ingeniería en `docs/development/`. La CI vive en `.github/workflows/`: `ci.yml` (fmt, clippy, pruebas, compilación de depuración, verificación x86, MSRV, política de dependencias, gates de código y locale) y `release.yml` (empaquetado con atestación SLSA y escaneo opcional de VirusTotal).

### Flags de características

Los flags se leen de `DockSettings.extra`; los valores por defecto coinciden con el código.

| Flag | Por defecto | Efecto |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | El descubrimiento por registro y la franja de bandeja dejan intacta la bandeja nativa |
| `native_flyout_reposition` | `true` | Posicionamiento de Inicio/Buscar/Centro de control cancelable por generación; `false` usa el posicionamiento heredado solo con diario |
| `enable_vertical_dock` | `true` | Bordes izquierdo/derecho activados; `false` fuerza Inferior |

El editor de temas, la lectura de batería del fabricante y los flujos de inicio de sesión de IA están siempre disponibles; no están limitados por flags de ajustes.

</details>
