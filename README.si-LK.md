# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — macOS හි එකක් වැනි Windows සඳහා Dock එකක්." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="ඩෙස්ක්ටොප් එකේ OpenTaskbar" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="පාවෙන Dock එක" width="100%" />

</div>

OpenTaskbar, Windows කාර්ය තීරුව වෙනුවට පාවෙන යෙදුම් අයිකන පේළියක් භාවිත කරයි. අයිකනයක් මත කර්සරය තබන්න, එය විශාල වේ; එය ක්ලික් කරන්න, යෙදුම විවෘත වේ. එය Windows 10 සහ 11 මත ක්‍රියා කරයි. එය [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8) එකෙන් ගන්න, ඔබට අවශ්‍ය ඕනෑම ෆෝල්ඩරයකට එය දමා ගැනීමට MSI ස්ථාපකය භාවිත කරන්න, නැතහොත් පොර්ටබල් EXE එක කෙලින්ම ධාවනය කරන්න — කිසිදු විකල්පයකට පරිපාලක අවසර අවශ්‍ය නොවේ.

## ඔබට එයින් කළ හැකි දේ

- **විවෘතව ඇති දේ බලන්න.** යෙදුම් අයිකනයක් මත කර්සරය තබා එහි විවෘත කවුළු බලන්න. කවුළුවකට මාරු වීමට එය ක්ලික් කරන්න, නැතහොත් එය වැසීමට එහි පෙරදසුනේ × භාවිත කරන්න.
- **ඔබේ යෙදුම් අත ළඟ තබා ගන්න.** යෙදුමක් Dock මතට ඇදගෙන එය අමුණන්න. අයිකන ගෙන යන්න, සම්බන්ධ යෙදුම් සමූහයකට එකතු කරන්න, නැතහොත් ෆෝල්ඩර ස්ටැක් එකක් සාදන්න. අමුණා ඇති එකක් ඉවත් කිරීමට අයිකනය Dock එකෙන් පිටතට ඇදගෙන යන්න.
- **Windows පාලක වෙත ළඟා වන්න.** Start, Search, Task View සහ Recycle Bin සඳහා තමන්ගේම බොත්තම් ඇත. Start, Search සහ Task View අයිකනවලට තමන්ගේම වර්ණ දෙන්න, නැතහොත් ඒවා ඔබේ තේමාවට ගැළපෙන්න තබන්න. Recycle Bin ඔබේ යෙදුම් අයිකන තරම්ම ප්‍රමාණය වන අතර ඒවා මෙන් විශාල වී සජීවීකරණය වේ. යෙදුමක Windows Jump List (අමුණා ඇති කාර්යයන් සහ මෑත ගොනු) බැලීමට එය දකුණු-ක්ලික් කරන්න.
- **අවශ්‍ය විට සඟවන්න.** එය සැමවිටම දෘශ්‍යව තබන්න, කවුළුවක් එය ආවරණය කරන විට සඟවන්න, නැතහොත් ඔබේ මූසිකය එහි දාරයට ගෙන යන තෙක් සඟවන්න තෝරන්න. පූර්ණ තිර ගේම් සහ වීඩියෝ සඳහා ද එය ඉවත් වේ.
- **එය ඔබේ පෙනුමට හරවන්න.** එය තිරයේ පහළ, වම හෝ දකුණට ගෙන යන්න; එහි ප්‍රමාණය, කොන් සහ පාරදෘශ්‍ය පෙනුම වෙනස් කරන්න; වර්ණ තේමා දොළහෙන් එකක් තෝරන්න හෝ ඔබේම එකක් එකතු කරන්න. Dock එක වඩා කුඩා හෝ විශාල කරන්න, එහි අයිකන වෙන වෙනම ප්‍රමාණ කරන්න සහ ඒවා එකිනෙකට ළං කරන්න — [ඔබේ Dock එක අභිරුචිකරණය කරන්න](#ඔබේ-dock-එක-අභිරුචිකරණය-කරන්න) බලන්න. යෙදුම් අයිකන පවා වෙනස් කළ හැකියි — [තේමා](docs/guides/themes.md) බලන්න.
- **ඔබේ අයිකන සජීවීකරණය කරන්න.** අයිකන කොතරම් විශාල වේද යන්න සකසන්න, සහ යෙදුමක් මත කර්සරය තබන විට, විවෘත කරන විට, ප්‍රතිස්ථාපනය කරන විට හෝ වසන විට, නැතහොත් යෙදුමකට අවධානය අවශ්‍ය විට සිදුවන දේ තෝරන්න.
- **ප්‍රයෝජනවත් දේ එක බැල්මකින් බලන්න.** නාමාවලියේ ගොඩනඟා ඇති විජට් 62ක් දිස්වේ (Dock-පමණක් සහායක Folder Stacks සහ App Groups, සහ Show Desktop ෂෙල් ක්‍රියාව ඇතුළුව මුළු 65ක්), ඒවා අතර ඔරලෝසුව සහ දිනය, කාලගුණය, දවසේ ප්‍රගතිය, වේලාමානය, ගණන් කිරීම, පද්ධති සංඛ්‍යාලේඛන, ජාල වේගය, බැටරිය, Bluetooth බැටරිය, ගබඩාව, AI කෝටා සැපයුම්කරුවන් නවයක්, මාධ්‍ය, ශ්‍රව්‍ය, ඉක්මන් සැකසීම්, යතුරුපුවරු පිරිසැලසුම, අවධානය, තිර කාලය, බල මාදිලිය සහ තිර රූපය ඇතුළත් වේ. ඔබට [අභිරුචි විජට් එකතු කළ](docs/guides/custom-widgets.md) හැකිය, ඒවා ගතිකව පූරණය වේ. එක් එක් AI කෝටාව එහි ලාංඡනයට සහ පැය 5 සීමාවෙන් ඉතිරි වී ඇති දේට කුඩා කිරීමට **සංක්ෂිප්ත AI භාවිතය** සක්‍රීය කරන්න; විහිදුවා ගැනීමට එකක් මත කර්සරය තබන්න. **සංක්ෂිප්ත මාධ්‍ය** මාධ්‍ය විජට් එකට ද එසේම කරයි: එය ඇල්බම කලාවට සහ සංගීතය සමඟ චලනය වන ශබ්ද තරංගයකට කුඩා වන අතර, මාතෘකාව, කලාකරු සහ ඉතිරි කාලය දක්වා විවෘත වේ.
- **ඔබේ මුළු තිරයම භාවිත කරන්න.** Dock එක පහළ ඇති විට, උපරිම කළ කවුළු එහි ඉහළ කෙළවරින්ම අවසන් වේ, Dock එක Windows කාර්ය තීරුවට වඩා කෙටි වුවද, ඔබ එය ප්‍රමාණය වෙනස් කරන විට ඒවා එය අනුගමනය කරයි.
- **සෑම තිරයක්ම භාවිත කරන්න.** එක් එක් මොනිටරයේ Dock එකක් තබන්න, නැතහොත් තිරයේ ඉහළ ඇති විකල්ප තීරුව භාවිත කරන්න.
- **ස්පර්ශ සහ පෑන ද ක්‍රියා කරයි.** විවෘත කිරීමට තට්ටු කරන්න, සන්දර්භ මෙනුව සඳහා දිගු කලක් එබන්න, නැවත සකස් කිරීමට ඇදගෙන යන්න, Dock, Dynamic Island සහ ෆ්ලයිඅවුට් මත ඇඟිලි දෙකකින් අනුචලනය කරන්න සහ ස්ක්‍රෝල් කිරීමට ෆ්ලික් කරන්න. පෑන නිවැරදි ස්පර්ශ ලෙස ක්‍රියා කරයි, හෝවර් ඇතුළුව. සැකසීම් කවුළුව සාම්ප්‍රදායික ස්පර්ශ-මූසික හැසිරීම රඳවා ගනී.
- **ඔබේ කාර්ය තීරුව කිසිදා අහිමි නොකරන්න.** OpenTaskbar වැසුණොත් හෝ ක්‍රෑෂ් වුණොත්, සාමාන්‍ය Windows කාර්ය තීරුව තනිවම නැවත පැමිණේ. `OpenTaskbar.exe --restore` සමඟ ඕනෑම වේලාවක එය ප්‍රතිස්ථාපනය කළ හැකිය.

<div align="center">

| Dock සැකසීම් | තේමා |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Dock සැකසීම්" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="තේමා ගැලරිය" width="460" /> |

</div>

## ඔබේ Dock එක අභිරුචිකරණය කරන්න

Dock එක ක්‍රියාත්මක වන අතරතුර වෙනස්කම් බලපායි.

| සැකසීම | කොහෙද | ඔබට තෝරාගත හැකි දේ |
| :--- | :--- | :--- |
| **Dock ප්‍රමාණය** | සැකසීම් → Dock | ඉතා කුඩා, කුඩා, සංයුක්ත, මධ්‍යම, විශාල හෝ ඉතා විශාල |
| **කාර්ය තීරු පරිමාණය** | සැකසීම් → Dock | තෝරාගත් ප්‍රමාණයෙන් 50% සිට 150% දක්වා, 1% පියවරෙන්. සම්මත එකට වඩා තුනී Dock, විජට්, පරතරය සහ දර්ශක ද ඒ සමඟ කුඩා කරයි |
| **අයිකන ප්‍රමාණය** | සැකසීම් → Dock | 70% සිට 120% දක්වා, Dock හි ප්‍රමාණය නොවෙනස්ව |
| **අයිකන පරතරය** | සැකසීම් → Dock | -16 px දක්වා, එය අයිකන ස්පර්ශ නොවී ළං කරයි |
| **සංක්ෂිප්ත AI භාවිතය** | සැකසීම් → Dock | ඔබ ඒවා මත කර්සරය තබන තෙක් AI කෝටා විජට් හකුළුවා දමයි. පෙරනිමියෙන් ක්‍රියා විරහිතයි |
| **සංක්ෂිප්ත මාධ්‍ය** | සැකසීම් → Dock | මාධ්‍ය විජට් එක එහි ඇල්බම කලාවට සහ වාදනය වන දේ අනුගමනය කරන ශබ්ද තරංගයකට හකුළුවා දමයි. මාතෘකාව, කලාකරු, ඉතිරි කාලය සහ වාදන බොත්තම් බැලීමට එය මත කර්සරය තබන්න. පෙරනිමියෙන් ක්‍රියා විරහිතයි |
| **Start, Search සහ Task View වර්ණ** | සැකසීම් → Dock, **Start බොත්තම සහ මූසිකය** යටතේ | ඕනෑම වර්ණයක්. **×** හෝ **යළි සකසන්න** මගින් ඔබේ තේමාව අනුගමනය කරන **ස්වයංක්‍රීය** වෙත ආපසු යයි |
| **හෝවර් විශාලනය** | සැකසීම් → සජීවීකරණ | විශාල කළ ප්‍රමාණය (200% දක්වා), අසල්වැසි අයිකනවලට පැතිරීම, වේගය සහ එසවීම |
| **ක්ලික් එබීම** | සැකසීම් → සජීවීකරණ | අයිකනයක් කොතරම් ඇතුළට එබේද, නැතහොත් කිසිසේත් නැත |
| **මූසික-හෝවර්, දියත් කිරීම, කවුළු ප්‍රතිස්ථාපනය සහ අවධානය ඇති කිරීමේ ප්‍රයෝග** | සැකසීම් → සජීවීකරණ | කිසිවක් නැත, පනින, උඩ පැන, ස්පන්දනය, පැද්දෙන, කැරකෙන, ජෙලි, සෙලවෙන හෝ නිවි නිවෙන, එක් එක් එකට ශක්තිය, කාලය සහ පුනරාවර්තනය සමඟ. මූසික-හෝවර් ප්‍රයෝගයක් ඔබ හෝවර් කරන අතරතුර නැවත නැවත ද ක්‍රියා කළ හැක |
| **නව සහ වැසෙන අයිකන ප්‍රයෝග** | සැකසීම් → සජීවීකරණ | නව අයිකන වර්ධනය වී ඉහළට ඒම, මැකී යාම, පොප් වීම හෝ කැරකීම කළ හැක; වැසෙන අයිකන හැකිලී මැකී යාම, මැකී යාම, වැටීම හෝ කැරකීම කළ හැක. දෙකම ක්‍රියා විරහිත කළ හැක |
| **Genie කවුළු සංක්‍රාමණය** | සැකසීම් → සජීවීකරණ | Dock එකෙන් අවම කරන විට විකල්ප කවුළු සජීවීකරණය. මෑත Genie අවම කිරීමක් එම කවුළුවම ආපසු සජීවීකරණය කළ හැක. භාවිත කළ හැකි රාමුවක් නොමැති විට Windows සාමාන්‍ය ලෙස ක්‍රියාව හසුරුවයි |

සැකසීම් කවුළුවේම පැතලි, මධ්‍යස්ථ පෙනුමක් ඇත: කුඩා කොන්, අළු පැහැති ෆෝකස් සහ තේරීම් වර්ණ, සහ ඒවායේ වර්ණ නියැදි සමඟ ලැයිස්තුගත තේමා.

## මූසික කෙටිමං

| මෙය කරන්න | එය කරන්නේ |
| :--- | :--- |
| Dock මත `Shift + mouse wheel` | අයිකන හරහා පැති අනුව අනුචලනය කරන්න |
| Dock මත `Ctrl + mouse wheel` | පැති අනුව, වඩා නිවැරදිව අනුචලනය කරන්න |
| `Middle mouse button + drag` | නොගැළපෙන අයිකන හරහා ගමන් කරන්න |
| `Alt + F4` | කවුළු පෙරදසුනක් වසන්න |
| `Esc` | විවෘත මෙනුවක් හෝ පොප්අප් එකක් වසන්න |

## එය ක්‍රියාත්මක කරගන්න

### Microsoft Store

[Microsoft Store එකෙන් OpenTaskbar ස්ථාපනය කරන්න](https://apps.microsoft.com/detail/9p9f67j3q5h8).

### GitHub Releases

1. [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) වෙත ගොස් MSI ස්ථාපකය බාගන්න: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (බොහෝ පරිගණක) හෝ [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (32-bit Windows).
2. එය දෙවරක් ක්ලික් කර **ඉලක්ක ෆෝල්ඩරය** පිටුවේ ඔබ කැමති ඕනෑම ෆෝල්ඩරයක් තෝරන්න. එය ඔබේ පරිශීලකයාට පමණක් ස්ථාපනය කරයි, Start මෙනු කෙටිමඟක් එකතු කරයි, සහ සැකසීම් → යෙදුම් වෙතින් ඉවත් කළ හැක. පරිපාලක අවසර හෝ අමතර මෘදුකාංග අවශ්‍ය නොවේ.

ස්ථාපනය නොකිරීමට කැමතිද? ඒ වෙනුවට [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (හෝ x86 අනුවාදය) බාගෙන දෙවරක් ක්ලික් කරන්න — ඔබ එය තබන ඕනෑම තැනකින් එය ක්‍රියා කරයි. පොර්ටබල් අනුවාදය නව අනුවාද තමන්ම පරීක්ෂා කරයි. නිකුතුවල පොර්ටබල් ZIP එකක්, Store සඳහා සූදානම් MSIX පැකේජයක් සහ සත්‍යාපනය සඳහා `checksums.txt` (SHA-256) ද ඇතුළත් වේ.

ඔබට Windows 10 (අනුවාදය 2004 හෝ ඊට නවතර) හෝ Windows 11 අවශ්‍යයි. භාෂා පරිවර්තන, නිශ්ශබ්ද ස්ථාපනය සහ පැකේජ කළමනාකරු සටහන් සඳහා [ස්ථාපනය කිරීම](docs/guides/installing.md) බලන්න, සහ සෑම නිල නාලිකාවක්ම (Microsoft Store, GitHub Releases, WinGet මූලාශ්‍ර) සහ තෙවන පාර්ශ්ව නාමාවලිවල තත්ත්වය සඳහා [බෙදාහැරීම](docs/guides/distribution.md) බලන්න.

භාෂාව හෝ පෙනුම වෙනස් කිරීමට, **සැකසීම් → පෙනුම** විවෘත කරන්න. සම්ප්‍රදායික චීන (තායිවානය) ඇතුළුව භාෂා 25ක් ඇත; [භාෂා](docs/guides/localization.md) බලන්න.

පරිපාලක ලෙස ක්‍රියාත්මක වන කවුළු ප්‍රතිස්ථාපනය කිරීමේ ගැටලුවක් ඇත්නම්, MSI සහ පොර්ටබල් අනුවාද විකල්ප පිවිසුම් විමසුමක් ලබා දෙයි. **සැකසීම් → මනාප** තුළ, **Windows සමඟ අරඹන්න** සක්‍රීය කරන්න, පසුව **පිවිසීමේදී පරිපාලක වරප්‍රසාද ඉල්ලන්න** සක්‍රීය කරන්න. Windows සෑම පිවිසුමකදීම අනුමැතිය ඉල්ලයි. සම්මත අවසර සමඟ ආරම්භ කිරීමට ප්‍රතික්ෂේප කරන්න. අවශ්‍ය නොවේ නම් මෙය ක්‍රියා විරහිතව තබන්න, මන්ද උසස් කළ Dock එකකින් දියත් කරන යෙදුම් එහි වරප්‍රසාද උරුම විය හැක. අතින් දියත් කිරීම් නොවෙනස්ව පවතී.

## පෞද්ගලිකත්වය සහ බලපත්‍රය

OpenTaskbar ඔබ ගැන කිසිවක් එකතු නොකරයි. පොර්ටබල් අනුවාදය පෙරනිමියෙන් යාවත්කාලීන පරීක්ෂා කරයි; පරීක්ෂාව අවශ්‍ය නැති නම් සැකසීම් තුළ එය ක්‍රියා විරහිත කරන්න. එසේ නොවේ නම්, කාලගුණය වැනි එය අවශ්‍ය වන විශේෂාංගයක් ඔබ සක්‍රීය කරන විට පමණක් එය අන්තර්ජාලයට සම්බන්ධ වන අතර, ඔබේ අක්තපත්‍ර ඔබේ පරිගණකයේම රැඳේ. [PRIVACY.md](PRIVACY.md) බලන්න. එය MIT බලපත්‍රය යටතේ නොමිලේ — [LICENSE](LICENSE) බලන්න.

<details>
<summary><strong>තාක්ෂණික විස්තර (සංවර්ධකයන් සඳහා)</strong></summary>

අනුවාදය **v0.3.8-stable** (ස්ථාවර නාලිකාව; සංවර්ධන නිකුතු `vX.Y.Z-<8-character Git HEAD SHA>` භාවිත කරයි). ගබඩා මූලය Cargo වර්ක්ස්පේස් එකකි; පහත සියලුම විධාන එතැනින් ධාවනය කරන්න.

### එය ගොඩනඟා පරීක්ෂා කරන්න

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

ගොඩනැගීමට Rust 1.100+ (edition 2024, Windows හි MSVC) සහ ස්ථාපක සඳහා WiX 5.0.2 / Windows SDK අවශ්‍යයි. ජනනය කළ ගොඩනැගීම් සහ පැකේජ ගොනු `artifacts/` යටතේ තබා ඇත: Cargo අතරමැදි `artifacts/cargo/`, පොර්ටබල් සහ අනුවාදිත නිකුත් කිරීමේ ගොනු `artifacts/release/`, MSI පැකේජ `artifacts/msi-rust/`, සහ MSIX කටයුතු සහ පැකේජ `artifacts/msix-rust/`.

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

සංවර්ධන නිකුතු ස්වයංක්‍රීයව `vX.Y.Z-<8-character Git HEAD SHA>` භාවිත කරයි (උදාහරණයක් ලෙස `v0.3.5-0123abcd`); ස්ථාවර නිකුතු `vX.Y.Z-stable` රඳවා ගනී. වර්ක්ස්පේස් `X.Y.Z-dev` හෝ `X.Y.Z-stable` භාවිත කරයි; පැරණි `dev.N` ටැග් ගැළපුම සඳහා තවදුරටත් පිළිගැනේ. Release වැඩපළ හිස් ටැග් ආදානයක් පිළිගනී. පැහැදිලි ටැග් සංඛ්‍යාත්මක වර්ක්ස්පේස් අනුවාදය, නාලිකාව, MSIX අනන්‍යතාවය සහ කමිට් ටැග් සඳහා Git HEAD සමඟ ගැළපිය යුතුය. මූලාශ්‍ර අනුවාදයක් ස්වයංක්‍රීයව වැඩි නොකෙරේ. යවන ලද යෙදුම නිකුත් කිරීමේ ටැග් එක කාවැද්දූ අතර, එකම මූලිකයේ සංවර්ධන යාවත්කාලීන SHA අනුපිළිවෙලින් නොව GitHub ප්‍රකාශන වේලාවෙන් සංසන්දනය කරයි. බාහිර පැකේජ මෙවලම් සඳහා Windows මාර්ග සාමාන්‍යකරණය කෙරේ; UPX සාපේක්ෂ ස්ටේජින් ගොනු නාමයක් මත ක්‍රියා කරන අතර උසස් කිරීමට පෙර ඇසුරුම් කළ ක්‍රියාත්මක ගොනුව තහවුරු කරයි. දේශීය නිකුත් කිරීමේ CLI ඉක්මනින් අසාර්ථක වන අතර ප්‍රතිදාන artifacts/ යටතේ ලියයි. ආකිටෙක්චර දෙකම සියල්ල විසින් ගොඩනගනු ලැබේ. MSI එක් එක් ආකිටෙක්චරය සඳහා භාෂා පරිවර්තන 24ක් (en-US ඇතුළුව මුළු භාෂා 25ක්) ඇතුළත් කරයි; MSIX Microsoft Store ඉදිරිපත් කිරීම සඳහා අත්සන් නොකළ ලෙස පවතී. පොර්ටබල් EXE සහ MSI ස්ථාපක අත්සන් නොකළ ඒවාය. මැනිෆෙස්ට් ජනකය සත්‍යාපිත නිකුතු චෙක්සම්ස් වලින් පැකේජ-කළමනාකරු හැෂ් ලබා ගනී; නිකුතු මැනිෆෙස්ට් සහ WinGet/Scoop විස්තරකරුවන් නිකුත් කිරීමේ සම්පත් ලෙස පළ නොකර දින 90ක CI තාක්ෂණික කෞතුක වස්තුවක තබා ඇත (`checksums.txt` සහ ටැග් එකෙන් විස්තරකරුවන් නැවත ජනනය කළ හැක). ප්‍රකාශනය තවමත් හිමිකරුවෙකු විසින් අනුමත කළ GitHub Actions ක්‍රියාවකි; CLI නිකුතු පළ නොකරයි. Git PATH, Git for Windows රෙජිස්ට්‍රිය, සම්මත ස්ථාපන නාමාවලි සහ පොදු පොර්ටබල්/පැකේජ-කළමනාකරු ස්ථාන (GitHub Desktop ඇතුළුව) වලින් ස්වයංක්‍රීයව සොයා ගැනේ. අසාමාන්‍ය ස්ථාපනයක් සඳහා, `OPENTASKBAR_GIT` ධාවන ගොනුවේ නිරපේක්ෂ මාර්ගයට සකසන්න. `cargo xtask release doctor` විසඳන ලද ධාවන ගොනුව සහ අනුවාදය වාර්තා කරයි. පිරිසිදු Git පිටපතක් අවශ්‍යයි: නිකුතු මැනිෆෙස්ට් මූලාශ්‍ර කමිට්, ටැග් සහ එක් එක් ප්‍රතිදානයේ SHA-256 වාර්තා කරයි. පැකේජ කිරීම සෑම ප්‍රතිදානයක්ම සත්‍යාපනය කර සත්‍යාපිත ස්ටේජින් නාමාවලියක් උසස් කරයි; අසාර්ථක වූ විට පෙර ටැග් කළ නිකුතු කාණ්ඩය රඳවා ගැනේ. සමගාමී නිකුතු විධාන ධාවනය නොකරන්න. බාධා වූ ධාවනයක් artifacts/release.backup හෝ artifacts/release.lock ඉතිරි කළේ නම්, උපස්ථය ප්‍රතිසාධනය කිරීමට හෝ කල් ඉකුත් වූ ලොක් එක ඉවත් කිරීමට පෙර නිකුතු ක්‍රියාවලියක් ක්‍රියාත්මක නොවන බව තහවුරු කරන්න. Actions → Manual Packaging → full_release හරහා සමාලෝචනය වන ශාඛාවේ, පළ නොකර සම්පූර්ණ නල මාර්ගය පරීක්ෂා කරන්න. WinGet සත්‍යාපනය ස්ථාපිත winget සේවාදායකය භාවිත කරයි; CI හි නොමැති නම්, දේශීයව validate-manifests ධාවනය කරන්න. පැරණි PowerShell පැකේජකරණ ස්ක්‍රිප්ට් ඉවත් කර ඇත.

පරීක්ෂණ නිශ්චිත සැකසීම්/i18n/ෂෙල්-ප්‍රතිසාධන තර්කය ආවරණය කරයි; සැබෑ Windows හැසිරීම සඳහා [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md) හි අතින් කළ යුතු පරීක්ෂණ අවශ්‍යයි. සැලසුම් සටහන්: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### වැඩ ක්ෂේත්‍රය

පහළ Dock එකක් එය ඇති සෑම මොනිටරයකම එහි දෘශ්‍ය තීරුව සහ පහළ පරතරය පමණක් වෙන් කරයි. එම කාර්ය තීරුව හුදෙක් සඟවා ඇති විට, Windows ස්වදේශීය කාර්ය තීරුවේ උසට වඩා අඩුවෙන් වෙන් නොකරන බැවින්, Dock එක ක්‍රියාත්මක වන අතරතුර OpenTaskbar සැඟවුණු කාර්ය තීරුව ස්වයංක්‍රීයව සැඟවීමට ද මාරු කරයි, Dock එකම දෘශ්‍යව පවතින විටද ඇතුළුව. මුල් තත්ත්වය මුලින්ම ප්‍රතිසාධන ජර්නලයේ සටහන් කරනු ලබන අතර, watchdog හෝ `--restore` මගින් ප්‍රතිස්ථාපනය කෙරේ.

### විධාන රේඛාව

| තර්කය | බලපෑම |
| :--- | :--- |
| *(කිසිවක් නැත)* | තනි-අවස්ථා ලොක් එක ලබා ගන්න, පොරොත්තුවෙන් ඇති ජර්නලයක් අලුත්වැඩියා කරන්න, සැකසීම් පූරණය කරන්න, Dock එක ධාවනය කරන්න |
| `--settings` | සැකසීම් කවුළුව පමණක් විවෘත කරන්න; එය වැසුණු විට ඉවත් වන්න |
| `--restore` | කාර්ය තීරු/ෆ්ලයිඅවුට් ප්‍රතිසාධන ජර්නලය නැවත ක්‍රියාත්මක කර ඉවත් වන්න |
| `--extract-icons` | stdin/stdout හරහා මෙහෙයවන අයිකන උපුටා ගැනීමේ කම්කරු |
| `--software-render` | මෙම දියත් කිරීම සඳහා මෘදුකාංග රෙන්ඩරින් බල කරන්න |
| `--uninstall-cleanup` | ඉවත් කිරීමේදී යෙදුම් ආරම්භක/දත්ත අවශේෂ ඉවත් කරන්න |
| `--read-jumplist` | යෙදුමක Jump List කියවීමට යවන සහායක කම්කරු |
| `--update*` / `action=update*` | යෙදුම තුළ ඇති යාවත්කාලීනකරු විසින් හසුරුවන යාවත්කාලීන-දැනුම්දීම් සක්‍රීය කිරීමේ තර්ක |

ගොනු කළමනාකරු හෝ පැනල් දියත් කිරීමේ මාදිලි නොමැත.

### දත්ත ගබඩා වන්නේ කොහේද

සියල්ල `%LOCALAPPDATA%\OpenTaskbar\` තුළ පවතී:

| මාර්ගය | අන්තර්ගතය |
| :--- | :--- |
| `settings.json` | මනාප, Dock ජ්‍යාමිතිය, අමුණා ඇති දේ, විජට් හැඳුනුම්, පැතිකඩ |
| `widget-data.json` | ඉක්මන් සටහන්, ප්‍රතිසාධනය කළ හැකි සටහන් කෙටුම්පත්, Todo කාර්යයන් සහ File Drop මාර්ග යොමු |
| `log.txt` | රෝග විනිශ්චය; `log.old.txt` වෙත පරිභ්‍රමණය වේ |
| `Themes\` | ස්ථාපිත තේමා පැකේජ |
| `secrets\` | DPAPI-ආරක්ෂිත සැපයුම්කරු අක්තපත්‍ර |
| `rust-cache\icon-cache\` | උපුටා ගත් අයිකන |
| `taskbar-state.txt`, `flyout-positions.txt` | ප්‍රතිසාධන ජර්නල |
| `OpenTaskbarWatchdog.exe` | ක්‍රෑෂ් ප්‍රතිසාධනය සඳහා යෙදුම් EXE එකෙන් උපුටා ගත් ධාවන-කාල watchdog |

නොදන්නා සැකසීම් යතුරු සුරකින විට රඳවා ගැනේ, පෙරනිමි ප්‍රතිස්ථාපනය කිරීමට පෙර වලංගු නොවන JSON උපස්ථ කෙරේ, සහ කිසිදු රහසක් ලොගයට හෝ `.otbackup` ලේඛනාගාරවලට ලියන්නේ නැත. පැරණි වෙන් ෆෝල්ඩර පිරිසැලසුම ඉවත් කර ඇත; එයින් සංක්‍රමණය වීමට සම්පූර්ණ උපස්ථයක් ආනයනය කරන්න.

### විජට් නාමාවලිය

බිල්ට්-ඉන් නාමාවලිය `crates/opentaskbar-widgets-ui/src/registry.rs` වෙතින් ජනනය කෙරෙන අතර ගොඩනඟා ඇති නාමාවලි විජට් 62ක් අඩංගු වේ (Dock-පමණක් සහායක Folder Stacks සහ App Groups, සහ Show Desktop ෂෙල් ක්‍රියාව ඇතුළුව මුළු 65ක්). අභිරුචි විජට් වෙනම දේශීය ක්‍රියාවලි ලෙස ක්‍රියා කර නාමාවලියට ගතිකව එකතු වේ.

### කේත පිරිසැලසුම

| Crate | වගකීම |
| :--- | :--- |
| `opentaskbar-core` | සැකසීම් ස්කීමාව, i18n (OTL4 නාමාවලි 25), මාර්ග, ලොග්කිරීම, නිශ්චිත තර්කය |
| `opentaskbar-design` | සැලසුම් ටෝකන, වර්ණ පුවරු, තේමා පැකේජ, අකුරු, අයිකන, Clear Crystal වීදුරු |
| `opentaskbar-shell` | කාර්ය තීරු ජර්නලය, AppBar වෙන් කිරීම, ෆ්ලයිඅවුට් නැවත ස්ථානගත කිරීම, watchdog |
| `opentaskbar-platform` | Win32/WinRT වේදිකා සහායක, අයිකන, මොනිටර, යාවත්කාලීනකරු, තැටිය, රැහැන් රහිත බැටරිය |
| `opentaskbar-ui` | හවුල් ස්වදේශීය UI රෙන්ඩරින්, මෙනු, විමසුම්, ෆ්ලයිඅවුට්, චලනය |
| `opentaskbar-widgets` | විජට් ටෙලිමෙට්‍රි සැපයුම්කරු, මාධ්‍ය/ශ්‍රව්‍ය/AI/ජාල/සංවර්ධක ඒකාබද්ධතා |
| `opentaskbar-widgets-ui` | විජට් ලේඛනය, ධාවන කාලය, අභිරුචි විජට් සයිඩ්කාර් සත්කාරකය, ෆ්ලයිඅවුට් UI |
| `opentaskbar-settings` | GPUI සැකසීම් UI, තේමා ස්ටුඩියෝ, සමූහ සංස්කාරකය, උපස්ථ/ප්‍රතිසාධනය |
| `opentaskbar-app` | DirectComposition Dock, Dynamic Island, Alt+Tab, ධාවන ගොනු පිවිසුම් ස්ථානය |
| `tools/xtask` | ගොඩනැගීම, භාෂා/මූලාශ්‍ර/අනුවාද ද්වාර, සහ දේශීය නිකුතු පැකේජකරණ CLI |

බන්ඩල් කළ සම්පත් `resources/fonts/`, `resources/assets/` සහ `resources/themes/` තුළ පවතී; මූලයේ `packaging/msix/` සහ `tools/watchdog/` ද ඇත. පරිශීලක මාර්ගෝපදේශ `docs/guides/` තුළත්, ඉංජිනේරු සටහන් `docs/development/` තුළත් ඇත. CI `.github/workflows/` තුළ පවතී: `ci.yml` (fmt, clippy, පරීක්ෂණ, ඩීබග් ගොඩනැගීම, x86 පරීක්ෂාව, MSRV, යැපුම් ප්‍රතිපත්තිය, මූලාශ්‍ර සහ භාෂා ද්වාර) සහ `release.yml` (SLSA සහතික කිරීම සහ විකල්ප VirusTotal ස්කෑනය සමඟ පැකේජකරණය).

### විශේෂාංග ධජ

ධජ `DockSettings.extra` වෙතින් කියවනු ලැබේ; පෙරනිමි අගයන් කේතයට ගැළපේ.

| ධජය | පෙරනිමිය | බලපෑම |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | රෙජිස්ට්‍රි සොයාගැනීම සහ තැටි තීරුව ස්වදේශීය තැටියට හානි නොකර තබයි |
| `native_flyout_reposition` | `true` | ජනනය-අවලංගු කළ Start/Search/Control Center ස්ථානගත කිරීම; `false` ජර්නලය-පමණක් පැරණි ස්ථානගත කිරීම භාවිත කරයි |
| `enable_vertical_dock` | `true` | වම/දකුණු දාර සක්‍රීය; `false` පහළ බල කරයි |

තේමා සංස්කාරකය, වෙළඳ සැපයුම්කරු බැටරි කියවීම සහ AI පිවිසුම් ප්‍රවාහ සැමවිටම ලබා ගත හැක;
ඒවා සැකසීම් ධජ මගින් ද්වාර නොකෙරේ.

</details>
