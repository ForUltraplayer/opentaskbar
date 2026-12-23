# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — 適用於 Windows、外觀類似 macOS Dock 的應用程式 Dock。" width="100%" />
</picture>

[![平台](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![執行環境](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![架構](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![授權條款](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![測試](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="桌面上的 OpenTaskbar" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="浮動 Dock" width="100%" />

</div>

OpenTaskbar 會以一列浮動的應用程式圖示取代 Windows 工作列。將滑鼠游標停留在圖示上時，圖示會放大；按一下圖示即可開啟應用程式。支援 Windows 10 和 Windows 11，也可從 Microsoft Store 取得。你可以使用 MSI 安裝程式，將程式安裝到任意資料夾；也可以直接執行免安裝的 EXE。兩種方式都不需要系統管理員權限。

## OpenTaskbar 可以做什麼

- **檢視已開啟的視窗。** 將滑鼠游標停留在應用程式圖示上，即可檢視它開啟的視窗。按一下視窗即可切換，也可以按預覽上的 × 關閉視窗。
- **讓常用應用程式隨手可用。** 將應用程式拖曳到 Dock 上即可釘選。你可以重新排列圖示、將相關應用程式編成群組，或建立資料夾堆疊。將圖示拖離 Dock 即可取消釘選。
- **快速使用 Windows 功能。** 「開始」、搜尋、工作檢視和資源回收筒都有專屬按鈕。「開始」、搜尋和工作檢視圖示可使用自訂顏色，也可配合主題自動調整。資源回收筒的大小與應用程式圖示相同，也會像其他圖示一樣放大並播放動畫。在應用程式上按一下滑鼠右鍵，可檢視 Windows 跳躍清單（釘選工作和最近使用的檔案）。
- **需要時隱藏 Dock。** 可設定為永遠顯示、被視窗遮住時隱藏，或直到滑鼠移到螢幕邊緣才顯示。進入全螢幕遊戲或播放影片時，Dock 也會自動避開。
- **打造自己的外觀。** 將 Dock 移至螢幕底部、左側或右側，調整大小、圓角和透明效果；可選擇十二種色彩主題，或建立自己的主題。你可以縮小或放大 Dock、個別調整圖示大小，並縮短圖示間距；詳見[自訂 Dock](#自訂-dock)。也可以更換應用程式圖示；詳見[主題](docs/guides/themes.md)。
- **為圖示加入動畫。** 調整圖示放大程度，並選擇滑鼠游標停留、應用程式啟動、視窗還原、應用程式關閉或應用程式需要注意時的動畫效果。
- **一眼檢視實用資訊。** 小工具目錄內建 62 種小工具（連同 Dock 專用的資料夾堆疊、應用程式群組和「顯示桌面」Shell 動作共 65 種），包括時鐘與日期、天氣、每日進度、碼錶、倒數計時、系統資訊、網路速度、電池、藍牙電池、儲存空間、九種 AI 用量服務、媒體、音訊、快速設定、鍵盤配置、專注模式和螢幕截圖。你也可以[新增自訂小工具](docs/guides/custom-widgets.md)，系統會動態載入。開啟 **精簡 AI 用量** 後，各 AI 用量小工具會縮成服務標誌和五小時額度剩餘量；將滑鼠游標停留在上方即可展開。**精簡媒體**會將媒體小工具縮成專輯封面和隨音樂律動的聲波；展開後可檢視曲名、藝人、剩餘時間和播放控制。
- **善用整個螢幕。** Dock 位於底部時，即使 Dock 比 Windows 工作列矮，最大化視窗也會延伸到 Dock 上緣；調整 Dock 大小時，視窗也會隨之調整。
- **支援多個顯示器。** 每部顯示器都能使用自己的 Dock，也可以選擇在螢幕頂端顯示額外工具列。
- **不必擔心工作列消失。** 如果 OpenTaskbar 關閉或發生錯誤，Windows 工作列會自動還原。你也可以隨時執行 <code>OpenTaskbar.exe --restore</code> 還原工作列。

<div align="center">

| Dock 設定 | 主題 |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Dock 設定" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="主題圖庫" width="460" /> |

</div>

## 自訂 Dock

Dock 執行期間，所有變更都會立即套用。

| 設定 | 位置 | 可選項目 |
| :--- | :--- | :--- |
| **Dock 大小** | 設定 → Dock | 特小、小、精簡、中、大或特大 |
| **Dock 縮放比例** | 設定 → Dock | 所選大小的 50% 至 150%，每次調整 1%。Dock 矮於標準高度時，小工具、間距和指示器也會一起縮小 |
| **圖示大小** | 設定 → Dock | 70% 至 120%，不會改變 Dock 大小 |
| **圖示間距** | 設定 → Dock | 最小可至 -16 px，縮短圖示間距但不會讓圖示互相碰觸 |
| **精簡 AI 用量** | 設定 → Dock | 將 AI 用量小工具收合，滑鼠游標停留時展開。預設為關閉 |
| **精簡媒體** | 設定 → Dock | 將媒體小工具收合為專輯封面和隨音樂律動的聲波。滑鼠游標停留時可檢視曲名、藝人、剩餘時間和播放按鈕。預設為關閉 |
| **「開始」、搜尋和工作檢視的顏色** | 設定 → Dock → **開始按鈕與滑鼠** | 可選擇任意顏色。按 **×** 或 **重設** 可恢復為 **自動**，依照主題調整 |
| **滑鼠停留放大** | 設定 → 動畫 | 放大尺寸（最高 200%）、周圍圖示的展開幅度、速度和抬升效果 |
| **按下圖示時的效果** | 設定 → 動畫 | 圖示按下的幅度，也可設定為不產生效果 |
| **滑鼠停留、啟動、視窗還原和注意提示動畫** | 設定 → 動畫 | 無、跳動、彈跳、脈動、搖擺、旋轉、果凍、震動或閃爍；每種效果都可調整強度、時間和重複次數。滑鼠停留效果也能在停留期間重複播放 |
| **新增和關閉圖示的動畫** | 設定 → 動畫 | 新圖示可放大並升起、淡入、彈出或旋轉；關閉時可縮小並淡出、淡出、落下或旋轉。兩種動畫都可停用 |
| **精靈視窗轉場** | 設定 → 動畫 | 可選擇 Dock 最小化視窗時播放動畫。最近播放過精靈最小化動畫的視窗，也可使用動畫還原。沒有可用視窗框架時，仍由 Windows 正常處理 |

「設定」視窗採用簡潔、中性的外觀：小圓角、灰色焦點和選取顏色，並以色彩範例呈現主題。

## 滑鼠快速操作

| 操作 | 效果 |
| :--- | :--- |
| 在 Dock 上按住 <code>Shift</code> 並捲動滑鼠滾輪 | 水平捲動圖示 |
| 在 Dock 上按住 <code>Ctrl</code> 並捲動滑鼠滾輪 | 更精確地水平捲動 |
| 按住滑鼠中鍵並拖曳 | 瀏覽目前未顯示的圖示 |
| <code>Alt + F4</code> | 關閉視窗預覽 |
| <code>Esc</code> | 關閉開啟的選單或快顯面板 |

## 開始使用

### Microsoft Store

[從 Microsoft Store 安裝 OpenTaskbar](https://apps.microsoft.com/detail/9p9f67j3q5h8)。

### GitHub Releases

1. 前往 [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) 並下載 MSI 安裝程式：[<code>OpenTaskbar-x64.msi</code>](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi)（大多數電腦適用）或 [<code>OpenTaskbar-x86.msi</code>](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi)（32 位元 Windows）。
2. 按兩下安裝程式，並在 **Destination Folder** 頁面選擇任意資料夾。安裝只會套用至目前使用者、建立開始功能表捷徑，並可從「設定 → 應用程式」移除。無需系統管理員權限或額外軟體。

不想安裝？下載 [<code>OpenTaskbar-x64.exe</code>](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe)（或 x86 版本）後按兩下即可，程式會從所在位置直接執行。免安裝版會自行檢查更新。每個版本也提供可攜 ZIP、可供商店使用的 MSIX 套件，以及用於驗證的 <code>checksums.txt</code>（SHA-256）。

需要 Windows 10（版本 2004 或更新版本）或 Windows 11。語系轉換、無人值守部署和套件管理員相關說明，請參閱[安裝指南](docs/guides/installing.md)。 所有官方管道與第三方目錄狀態請參閱[發行與取得](docs/guides/distribution.md)。

若要變更語言或外觀，請開啟 **設定 → 外觀**。OpenTaskbar 支援 25 種語言，包括繁體中文（台灣）；詳見[語言指南](docs/guides/localization.md)。

## 隱私權與授權

OpenTaskbar 不會蒐集任何個人資訊。免安裝版預設會檢查更新；若不希望檢查，可在「設定」中關閉。除此之外，只有在你啟用需要網路的功能（例如天氣）時，程式才會連線；你的憑證會留在自己的電腦上。詳見 [PRIVACY.md](PRIVACY.md)。本程式以 MIT 授權條款免費提供；詳見 [LICENSE](LICENSE)。

<details>
<summary><strong>技術資訊（開發者）</strong></summary>

版本為 **v0.3.6-stable**（穩定通道；開發版使用 <code>vX.Y.Z-&lt;8 字元 Git HEAD SHA&gt;</code> 標籤）。儲存庫根目錄是 Cargo 工作區，以下指令都請在根目錄執行。

### 建置與檢查

~~~powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # 啟動 Dock
cargo run --bin OpenTaskBar -- --settings   # 只開啟「設定」視窗

# 開發與測試建置只保留工作區 crate 的行號表格，依賴項則不含偵錯資訊（見 [profile.dev]）。
# 若要完整偵錯，請使用：
cargo build --profile debugging              # 輸出：artifacts/cargo/debugging/

# 與 CI 相同的檢查
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
~~~

建置需要 Rust 1.100 以上版本（Edition 2024；Windows 上需 MSVC）以及 WiX 5.0.2 / Windows SDK。建置和封裝檔案都存放在 <code>artifacts/</code>：Cargo 中間檔位於 <code>artifacts/cargo/</code>，免安裝程式和版本化發行檔位於 <code>artifacts/release/</code>，MSI 套件位於 <code>artifacts/msi-rust/</code>，MSIX 工作檔和套件位於 <code>artifacts/msix-rust/</code>。

~~~bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# 個別作業（建立 MSI/MSIX 前，請先建置免安裝版套件內容）
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # 會移除發行檔案，不會移除 Cargo 快取

# Cargo 目標大小與舊設定檔清理（預設為預覽，不會實際刪除；除非加上 --yes）
cargo xtask target status
cargo xtask target clean --dry-run
~~~

開發版本會自動使用 <code>vX.Y.Z-&lt;8-character Git HEAD SHA&gt;</code> 標籤（例如 <code>v0.3.5-0123abcd</code>）；穩定版本則使用 <code>vX.Y.Z-stable</code>。工作區版本使用 <code>X.Y.Z-dev</code> 或 <code>X.Y.Z-stable</code>；為相容性仍接受舊的 <code>dev.N</code> 標籤。Release 工作流程可不指定標籤輸入值；明確指定的標籤必須符合工作區數字版本、通道、MSIX 識別碼；若標籤包含 commit，則也必須符合 Git HEAD。系統不會自動遞增來源版本。應用程式會嵌入發行標籤，並根據 GitHub 發布時間（而非 SHA 順序）比較同一基礎版本的開發版更新。外部封裝工具使用前會先正規化 Windows 路徑；UPX 使用相對暫存檔名，並在更新前驗證壓縮後的執行檔。原生發行 CLI 會在錯誤時立即停止，並將輸出寫入 <code>artifacts/</code>。所有發行作業都會建置兩種架構。每種架構的 MSI 都包含 24 種語言轉換；MSIX 未簽署，供提交至 Microsoft Store。免安裝 EXE 和 MSI 安裝程式也未簽署。套件資訊清單產生器會使用已驗證的發行檢查碼計算套件管理員所需的雜湊值。

發布仍須由專案擁有者授權執行 GitHub Actions；CLI 不會發布版本。Git 會從 PATH、Git for Windows 登錄資料、標準安裝目錄和常見的免安裝版／套件管理員路徑（包含 GitHub Desktop）自動尋找。若 Git 安裝在特殊位置，請將 <code>OPENTASKBAR_GIT</code> 設為執行檔的絕對路徑。<code>cargo xtask release doctor</code> 會顯示找到的執行檔及其版本。工作目錄必須是乾淨的 Git 儲存庫：發行資訊清單會記錄來源 commit、標籤和每個成品的 SHA-256。封裝會驗證所有成品，並將已驗證的暫存目錄移至正式位置；若失敗，先前標籤版本的發行檔會保留。請勿同時執行多個發行作業。若中斷的執行留下 <code>artifacts/release.backup</code> 或 <code>artifacts/release.lock</code>，請先確認沒有發行程序正在執行，再復原備份或移除過期的鎖定檔。若要在不發布的情況下測試完整流程，請在待審查分支執行 Actions → Manual Packaging → <code>full_release</code>。CI 上若沒有 winget 用戶端，請在本機執行 <code>validate-manifests</code>。舊版 PowerShell 封裝指令碼已停止使用。

測試涵蓋設定、i18n 和 Shell 復原邏輯的確定性行為；實際 Windows 行為仍需依照[手動檢查項目](docs/development/windows-reliability-audit.md)驗證。設計說明：[Windows 工作列模型](docs/development/windows-taskbar-model.md)。

### Dock 工作區

Dock 位於底部時，只會保留可見工具列和底部間距所需的工作區；每部顯示器都會套用。Windows 工作列只是隱藏時，Windows 不允許保留小於原生工作列高度的工作區，因此 OpenTaskbar 執行期間也會將隱藏的工作列切換為自動隱藏，即使 Dock 本身仍保持顯示。系統會先將原始狀態記錄至復原日誌，再由監控程序或 <code>--restore</code> 還原。

### 指令列

| 參數 | 效果 |
| :--- | :--- |
| （無） | 取得單一執行個體鎖定、修復未完成的日誌、載入設定並啟動 Dock |
| <code>--settings</code> | 只開啟「設定」視窗；視窗關閉後程式就會結束 |
| <code>--restore</code> | 重播工作列／快顯面板復原日誌後結束 |
| <code>--extract-icons</code> | 透過 stdin/stdout 執行圖示擷取工作程序 |
| <code>--software-render</code> | 強制此執行個體使用軟體繪圖 |
| <code>--uninstall-cleanup</code> | 解除安裝時清理應用程式啟動與資料成品 |
| <code>--read-jumplist</code> | 讀取應用程式跳躍清單的輔助工作程式 |
| <code>--update*</code> / <code>action=update*</code> | 由應用程式內更新程式處理的更新通知啟動引數 |

沒有檔案總管或面板啟動模式。

### 資料存放位置

所有資料都存放於 <code>%LOCALAPPDATA%\OpenTaskbar\</code>：

| 路徑 | 內容 |
| :--- | :--- |
| <code>settings.json</code> | 偏好設定、Dock 幾何位置、釘選項目、小工具 ID 和設定檔 |
| <code>widget-data.json</code> | 快速記事、可復原的記事草稿、待辦事項和檔案暫存區路徑參照 |
| <code>log.txt</code> | 診斷記錄；輪替後存為 <code>log.old.txt</code> |
| <code>Themes\</code> | 已安裝的主題套件 |
| <code>secrets\</code> | 以 DPAPI 保護的服務提供者憑證 |
| <code>rust-cache\icon-cache\</code> | 擷取出的圖示 |
| <code>taskbar-state.txt</code>、<code>flyout-positions.txt</code> | 復原日誌 |
| <code>OpenTaskbarWatchdog.exe</code> | 從應用程式 EXE 擷取、用於當機復原的執行階段監控工具 |

儲存設定時會保留未知的設定鍵；無效 JSON 會先備份再還原預設值；金鑰不會寫入記錄檔或 <code>.otbackup</code> 封存檔。舊版分離資料夾資料結構已停用；若要從舊版移轉，請匯入完整備份。

### 小工具目錄

內建目錄由 <code>crates/opentaskbar-widgets-ui/src/registry.rs</code> 產生，包含 62 個目錄小工具（連同資料夾堆疊、應用程式群組和「顯示桌面」Shell 動作共 65 個）。自訂小工具會以獨立的本機程序執行，並動態加入目錄。

### 程式碼結構

工作區包含 <code>opentaskbar-core</code>、<code>opentaskbar-design</code>、<code>opentaskbar-shell</code>、<code>opentaskbar-settings</code>、<code>opentaskbar-ui</code>、<code>opentaskbar-widgets-ui</code>、<code>opentaskbar-platform</code>、<code>opentaskbar-widgets</code>、<code>opentaskbar-app</code> 和 <code>tools/xtask</code>。

內建資源位於 <code>resources/fonts/</code>、<code>resources/assets/</code> 和 <code>resources/themes/</code>；根目錄也包含 <code>packaging/msix/</code>和 <code>tools/watchdog/</code>。使用者指南位於 <code>docs/guides/</code>，工程說明位於 <code>docs/development/</code>。CI 設定位於 <code>.github/workflows/</code>：<code>ci.yml</code>（fmt、clippy、測試、偵錯建置、x86 檢查、MSRV、相依性政策、原始碼與語言目錄檢查）以及 <code>release.yml</code>（封裝、SLSA 證明和可選的 VirusTotal 掃描）。

### 功能旗標

旗標從 <code>DockSettings.extra</code> 讀取，預設值與程式碼一致。

| 旗標 | 預設值 | 效果 |
| :--- | :--- | :--- |
| <code>enable_live_tray_host</code> | <code>false</code> | 登錄探索和通知區域工具列不會變更原生通知區域 |
| <code>native_flyout_reposition</code> | <code>true</code> | 使用可取消前一代作業的 Start/Search/Control Center 定位；設為 <code>false</code> 時使用僅依日誌定位的舊方法 |
| <code>enable_vertical_dock</code> | <code>true</code> | 啟用左／右螢幕邊緣；設為 <code>false</code> 時固定使用底部 |

主題編輯器、廠商電池讀取和 AI 登入流程皆可直接使用，不受設定旗標控制。

</details>
