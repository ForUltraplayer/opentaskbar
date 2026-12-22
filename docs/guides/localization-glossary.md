# OpenTaskbar Localization Glossary

Shared terminology decisions across all 25 catalogs so concepts stay consistent
and product/brand names are preserved intentionally.

> **AI-assisted reference.** This glossary was compiled with automated assistance
> from the `en-US` source catalog and the 25 translated catalogs. It is **not
> native-speaker certification** and does not replace review by a fluent speaker
> of each language. Cells marked `†` are proposals; cells marked `‡` have
> conflicting or risky catalog evidence. Treat every unmarked cell as
> "catalog-attested", not "approved".

## How to read this glossary

- The English source is `crates/opentaskbar-core/locales/en-US.json`; every other
  catalog must carry the same keys with the same placeholders.
- The matrices quote the term used by at least one representative key. **A quoted
  term is evidence, not approval**: several catalogs still use more than one
  synonym for the same concept.
- `†` = **proposed**. No direct catalog evidence (or the concept has no key yet);
  the cell follows the platform/OS wording and needs a native speaker to confirm.
- `‡` = **conflict or risk**. The catalog uses more than one form, or the form is
  semantically risky. See [Uncertain cells](#uncertain-cells).
- Terms are quoted in citation form. Running text inflects normally (case,
  gender, number, article), so a catalog sentence may show a different ending.
- An English-identical term is **not automatically wrong**. `Dock`, `Widget`,
  `Flyout`, `Dynamic Island` and technical tokens are valid loanwords in several
  locales; decide per concept, not per spelling.

## Keep Untranslated (Product, Brand, Protocol, Technical Tokens)

- `OpenTaskbar`, `OpenTaskBar` (product name)
- `Dynamic Island` (feature brand name where established; localized only where the locale has an established localized name - see the matrix)
- `Windows`, `Microsoft Store`, `GitHub`, `Git`, `Cursor`, `Linear`, `Resend`, `Supabase`, `YouTube`, `Twitch`, `Kick`, `Plausible`, `DataFast`, `Dub`, `NASDAQ`
- `Wi-Fi`, `Bluetooth`, `USB`, `HDMI`, `GPU`, `CPU`, `RAM`, `SSD`, `HDD`, `AC`, `HUD`, `API`, `URL`, `URI`, `JSON`, `UTC`, `GMT`, `MSIX`, `MSI`
- Keyboard shortcuts (`Ctrl+C`, `Win+...`, `Alt+Tab`), units (`px`, `ms`, `s`, `Hz`, `FPS`, `KB`, `MB`, `GB`, `%`)

`Dock` is **not** in the always-untranslated list: many locales keep the English
noun, but `док`, `ドック`, `독`, `程序坞`, `الرصيف` and `डॉक` are equally valid
where the catalog already uses them. Never replace an established native noun
with English just to match another locale.

`Spotlight` is an Apple brand. Use it only when naming Apple compatibility; call
OpenTaskbar's own feature Launcher/search (`fr`: lanceur, `ko`: 런처, `zh-CN`:
启动器, `zh-TW`: 啟動器).

## Concept boundaries

One English term may map to different words in another language. These are the
meaning and distinction rules; the per-language forms are in the matrices below.
Pin and Unpin are listed separately because the pair rule is asymmetric.

| English term | Means | Must not be confused with | Consistency rule |
| :--- | :--- | :--- | :--- |
| Taskbar | The Windows shell bar, or OpenTaskbar in taskbar-replacement mode | Dock | Never use the Taskbar word for the OpenTaskbar floating dock. |
| Dock | The OpenTaskbar floating launcher strip | Windows taskbar, Start menu | One noun in Settings, Dock menus, tooltips, previews and installer copy. |
| Dynamic Island | The branded top-of-screen overlay | Notification center, widget flyout | Keep one form per language; do not alternate brand and translation. |
| Widget | A compact live module on the dock or island | App icon, dock pin | Match the platform's established Widgets term where one exists. |
| Profile | A saved dock configuration/layout | Windows user account, app profile | Translate as configuration/profile-of-settings, never as account. |
| Task View | The Windows window/desktop overview surface | Alt-Tab, Show desktop | Match the Windows OS label for the target language. |
| Spotlight | Apple's search surface, only when naming compatibility | OpenTaskbar launcher/search | Prefer Launcher/search for OpenTaskbar's own feature. |
| Flyout | An anchored popup detail panel | Modal dialog, context menu, tooltip | Keep a distinct noun from menu and dialog. |
| System tray | The Windows notification area | Dock, background-apps menu | Match the Windows OS term; do not call it taskbar. |
| Window preview | The hover thumbnail for an open window | Alt-Tab card, dock icon | Keep the label short enough for a thumbnail header. |
| Application group | Several apps grouped as one dock item | Folder stack, pinned single app | Use the same term as the app-group editor and dock menu. |
| Pin | Keep an app/window/note on the dock or in place | Bookmark, favorite | Use a verb that pairs naturally with Unpin. |
| Unpin | Remove the pin/keep-open state | Close, delete, remove | The pair Pin/Unpin must be morphologically consistent. |
| Auto-hide | Hide the dock when idle until revealed | Hide/Show dock, always-on-top | Keep the same term in Dock, Displays and Settings search. |
| Monitor / Display | A physical screen | Workspace, virtual desktop | Physical placement and coordinates never mirror under RTL. |
| Workspace | Virtual desktop or project area | Monitor, physical desktop | Distinguish from the visible desktop and from a saved profile. |
| Transparency | See-through/opacity of a surface | Blur, glass | Transparency is opacity; it is not backdrop blur. |
| Blur | Backdrop blur strength | Transparency, shadow | Use the visual-effect term, not a generic "softness". |
| Glass | The material combining transparency, blur, saturation and rim | Plain transparent surface | Keep the material name distinct from its blur sub-setting. |
| Animation | Motion/transition effects | Animation speed, frame rate | The noun is Animation; speed/FPS are separate qualifiers. |
| Alignment | Dock edge/content placement | Text alignment | In dock context it means placement; in text context it means text alignment. |
| Appearance | Theme and visual style | View, layout | Use the same top-level label as the Settings page. |
| Settings | OpenTaskbar's settings surface | Windows Settings | Specify "OpenTaskbar settings" where ambiguity is possible. |
| Keyboard focus to dock (`dock.DockHotkey`) | Move keyboard focus onto the dock | Show/hide dock, generic hotkey | Never translate as show/hide or as a generic shortcut. |
| 5-hour window (AI usage quota) | Rolling 5-hour time span | A GUI window | Never use the GUI word for window (`окно`, `Fenster`, `ウィンドウ`, `窗口`) for the quota. |

## Terminology by language

The five matrices cover the 25 catalogs in the order used by
[localization.md](localization.md). Every row is one catalog; every column is one
concept. Markers: `†` proposed, `‡` conflict/risk (see
[Uncertain cells](#uncertain-cells)).

### Shell and dock

| Locale | Taskbar | Dock | Dynamic Island | Widget |
| :--- | :--- | :--- | :--- | :--- |
| `ar` | شريط المهام | الرصيف | الجزيرة الديناميكية | الأداة |
| `bg-BG` | лента на задачите | док | Dynamic Island | приспособление |
| `de-DE` | Taskleiste | Dock | Dynamic Island | Widget |
| `en-US` | taskbar | dock | Dynamic Island | widget |
| `es-ES` | barra de tareas | dock | Dynamic Island | widget |
| `fr-FR` | barre des tâches | dock | Dynamic Island | widget |
| `hi-IN` | टास्कबार | डॉक | डायनामिक आइलैंड | विजेट |
| `id-ID` | bilah tugas | dock | Dynamic Island | widget |
| `it-IT` | barra delle applicazioni | dock | Dynamic Island | widget |
| `ja-JP` | タスクバー | ドック‡ | Dynamic Island‡ | ウィジェット |
| `ko-KR` | 작업 표시줄 | 독 | 다이내믹 아일랜드‡ | 위젯 |
| `nl-NL` | taakbalk | dock | Dynamic Island | widget |
| `pl-PL` | pasek zadań | dok | Dynamic Island | widżet |
| `pt-BR` | barra de tarefas | dock | Dynamic Island | widget |
| `ru-RU` | панель задач | док‡ | Динамический остров | виджет |
| `si-LK` | කාර්ය තීරුව | Dock | Dynamic Island | විජට් |
| `sr-Cyrl-RS` | трака задатака | док | Dynamic Island | виџет |
| `sr-Latn-RS` | traka zadataka | dok | Dynamic Island | vidžet |
| `sv-SE` | aktivitetsfält | docka | Dynamic Island | widget |
| `ta-LK` | பணிப்பட்டி | Dock | Dynamic Island | விட்ஜெட் |
| `tr-TR` | görev çubuğu | dock | Dinamik Ada | widget |
| `uk-UA` | панель завдань | док‡ | Динамічний острів | віджет |
| `yue-Hant-HK` | 工作列 | Dock | 動態島 | 小工具 |
| `zh-CN` | 任务栏 | 程序坞 | 灵动岛 | 小组件 |
| `zh-TW` | 工作列 | Dock | 動態島 | 小工具 |

### Shell surfaces

| Locale | Profile | Task View | Launcher | Flyout | System tray |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `ar` | الملف الشخصي‡ | عرض المهام | المشغّل | القائمة المنبثقة‡ | منطقة إشعارات Windows |
| `bg-BG` | профил | изглед на задачите | стартер | панел | област за уведомления |
| `de-DE` | Profile | Aufgabenansicht | Launcher | Flyout | Infobereich |
| `en-US` | profile | Task View | launcher | flyout | system tray |
| `es-ES` | perfil | Vista de tareas | lanzador | panel | bandeja de Windows‡ |
| `fr-FR` | profil | Affichage des tâches‡ | lanceur‡ | panneau | zone de notification |
| `hi-IN` | प्रोफ़ाइल | टास्क व्यू | लॉन्चर | फ़्लायआउट | ट्रे |
| `id-ID` | profil | Tampilan Tugas | peluncur | panel | baki |
| `it-IT` | profilo | Visualizzazione attività | launcher | riquadro‡ | area di notifica |
| `ja-JP` | プロファイル | タスク ビュー | ランチャー | フライアウト‡ | トレイ‡ |
| `ko-KR` | 프로필 | 작업 보기 | 런처‡ | 플라이아웃‡ | 트레이 |
| `nl-NL` | profiel | taakweergave | launcher‡ | flyout | systeemvak |
| `pl-PL` | profil | Widok zadań | program uruchamiający‡ | panel | zasobnik systemowy |
| `pt-BR` | perfil | Exibição de tarefas | inicializador | painel | área de notificação |
| `ru-RU` | профиль | Представление задач | лаунчер‡ | панель | область уведомлений |
| `si-LK` | පැතිකඩ | කාර්ය දර්ශනය | දියත් කරන්නා | ෆ්ලයිඅවුට් | තැටිය |
| `sr-Cyrl-RS` | профил | Приказ задатака | покретач | искачући панел | трака система‡ |
| `sr-Latn-RS` | profil | Prikaz zadataka | pokretač | iskačući panel | traka sistema‡ |
| `sv-SE` | profil | aktivitetsvy | startare | utfällningsmeny‡ | systemfält |
| `ta-LK` | சுயவிவரம் | பணிக்காட்சி | தொடக்கி | பறக்கும் பேனல்‡ | தட்டு |
| `tr-TR` | profil | Görev görünümü | başlatıcı | açılır panel‡ | sistem tepsisi |
| `uk-UA` | профіль | Подання завдань | лаунчер‡ | панель | область сповіщень |
| `yue-Hant-HK` | 設定檔 | 工作檢視 | 啟動器 | 浮出面板 | 系統匣 |
| `zh-CN` | 配置文件‡ | 任务视图 | 启动器‡ | 弹出面板 | 托盘 |
| `zh-TW` | 設定檔‡ | 任務檢視 | 啟動器‡ | 彈出面板 | 通知區域 |

### Windows and structure

| Locale | Window preview | App group | Pin | Unpin | Auto-hide |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `ar` | معاينة النافذة | مجموعة التطبيقات | تثبيت | إلغاء التثبيت | الإخفاء التلقائي |
| `bg-BG` | преглед на прозорец | група приложения | закачи | откачи | автоматично скриване |
| `de-DE` | Fenstervorschau | App-Gruppe | anheften | lösen | automatisches Ausblenden |
| `en-US` | window preview | app group | pin | unpin | auto-hide |
| `es-ES` | vista previa de ventana | grupo de aplicaciones | anclar | desanclar | ocultar automáticamente |
| `fr-FR` | aperçu de fenêtre | groupe d’applications | épingler | détacher | masquage automatique |
| `hi-IN` | पूर्वावलोकन | ऐप समूह | पिन करें | अनपिन करें | स्वतः छिपाएं |
| `id-ID` | pratinjau jendela | grup aplikasi | sematkan | lepas sematan | sembunyikan otomatis |
| `it-IT` | anteprima finestra | gruppo di app | aggiungi‡ | rimuovi | nascondi automaticamente |
| `ja-JP` | ウィンドウ プレビュー | アプリ グループ | ピン留め | ピン留めを解除 | 自動的に隠す |
| `ko-KR` | 미리 보기 | 앱 그룹 | 고정 | 고정 해제 | 자동 숨기기 |
| `nl-NL` | venstervoorbeeld | app-groep | vastmaken | losmaken | automatisch verbergen |
| `pl-PL` | podgląd okna | grupa aplikacji | przypnij | odepnij | autoukrywanie |
| `pt-BR` | pré-visualização | grupo de aplicativos | fixar | desafixar | ocultar automaticamente |
| `ru-RU` | предпросмотр‡ | группа приложений | закрепить | открепить | автоматически скрывать |
| `si-LK` | පෙරදසුන | යෙදුම් කණ්ඩායම | අමුණන්න | ගලවන්න | ස්වයංක්‍රීයව සඟවන්න |
| `sr-Cyrl-RS` | преглед прозора | група апликација | закачи | откачи | аутоматско сакривање |
| `sr-Latn-RS` | pregled prozora | grupa aplikacija | zakači | otkači | automatsko sakrivanje |
| `sv-SE` | förhandsgranskning | appgrupp | fäst | lossa | dölj automatiskt |
| `ta-LK` | முன்னோட்டம் | செயலி குழு | பின் செய் | பின் நீக்கு | தானியங்கு மறைவு |
| `tr-TR` | pencere önizlemesi | uygulama grubu | sabitle | sabitlemeyi kaldır‡ | otomatik gizleme |
| `uk-UA` | попередній перегляд | група застосунків | закріпити | відкріпити | автоприховування |
| `yue-Hant-HK` | 視窗預覽 | 應用程式群組 | 釘選 | 取消釘選 | 自動隱藏 |
| `zh-CN` | 窗口预览 | 应用组 | 固定 | 取消固定 | 自动隐藏 |
| `zh-TW` | 視窗預覽 | 應用程式群組 | 釘選 | 取消釘選 | 自動隱藏 |

### Screens, space and materials

| Locale | Display | Workspace | Opacity | Blur | Glass |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `ar` | الشاشة | سطح المكتب الافتراضي† | العتامة | التمويه | الزجاج |
| `bg-BG` | дисплей | виртуален работен плот† | непрозрачност | замъгляване | стъкло |
| `de-DE` | Bildschirm | virtueller Desktop† | Deckkraft | Unschärfe | Glas |
| `en-US` | display | virtual desktop† | opacity | blur | glass |
| `es-ES` | pantalla | escritorio virtual† | opacidad | desenfoque | cristal |
| `fr-FR` | écran | bureau virtuel† | opacité | flou | verre |
| `hi-IN` | डिस्प्ले | वर्चुअल डेस्कटॉप† | अपारदर्शिता | ब्लर | ग्लास |
| `id-ID` | layar | desktop virtual† | opasitas | buram | kaca |
| `it-IT` | schermo | desktop virtuale† | opacità | sfocatura | vetro |
| `ja-JP` | ディスプレイ | 仮想デスクトップ† | 不透明度 | ぼかし | ガラス |
| `ko-KR` | 디스플레이 | 가상 데스크톱† | 불투명도 | 흐림 | 유리 |
| `nl-NL` | beeldscherm | virtueel bureaublad† | dekking | vervaging | glas |
| `pl-PL` | ekran | wirtualny pulpit† | krycie‡ | rozmycie | szkło |
| `pt-BR` | tela | área de trabalho virtual† | opacidade | desfoque | vidro |
| `ru-RU` | дисплей | виртуальный рабочий стол† | непрозрачность | размытие | стекло |
| `si-LK` | සංදර්ශකය | අතථ්‍ය ඩෙස්ක්ටොප්† | පාරදෘශ්‍යතාව‡ | බොඳ | වීදුරු |
| `sr-Cyrl-RS` | екран | виртуелна радна површина† | непровидност | замућење | стакло |
| `sr-Latn-RS` | ekran | virtuelna radna površina† | neprovidnost | zamućenje | staklo |
| `sv-SE` | bildskärm | virtuellt skrivbord† | opacitet | oskärpa | glas |
| `ta-LK` | காட்சி | மெய்நிகர் டெஸ்க்டாப்† | ஒளிபுகாநிலை | மங்கல் | கண்ணாடி |
| `tr-TR` | ekran | sanal masaüstü† | opaklık | bulanıklık | cam |
| `uk-UA` | дисплей | віртуальний робочий стіл† | прозорість‡ | розмиття | скло |
| `yue-Hant-HK` | 顯示器 | 虛擬桌面† | 不透明度 | 模糊 | 玻璃 |
| `zh-CN` | 显示器 | 虚拟桌面† | 不透明度 | 模糊 | 玻璃 |
| `zh-TW` | 顯示器 | 虛擬桌面† | 不透明度 | 模糊 | 玻璃 |

### Look and feel

| Locale | Animation | Alignment | Appearance | Settings |
| :--- | :--- | :--- | :--- | :--- |
| `ar` | الحركات‡ | المحاذاة | المظهر | الإعدادات |
| `bg-BG` | анимации | подравняване | изглед‡ | настройки |
| `de-DE` | Animationen | Ausrichtung | Darstellung | Einstellungen |
| `en-US` | animation | alignment | appearance | settings |
| `es-ES` | animaciones | alineación | apariencia | configuración |
| `fr-FR` | animations | alignement | apparence | paramètres |
| `hi-IN` | एनिमेशन | संरेखण | रूप | सेटिंग्स |
| `id-ID` | animasi | perataan | tampilan | pengaturan |
| `it-IT` | animazioni | allineamento | aspetto | impostazioni |
| `ja-JP` | アニメーション‡ | 配置 | 外観 | 設定 |
| `ko-KR` | 애니메이션 | 정렬 | 모양 | 설정 |
| `nl-NL` | animaties | uitlijning | vormgeving | instellingen |
| `pl-PL` | animacje | wyrównanie | wygląd | ustawienia |
| `pt-BR` | animações | alinhamento | aparência | configurações |
| `ru-RU` | анимации | выравнивание | оформление | параметры |
| `si-LK` | සජීවීකරණ | පෙළගැස්ම | පෙනුම | සැකසීම් |
| `sr-Cyrl-RS` | анимације | поравнање | изглед | подешавања |
| `sr-Latn-RS` | animacije | poravnanje | izgled | podešavanja |
| `sv-SE` | animeringar | justering | utseende | inställningar |
| `ta-LK` | அனிமேஷன் | சீரமைப்பு | தோற்றம் | அமைப்புகள் |
| `tr-TR` | animasyonlar | hizalama | görünüm | ayarlar |
| `uk-UA` | анімація | вирівнювання | вигляд | налаштування |
| `yue-Hant-HK` | 動畫 | 對齊 | 外觀 | 設定 |
| `zh-CN` | 动画 | 对齐 | 外观 | 设置 |
| `zh-TW` | 動畫 | 對齊 | 外觀 | 設定 |

## Register and formality notes

Observed in the current catalogs. "Formal" and "informal" describe the address
form, not politeness of tone.

- `ar`: Modern Standard Arabic only, no dialect. RTL. No direct pronoun address
  found; keep the Windows Arabic terminology. Never mirror physical monitor
  placement or the chosen dock edge.
- `bg-BG`: Polite address with `ви` imperatives. `изглед` is used for both
  Appearance and Task View - see [Uncertain cells](#uncertain-cells).
- `de-DE`: Formal `Sie` dominates (78 occurrences vs 2 `du`). Never introduce
  `du`; fix the leftovers instead of copying them.
- `en-US`: Source language. Sentence case, concise imperatives, no trailing
  period on short labels.
- `es-ES`: Castilian with informal `tú` imperatives; no voseo. Use
  `anclar/desanclar` for dock and taskbar pins, `fijar/desfijar` only for widget
  content.
- `fr-FR`: Formal `vous`/`votre`; no `tu`.
- `hi-IN`: Polite `आप`; Devanagari. Technical loanwords (`टास्कबार`, `डॉक`,
  `विजेट`) are acceptable and common.
- `id-ID`: Formal `Anda`; Windows Indonesian (`bilah tugas`, `baki`).
- `it-IT`: Informal `tu` through imperatives (`Fai clic`); no `Lei`.
- `ja-JP`: Polite `です・ます`; no pronouns. Katakana for technical nouns. Keep
  the Windows half-width space only when reproducing an OS label
  (`タスク ビュー`), not in ordinary compounds.
- `ko-KR`: Polite `합니다`; `사용자` for "user", never `당신`.
- `nl-NL`: Register is mixed in the catalog (`je` 27, `u` 19, `uw` 9). The
  project target is formal `u`/`uw`; harmonize with native review.
- `pl-PL`: Imperative without a pronoun; no `ty`.
- `pt-BR`: Brazilian Portuguese only. Avoid European forms such as `ecrã`,
  `ficheiro`, `palavra-passe`.
- `ru-RU`: Formal `вы`; Windows Russian calls the Settings app `Параметры`.
- `si-LK`: Sinhala with `ඔබ` address; technical terms are often borrowed. Check
  the opacity term direction.
- `sr-Cyrl-RS`: Cyrillic is the default script; ekavian; no pronoun address.
  Every term must have the same meaning in the Latin catalog.
- `sr-Latn-RS`: Latin transliteration that must mirror the Cyrillic catalog
  exactly, including terminology - not a separately worded translation.
- `sv-SE`: Informal `du` is standard Swedish UI style.
- `ta-LK`: Tamil (Sri Lanka); imperative style. `Dock` stays English in most keys.
- `tr-TR`: Polite `siz` imperatives (`tıklayın`); no `sen`.
- `uk-UA`: Formal `ви` imperatives.
- `yue-Hant-HK`: Written Cantonese (`嘅`, `呢個`, `揀`, `撳`, `喺`). Never copy
  Mandarin prose from `zh-TW` into it.
- `zh-CN`: Simplified Chinese. Address pronouns are mixed (`您` 15, `你` 5);
  pick one convention or avoid the pronoun with an imperative.
- `zh-TW`: Traditional Chinese (Taiwan). Mixed `您` 14 / `你` 5; harmonize.
  `設定` is the standard term for Settings.

## Cross-cutting consistency rules

### 1. Dock is not the Windows taskbar

`Dock` is the OpenTaskbar floating strip; `Taskbar` is the Windows shell bar.
Never translate one with the other's word, in either direction.

- Confirmed risk: `it-IT` renders `common.Unpin` ("Unpin from taskbar") as
  `Rimuovi dal dock`, and `nl-NL` as `Losmaken van dock`.
- `ru-RU` and `uk-UA` call the dock `док` in most keys but `панель` in
  `other.TargetDisplay` and `dock.PinTrayIcon`; `ru-RU` also has
  `Закрепить на доке` elsewhere. Pick one noun per locale.
- If the UI actually shows the dock, the English source is wrong - fix the
  source, do not bend the translation.

### 2. Dynamic Island: one name per locale

The standalone label and every compound must use the same head term. Do not
alternate the full English brand with a translated full name in one locale.

- Brand kept: `bg-BG`, `de-DE`, `es-ES`, `fr-FR`, `id-ID`, `it-IT`, `ja-JP`,
  `nl-NL`, `pl-PL`, `pt-BR`, `si-LK`, `sr-Cyrl-RS`, `sr-Latn-RS`, `sv-SE`,
  `ta-LK`.
- Localized: `ar` الجزيرة الديناميكية, `hi-IN` डायनामिक आइलैंड, `ru-RU`
  Динамический остров, `tr-TR` Dinamik Ada, `uk-UA` Динамічний острів,
  `yue-Hant-HK` 動態島, `zh-CN` 灵动岛, `zh-TW` 動態島.
- Where the brand is kept, a translated bare head in a compound (`Island-Skalierung`,
  `Échelle de l'île`, `アイランドの拡大率`) is acceptable only if it is used
  consistently and the standalone label stays the brand. Never invent a second
  full name.

### 3. Task View

Match the Windows OS label and use one form per locale. `fr-FR` currently has
`Affichage des tâches` in `other.DesktopTaskView` but `Vue des tâches` in the
Settings description; `ja-JP` has `タスク ビュー` and `タスクビュー`. Choose one
(the Windows label) and apply it everywhere.

### 4. Pin / Unpin pairs

The pair must share a stem: `de` anheften/lösen (the Windows pair),
`fr` épingler/détacher (taskbar) and épingler/désépingler (notes),
`ru` закрепить/открепить, `pl` przypnij/odepnij, `ja` ピン留め/ピン留めを解除,
`zh-CN` 固定/取消固定, `zh-TW` 釘選/取消釘選.

- Do not mix pairs inside one surface: `it-IT` uses `aggiungi`/`rimuovi` for the
  dock but `fissa` for widgets; `tr-TR` uses `sabitle`/`kaldır` for the dock but
  `sabitle`/`sabitlemeyi kaldır` for notes.
- Never translate a state as an action: `zh-TW` `widgets.QuickNotesPin` is
  `已釘選便箋` ("pinned note"), not "Pin note".

### 5. Opacity, Blur and Glass are different things

- **Opacity** is the measurable property of the background; a higher value means
  less transparent. If a locale labels the slider "transparency", the direction
  becomes ambiguous.
  - Confirmed: `uk-UA` labels it `Прозорість` (transparency) while its
    description says `непрозорість` (opacity); `si-LK` uses
    `පාරදෘශ්‍යතාව` (transparency); `pl-PL` labels it `Krycie` but describes
    `przezroczystość`.
  - Fix by using the opacity noun consistently, or by showing the value as a
    percentage so the direction is unambiguous.
- **Blur** is the backdrop effect (`de` Unschärfe, `fr` flou, `ja` ぼかし,
  `zh` 模糊). Never use the opacity word for it.
- **Glass** is the material that combines opacity, blur, saturation and rim
  (`de` Glas, `fr` verre, `ja` ガラス, `zh` 玻璃). Keep it distinct from its
  blur sub-setting.

### 6. Serbian Cyrillic and Latin are one translation in two scripts

`sr-Cyrl-RS` and `sr-Latn-RS` must keep the same meaning for every changed key.
Check at least: `трака задатака`/`traka zadataka`, `закачи`/`zakači`,
`откачи`/`otkači`, `непровидност`/`neprovidnost`, `замућење`/`zamućenje`,
`поравнање`/`poravnanje`, `изглед`/`izgled`, `подешавања`/`podešavanja`,
`виџет`/`vidžet`. Never mix scripts inside one catalog.

### 7. Cantonese (yue-Hant-HK) and Taiwan Mandarin (zh-TW) are separate registers

`yue-Hant-HK` is written Cantonese; `zh-TW` is Traditional Mandarin. Never copy
one into the other. Han technical compounds may coincide (`工作列`,
`通知區域`, `不透明度`), but prose must not: compare yue
`揀 Dock 幾時自動隱藏` with zh-TW `選擇 Dock 自動隱藏`.

### 8. RTL mirrors layout, never physical facts

For `ar`, mirror text direction and logical layout, but never monitor
coordinates, the user's chosen dock edge, window placement, pointer position,
media transport controls or numbers. See
[localization.md](localization.md#writing-direction-rtl).

### 9. One noun per concept per locale

Do not alternate synonyms inside the same surface family (`ja` Flyout as both
`フライアウト` and `ポップアップ`, `fr` Task View as both `Affichage` and `Vue`).
Keeping an English technical noun is fine when the locale's platform does it;
switching between two translations of the same concept is not.

## Uncertain cells

Grouped by locale. Each item needs a native speaker (or a check against a real
Windows UI in that language) before the `‡` marker is removed.

- `ar`: **Profile** `الملف الشخصي` also means account profile; **Flyout**
  `القائمة المنبثقة` is the same phrase as menu; **Animation** `الحركات` vs
  the more usual `الرسوم المتحركة`.
- `bg-BG`: **Appearance** `изглед` also means view (Task View is `изглед на
  задачите`). Consider `външен вид` for Appearance.
- `es-ES`: **System tray** `bandeja de Windows`; Windows 11 es-ES may use
  `Área de notificación`.
- `fr-FR`: **Task View** `Affichage des tâches` vs `Vue des tâches`;
  **Launcher** `lanceur` vs `Spotlight` in one key.
- `it-IT`: **Flyout** `riquadro` vs `pannello`; **Pin** `aggiungi` vs `fissa`.
- `ja-JP`: **Dock** `Dock` vs `ドック`; **Dynamic Island** brand vs `アイランド`;
  **Flyout** `フライアウト` vs `ポップアップ`; **System tray** `トレイ` vs the
  Windows term `通知領域`; **Animation** `動き` vs `アニメーション`.
- `ko-KR`: **Dynamic Island** `다이내믹 아일랜드` vs `Dynamic Island`;
  **Launcher** `런처` vs `실행기` vs `Spotlight`; **Flyout** `플라이아웃` vs
  `팝업`.
- `nl-NL`: **Launcher** `launcher` vs `starter` vs `zoekvenster`; address form
  `je` vs `u`.
- `pl-PL`: **Launcher** `program uruchamiający` vs `wyszukiwarka`;
  **Opacity** `krycie` vs `przezroczystość`.
- `ru-RU`: **Dock** `док` vs `панель`; **Launcher** `лаунчер` vs `средство
  запуска`; **Window preview** `предпросмотр` vs `эскиз`.
- `si-LK`: **Opacity** `පාරදෘශ්‍යතාව` means transparency, the inverse of the
  English label. Verify the correct opacity noun.
- `sr-Cyrl-RS` / `sr-Latn-RS`: **System tray** `трака система` reads as "system
  bar", not the notification area; check the Windows Serbian term.
- `sv-SE`: **Flyout** `utfällningsmeny` (expanding *menu*) vs `panel`.
- `ta-LK`: **Flyout** `பறக்கும் பேனல்` is a literal coinage; check whether a
  shorter common term exists.
- `tr-TR`: **Flyout** `açılır pencere` (popup window) vs `açılır panel`;
  **Unpin** `sabitlemeyi kaldır` vs `kaldır`.
- `uk-UA`: **Dock** `док` vs `панель`; **Launcher** `лаунчер` vs `засіб
  запуску` vs `пошук`; **Opacity** label `прозорість` is the inverse of the
  description `непрозорість`.
- `zh-CN`: **Profile** `配置文件` can read as "configuration file" (Windows
  uses it for profile); **Launcher** `启动器` vs `Spotlight`.
- `zh-TW`: **Profile** `設定檔` vs `設定檔案`; **Launcher** `啟動器` vs
  `Spotlight`.
- All locales: **Workspace** has no key today. The app says "virtual desktop"
  (`other.CurrentDesktopOnlyDescription`), so the matrix quotes that term as a
  proposal. If a real Workspace feature is added, give it its own key and term.

## How to update this glossary

1. Change `en-US.json` first; it is the source of truth for the concept.
2. Update the same key in all 25 catalogs (same placeholders, UTF-8, LF).
3. Pick a short representative key (for example `other.WindowsTaskbar`,
   `other.DisplayMainDockBadge`, `widgets.DynamicIslandEmpty`) and quote the
   exact catalog value in the matrix.
4. Mark the cell `†` when it is proposed and `‡` when the catalog conflicts or
   the term is risky. Add a line to [Uncertain cells](#uncertain-cells) with the
   reason - never hide a conflict behind an unmarked cell.
5. Remove a `‡` only after a native-speaker review or a verified Windows UI
   check; note the decision in the pull request.
6. Keep product, brand, protocol and technical tokens untranslated (see above).
   English-identical is allowed when the locale's platform does it.
7. Glossary-only edits need no build. Catalog edits must pass
   `cargo xtask gate locale` and the i18n gate before review.
8. Do not add AI attribution to commits, pull requests or reports.
