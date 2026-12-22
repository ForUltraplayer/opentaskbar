# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Windows 版程序坞，如同 macOS 上的程序坞。" width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="桌面上的 OpenTaskbar" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="悬浮程序坞" width="100%" />

</div>

OpenTaskbar 用一排悬浮的应用图标取代了 Windows 任务栏。悬停在图标上，它会变大；单击即可打开应用。它适用于 Windows 10 和 11。使用 MSI 安装程序将其放入任意文件夹，或直接运行便携版 EXE——两种方式都不需要管理员权限。

## 可以用它做什么

- **查看打开了什么。** 将鼠标悬停在应用图标上即可查看其打开的窗口。单击窗口即可切换，或使用其预览上的 × 关闭。
- **把应用放在手边。** 将应用拖到程序坞即可固定。移动图标、将相关应用放入分组，或创建文件夹堆叠。将图标拖出程序坞即可取消固定。
- **访问 Windows 控件。** “开始”、“搜索”、“任务视图”和“回收站”各有自己的按钮。可以为“开始”、“搜索”和“任务视图”图标设置各自的颜色，或让它们跟随主题。回收站与应用图标同尺寸，并像它们一样放大和动画。右键单击应用可查看其 Windows 跳转列表（已固定任务和最近文件）。
- **想隐藏就隐藏。** 可以选择一直保持可见、被窗口遮挡时隐藏，或直到鼠标移至边缘才显示。全屏游戏和视频时它也会自动避让。
- **让它属于你。** 将其移至屏幕底部、左侧或右侧；更改其尺寸、圆角和透明外观；在六种配色主题中挑选一款，或添加你自己的。把程序坞变得更小或更大，单独调整图标大小并让它们更紧密——参见[自定义你的程序坞](#自定义你的程序坞)。你甚至可以更改应用图标——参见[主题](docs/guides/themes.md)。
- **为图标添加动画。** 调整图标放大的幅度，并选择当你指向、打开、还原或关闭应用时，以及应用需要关注时发生什么。
- **一眼看到有用的信息。** 目录中包含 25 个内置小组件，包括时钟与日期、天气、一天进度、秒表、倒计时、系统统计、网络速度、电池、蓝牙电池、存储、九家 AI 配额提供商、媒体、音频、快速设置、键盘布局、专注和截屏。文件夹堆叠和应用分组是程序坞专用辅助功能；显示桌面是一个 Shell 操作。你也可以添加动态加载的[自定义小组件](docs/guides/custom-widgets.md)。开启**紧凑 AI 用量**后，每个 AI 配额都会缩减为其徽标和 5 小时限额的剩余量；指向它即可展开。**紧凑媒体**对媒体小组件做同样的事：它会缩减为专辑封面和随音乐律动的声波，并打开到标题、艺术家和剩余时间。
- **用好整个屏幕。** 程序坞在底部时，最大化窗口恰好在其顶部结束，即使程序坞比 Windows 任务栏短也是如此，并且在你调整其大小时跟随它。
- **用好每一块屏幕。** 每块显示器上都有一个程序坞，或使用屏幕顶部的可选条带。
- **触摸和手写笔也同样适用。** 点按打开、长按弹出上下文菜单、拖动重排、在程序坞、动态岛和浮出窗上双指平移与甩动滚动。手写笔像精确的触点一样工作，包括悬停。设置窗口保持经典的触摸即鼠标行为。
- **永远不会丢失任务栏。** 如果 OpenTaskbar 关闭或崩溃，正常的 Windows 任务栏会自动恢复。你也可以随时用 `OpenTaskbar.exe --restore` 恢复。

<div align="center">

| 程序坞设置 | 主题 |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="程序坞设置" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="主题库" width="460" /> |

</div>

## 自定义你的程序坞

更改会在程序坞运行时立即应用。

| 设置 | 位置 | 可选内容 |
| :--- | :--- | :--- |
| **程序坞大小** | 设置 → 程序坞 | 特小、小、紧凑、中、大或特大 |
| **任务栏缩放** | 设置 → 程序坞 | 所选大小的 50% 到 150%，以 1% 为步长。比标准更薄的程序坞会连同小组件、间距和指示器一起缩小 |
| **图标大小** | 设置 → 程序坞 | 70% 到 120%，不改变程序坞大小 |
| **图标间距** | 设置 → 程序坞 | 低至 −16 px，让图标更紧密但不相碰 |
| **紧凑 AI 用量** | 设置 → 程序坞 | 在你指向之前折叠 AI 配额小组件。默认关闭 |
| **紧凑媒体** | 设置 → 程序坞 | 将媒体小组件折叠为专辑封面和跟随播放内容的声波。指向它可查看标题、艺术家、剩余时间和播放按钮。默认关闭 |
| **“开始”、“搜索”和“任务视图”颜色** | 设置 → 程序坞，在**开始按钮与鼠标**之下 | 任意颜色。**×** 或**重置**会回到跟随主题的**自动** |
| **悬停放大** | 设置 → Animations | 放大尺寸（最高 200%）、向附近图标的扩散、速度和抬升 |
| **单击按压** | 设置 → Animations | 图标按下时陷入的程度，或完全不陷入 |
| **鼠标悬停、启动、窗口还原和提醒效果** | 设置 → Animations | 无、跳跃、弹跳、脉冲、摇摆、旋转、果冻、抖动或闪烁，各自可调强度、时长和重复次数。鼠标悬停效果可在悬停时重复播放 |
| **新图标和关闭中图标的效果** | 设置 → Animations | 新图标可生长上升、淡入、弹出或旋转；关闭中的图标可缩小淡出、淡出、坠落或旋转。两者均可关闭 |
| **Genie 窗口过渡** | 设置 → Animations | 从程序坞最小化时的可选窗口动画。最近的 Genie 最小化也能让同一窗口以动画恢复。无可用帧时 Windows 将按通常方式处理该操作 |

设置窗口本身外观简洁中性：小圆角、灰色焦点和选中颜色，以及附带颜色示例的主题列表。

## 鼠标快捷方式

| 操作 | 效果 |
| :--- | :--- |
| 程序坞上 `Shift + 鼠标滚轮` | 在图标间横向滚动 |
| 程序坞上 `Ctrl + 鼠标滚轮` | 更精确地横向滚动 |
| `鼠标中键 + 拖动` | 在放不下的图标间移动 |
| `Alt + F4` | 关闭窗口预览 |
| `Esc` | 关闭打开的菜单或弹出窗口 |

## 开始运行

1. 前往 [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) 下载 MSI 安装程序：[`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi)（大多数电脑）或 [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi)（32 位 Windows）。
2. 双击它并在**目标文件夹**页面选择任意文件夹。它仅为当前用户安装，添加开始菜单快捷方式，并可从“设置 → 应用”中删除。无需管理员权限或额外软件。

不想安装任何东西？可以改为下载 [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe)（或 x86 版本）并双击——它可在任意位置运行。便携版会自行检查新版本。每个发行版还包含便携 ZIP、适用于商店的 MSIX 包以及用于校验的 `checksums.txt`（SHA-256）。

需要 Windows 10（2004 或更高版本）或 Windows 11。语言转换、静默部署和包管理器说明请参见[安装](docs/guides/installing.md)。

如需更改语言或外观，请打开**设置 → 外观**。共有 25 种语言，包括繁体中文（台湾）；参见[语言](docs/guides/localization.md)。

## 隐私与许可证

OpenTaskbar 不收集任何关于你的信息。便携版默认会检查更新；如果不想检查，请在设置中关闭。除此之外，只有在你开启需要联网的功能（例如天气）时它才会联网，且你的凭据会保留在你的电脑上。参见 [PRIVACY.md](PRIVACY.md)。它在 MIT 许可证下免费——参见 [LICENSE](LICENSE)。

<details>
<summary><strong>技术细节（面向开发者）</strong></summary>

版本 **v0.3.6-stable**（开发通道；稳定版以 `vX.Y.Z-stable` 发布）。仓库根目录是一个 Cargo 工作区；请在该目录运行以下所有命令。

### 构建与检查

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # 启动程序坞
cargo run --bin OpenTaskBar -- --settings   # 仅打开设置

# 开发和测试构建仅保留工作区 crate 的行表，且不为依赖项保留调试信息
#（见 `[profile.dev]`）。完整调试会话请使用：
cargo build --profile debugging              # 输出：artifacts/cargo/debugging/

# 与 CI 相同的门禁
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

构建需要 Rust 1.100+（edition 2024，Windows 上使用 MSVC）和用于安装程序的 WiX 5.0.2 / Windows SDK。生成的构建与包文件保存在 `artifacts/` 下：Cargo 中间文件在 `artifacts/cargo/`，便携版和带版本号的发行文件在 `artifacts/release/`，MSI 包在 `artifacts/msi-rust/`，MSIX 工作与包在 `artifacts/msix-rust/`。

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# 单项操作（在 MSI/MSIX 之前构建便携载荷）。
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # 删除发行输出，不删除 Cargo 缓存

# Cargo 目标大小与过时配置文件清理（默认 dry-run；--yes 为实际执行）。
cargo xtask target status
cargo xtask target clean --dry-run
```

开发版会自动使用 `vX.Y.Z-<8 位 Git HEAD SHA>`（例如 `v0.3.5-0123abcd`）；稳定版保留 `vX.Y.Z-stable`。工作区使用 `X.Y.Z-dev` 或 `X.Y.Z-stable`；旧的 `dev.N` 标签仍为兼容性接受。Release 工作流接受空标签输入。显式标签必须与工作区数字版本、通道、MSIX 标识匹配，对于提交标签还须与 Git HEAD 匹配。源码版本不会自动递增。随附应用内嵌了发行标签，并按 GitHub 发布时间（而非 SHA 顺序）比较同一基线的开发更新。Windows 路径会为外部打包工具做规范化；UPX 在相对的暂存文件名上工作，并在提升前验证打包后的 EXE。原生发行 CLI 快速失败，并将输出写入 `artifacts/` 下。`all` 会构建两种架构。MSI 每种架构包含 24 种语言转换；MSIX 未签名以供提交 Microsoft Store。便携版 EXE 和 MSI 安装程序未签名。清单生成器从已验证的发行校验和派生包管理器哈希；发行清单以及 WinGet/Scoop 描述符会保存在 90 天的 CI 技术工件中，而不是作为发行资产发布（描述符可由 `checksums.txt` 和标签确定性地重新生成）。发布仍是所有者授权的 GitHub Actions 操作；CLI 本身不发布。Git 会从 PATH、Git for Windows 注册表、标准安装目录以及常见的便携/包管理器位置（包括 GitHub Desktop）自动定位。对于不常见的安装，请将 `OPENTASKBAR_GIT` 设为可执行文件的绝对路径。`cargo xtask release doctor` 会报告解析到的路径和版本。需要干净的 Git 工作区：发行清单会记录源提交、标签及每个工件的 SHA-256。打包会验证每个工件并提升已验证的暂存目录；失败时保留上一个已标记的发行包。不要并行运行发行命令。如果中断的运行留下了 `artifacts/release.backup` 或 `artifacts/release.lock`，在恢复备份或删除过期锁之前，请先确认没有正在进行的发行进程。无需发布即可测试完整流水线：Actions → Manual Packaging → full_release（在待审分支上）。WinGet 验证使用已安装的 winget 客户端；若 CI 中不可用，请在本地运行 validate-manifests。旧的 PowerShell 打包脚本已经退役。

测试覆盖确定性的设置/国际化/外壳恢复逻辑；真实 Windows 行为需要 [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md) 中的手动检查。设计说明：[docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md)。

### 工作区

底部程序坞在其所在的每台显示器上仅保留其可见条带和底部间隙。当原生任务栏只是被隐藏时，Windows 不会保留低于原生任务栏高度的空间，因此 OpenTaskbar 在程序坞运行时也会把隐藏的任务栏切换为自动隐藏，即使程序坞本身保持可见。原始状态会先记录在恢复日志中，并由看门狗或 `--restore` 恢复。

### 命令行

| 参数 | 效果 |
| :--- | :--- |
| *（无）* | 获取单实例锁、修复挂起的日志、加载设置、运行程序坞 |
| `--settings` | 仅打开设置窗口；关闭时退出 |
| `--restore` | 重演任务栏/浮出窗恢复日志并退出 |
| `--extract-icons` | 通过 stdin/stdout 驱动的图标提取工作线程 |
| `--software-render` | 对本次启动强制软件渲染 |
| `--update*` / `action=update*` | 由应用内更新器处理的更新提示激活参数 |

没有文件管理器或面板启动模式。

### 数据存储位置

一切都位于 `%LOCALAPPDATA%\OpenTaskbar\`：

| 路径 | 内容 |
| :--- | :--- |
| `settings.json` | 首选项、程序坞几何、固定项、小组件 ID、配置文件 |
| `widget-data.json` | 快速笔记、可恢复的笔记草稿、Todo 任务和 File Drop 路径引用 |
| `log.txt` | 诊断日志；轮转为 `log.old.txt` |
| `Themes\` | 已安装的主题包 |
| `secrets\` | 受 DPAPI 保护的提供商凭据 |
| `rust-cache\icon-cache\` | 已提取的图标 |
| `taskbar-state.txt`, `flyout-positions.txt` | 恢复日志 |
| `OpenTaskbarWatchdog.exe` | 从应用 EXE 中提取的运行时看门狗，用于崩溃恢复 |

未知设置键在保存时保留，无效 JSON 会在恢复默认前备份，且不会有任何机密写入日志或 `.otbackup` 归档。旧的独立文件夹布局已退役；导入完整备份以从中迁移。

### 小组件目录

内置目录由 `crates/opentaskbar-app/src/widgets/registry.rs` 生成，包含 43 张卡片：时间与天气（时钟与日期、Prayer、天气、一天进度、秒表、倒计时）、系统与硬件（系统统计、网络速度、电池、蓝牙电池、存储）、AI 配额（Claude、Codex、OpenCode、Copilot、DeepSeek、Ollama、Kimi、OpenRouter、Cursor）、媒体与控件（媒体、音频、快速设置、键盘布局）、生产力（专注、截屏、快速笔记、Todo、文件暂存、剪贴板历史、邮件）、财经（货币、加密货币、股市）和开发者（Git 状态、GitHub 活动、Resend、Linear、Supabase、GitHub 通知、GitHub 活动、GitHub 概览、LeetCode）。文件夹堆叠和应用分组是程序坞专用辅助功能，不是目录卡片；显示桌面是无程序坞小组件的 Shell 操作。自定义小组件作为独立本地进程运行并动态添加到目录。

### 代码布局

| Crate | 职责 |
| :--- | :--- |
| `opentaskbar-core` | 设置模式、国际化（15 个目录）、路径、日志、确定性逻辑 |
| `opentaskbar-shell` | 任务栏日志、AppBar 预留、浮出窗重新定位、看门狗 |
| `opentaskbar-app` | DirectComposition 程序坞与 GPUI 设置界面、小组件目录、Win32 平台层 |

捆绑资源位于 `resources/fonts/`、`resources/assets/` 和 `resources/themes/`；根目录还包含 `packaging/msix/`和 `tools/watchdog/`。用户指南位于 `docs/guides/`，工程说明位于 `docs/development/`。CI 位于 `.github/workflows/`：`ci.yml`（fmt、clippy、测试、调试构建、x86 检查、MSRV、依赖策略、源码与语言门禁）和 `release.yml`（带 SLSA 证明的打包以及可选的 VirusTotal 扫描）。

### 功能标志

标志从 `DockSettings.extra` 读取；默认值与代码一致。

| 标志 | 默认值 | 效果 |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | 注册表发现和托盘条保持原生托盘不受影响 |
| `native_flyout_reposition` | `true` | 带代次取消的开始/搜索/控制中心定位；`false` 时使用仅日志的旧式定位 |
| `enable_vertical_dock` | `true` | 启用左/右边缘；`false` 时强制底部 |

主题编辑器、厂商电池读取和 AI 登录流程始终可用；它们不受设置标志门控。

</details>
