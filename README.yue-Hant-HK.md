# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Windows 用嘅 Dock，就好似 macOS 嗰個咁。" width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="桌面上面嘅 OpenTaskbar" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="浮動 Dock" width="100%" />

</div>

OpenTaskbar 用一排浮動嘅應用程式圖示代替 Windows 工作列。將滑鼠移去圖示上面，佢就會變大；撳一下就會開啟應用程式。佢支援 Windows 10 同 11。你可以喺 [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8) 下載，或者用 MSI 安裝程式裝去你想要嘅任何資料夾，又或者直接執行免安裝 EXE — 兩個方法都唔需要管理員權限。

## 你可以用佢做啲咩

- **睇吓開咗啲咩。** 將滑鼠移去應用程式圖示上面，就會見到佢開咗嘅視窗。撳一下視窗就可以切換過去，或者撳預覽上面嘅 × 閂咗佢。
- **將常用應用程式放喺手邊。** 將應用程式拖去 Dock 上面就可以釘選。你可以移動圖示、將相關嘅應用程式放埋一組，或者建立資料夾堆疊。將圖示拖出 Dock 就可以取消釘選。
- **用到 Windows 嘅控制項。** 開始、搜尋、工作檢視同資源回收筒都有自己嘅按鈕。可以俾開始、搜尋同工作檢視圖示各自嘅顏色，或者留返佢哋跟隨你嘅主題。資源回收筒同你嘅應用程式圖示一樣大，放大同動畫效果都一樣。右鍵撳應用程式，就可以睇佢嘅 Windows 跳躍清單（釘選咗嘅工作同最近嘅檔案）。
- **想收埋就收埋。** 你可以揀永遠顯示、有視窗遮住佢嗰陣收埋，或者收埋到等你將滑鼠移去邊緣先彈出嚟。全螢幕打機同睇片嗰陣，佢都會自動讓開。
- **整到似你自己嘅風格。** 可以將佢移去螢幕底部、左邊或者右邊；改佢嘅大小、圓角同透明效果；揀十二款顏色主題其中一款，或者加你自己嘅。可以將 Dock 整到好細或者好大，個別調整圖示大小，再將佢哋拉埋啲 — 睇[自訂你嘅 Dock](#自訂你嘅-dock)。你仲可以換應用程式圖示 — 睇[主題](docs/guides/themes.md)。
- **幫圖示加動畫。** 調整圖示放大嘅程度，仲可以揀你指向、開啟、還原或者閂應用程式嗰陣，或者應用程式需要你注意嗰陣會發生咩事。
- **一眼睇到有用嘅嘢。** 目錄入面有 62 個內建小工具（連 Dock 專用輔助嘅資料夾堆疊同應用程式群組，以及顯示桌面 shell 動作，總共 65 個），包括時鐘同日曆、天氣、今日進度、計時器、倒數、系統統計、網速、電池、藍牙電池、儲存空間、九個 AI 額度供應商、媒體、音訊、快速設定、鍵盤配置、專注、螢幕使用時間、電源模式同截圖。你仲可以[加入自訂小工具](docs/guides/custom-widgets.md)，佢哋會動態載入。開啟**精簡 AI 用量**，每個 AI 額度就會縮到只剩標誌同 5 小時上限剩返幾多；指向其中一個就會展開。**精簡媒體**對媒體小工具都一樣：會縮到只剩專輯封面同一道跟住音樂郁嘅聲波，打開就見到標題、歌手同剩餘時間。
- **用盡成個螢幕。** 當 Dock 放喺底部，最大化嘅視窗會啱啱好停喺佢頂部，即使 Dock 比 Windows 工作列矮都一樣，而且你調整 Dock 大小嗰陣，視窗都會跟住變。
- **每個螢幕都用。** 你可以喺每個螢幕都放一個 Dock，或者用螢幕頂部嘅選用長條。
- **觸控同手寫筆都用得。** 喺 Dock、動態島同浮出面板上面，撳一下就開，長按出右鍵選單，拖曳可以重新排序，兩隻手指可以平移，一掃就可以捲動。手寫筆當精準嘅觸控點用，連懸浮都支援。設定視窗就保留傳統「觸控當滑鼠」嘅行為。
- **永遠唔會失去工作列。** 如果 OpenTaskbar 閂咗或者當機，正常嘅 Windows 工作列會自動返嚟。你亦可以隨時用 `OpenTaskbar.exe --restore` 還原佢。

<div align="center">

| Dock 設定 | 主題 |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Dock 設定" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="主題畫廊" width="460" /> |

</div>

## 自訂你嘅 Dock

Dock 執行緊嘅時候，改動會即時生效。

| 設定 | 位置 | 可以揀啲咩 |
| :--- | :--- | :--- |
| **Dock 大小** | 設定 → Dock | 超細、細、精簡、中、大或者超大 |
| **工作列縮放** | 設定 → Dock | 所選大小嘅 50% 到 150%，以 1% 為一級。比標準 Dock 更薄嘅時候，小工具、間距同指示器都會跟住縮細 |
| **圖示大小** | 設定 → Dock | 70% 到 120%，唔會改變 Dock 本身嘅大小 |
| **圖示間距** | 設定 → Dock | 最細可以去到 -16 px，令圖示貼近啲但唔會掂到 |
| **精簡 AI 用量** | 設定 → Dock | 將 AI 額度小工具收埋，直到你指向佢哋為止。預設關閉 |
| **精簡媒體** | 設定 → Dock | 將媒體小工具縮到只剩專輯封面同一道跟住音樂郁嘅聲波。指向佢就可以睇到標題、歌手、剩餘時間同播放按鈕。預設關閉 |
| **開始、搜尋同工作檢視顏色** | 設定 → Dock，喺**開始按鈕同滑鼠**下面 | 任何顏色。撳 **×** 或者 **重設** 就會返去 **自動**，跟隨你嘅主題 |
| **懸停放大** | 設定 → 動畫 | 放大後嘅大小（最多 200%）、影響附近圖示嘅範圍、速度同升起效果 |
| **撳落去嘅按壓效果** | 設定 → 動畫 | 圖示會按入去幾多，或者完全唔按 |
| **滑鼠懸停、啟動、視窗還原同提示效果** | 設定 → 動畫 | 無、跳、彈、脈動、搖擺、旋轉、果凍、震動或者閃爍，每款都可以調強度、時長同重複次數。滑鼠懸停效果仲可以喺你懸停期間重複播放 |
| **新開同閂埋圖示效果** | 設定 → 動畫 | 新圖示可以邊變大邊升起、淡入、彈出或者旋轉；閂緊嘅圖示可以邊縮細邊淡出、淡出、掉落或者旋轉。兩樣都可以關閉 |
| **精靈視窗轉場** | 設定 → 動畫 | 從 Dock 最小化時嘅選用視窗動畫。最近精靈最小化咗嘅視窗都可以動畫還原。冇可用畫面嘅時候，Windows 會照常處理 |

設定視窗本身就走平實、中性嘅風格：細圓角、灰色嘅焦點同選取顏色，主題會連埋顏色樣本一齊列出。

## 滑鼠快捷操作

| 咁樣做 | 會點 |
| :--- | :--- |
| 喺 Dock 上面 `Shift + mouse wheel` | 左右捲動圖示 |
| 喺 Dock 上面 `Ctrl + mouse wheel` | 左右捲動，更精細 |
| `Middle mouse button + drag` | 喺放唔晒嘅圖示之間移動 |
| `Alt + F4` | 閂咗視窗預覽 |
| `Esc` | 閂咗開住嘅選單或者彈出視窗 |

## 安裝同執行

### Microsoft Store

[喺 Microsoft Store 安裝 OpenTaskbar](https://apps.microsoft.com/detail/9p9f67j3q5h8)。

### GitHub Releases

1. 去 [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) 下載 MSI 安裝程式：[`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi)（大部分電腦）或者 [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi)（32 位元 Windows）。
2. 雙擊佢，喺**目標資料夾**頁面揀你想要嘅任何資料夾。佢只會為你嘅使用者安裝，加一個開始選單捷徑，之後可以喺設定 → 應用程式移除。唔需要管理員權限，亦唔需要額外軟件。

唔想裝任何嘢？咁就下載 [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe)（或者 x86 版本），雙擊佢就得 — 放喺邊度都可以執行。免安裝版會自己檢查有冇新版本。每個版本仲包括免安裝 ZIP、可以直接上架 Store 嘅 MSIX 套件，同埋用嚟驗證嘅 `checksums.txt`（SHA-256）。

你需要 Windows 10（2004 版或者更新）或者 Windows 11。語言轉換、靜默部署同套件管理員相關嘅注意事項，睇[安裝](docs/guides/installing.md)；所有官方渠道（Microsoft Store、GitHub Releases、WinGet 來源）同第三方目錄嘅狀態，就睇[發佈渠道](docs/guides/distribution.md)。

想改語言或者外觀，就開**設定 → 外觀**。總共有 25 種語言，包括繁體中文（台灣）；睇[語言](docs/guides/localization.md)。

如果你還原以管理員身分執行嘅視窗嗰陣有問題，MSI 同免安裝版都提供一個選用嘅登入提示。喺**設定 → 偏好設定**入面，開啟**跟 Windows 一齊啟動**，再開啟**登入時要求管理員權限**。每次登入 Windows 都會問你批准。拒絕嘅話就會以標準權限啟動。除非有需要，否則唔好開，因為由提權 Dock 啟動嘅應用程式可能會繼承佢嘅權限。手動啟動就唔受影響。

## 私隱同授權

OpenTaskbar 唔會收集你任何資料。免安裝版預設會檢查更新；唔想檢查嘅話可以喺設定度關咗佢。除此之外，佢只會喺你開啟需要上網嘅功能（例如天氣）嗰陣先連線，而你嘅憑證會留喺你部電腦。睇[PRIVACY.md](PRIVACY.md)。佢以 MIT 授權免費提供 — 睇[LICENSE](LICENSE)。

<details>
<summary><strong>技術細節（俾開發者睇）</strong></summary>

版本 **v0.3.6-stable**（穩定渠道；開發版本用 `vX.Y.Z-<8-character Git HEAD SHA>`）。倉庫根目錄係一個 Cargo 工作區；以下所有指令都要喺嗰度執行。

### 建置同檢查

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

建置需要 Rust 1.100+（edition 2024，Windows 上用 MSVC），安裝程式就需要 WiX 5.0.2 / Windows SDK。產生嘅建置同封裝檔案會放喺 `artifacts/` 下面：Cargo 中間檔案喺 `artifacts/cargo/`、免安裝同版本化發佈檔案喺 `artifacts/release/`、MSI 套件喺 `artifacts/msi-rust/`，MSIX 工作檔案同套件就喺 `artifacts/msix-rust/`。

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

開發版本會自動用 `vX.Y.Z-<8-character Git HEAD SHA>`（例如 `v0.3.5-0123abcd`）；穩定版本就保留 `vX.Y.Z-stable`。工作區用 `X.Y.Z-dev` 或者 `X.Y.Z-stable`；舊嘅 `dev.N` 標籤為咗相容性仍然接受。Release 工作流程接受空白標籤輸入。指定標籤必須配合數字化工作區版本、渠道、MSIX 身分，而提交標籤仲要配合 Git HEAD。任何來源版本都唔會自動加一。出貨嘅應用程式會嵌入發佈標籤，同一個基底嘅開發更新會按 GitHub 發佈時間比較，而唔係按 SHA 次序。Windows 路徑會為外部封裝工具正規化；UPX 喺相對嘅暫存檔名上運作，推廣之前會驗證封裝咗嘅執行檔。原生發佈 CLI 會快速失敗，並將輸出寫入 artifacts/ 下面。兩個架構都會全部建置。MSI 每個架構包含 24 個語言轉換（連 en-US 總共 25 種語言）；MSIX 就維持未簽署，用於 Microsoft Store 提交。免安裝 EXE 同 MSI 安裝程式都係未簽署。清單產生器會由驗證咗嘅發佈校驗和推導套件管理員雜湊；發佈清單同 WinGet/Scoop 描述檔會放喺 90 日嘅 CI 技術產物，而唔係當作發佈資產公開（描述檔可以喺 `checksums.txt` 同標籤重新產生）。發佈仍然係由擁有者授權嘅 GitHub Actions 操作；CLI 唔會發佈版本。Git 會自動喺 PATH、Git for Windows 登錄檔、標準安裝目錄同常見嘅免安裝/套件管理員位置（包括 GitHub Desktop）搵到。如果係特別嘅安裝方式，就將 `OPENTASKBAR_GIT` 設做執行檔嘅絕對路徑。`cargo xtask release doctor` 會報告解析到嘅執行檔同版本。需要乾淨嘅 Git 檢出：發佈清單會記錄來源提交、標籤同每個產物嘅 SHA-256。封裝會驗證每個產物，並推廣驗證過嘅暫存目錄；失敗嘅話會保留上一個已標籤嘅發佈組合。唔好同時執行多個發佈指令。如果中斷嘅執行留低 artifacts/release.backup 或者 artifacts/release.lock，請先確認冇發佈程序執行緊，先至還原備份或者移除過期鎖。可以喺審核中嘅分支用 Actions → Manual Packaging → full_release 測試完整流程而唔發佈。WinGet 驗證會用已安裝嘅 winget 用戶端；如果 CI 上面冇，就喺本機執行 validate-manifests。舊嘅 PowerShell 封裝腳本已經退役。

測試涵蓋確定性嘅設定/i18n/shell 還原邏輯；真正嘅 Windows 行為就要靠 [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md) 入面嘅手動檢查。設計筆記：[docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md)。

### 工作區域

底部 Dock 只會喺佢所在嘅每個螢幕保留佢可見嘅長條同底部間隙。當原生工作列只係隱藏嘅時候，Windows 唔會保留少過佢高度嘅空間，所以 OpenTaskbar 喺 Dock 執行期間會順便將隱藏咗嘅工作列轉做自動隱藏，即使 Dock 本身保持可見都一樣。原本嘅狀態會先記錄喺還原日誌，之後由看門狗或者 `--restore` 還原。

### 命令列

| 參數 | 作用 |
| :--- | :--- |
| *（無）* | 取得單一執行個體鎖、修復待處理嘅日誌、載入設定、執行 Dock |
| `--settings` | 只開啟設定視窗；閂咗就結束 |
| `--restore` | 重播工作列/浮出面板還原日誌然後結束 |
| `--extract-icons` | 透過 stdin/stdout 驅動嘅圖示擷取工作程序 |
| `--software-render` | 今次啟動強制使用軟體渲染 |
| `--uninstall-cleanup` | 解除安裝時清除應用程式開機啟動/資料殘留 |
| `--read-jumplist` | 用嚟讀取應用程式跳躍清單嘅輔助工作程序 |
| `--update*` / `action=update*` | 由應用程式內建更新器處理嘅更新提示啟動參數 |

冇檔案管理員或者面板啟動模式。

### 資料存放位置

所有嘢都放喺 `%LOCALAPPDATA%\OpenTaskbar\`：

| 路徑 | 內容 |
| :--- | :--- |
| `settings.json` | 偏好設定、Dock 幾何、釘選、小工具 ID、設定檔 |
| `widget-data.json` | 快速筆記、可還原嘅筆記草稿、待辦事項同檔案拖放路徑參照 |
| `log.txt` | 診斷記錄；會輪替去 `log.old.txt` |
| `Themes\` | 已安裝嘅主題套件 |
| `secrets\` | 受 DPAPI 保護嘅供應商憑證 |
| `rust-cache\icon-cache\` | 擷取咗嘅圖示 |
| `taskbar-state.txt`, `flyout-positions.txt` | 還原日誌 |
| `OpenTaskbarWatchdog.exe` | 為咗當機還原而由應用程式 EXE 擷取出嚟嘅執行期看門狗 |

未知嘅設定鍵儲存嗰陣會保留，無效嘅 JSON 會先備份再還原預設值，而且任何密鑰都唔會寫入日誌或者 `.otbackup` 封存檔。舊嘅分開資料夾配置已經退役；想由嗰度搬過嚟，就匯入完整備份。

### 小工具目錄

內建目錄係由 `crates/opentaskbar-widgets-ui/src/registry.rs` 產生，包含 62 個內建目錄小工具（連 Dock 專用輔助嘅資料夾堆疊同應用程式群組，以及顯示桌面 shell 動作，總共 65 個）。自訂小工具會以獨立本機程序執行，並動態加入目錄。

### 程式碼結構

| Crate | 職責 |
| :--- | :--- |
| `opentaskbar-core` | 設定架構、i18n（25 個 OTL4 目錄）、路徑、日誌、確定性邏輯 |
| `opentaskbar-design` | 設計 Token、色板、主題套件、字體排印、圖示、Clear Crystal 玻璃 |
| `opentaskbar-shell` | 工作列日誌、AppBar 保留區、浮出面板重新定位、看門狗 |
| `opentaskbar-platform` | Win32/WinRT 平台輔助、圖示、螢幕、更新器、系統匣、無線電池 |
| `opentaskbar-ui` | 共用原生 UI 渲染、選單、提示、浮出面板、動態效果 |
| `opentaskbar-widgets` | 小工具遙測供應商、媒體/音訊/AI/網絡/開發者整合 |
| `opentaskbar-widgets-ui` | 小工具登錄表、執行期、自訂小工具 Sidecar 主機、浮出面板 UI |
| `opentaskbar-settings` | GPUI 設定 UI、主題工作室、群組編輯器、備份/還原 |
| `opentaskbar-app` | DirectComposition Dock、動態島、Alt+Tab、執行檔入口 |
| `tools/xtask` | 建置、語言/來源/版本檢查關卡，同埋原生發佈封裝 CLI |

捆綁資源放喺 `resources/fonts/`、`resources/assets/` 同 `resources/themes/`；根目錄仲有 `packaging/msix/` 同 `tools/watchdog/`。使用者指南喺 `docs/guides/`，工程筆記喺 `docs/development/`。CI 喺 `.github/workflows/`：`ci.yml`（fmt、clippy、測試、除錯建置、x86 檢查、MSRV、依賴政策、來源同語言關卡）同 `release.yml`（帶 SLSA 證明的封裝，同埋選用嘅 VirusTotal 掃描）。

### 功能旗標

旗標會由 `DockSettings.extra` 讀取；預設值同程式碼一致。

| 旗標 | 預設 | 作用 |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | 登錄檔探索同系統匣長條唔會郁原生系統匣 |
| `native_flyout_reposition` | `true` | 以世代取消嘅開始/搜尋/控制中心定位；`false` 就只用日誌嘅舊版定位 |
| `enable_vertical_dock` | `true` | 啟用左/右邊緣；`false` 強制用底部 |

主題編輯器、廠商電池讀數同 AI 登入流程一直都可用；
佢哋唔受設定旗標限制。

</details>
