# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — رصيف لنظام Windows، مثل الرصيف الموجود في macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar على سطح المكتب" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="الرصيف العائم" width="100%" />

</div>

يستبدل OpenTaskbar شريط مهام Windows بصف عائم من أيقونات التطبيقات. مرّر المؤشر فوق أيقونة فتتضخم؛ وانقر عليها فيُفتح التطبيق. يعمل على Windows 10 و11. احصل عليه من [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8)، أو استخدم مثبّت MSI لوضعه في أي مجلد تريد، أو شغّل ملف EXE المحمول مباشرةً؛ فلا يحتاج أي من الخيارين إلى صلاحيات المسؤول.

## ما يمكنك فعله به

- **اطّلع على ما هو مفتوح.** مرّر المؤشر فوق أيقونة تطبيق لترى نوافذه المفتوحة. انقر على نافذة للانتقال إليها، أو استخدم × على معاينتها لإغلاقها.
- **أبقِ تطبيقاتك في متناول اليد.** اسحب تطبيقًا إلى الرصيف لتثبيته. حرّك الأيقونات، أو ضع التطبيقات المرتبطة في مجموعة، أو أنشئ مكدّس مجلدات. اسحب أيقونة خارج الرصيف لإلغاء تثبيتها.
- **بسرعة إلى عناصر التحكم في Windows.** لزر Start وSearch وTask View وسلة المحذوفات أزرار خاصة بها. امنح أيقونات Start وSearch وTask View ألوانها الخاصة، أو اتركها متوافقة مع سمتك. سلة المحذوفات بالحجم نفسه لأيقونات تطبيقاتك، وتتضخم وتتحرك مثلها. انقر بزر الفأرة الأيمن على تطبيق لترى قائمة Jump List الخاصة به في Windows (المهام المثبتة والملفات الأخيرة).
- **أخفِه متى شئت.** اختر إبقاءه ظاهرًا دائمًا، أو إخفاءه عندما تغطيه نافذة، أو إخفاءه حتى تحرّك الفأرة إلى حدّه. كما يفسح المجال للألعاب والفيديوهات بملء الشاشة.
- **اجعله على ذوقك.** انقله إلى أسفل الشاشة أو يسارها أو يمينها؛ غيّر حجمه وزواياه ومظهره الشفاف؛ اختر واحدًا من اثني عشر سمة لونية أو أضف سمتك. اجعل الرصيف أصغر أو أكبر بكثير، واضبط حجم أيقوناته على حدة وقرّبها من بعضها — راجع [تخصيص الرصيف](#تخصيص-الرصيف). يمكنك حتى تغيير أيقونات التطبيقات — راجع [السمات](docs/guides/themes.md).
- **حرّك أيقوناتك.** اضبط مقدار تضخّم الأيقونات، واختر ما يحدث عند الإشارة إلى تطبيق أو فتحه أو استعادته أو إغلاقه، أو عندما يحتاج تطبيق إلى انتباه.
- **اطّلع على أشياء مفيدة في لمحة.** تظهر 62 أداة مصغّرة مدمجة في الكتالوج (65 إجمالًا مع الأدوات المساعدة الخاصة بالرصيف فقط Folder Stacks وApp Groups، وإجراء Show Desktop في shell)، بما في ذلك الساعة والتاريخ، والطقس، وتقدّم اليوم، وساعة التوقيت، والعدّ التنازلي، وإحصاءات النظام، وسرعة الشبكة، والبطارية، وبطارية Bluetooth، والتخزين، وتسعة مزوّدي حصص AI، والوسائط، والصوت، والإعدادات السريعة، وتخطيط لوحة المفاتيح، والتركيز، ووقت الشاشة، ووضع الطاقة، ولقطة الشاشة. يمكنك أيضًا [إضافة أدوات مصغّرة مخصّصة](docs/guides/custom-widgets.md)، تُحمَّل ديناميكيًا. فعّل **استخدام AI المدمج** لتقليص كل حصة AI إلى شعارها وما تبقّى من حدّ الخمس ساعات؛ أشر إلى واحدة لتوسيعها. و**الوسائط المدمجة** يفعل الشيء نفسه لأداة الوسائط المصغّرة: تتقلّص إلى غلاف الألبوم وموجة صوت تتحرّك مع الموسيقى، وتنفتح لتعرض العنوان والفنان والوقت المتبقي.
- **استخدم شاشتك بالكامل.** مع الرصيف في الأسفل، تنتهي النوافذ المكبّرة عند حافته العليا تمامًا، حتى عندما يكون الرصيف أقصر من شريط مهام Windows، وتتبعه عند تغيير حجمه.
- **استخدم كل شاشة.** احصل على رصيف على كل شاشة، أو استخدم الشريط الاختياري أعلى الشاشة.
- **اللمس والقلم يعملان أيضًا.** انقر للفتح، واضغط مطوّلًا لقائمة السياق، واسحب لإعادة الترتيب، وحرّك بإصبعين ومرّر بسرعة للتنقل على الرصيف وDynamic Island والقوائم المنسدلة. تعمل الأقلام كلمسات دقيقة، بما في ذلك التحويم. تحتفظ نافذة الإعدادات بسلوك اللمس الكلاسيكي كالفأرة.
- **لا تفقد شريط مهامك أبدًا.** إذا أُغلق OpenTaskbar أو تعطّل، يعود شريط مهام Windows العادي من تلقاء نفسه. يمكنك أيضًا استعادته في أي وقت باستخدام `OpenTaskbar.exe --restore`.

<div align="center">

| إعدادات الرصيف | السمات |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="إعدادات الرصيف" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="معرض السمات" width="460" /> |

</div>

## تخصيص الرصيف

تُطبَّق التغييرات أثناء تشغيل الرصيف.

| الإعداد | المكان | ما يمكنك اختياره |
| :--- | :--- | :--- |
| **حجم الرصيف** | الإعدادات → الرصيف | صغير جدًا، صغير، مدمج، متوسط، كبير أو كبير جدًا |
| **مقياس شريط المهام** | الإعدادات → الرصيف | من 50% إلى 150% من الحجم المختار، بخطوات 1%. الرصيفات الأنحف من الرصيف القياسي تصغّر الأدوات المصغّرة والتباعد والمؤشرات معها |
| **حجم الأيقونات** | الإعدادات → الرصيف | من 70% إلى 120%، دون تغيير حجم الرصيف |
| **تباعد الأيقونات** | الإعدادات → الرصيف | حتى -16 px، ما يقرّب الأيقونات دون أن تلامس بعضها |
| **استخدام AI المدمج** | الإعدادات → الرصيف | يطوي أدوات حصص AI حتى تشير إليها. معطّل افتراضيًا |
| **الوسائط المدمجة** | الإعدادات → الرصيف | يطوي أداة الوسائط المصغّرة إلى غلاف الألبوم وموجة صوت تتبع ما يُشغَّل. أشر إليه لترى العنوان والفنان والوقت المتبقي وأزرار التشغيل. معطّل افتراضيًا |
| **ألوان Start وSearch وTask View** | الإعدادات → الرصيف، ضمن **زر Start والفأرة** | أي لون. **×** أو **إعادة تعيين** يعود إلى **تلقائي**، الذي يتبع سمتك |
| **تكبير التحويم** | الإعدادات → الحركات | الحجم المكبَّر (حتى 200%)، والانتشار إلى الأيقونات المجاورة، والسرعة، والارتفاع |
| **ضغطة النقر** | الإعدادات → الحركات | مقدار انضغاط الأيقونة، أو عدمه كليًا |
| **تأثيرات التحويم والتشغيل واستعادة النوافذ والتنبيه** | الإعدادات → الحركات | بلا، وثب، ارتداد، نبض، تأرجح، دوران، هلام، اهتزاز أو وميض، لكل منها القوة والمدة والتكرار. يمكن لتأثير التحويم أن يتكرر أيضًا أثناء التحويم |
| **تأثيرات الأيقونات الجديدة والمغلقة** | الإعدادات → الحركات | يمكن للأيقونات الجديدة أن تنمو وترتفع، أو تتلاشى، أو تنبثق، أو تدور؛ ويمكن للأيقونات المغلقة أن تتقلّص وتتلاشى، أو تتلاشى، أو تسقط، أو تدور. يمكن إيقاف أيّ منها |
| **انتقال النوافذ Genie** | الإعدادات → الحركات | حركة نافذة اختيارية عند التصغير من الرصيف. ويمكن لتصغير Genie حديث أن يحرّك النافذة نفسها عودةً. يتولى Windows الإجراء عادةً عندما لا يوجد إطار صالح |

تتميز نافذة الإعدادات نفسها بمظهر مسطّح ومحايد: زوايا صغيرة، وألوان تركيز وتحديد رمادية، وسمات معروضة مع عيّنات من ألوانها.

## اختصارات الفأرة

| افعل هذا | النتيجة |
| :--- | :--- |
| `Shift + mouse wheel` فوق الرصيف | تمرير جانبي عبر الأيقونات |
| `Ctrl + mouse wheel` فوق الرصيف | تمرير جانبي، بدقة أكبر |
| `Middle mouse button + drag` | التنقل عبر الأيقونات التي لا تتسع |
| `Alt + F4` | إغلاق معاينة نافذة |
| `Esc` | إغلاق قائمة أو نافذة منبثقة مفتوحة |

## تشغيله

### Microsoft Store

[ثبّت OpenTaskbar من Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8).

### GitHub Releases

1. انتقل إلى [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) ونزّل مثبّت MSI: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (معظم أجهزة الكمبيوتر) أو [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (لـ Windows 32-bit).
2. انقر عليه نقرًا مزدوجًا واختر أي مجلد تريده في صفحة **مجلد الوجهة**. يُثبَّت لمستخدمك فقط، ويضيف اختصارًا إلى قائمة Start، ويمكن إزالته من الإعدادات → التطبيقات. لا حاجة إلى صلاحيات مسؤول أو برامج إضافية.

هل تفضّل عدم تثبيت أي شيء؟ نزّل [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (أو إصدار x86) بدلًا من ذلك وانقر عليه نقرًا مزدوجًا — يعمل من أي مكان تضعه فيه. يتحقق الإصدار المحمول من الإصدارات الجديدة بنفسه. تتضمن الإصدارات أيضًا ملف ZIP محمولًا وحزمة MSIX جاهزة للمتجر و`checksums.txt` (SHA-256) للتحقق.

تحتاج إلى Windows 10 (الإصدار 2004 أو أحدث) أو Windows 11. راجع [التثبيت](docs/guides/installing.md) للاطلاع على تحويلات اللغة والنشر الصامت وملاحظات مديري الحزم، و[التوزيع](docs/guides/distribution.md) لكل قناة رسمية (Microsoft Store وGitHub Releases ومصادر WinGet) وحالة الكتالوجات التابعة لجهات خارجية.

لتغيير اللغة أو المظهر، افتح **الإعدادات → المظهر**. هناك 25 لغة، بما فيها الصينية التقليدية (تايوان)؛ راجع [اللغات](docs/guides/localization.md).

إذا واجهت مشكلة في استعادة النوافذ التي تعمل بصلاحيات المسؤول، فإن إصداري MSI والمحمول يوفّران مطالبة تسجيل دخول اختيارية. في **الإعدادات → التفضيلات**، فعّل **البدء مع Windows**، ثم **طلب صلاحيات المسؤول عند تسجيل الدخول**. يطلب Windows الموافقة عند كل تسجيل دخول. ارفض للبدء بالصلاحيات القياسية. اترك هذا مغلقًا إلا عند الحاجة، لأن التطبيقات التي يشغّلها رصيف مرفوع الصلاحيات قد ترث صلاحياته. عمليات التشغيل اليدوية لا تتغير.

## الخصوصية والترخيص

لا يجمع OpenTaskbar أي شيء عنك. يتحقق الإصدار المحمول من التحديثات افتراضيًا؛ أوقف ذلك في الإعدادات إن لم ترغب في التحقق. عدا ذلك فإنه لا يتصل بالإنترنت إلا عندما تفعّل ميزة تحتاج إليه، مثل الطقس، وتبقى بيانات اعتمادك على جهازك. راجع [PRIVACY.md](PRIVACY.md). إنه مجاني بموجب ترخيص MIT — راجع [LICENSE](LICENSE).

<details>
<summary><strong>تفاصيل تقنية (للمطورين)</strong></summary>

الإصدار **v0.3.7-stable** (القناة المستقرة؛ تستخدم إصدارات التطوير `vX.Y.Z-<8-character Git HEAD SHA>`). جذر المستودع هو مساحة عمل Cargo؛ شغّل جميع الأوامر أدناه منه.

### بناؤه وفحصه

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

يتطلب البناء Rust 1.100+ (edition 2024، MSVC على Windows) وWiX 5.0.2 / Windows SDK للمثبّتات. تُحفظ ملفات البناء والحزم المولّدة تحت `artifacts/`: الوسائط المتوسطة لـ Cargo في `artifacts/cargo/`، وملفات الإصدار المحمولة والمرقّمة في `artifacts/release/`، وحزم MSI في `artifacts/msi-rust/`، وأعمال وحزم MSIX في `artifacts/msix-rust/`.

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

تستخدم إصدارات التطوير تلقائيًا `vX.Y.Z-<8-character Git HEAD SHA>` (مثل `v0.3.5-0123abcd`)؛ وتحتفظ الإصدارات المستقرة بـ `vX.Y.Z-stable`. تستخدم مساحة العمل `X.Y.Z-dev` أو `X.Y.Z-stable`؛ وتظل وسوم `dev.N` الأقدم مقبولة للتوافق. يقبل سير عمل Release إدخال وسم فارغًا. يجب أن تطابق الوسوم الصريحة إصدار مساحة العمل الرقمي، والقناة، وهوية MSIX، ولوسوم الالتزامات Git HEAD. لا يُزاد أي إصدار في المصدر تلقائيًا. يتضمّن التطبيق المشحون وسم الإصدار ويقارن تحديثات التطوير ذات الأساس نفسه بوقت النشر على GitHub، لا بترتيب SHA. تُطبَّع مسارات Windows لأدوات التغليف الخارجية؛ ويعمل UPX على اسم ملف staging نسبي ويتحقق من الملف التنفيذي المضغوط قبل ترقيته. تفشل أداة الإصدار الأصلية بسرعة وتكتب المخرجات تحت artifacts/. تُبنى المعماريتان كليهما في العملية الكاملة. يتضمن MSI أربعة وعشرين تحويلًا لغويًا (25 لغة إجمالًا بما فيها en-US) لكل معمارية؛ ويبقى MSIX غير موقّع لتقديمه إلى Microsoft Store. ملفات EXE المحمولة ومثبّتات MSI غير موقّعة. يستخرج مولّد المانيفست بصمات مديري الحزم من مجاميع التحقق الموثّقة للإصدار؛ ويُحفظ مانيفست الإصدار ووصفات WinGet/Scoop في أثر تقني لـ CI صالح 90 يومًا بدلًا من نشرها كأصول إصدار (يمكن إعادة توليد الوصفات من `checksums.txt` والوسم). لا يزال النشر عملية GitHub Actions يصرّح بها المالك؛ ولا تنشر أداة CLI الإصدارات. يُعثر على Git تلقائيًا من PATH، وسجل Git for Windows، وأدلّة التثبيت القياسية، والمواقع الشائعة للمحمول/مديري الحزم (بما فيها GitHub Desktop). لتثبيت غير معتاد، عيّن `OPENTASKBAR_GIT` إلى المسار المطلق للملف التنفيذي. يبلّغ `cargo xtask release doctor` عن الملف التنفيذي المحلول وإصداره. يلزم مستودع Git نظيف: يسجّل مانيفست الإصدار التزام المصدر والوسم وSHA-256 لكل أصل. يتحقق التغليف من كل أصل ويرقّي دليل staging موثّقًا؛ وعند الفشل تُحفظ حزمة الإصدار الموسومة السابقة. لا تشغّل أوامر إصدار متزامنة. إذا تركت جلسة متقطعة artifacts/release.backup أو artifacts/release.lock، فتأكد من عدم وجود عملية إصدار نشطة قبل استعادة النسخة الاحتياطية أو إزالة القفل القديم. اختبر الخط الكامل دون نشر عبر Actions → Manual Packaging → full_release على الفرع قيد المراجعة. يستخدم التحقق من WinGet عميل winget المثبّت؛ وإذا لم يتوفر في CI، فشغّل validate-manifests محليًا. أُحيلت سكربتات التغليف القديمة PowerShell إلى التقاعد.

تغطي الاختبارات المنطق الحتمي للإعدادات/i18n/استعادة shell؛ ويحتاج سلوك Windows الحقيقي إلى الفحوص اليدوية في [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). ملاحظات التصميم: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### منطقة العمل

يحجز الرصيف السفلي شريطه الظاهر والفراغ السفلي فقط، على كل شاشة يوجد عليها. لن يحجز Windows أقل من ارتفاع شريط المهام الأصلي ما دام ذلك الشريط مخفيًا فقط، لذا يحوّل OpenTaskbar أيضًا شريط المهام المخفي إلى الإخفاء التلقائي أثناء تشغيل الرصيف، بما في ذلك عندما يبقى الرصيف نفسه ظاهرًا. تُسجَّل الحالة الأصلية في دفتر الاستعادة أولًا، وتُستعاد بواسطة watchdog أو `--restore`.

### سطر الأوامر

| الوسيط | التأثير |
| :--- | :--- |
| *(لا شيء)* | الحصول على قفل النسخة الواحدة، وإصلاح دفتر معلّق، وتحميل الإعدادات، وتشغيل الرصيف |
| `--settings` | فتح نافذة الإعدادات فقط؛ والخروج عند إغلاقها |
| `--restore` | إعادة تشغيل دفتر استعادة شريط المهام/القوائم المنسدلة والخروج |
| `--extract-icons` | عامل استخراج الأيقونات المُدار عبر stdin/stdout |
| `--software-render` | فرض العرض البرمجي لهذا التشغيل |
| `--uninstall-cleanup` | إزالة آثار بدء التشغيل/البيانات أثناء إلغاء التثبيت |
| `--read-jumplist` | عامل مساعد يُستدعى لقراءة Jump List لتطبيق |
| `--update*` / `action=update*` | وسائط تفعيل تنبيه التحديث التي يعالجها المحدّث المدمج |

لا توجد أوضاع تشغيل لمدير الملفات أو اللوحة.

### أين تُخزَّن البيانات

كل شيء موجود في `%LOCALAPPDATA%\OpenTaskbar\`:

| المسار | المحتويات |
| :--- | :--- |
| `settings.json` | التفضيلات، وهندسة الرصيف، والتثبيتات، ومعرّفات الأدوات المصغّرة، والملفات الشخصية |
| `widget-data.json` | Quick Notes، ومسودات الملاحظات القابلة للاستعادة، ومهام Todo، ومراجع مسارات File Drop |
| `log.txt` | التشخيصات؛ تُدوَّر إلى `log.old.txt` |
| `Themes\` | حزم السمات المثبّتة |
| `secrets\` | بيانات اعتماد المزوّدين المحمية بـ DPAPI |
| `rust-cache\icon-cache\` | الأيقونات المستخرجة |
| `taskbar-state.txt`, `flyout-positions.txt` | دفاتر الاستعادة |
| `OpenTaskbarWatchdog.exe` | watchdog وقت التشغيل المستخرج من ملف التطبيق EXE لاستعادة الأعطال |

تُحفظ مفاتيح الإعدادات غير المعروفة عند الحفظ، وتُنسخ JSON غير الصالحة احتياطيًا قبل استعادة القيم الافتراضية، ولا يُكتب أي سر في السجل أو في أرشيفات `.otbackup`. أُحيل تخطيط المجلدات المنفصلة القديم إلى التقاعد؛ استورد نسخة احتياطية كاملة للترحيل منه.

### كتالوج الأدوات المصغّرة

يُولَّد الكتالوج المدمج من `crates/opentaskbar-widgets-ui/src/registry.rs` ويحتوي 62 أداة مصغّرة مدمجة في الكتالوج (65 إجمالًا بما فيها الأدوات المساعدة الخاصة بالرصيف فقط Folder Stacks وApp Groups، وإجراء Show Desktop في shell). تعمل الأدوات المصغّرة المخصّصة كعمليات محلية منفصلة وتُضاف إلى الكتالوج ديناميكيًا.

### تخطيط الشيفرة

| الحزمة | المسؤولية |
| :--- | :--- |
| `opentaskbar-core` | مخطط الإعدادات، وi18n (25 كتالوج OTL4)، والمسارات، والتسجيل، والمنطق الحتمي |
| `opentaskbar-design` | رموز التصميم، واللوحات اللونية، وحزم السمات، والطباعة، والأيقونات، وزجاج Clear Crystal |
| `opentaskbar-shell` | دفتر شريط المهام، وحجز AppBar، وإعادة تموضع القوائم المنسدلة، وwatchdog |
| `opentaskbar-platform` | مساعدات منصة Win32/WinRT، والأيقونات، والشاشات، والمحدّث، وصينية النظام، وبطارية اللاسلكي |
| `opentaskbar-ui` | العرض الأصلي المشترك للواجهة، والقوائم، والمطالبات، والقوائم المنسدلة، والحركة |
| `opentaskbar-widgets` | مزوّدو بيانات الأدوات المصغّرة، وتكاملات الوسائط/الصوت/AI/الشبكة/المطوّرين |
| `opentaskbar-widgets-ui` | سجل الأدوات المصغّرة، ووقت التشغيل، ومضيف sidecar للأدوات المخصّصة، وواجهة القوائم المنسدلة |
| `opentaskbar-settings` | واجهة الإعدادات GPUI، وTheme Studio، ومحرّر المجموعات، والنسخ الاحتياطي/الاستعادة |
| `opentaskbar-app` | رصيف DirectComposition، وDynamic Island، وAlt+Tab، ونقطة دخول الملف التنفيذي |
| `tools/xtask` | البناء، وبوّابات اللغة/المصدر/الإصدار، وأداة التغليف الأصلية للإصدارات |

توجد الموارد المرفقة في `resources/fonts/` و`resources/assets/` و`resources/themes/`؛ ويحتوي الجذر أيضًا على `packaging/msix/` و`tools/watchdog/`. أدلّة المستخدم في `docs/guides/`، والملاحظات الهندسية في `docs/development/`. يعيش CI في `.github/workflows/`: `ci.yml` (fmt، clippy، الاختبارات، بناء التصحيح، فحص x86، MSRV، سياسة التبعيات، بوّابات المصدر واللغة) و`release.yml` (التغليف مع إثبات SLSA وفحص VirusTotal اختياري).

### أعلام الميزات

تُقرأ الأعلام من `DockSettings.extra`؛ والقيم الافتراضية تطابق الشيفرة.

| العلم | الافتراضي | التأثير |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | اكتشاف السجل وشريط صينية النظام يتركان صينية النظام الأصلية دون مساس |
| `native_flyout_reposition` | `true` | تموضع Start/Search/Control Center بإلغاء الأجيال؛ `false` يستخدم التموضع القديم المعتمد على الدفتر فقط |
| `enable_vertical_dock` | `true` | الحافتان اليسرى/اليمنى مفعّلتان؛ `false` يفرض الأسفل |

محرّر السمات، وقراءة بطارية المورّد، وتدفقات تسجيل الدخول إلى AI متاحة دائمًا؛ ولا تخضع لأعلام الإعدادات.

</details>

