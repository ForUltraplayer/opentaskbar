# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Windows 用の Dock（macOS のようなドック）" width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="デスクトップ上の OpenTaskbar" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="フローティングドック" width="100%" />

</div>

OpenTaskbar は、Windows タスクバーを、アプリ アイコンのフローティングな列に置き換えます。アイコンにホバーすると大きくなり、クリックするとアプリが開きます。Windows 10 および 11 で動作します。MSI インストーラーで好きなフォルダーに配置することも、ポータブル EXE を実行するだけでも構いません — どちらの方法も管理者権限を必要としません。

## できること

- **開いているものを確認する。**アプリ アイコンにホバーすると、開いているウィンドウが表示されます。ウィンドウをクリックして切り替えるか、そのプレビューの × で閉じます。
- **アプリを手の届くところに置く。**アプリをドックへドラッグしてピン留めします。アイコンを移動したり、関連するアプリをグループに入れたり、フォルダー スタックを作成したりできます。アイコンをドックからドラッグして離すとピン留め解除されます。
- **Windows のコントロールにアクセスする。**スタート、検索、タスク ビュー、ごみ箱にはそれぞれ専用ボタンがあります。スタート、検索、タスク ビューのアイコンに独自の色を指定したり、テーマに合わせたりできます。ごみ箱はアプリ アイコンと同じサイズで、それらと同じように拡大・アニメーションします。アプリを右クリックすると、Windows ジャンプ リスト（固定されたタスクと最近のファイル）が表示されます。
- **好きなときに隠す。**常に表示しておく、ウィンドウに覆われたときに隠れる、カーソルを端に移動するまでは隠す、などから選べます。フルスクリーンのゲームや動画の邪魔にもなりません。
- **自分仕様にする。**画面の下・左・右へ移動したり、サイズ、角、透明感を変えたりします。6 つのカラー テーマから選ぶか、独自のものを追加します。ドックをかなり小さくしたり大きくしたり、アイコンだけを別にサイズ調整したり、間隔を詰めたりできます — [ドックをカスタマイズ](#ドックをカスタマイズ) を参照してください。アプリアイコン自体も変更できます — [テーマ](docs/guides/themes.md) を参照してください。
- **アイコンをアニメーションさせる。**アイコンがどれだけ拡大するか調整し、アプリを指したとき・開いたとき・復元したとき・閉じたとき、そして注意が必要なときに何が起こるかを選びます。
- **役立つ情報を一目で見る。**カタログには、時計と日付、天気、1 日の経過、ストップウォッチ、カウントダウン、システム統計、ネットワーク速度、バッテリー、Bluetooth バッテリー、ストレージ、9 つの AI 利用枠プロバイダー、メディア、オーディオ、クイック設定、キーボード レイアウト、集中、スクリーンショットなど、25 個の組み込みウィジェットが並びます。Folder Stacks と App Groups はドック専用の補助機能で、デスクトップの表示はシェル アクションです。[カスタム ウィジェット](docs/guides/custom-widgets.md) を動的に追加することもできます。**コンパクト AI 使用量** をオンにすると、各 AI 利用枠がロゴと 5 時間枠の残量だけに縮小します。指を当てると展開します。**コンパクト メディア** はメディア ウィジェットにも同じことを行います：アルバム アートと音楽に合わせて動く音波だけに縮小し、タイトル、アーティスト、残り時間に開きます。
- **画面全体を使う。**ドックが下にあるとき、最大化したウィンドウはドックの真上で終わります（Windows タスクバーより短くても）。ドックのサイズを変更すると、それに追随します。
- **すべての画面を使う。**モニターごとにドックを持ったり、画面上部の任意のストリップを使ったりできます。
- **タッチとペンも動作します。**タップで開く、長押しでコンテキスト メニュー、ドラッグで並べ替え、ドック・Dynamic Island・フライ アウト上の 2 本指パンとフリック スクロール。ペンはホバー含め精密な接触として動作します。設定ウィンドウは従来のタッチ＝マウス動作を維持します。
- **タスクバーを決して失わない。**OpenTaskbar が閉じたりクラッシュしたりしても、通常の Windows タスクバーが自動的に戻ります。`OpenTaskbar.exe --restore` でいつでも復元もできます。

<div align="center">

| ドック設定 | テーマ |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="ドック設定" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="テーマ ギャラリー" width="460" /> |

</div>

## ドックをカスタマイズ

変更はドックの実行中に適用されます。

| 設定 | 場所 | 選択できる内容 |
| :--- | :--- | :--- |
| **ドック サイズ** | 設定 → ドック | 特小、小、コンパクト、中、大、特大 |
| **タスクバーのスケール** | 設定 → ドック | 選択したサイズの 50%〜150%、1%刻み。標準より薄いドックは、ウィジェット、間隔、インジケーターも一緒に縮小します |
| **アイコン サイズ** | 設定 → ドック | 70%〜120%。ドック自体のサイズは変わりません |
| **アイコンの間隔** | 設定 → ドック | −16 px まで近づけられます（アイコン同士が触れることはありません） |
| **コンパクト AI 使用量** | 設定 → ドック | 指を当てるまで AI 利用枠ウィジェットを折りたたみます。既定ではオフ |
| **コンパクト メディア** | 設定 → ドック | メディア ウィジェットをアルバム アートと、再生中のものに追従する音波に折りたたみます。指を当てるとタイトル、アーティスト、残り時間、再生ボタンが表示されます。既定ではオフ |
| **スタート、検索、タスク ビューの色** | 設定 → ドック の「スタート ボタンとマウス」の下 | 任意の色。**×** または **リセット** でテーマに追従する **自動** に戻ります |
| **ホバー拡大** | 設定 → Animations | 拡大サイズ（最大 200%）、近くのアイコンへの広がり、速度、リフト |
| **クリック時の押し込み** | 設定 → Animations | アイコンがどれだけ押し込まれるか、または全く押し込まれないか |
| **マウス オーバー、起動、ウィンドウ復元、注意のエフェクト** | 設定 → Animations | なし、ホップ、バウンス、パルス、スイング、スピン、ジェリー、シェイク、点滅。各々に強さ、持続時間、繰り返しを設定できます。マウス オーバー エフェクトは、ホバー中に繰り返すこともできます |
| **新規アイコンと閉じるアイコンのエフェクト** | 設定 → Animations | 新しいアイコンは拡大して上昇、フェード、ポップ、スピンが可能。閉じるアイコンは縮小してフェード、フェード、落下、スピンが可能。どちらもオフにできます |
| **Genie ウィンドウ遷移** | 設定 → Animations | ドックから最小化するときのオプションのウィンドウ アニメーション。最近の Genie 最小化は、同じウィンドウを戻すときにもアニメーションできます。使えるフレームがない場合は、Windows が通常どおり処理します |

設定ウィンドウ自体はフラットでニュートラルな外観です：小さな角、グレーのフォーカス色と選択色、そして色のサンプル付きで一覧表示されるテーマ。

## マウス ショートカット

| 操作 | 結果 |
| :--- | :--- |
| ドック上で `Shift + マウスホイール` | アイコン間を横方向にスクロール |
| ドック上で `Ctrl + マウスホイール` | より精密に横方向にスクロール |
| `マウス中ボタン + ドラッグ` | 収まりきらないアイコン間を移動 |
| `Alt + F4` | ウィンドウ プレビューを閉じる |
| `Esc` | 開いているメニューまたはポップアップを閉じる |

## セットアップ

1. [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) にアクセスし、MSI インストーラーをダウンロードします：[`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi)（ほとんどの PC）または [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi)（32 ビット Windows）。
2. ダブルクリックして、**Destination Folder** ページで好きなフォルダーを選びます。現在のユーザー向けにのみインストールされ、スタート メニュー ショートカットを追加し、設定 → アプリから削除できます。管理者権限も追加ソフトウェアも不要です。

インストールしたくない場合は、代わりに [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe)（または x86 ビルド）をダウンロードしてダブルクリックしてください — 置いた場所からそのまま動作します。ポータブル ビルドは新しいバージョンを自動で確認します。各リリースにはポータブル ZIP、Store 対応の MSIX パッケージ、検証用の `checksums.txt`（SHA-256）も含まれます。

Windows 10（バージョン 2004 以降）または Windows 11 が必要です。言語変換、サイレント展開、パッケージ マネージャーに関する注意は [インストール](docs/guides/installing.md) を参照してください。

言語や外観を変更するには、**設定 → 外観** を開きます。繁体字中文（台湾）を含む 25 言語があります。[言語](docs/guides/localization.md) を参照してください。

## プライバシーとライセンス

OpenTaskbar はあなたに関する情報を一切収集しません。ポータブル ビルドは既定で更新を確認します。確認したくない場合は設定でオフにしてください。それ以外の場合、オンラインになるのは、天気など、必要とする機能をオンにしたときだけであり、認証情報はあなたのコンピューター上に留まります。[PRIVACY.md](PRIVACY.md) を参照してください。MIT ライセンスで無料です — [LICENSE](LICENSE) を参照してください。

<details>
<summary><strong>技術詳細（開発者向け）</strong></summary>

バージョン **v0.3.6-stable**（開発チャネル。安定版リリースは `vX.Y.Z-stable` として出荷されます）。リポジトリのルートは Cargo ワークスペースです。以下のすべてのコマンドはそこから実行してください。

### ビルドと確認

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # ドックを起動
cargo run --bin OpenTaskBar -- --settings   # 設定のみを開く

# Dev およびテスト ビルドはワークスペース クレートの行テーブルだけを保持し、
# 依存関係のデバッグ情報はありません（`[profile.dev]` を参照）。
# 完全なデバッグ セッションには次を使用してください：
cargo build --profile debugging              # 出力先: artifacts/cargo/debugging/

# CI と同じゲート
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

ビルドには Rust 1.100+（edition 2024、Windows では MSVC）と、インストーラー用の WiX 5.0.2 / Windows SDK が必要です。生成されるビルド／パッケージ ファイルは `artifacts/` の下に保持されます：Cargo 中間ファイルは `artifacts/cargo/`、ポータブルおよびバージョン付きリリース ファイルは `artifacts/release/`、MSI パッケージは `artifacts/msi-rust/`、MSIX の作業とパッケージは `artifacts/msix-rust/` です。

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# 個別操作（MSI/MSIX の前にポータブル ペイロードをビルドします）。
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # リリース出力のみ削除します（Cargo キャッシュは削除しません）

# Cargo ターゲット サイズと古いプロファイルのクリーンアップ（既定はドライラン。--yes で実際に削除）。
cargo xtask target status
cargo xtask target clean --dry-run
```

開発リリースは自動的に `vX.Y.Z-<8 文字の Git HEAD SHA>` を使用します（例：`v0.3.5-0123abcd`）。安定版リリースは `vX.Y.Z-stable` を保持します。ワークスペースは `X.Y.Z-dev` または `X.Y.Z-stable` を使用します。旧式の `dev.N` タグは互換性のため引き続き受け付けられます。Release ワークフローは空のタグ入力を受け付けます。明示的なタグは、数値のワークスペース バージョン、チャネル、MSIX ID、およびコミット タグの場合は Git HEAD と一致しなければなりません。ソース バージョンが自動でインクリメントされることはありません。出荷されるアプリはリリース タグを埋め込み、同一ベースの開発アップデートを SHA 順ではなく GitHub 公開時刻で比較します。Windows パスは外部パッケージング ツール向けに正規化されます。UPX は相対的なステージング ファイル名で動作し、昇格前にパック済み EXE を検証します。ネイティブ リリース CLI は素早く失敗し、出力を `artifacts/` 配下に書き込みます。`all` は両アーキテクチャをビルドします。MSI にはアーキテクチャごとに 24 の言語変換が含まれます。MSIX は Microsoft Store 提出用に未署名です。ポータブル EXE と MSI インストーラーは未署名です。マニフェスト生成器は、検証済みのリリース チェックサムからパッケージ マネージャー用ハッシュを導出します。リリース マニフェストと WinGet/Scoop ディスクリプターは、リリース アセットとして公開されるのではなく、90 日間の CI 技術アーティファクトに保持されます（ディスクリプターは `checksums.txt` とタグから決定的に再生成できます）。公開は引き続き所有者に承認された GitHub Actions 操作です。CLI 自体は公開しません。Git は PATH、Git for Windows レジストリ、標準のインストール ディレクトリ、一般的なポータブル／パッケージ マネージャーの場所（GitHub Desktop を含む）から自動で検索されます。通常と異なるインストールの場合、`OPENTASKBAR_GIT` に実行可能ファイルの絶対パスを設定してください。`cargo xtask release doctor` は解決されたパスとバージョンを報告します。クリーンな Git チェックアウトが必要です。リリース マニフェストにはソース コミット、タグ、各アーティファクトの SHA-256 が記録されます。パッケージングは全アーティファクトを検証し、検証済みのステージング ディレクトリを昇格させます。失敗した場合は、以前のタグ付きリリース バンドルが保持されます。リリース コマンドを並行して実行しないでください。中断された実行で `artifacts/release.backup` や `artifacts/release.lock` が残った場合は、復旧や古いロックの削除の前にアクティブなリリース プロセスがないことを確認してください。公開せずに全パイプラインをテストするには、Actions → Manual Packaging → full_release を、レビュー対象のブランチで実行してください。WinGet の検証にはインストール済みの winget クライアントを使用します。CI で利用できない場合は、validate-manifests をローカルで実行してください。旧来の PowerShell パッケージング スクリプトは廃止されました。

テストは、決定論的な設定／i18n／シェル復旧ロジックをカバーします。実際の Windows の動作については、[docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md) の手動チェックが必要です。設計ノート：[docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md)。

### 作業領域

下部のドックは、存在するすべてのモニターで、表示されるバーと下部の間隔だけを予約します。Windows は、ネイティブ タスクバーが単に非表示になっている間、その高さ未満を予約することはありません。そのため OpenTaskbar は、ドックの実行中（ドック自体が表示されたままの場合も含む）、非表示のタスクバーも自動非表示に切り替えます。元の状態はまず復旧ジャーナルに記録され、ウォッチドッグまたは `--restore` によって復元されます。

### コマンドライン

| 引数 | 効果 |
| :--- | :--- |
| *(なし)* | 単一インスタンス ロックを取得し、保留中のジャーナルを修復し、設定を読み込み、ドックを実行します |
| `--settings` | 設定ウィンドウのみを開きます。閉じると終了します |
| `--restore` | タスクバー／フライ アウト復旧ジャーナルを再生して終了します |
| `--extract-icons` | stdin/stdout 経由で駆動されるアイコン抽出ワーカー |
| `--software-render` | この起動ではソフトウェア レンダリングを強制します |
| `--update*` / `action=update*` | アプリ内アップデータが処理する更新トーストのアクティベーション引数 |

ファイル マネージャーやパネルの起動モードはありません。

### データの保存場所

すべては `%LOCALAPPDATA%\OpenTaskbar\` の下に存在します：

| パス | 内容 |
| :--- | :--- |
| `settings.json` | 環境設定、ドックのジオメトリ、ピン留め、ウィジェット ID、プロファイル |
| `widget-data.json` | Quick Notes、復旧可能なメモの下書き、Todo タスク、File Drop パス参照 |
| `log.txt` | 診断情報。`log.old.txt` へローテーションされます |
| `Themes\` | インストール済みテーマ パック |
| `secrets\` | DPAPI で保護されたプロバイダー資格情報 |
| `rust-cache\icon-cache\` | 抽出されたアイコン |
| `taskbar-state.txt`, `flyout-positions.txt` | 復旧ジャーナル |
| `OpenTaskbarWatchdog.exe` | クラッシュ復旧のためにアプリ EXE から抽出されたランタイム ウォッチドッグ |

不明な設定キーは保存時にも保持され、無効な JSON は既定値が復元される前にバックアップされ、秘密情報がログや `.otbackup` アーカイブに書き込まれることはありません。旧形式の個別フォルダー レイアウトは廃止されました。移行するには完全バックアップをインポートしてください。

### ウィジェット カタログ

組み込みカタログは `crates/opentaskbar-app/src/widgets/registry.rs` から生成され、43 枚のカードを含みます：Time & Weather（Clock & Date、Prayer、Weather、Day Progress、Stopwatch、Countdown）、System & Hardware（System Stats、Net Speed、Battery、Bluetooth Battery、Storage）、AI Quotas（Claude、Codex、OpenCode、Copilot、DeepSeek、Ollama、Kimi、OpenRouter、Cursor）、Media & Controls（Media、Audio、Quick Settings、Keyboard Layout）、Productivity（Focus、Screenshot、Quick Notes、Todo、File Drop、Clipboard History、Email）、Finance（Currency、Crypto、Stock Market）、Developer（Git Status、GitHub Activity、Resend、Linear、Supabase、GitHub Notifications、GitHub Activity、GitHub Overview、LeetCode）。Folder Stacks と App Groups はドック専用の補助機能であり、カタログ カードではありません。Show Desktop はシェル アクションで、ドック チップはありません。カスタム ウィジェットは別個のローカル プロセスとして実行され、カタログに動的に追加されます。

### コード構成

| クレート | 責務 |
| :--- | :--- |
| `opentaskbar-core` | 設定スキーマ、i18n（15 カタログ）、パス、ログ、決定論的ロジック |
| `opentaskbar-shell` | タスクバー ジャーナル、AppBar 予約、フライ アウト再配置、ウォッチドッグ |
| `opentaskbar-app` | DirectComposition ドックと GPUI 設定 UI、ウィジェット カタログ、Win32 プラットフォーム層 |

同梱リソースは `resources/fonts/`、`resources/assets/`、`resources/themes/` に存在します。ルートには `packaging/msix/`、`tools/watchdog/` もあります。ユーザー ガイドは `docs/guides/`、エンジニアリング ノートは `docs/development/` です。CI は `.github/workflows/` にあります：`ci.yml`（fmt、clippy、テスト、デバッグ ビルド、x86 チェック、MSRV、依存関係ポリシー、ソースおよびロケール ゲート）と `release.yml`（SLSA アテステーション付きパッケージングと任意の VirusTotal スキャン）。

### フィーチャー フラグ

フラグは `DockSettings.extra` から読み取られます。既定値はコードと一致します。

| フラグ | 既定 | 効果 |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | レジストリ探索とトレイ ストリップはネイティブ トレイに触れません |
| `native_flyout_reposition` | `true` | 世代キャンセル付きのスタート／検索／コントロール センター配置。`false` ではジャーナルのみの旧配置を使用します |
| `enable_vertical_dock` | `true` | 左／右端を有効化します。`false` では下部を強制します |

テーマ エディター、ベンダー バッテリー読み取り、AI サインイン フローは常時利用可能です。設定フラグではゲートされません。

</details>
