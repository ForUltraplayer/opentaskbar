# Languages

OpenTaskbar comes in 25 languages. On first start it uses the same language as Windows; if
there's no translation, it uses English. If a single word is missing from a translation, that
word appears in English instead — nothing breaks.

Arabic is the first right-to-left (RTL) interface language; the direction infrastructure is
shared, so Hebrew, Persian or Urdu can be added without touching layout code.

## Localization Engine V4

The checked-in JSON files under `crates/opentaskbar-core/locales/` remain the
canonical translator-facing source format. At build time,
`crates/opentaskbar-core/build.rs` validates them with strict duplicate-key
detection and compiles all 25 catalogs into one deduplicated, immutable binary
table (`catalogs.bin`, magic `OTL4`; non-default catalogs are stored compressed and inflated lazily) embedded in read-only executable memory
(`.rdata`), plus a typed `Key` enum (`catalogs.rs`).

Runtime lookup performs zero JSON parsing, zero decompression, zero locking, and
zero heap allocation on every hit:

- `i18n::t_key(Key::Settings) -> &'static str`: O(1) direct index lookup.
- `i18n::tr_key(locale, Key::Settings) -> &'static str`: explicit `LocaleId`.
- `i18n::t_str("Settings") -> &str`: zero-allocation binary search over the
  shared sorted key table (supports both `"category.Key"` and legacy `"Key"`).
- `i18n::t_cow("Settings") -> Cow<'static, str>`: borrowed on hit, owned only on miss.
- `i18n::t("Settings") -> String`: backward-compatible wrapper over `t_str`.
- `i18n::t_fmt_into(&mut buf, key, args)` and `i18n::t_fmt_named(key, args)`:
  single-pass formatting with inline Unicode FSI/PDI isolation (stripping embedded
  `U+2069` from arguments so untrusted text cannot terminate isolation).

The active locale index and writing direction are packed into a single
`AtomicU16`, preventing torn reads between language and direction during live
switches.

### Pluralization and locale formatting

`opentaskbar_core::l10n_format` provides dependency-free CLDR v45/46 cardinal
plural rules (`zero`, `one`, `two`, `few`, `many`, `other`) for all 25 locales
(`t_plural`, `t_plural_culture`) alongside locale-aware number grouping
(including Indian lakh/crore grouping for `hi-IN`/`en-IN`/`ta-IN`), percentages,
compact numbers, numeric short dates (including Swedish `YYYY-MM-DD`), and
durations.

### Unicode text handling

`opentaskbar_core::text` is the shared single source of truth for UAX #29 GB9c
Indic-conjunct-aware grapheme segmentation, grapheme-safe truncation, consistent
secret masking, Unicode decimal digit normalization, and bidi spoofing control
stripping.

### Validation and terminology

`cargo xtask gate source` runs:

- `gate locale`: strict duplicate-key detection, C1/mojibake/CP437/`U+FFFD`
  checks, placeholder parity across all locales, MSIX `en-us` default ordering
  and Store-compatible `ta-in` alias validation, and per-catalog budgets.
- `gate i18n`: set-based `(locale, key)` allowlist (`i18n_debt_allowlist.rs`)
  replacing the legacy count baseline, cross-script checks including Devanagari,
  Sinhala, Tamil, Hebrew, and Thai, and hardcoded UI text detection.
- `msi` tests: exact 25 `.wxl` culture set, LCID accuracy, and non-empty strings
  including localized `ShortcutDescription`.

See [localization-glossary.md](localization-glossary.md) for terminology rules.

## Supported languages

| Language | Catalog tag | Native name |
| :--- | :--- | :--- |
| Arabic | `ar` | العربية |
| Bulgarian | `bg-BG` | Български |
| German | `de-DE` | Deutsch |
| English | `en-US` | English |
| Spanish | `es-ES` | Español |
| French | `fr-FR` | Français |
| Hindi | `hi-IN` | हिन्दी |
| Indonesian | `id-ID` | Bahasa Indonesia |
| Italian | `it-IT` | Italiano |
| Japanese | `ja-JP` | 日本語 |
| Korean | `ko-KR` | 한국어 |
| Dutch | `nl-NL` | Nederlands |
| Polish | `pl-PL` | Polski |
| Portuguese (Brazil) | `pt-BR` | Português (Brasil) |
| Russian | `ru-RU` | Русский |
| Sinhala | `si-LK` | සිංහල |
| Serbian (Cyrillic) | `sr-Cyrl-RS` | Српски (ћирилица) |
| Serbian (Latin) | `sr-Latn-RS` | Srpski (latinica) |
| Swedish | `sv-SE` | Svenska |
| Tamil | `ta-LK` | தமிழ் |
| Turkish | `tr-TR` | Türkçe |
| Ukrainian | `uk-UA` | Українська |
| Cantonese (Traditional, Hong Kong) | `yue-Hant-HK` | 粵語 (香港) |
| Chinese (Simplified) | `zh-CN` | 中文(简体) |
| Chinese (Traditional, Taiwan) | `zh-TW` | 中文(台灣) |

## Regional variants

Regional variants reuse the catalog of their language instead of duplicating a whole file.
Lookup resolves the full BCP 47 tag first, then an alias, then the first catalog of the same
primary language, and finally English:

| Requested | Catalog | Notes |
| :--- | :--- | :--- |
| `ar-EG`, `ar-SA`, `ar-LY`, `ar-TN`, `ar-*` | `ar` | one Modern Standard Arabic catalog |
| `en-US`, `en-GB`, `en-CA`, `en-SG`, `en-IN` | `en-US` | |
| `es-ES`, `es-MX`, `es-AR`, `es-CO`, `es-CR` | `es-ES` | |
| `pt-BR`, `pt-PT` | `pt-BR` | no separate European Portuguese catalog yet |
| `de-DE`, `de-AT` | `de-DE` | |
| `fr-FR`, `fr-CA` | `fr-FR` | |
| `hi-*` | `hi-IN` | |
| `id-*` | `id-ID` | |
| `sv-*` | `sv-SE` | |
| `bg-*` | `bg-BG` | |
| `si-*` | `si-LK` | |
| `ta-LK`, `ta-IN` | `ta-LK` | |
| `sr-Cyrl-*`, `sr-RS` | `sr-Cyrl-RS` | Cyrillic is the default Serbian script |
| `sr-Latn-*` | `sr-Latn-RS` | |
| `zh-CN`, `zh-SG`, `zh-Hans` | `zh-CN` | |
| `zh-TW`, `zh-Hant` | `zh-TW` | |
| `zh-HK`, `zh-MO`, `zh-Hant-HK`, `yue-*` | `yue-Hant-HK` | Hong Kong/Macau Chinese selects Cantonese |

A user who explicitly picks `zh-TW` keeps Traditional Mandarin even on a Hong Kong system:
the persisted language is an exact catalog tag, so the regional alias is only consulted when
resolving the system language or an unknown variant.

## Change the language

Open **Settings → Appearance** and pick a language. The choice is saved immediately and the
interface switches live; no restart is needed.

## Writing direction (RTL)

Direction is a property of the locale, not of individual screens:

- `opentaskbar_core::i18n::Direction` is the single model (`Ltr`, `Rtl`).
- `i18n::direction()` returns the active UI direction; it is cached when the language changes.
- `i18n::direction_for(tag)` resolves any locale, including script subtags (`az-Arab` is RTL,
  `sr-Latn` is LTR).
- `Direction::for_text(text)` implements the Unicode Bidirectional Algorithm's P2/P3 rule
  (first strong character, explicit marks and isolates honoured) for user-provided content
  such as window titles.

Never branch on a language tag to decide alignment: use the direction value, so a new RTL
language needs no code change.

### Logical layout

`opentaskbar_ui::direction` provides the shared helpers:

- `inline_edges(direction, start, end)` → physical `(left, right)`.
- `logical_insets(direction, start, top, end, bottom)` → physical
  `(left, top, right, bottom)`.
- `inline_offset(direction, container_width, element_width, offset)` for positioned rows.
- `pick(direction, ltr, rtl)` for any two-way choice.

Settings components built with `plainui` resolve logical edges themselves; the settings root
runs inside `plainui::style::with_direction(...)`, so the same component tree mirrors without
per-screen changes.

Physical concepts are never mirrored: monitor coordinates, the user's chosen dock edge,
window placement and pointer positions stay exactly where the user put them. The dock
continues to occupy the edge selected in the display settings.

### Directional icons

Only semantically directional glyphs mirror. `direction::mirrored` covers back/forward and
horizontal chevrons; vertical chevrons, media transport, clocks, numbers, brand marks,
application icons and user-positioned controls never mirror.

### Text rendering

Windows' DirectWrite performs Arabic shaping and the Unicode Bidirectional Algorithm. The
renderers set a base reading direction from the locale on every text format or layout; never
reverse Arabic strings manually, reorder code points into visual order, or insert bidi control
characters to fake shaping. Mixed Arabic/Latin sentences, numbers and punctuation are handled
by the platform shaper.

## Add or improve a language

Translations are simple text files named after the language and region, for example
`fr-FR.json`, in `crates/opentaskbar-core/locales/`.

1. Copy `en-US.json` and rename it to the new language's tag, such as `fr-FR.json`.
2. Translate the text on the right side of each line. Leave the names on the left unchanged.
3. Leave markers like `{0}` exactly as they are. They're replaced with a number or name while
   the app runs. Their order may change when the grammar requires it, but none may be lost.
4. Save the file. It's picked up automatically — no coding needed, and no menu to edit.

Then register the tag in the catalog list (`crates/opentaskbar-core/src/i18n.rs`), the key
parity lists (`crates/opentaskbar-core/tests/i18n_parity.rs` and
`tools/xtask/src/locale.rs`), the MSIX resources (`packaging/msix/AppxManifest.Rust.xml`) and a
flag entry (`crates/opentaskbar-design/src/fonts.rs`). For an RTL language, add it to the RTL
language table in `i18n.rs` (or rely on its script subtag).

Untranslated words show up in English until you translate them. Don't translate product
names, keyboard shortcuts, file types, Windows settings names or data that comes from Windows,
such as city names.

<details>
<summary><strong>Technical details</strong></summary>

Supported cultures: `ar`, `bg-BG`, `de-DE`, `en-US`, `es-ES`, `fr-FR`, `hi-IN`, `id-ID`,
`it-IT`, `ja-JP`, `ko-KR`, `nl-NL`, `pl-PL`, `pt-BR`, `ru-RU`, `si-LK`, `sr-Cyrl-RS`,
`sr-Latn-RS`, `sv-SE`, `ta-LK`, `tr-TR`, `uk-UA`, `yue-Hant-HK`, `zh-CN`, `zh-TW`. Each catalog
is a BCP 47 culture tag with stable JSON keys; the 25 catalogs are embedded from
`crates/opentaskbar-core/locales/*.json` (2084 keys each) through `opentaskbar_core::i18n`
(`t`, `tr`, `t_fmt`, `keys`, `key_count`). Lookup order: exact culture → alias → same
two-letter language → `en-US` → the key name itself. A missing key returns the key name and is
not a build error.

### Key counts

| Family | Location | Keys per catalog |
| :--- | :--- | :--- |
| Rust UI catalogs | `crates/opentaskbar-core/locales/*.json` | **2084** |

All 25 catalogs must have identical key sets. The catalogs carry the full feature key set
(Dynamic Island, calendar/fonts, widget features, UI localization, window picker/magnification,
OLED/display care and searchable location labels) and only keys referenced from Rust code;
keys without a call site are pruned.

### Add or change a key

1. Add the key to all 25 Rust catalogs with exactly the same spelling. Keep format
   placeholders such as `{0}` / `{1}` unchanged; only their multiset is compared because their
   order can legitimately differ by language.
2. Use real translations, never empty values. Product names, keyboard shortcuts, file formats,
   protocol values and source data such as city names are not translated UI copy.
3. Resolve user-facing strings through `opentaskbar_core::i18n::{t, tr, t_fmt}` in the app
   crate; do not leave English literals in the UI.
4. Add the key to the `REQUIRED` list in `tools/xtask/src/locale.rs` and, for contract keys, to
   the `C3_NEW_KEYS` list in `crates/opentaskbar-core/tests/i18n_parity.rs`.
5. The catalog size has no numeric gate; parity tests compare every catalog against en-US
   dynamically, so adding a key in all 25 catalogs in the same change is enough.

The parity tests also guard genuine Turkish labels (`FocusSession`, `DockBottomGap`) against
en-US or ASCII-only regressions, and assert zero empty values and zero lost placeholders in
every catalog. The en-US values of `Idle`, `Cancelled` and `Expired` intentionally equal their
keys so the fallback rule keeps working.

Every translated catalog also has a bounded budget of values that may stay byte-identical to
English (units, format examples, product names). The budget is a regression guard, not a
translation mandate; adding a real translation only lowers the count.

### Fonts and Unicode

Inter is bundled for Latin, Greek and Cyrillic. Arabic, Devanagari, Sinhala, Tamil and CJK are
rendered through Windows font fallback (Segoe UI, Nirmala UI, Malgun Gothic, Yu Gothic,
Microsoft YaHei/JhengHei depending on the system). No additional font files are bundled: the
license and binary-size cost is not justified while Windows ships coverage for these scripts.
If a glyph shows as a box, the cause is a missing Windows font or a broken fallback chain, not
a catalog problem.

### Platform limits

- The MSIX manifest declares `zh-HK` for the Cantonese catalog because `yue-Hant-HK` is not a
  Windows/Store resource language. The app still stores and displays the `yue-Hant-HK` tag.
- MSI transforms use WiX cultures independent of the app catalogs: Cantonese installs as
  `zh-HK`, Serbian has Cyrillic and Latin scripts, and other languages use their Windows
  installer culture.
- Only the `de-DE`, `en-US`, `es-ES`, `fr-FR`, `it-IT`, `ja-JP`, `ko-KR`, `nl-NL`, `pl-PL`,
  `pt-BR`, `ru-RU`, `tr-TR`, `uk-UA`, `zh-CN` and `zh-TW` catalogs predate the 2026 expansion;
  the others are newer and benefit most from native-speaker review.
- RTL layout, shaping and clipping must be verified visually on a real Windows desktop. A
  successful build or unit test does not prove that a mirrored layout looks correct.

### Checking parity

Check that every catalog has the same keys with:

```powershell
cargo xtask gate locale
cargo test --workspace
```

From the workspace root, `cargo xtask gate locale` is the source-level check over the catalog
files; `cargo test --workspace` repeats it against the embedded catalogs. Both assert
identical key sets and every required contract key, so parity is enforced in CI on every
branch.

</details>
