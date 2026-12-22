# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Windows용 Dock(macOS와 같은 독)" width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="데스크톱의 OpenTaskbar" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="플로팅 독" width="100%" />

</div>

OpenTaskbar는 Windows 작업 표시줄을 앱 아이콘의 플로팅 열로 대체합니다. 아이콘에 마우스를 올리면 커지고, 클릭하면 앱이 열립니다. Windows 10 및 11에서 작동합니다. 원하는 폴더에 넣으려면 MSI 설치 프로그램을 사용하거나 휴대용 EXE를 그냥 실행하세요 — 어느 쪽도 관리자 권한이 필요하지 않습니다.

## 할 수 있는 것

- **열려 있는 것을 보기.** 앱 아이콘에 마우스를 올리면 열린 창이 표시됩니다. 창을 클릭하면 전환되고, 미리 보기의 ×를 누르면 닫힙니다.
- **앱을 손 닿는 곳에 두기.** 앱을 독으로 드래그해 고정합니다. 아이콘을 옮기고, 관련 앱을 그룹으로 묶거나 폴더 스택을 만듭니다. 아이콘을 독에서 드래그해 빼면 고정이 해제됩니다.
- **Windows 컨트롤에 접근하기.** 시작, 검색, 작업 보기, 휴지통에는 각자 버튼이 있습니다. 시작, 검색, 작업 보기 아이콘에 개별 색상을 주거나 테마에 맞춰 두세요. 휴지통은 앱 아이콘과 같은 크기이며 그들처럼 확대되고 애니메이션됩니다. 앱을 마우스 오른쪽 버튼으로 클릭하면 Windows 점프 목록(고정된 작업 및 최근 파일)이 표시됩니다.
- **원할 때 숨기기.** 항상 표시, 창에 가려질 때 숨기기, 마우스를 가장자리로 옮길 때까지 숨기기 중 선택하세요. 전체 화면 게임과 비디오를 방해하지 않기도 합니다.
- **내 것으로 만들기.** 화면 아래쪽, 왼쪽, 오른쪽으로 옮기고; 크기, 모서리, 투명도를 변경하고; 여섯 가지 색상 테마 중 하나를 고르거나 나만의 것을 추가하세요. 독을 훨씬 작거나 크게 만들고, 아이콘은 별도로 크기를 정하고 서로 가깝게 당기세요 — [독 맞춤 설정](#독-맞춤-설정)을 참조하세요. 앱 아이콘까지 바꿀 수도 있습니다 — [테마](docs/guides/themes.md)를 참조하세요.
- **아이콘 애니메이션하기.** 아이콘이 얼마나 확대될지 조정하고, 앱을 가리킬 때, 열 때, 복원할 때, 닫을 때, 또는 앱의 주의가 필요할 때 일어날 일을 선택하세요.
- **유용한 것을 한눈에 보기.** 카탈로그에는 시계 및 날짜, 날씨, 하루 진행, 스톱워치, 카운트다운, 시스템 통계, 네트워크 속도, 배터리, 블루투스 배터리, 저장소, 아홉 개의 AI 할당량 제공업체, 미디어, 오디오, 빠른 설정, 키보드 레이아웃, 집중, 스크린샷을 포함한 25개의 내장 위젯이 표시됩니다. Folder Stacks와 App Groups는 독 전용 도우미이고, 바탕 화면 표시는 셸 동작입니다. 동적으로 로드되는 [사용자 지정 위젯](docs/guides/custom-widgets.md)도 추가할 수 있습니다. **컴팩트 AI 사용량**을 켜면 각 AI 할당량이 로고와 5시간 한도에 남은 양으로 줄어듭니다. 가리키면 확장됩니다. **컴팩트 미디어**는 미디어 위젯에도 같은 일을 합니다. 앨범 아트와 음악에 맞춰 움직이는 음파로 축소되고, 제목, 아티스트, 남은 시간으로 열립니다.
- **화면 전체 사용하기.** 독이 아래쪽에 있으면 최대화된 창이 Windows 작업 표시줄보다 독이 짧더라도 독 바로 위에서 끝나고, 독 크기를 변경하면 함께 따라옵니다.
- **모든 화면 사용하기.** 각 모니터에 독을 두거나 화면 위쪽의 선택적 스트립을 사용하세요.
- **터치와 펜도 작동합니다.** 탭하여 열고, 길게 눌러 상황에 맞는 메뉴를 열고, 드래그하여 재정렬하고, 독과 Dynamic Island, 플라이아웃에서 두 손가락 패닝과 플릭 스크롤을 하세요. 펜은 호버를 포함해 정밀한 접촉으로 동작합니다. 설정 창은 고전적인 터치-마우스 동작을 유지합니다.
- **작업 표시줄을 절대 잃지 않기.** OpenTaskbar가 닫히거나 충돌하면 일반 Windows 작업 표시줄이 스스로 돌아옵니다. `OpenTaskbar.exe --restore`로 언제든 복원할 수도 있습니다.

<div align="center">

| 독 설정 | 테마 |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="독 설정" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="테마 갤러리" width="460" /> |

</div>

## 독 맞춤 설정

변경 사항은 독이 실행 중일 때 적용됩니다.

| 설정 | 위치 | 선택할 수 있는 것 |
| :--- | :--- | :--- |
| **독 크기** | 설정 → Dock | 특소, 소형, 컴팩트, 중간, 대형 또는 특대 |
| **작업 표시줄 배율** | 설정 → Dock | 선택한 크기의 50%~150%, 1% 단위. 표준보다 얇은 독은 위젯, 간격, 표시기를 함께 축소합니다 |
| **아이콘 크기** | 설정 → Dock | 70%~120%, 독 크기는 변하지 않음 |
| **아이콘 간격** | 설정 → Dock | −16 px까지 가능하며, 아이콘이 서로 닿지 않게 가까워집니다 |
| **컴팩트 AI 사용량** | 설정 → Dock | 가리킬 때까지 AI 할당량 위젯을 접습니다. 기본값 꺼짐 |
| **컴팩트 미디어** | 설정 → Dock | 미디어 위젯을 앨범 아트와 재생 중인 것을 따라가는 음파로 접습니다. 가리키면 제목, 아티스트, 남은 시간, 재생 버튼이 표시됩니다. 기본값 꺼짐 |
| **시작, 검색, 작업 보기 색상** | 설정 → Dock의 **시작 버튼 및 마우스** 아래 | 모든 색상. **×** 또는 **재설정**은 테마를 따르는 **자동**으로 돌아갑니다 |
| **호버 확대** | 설정 → Animations | 확대 크기(최대 200%), 이웃 아이콘으로의 확산, 속도, 들어올리기 |
| **클릭 누르기** | 설정 → Animations | 아이콘이 얼마나 눌려 들어가는지, 또는 전혀 안 눌리는지 |
| **마우스 오버, 실행, 창 복원, 주의 효과** | 설정 → Animations | 없음, 홉, 바운스, 펄스, 스윙, 스핀, 젤리, 셰이크, 깜박임. 각 효과에 강도, 지속 시간, 반복을 설정할 수 있습니다. 마우스 오버 효과는 호버 중에 반복될 수 있습니다 |
| **새 아이콘 및 닫히는 아이콘 효과** | 설정 → Animations | 새 아이콘은 자라 오르고, 페이드되고, 팝되고, 회전할 수 있고; 닫히는 아이콘은 줄어들며 페이드되고, 페이드되고, 떨어지고, 회전할 수 있습니다. 둘 다 끌 수 있습니다 |
| **Genie 창 전환** | 설정 → Animations | 독에서 최소화할 때 선택적 창 애니메이션. 최근 Genie 최소화를 같은 창을 되돌릴 때도 애니메이션할 수 있습니다. 사용할 수 있는 프레임이 없을 때 Windows는 정상적으로 동작을 처리합니다 |

설정 창 자체는 평평하고 중립적인 모습을 가지고 있습니다. 작은 모서리, 회색 포커스 및 선택 색상, 색상 샘플과 함께 나열된 테마들입니다.

## 마우스 단축키

| 이렇게 하세요 | 결과 |
| :--- | :--- |
| 독 위에서 `Shift + 마우스 휠` | 아이콘 사이를 가로로 스크롤 |
| 독 위에서 `Ctrl + 마우스 휠` | 더 정밀하게 가로로 스크롤 |
| `가운데 마우스 버튼 + 드래그` | 맞지 않는 아이콘 사이로 이동 |
| `Alt + F4` | 창 미리 보기 닫기 |
| `Esc` | 열린 메뉴 또는 팝업 닫기 |

## 실행하기

1. [GitHub Releases](https://github.com/alztrk/opentaskbar/releases)로 이동해 MSI 설치 프로그램을 다운로드하세요: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi)(대부분의 PC) 또는 [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi)(32비트 Windows).
2. 더블클릭하고 **Destination Folder** 페이지에서 원하는 폴더를 고르세요. 현재 사용자용으로만 설치되고, 시작 메뉴 바로 가기를 추가하며, 설정 → 앱에서 제거할 수 있습니다. 관리자 권한이나 추가 소프트웨어가 필요 없습니다.

아무것도 설치하지 않는 것을 선호하시나요? 대신 [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe)(또는 x86 빌드)를 다운로드해 더블클릭하세요 — 둔 곳에서 그대로 실행됩니다. 휴대용 빌드는 새 버전을 스스로 확인합니다. 릴리스에는 휴대용 ZIP, Store 준비가 된 MSIX 패키지, 검증을 위한 `checksums.txt`(SHA-256)도 포함됩니다.

Windows 10(버전 2004 이상) 또는 Windows 11이 필요합니다. 언어 변환, 자동 배포, 패키지 관리자 관련 내용은 [설치](docs/guides/installing.md)를 참조하세요.

언어나 모양을 변경하려면 **설정 → 모양**을 여세요. 번체 중국어(타이완)를 포함해 25개 언어가 있습니다. [언어](docs/guides/localization.md)를 참조하세요.

## 개인정보 보호 및 라이선스

OpenTaskbar는 당신에 대한 어떤 것도 수집하지 않습니다. 휴대용 빌드는 기본적으로 업데이트를 확인합니다. 검사를 원하지 않으면 설정에서 끄세요. 그렇지 않으면 날씨처럼 필요한 기능을 켤 때만 온라인에 접속하며, 자격 증명은 컴퓨터에 그대로 남습니다. [PRIVACY.md](PRIVACY.md)를 참조하세요. MIT 라이선스 하에 무료입니다 — [LICENSE](LICENSE)를 참조하세요.

<details>
<summary><strong>기술 세부 정보(개발자용)</strong></summary>

버전 **v0.3.6-stable**(개발 채널; 안정 릴리스는 `vX.Y.Z-stable`로 배포됩니다). 저장소 루트는 Cargo 워크스페이스입니다. 아래의 모든 명령은 그곳에서 실행하세요.

### 빌드하고 확인하기

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # 독 시작
cargo run --bin OpenTaskBar -- --settings   # 설정만 열기

# Dev 및 테스트 빌드는 워크스페이스 크레이트에 대한 행 테이블만 유지하고
# 종속성에 대한 디버그 정보는 없습니다(`[profile.dev]` 참조). 전체 디버그
# 세션에는 다음을 사용하세요:
cargo build --profile debugging              # 출력: artifacts/cargo/debugging/

# CI와 동일한 게이트
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

빌드하려면 Rust 1.100+(edition 2024, Windows에서는 MSVC)와 설치 프로그램용 WiX 5.0.2 / Windows SDK가 필요합니다. 생성된 빌드 및 패키지 파일은 `artifacts/` 아래에 보관됩니다. Cargo 중간 파일은 `artifacts/cargo/`, 휴대용 및 버전이 지정된 릴리스 파일은 `artifacts/release/`, MSI 패키지는 `artifacts/msi-rust/`, MSIX 작업 및 패키지는 `artifacts/msix-rust/`입니다.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# 개별 작업(MSI/MSIX 전에 휴대용 페이로드를 빌드하세요).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # 릴리스 출력을 제거합니다(Cargo 캐시는 아님)

# Cargo 대상 크기와 오래된 프로필 정리(기본값 드라이런; --yes 없이).
cargo xtask target status
cargo xtask target clean --dry-run
```

개발 릴리스는 자동으로 `vX.Y.Z-<8자 Git HEAD SHA>`를 사용합니다(예: `v0.3.5-0123abcd`). 안정 릴리스는 `vX.Y.Z-stable`을 유지합니다. 워크스페이스는 `X.Y.Z-dev` 또는 `X.Y.Z-stable`를 사용합니다. 오래된 `dev.N` 태그는 호환성을 위해 계속 허용됩니다. Release 워크플로는 빈 태그 입력을 허용합니다. 명시적 태그는 워크스페이스 숫자 버전, 채널, MSIX ID, 그리고 커밋 태그의 경우 Git HEAD와 일치해야 합니다. 소스 버전은 자동으로 증가하지 않습니다. 배포되는 앱은 릴리스 태그를 내장하고, 같은 베이스의 개발 업데이트를 SHA 순서가 아닌 GitHub 게시 시간으로 비교합니다. Windows 경로는 외부 패키징 도구를 위해 정규화됩니다. UPX는 상대 스테이징 파일명으로 동작하고 승격 전에 패키징된 EXE를 검증합니다. 네이티브 릴리스 CLI는 빠르게 실패하고 출력을 `artifacts/` 아래에 씁니다. `all`은 두 아키텍처를 모두 빌드합니다. MSI는 아키텍처당 24개 언어 변환을 포함합니다. MSIX는 Microsoft Store 제출용으로 서명되지 않았습니다. 휴대용 EXE와 MSI 설치 프로그램은 서명되지 않았습니다. 매니페스트 생성기는 검증된 릴리스 체크섬에서 패키지 관리자 해시를 파생합니다. 릴리스 매니페스트와 WinGet/Scoop 설명자는 릴리스 자산으로 게시되는 대신 90일 CI 기술 아티팩트에 보관됩니다(설명자는 `checksums.txt`와 태그로 결정적으로 재생성할 수 있습니다). 게시 작업은 여전히 소유자가 승인한 GitHub Actions 작업입니다. CLI는 게시하지 않습니다. Git은 PATH, Git for Windows 레지스트리, 표준 설치 디렉토리, 일반적인 휴대용/패키지 관리자 위치(GitHub Desktop 포함)에서 자동으로 찾습니다. 특이한 설치의 경우 `OPENTASKBAR_GIT`을 실행 파일의 절대 경로로 설정하세요. `cargo xtask release doctor`는 해결된 경로와 버전을 보고합니다. 깨끗한 Git 체크아웃이 필요합니다. 릴리스 매니페스트는 소스 커밋, 태그, 각 아티팩트의 SHA-256을 기록합니다. 패키징은 모든 아티팩트를 검증하고 검증된 스테이징 디렉토리를 승격합니다. 실패하면 이전 태그 릴리스 번들이 유지됩니다. 동시 릴리스 명령을 실행하지 마세요. 중단된 실행이 `artifacts/release.backup` 또는 `artifacts/release.lock`을 남기면, 백업을 복구하거나 오래된 잠금을 제거하기 전에 활성 릴리스 프로세스가 없는지 확인하세요. 게시 없이 전체 파이프라인을 테스트하려면 검토 중인 브랜치에서 Actions → Manual Packaging → full_release를 사용하세요. WinGet 검증은 설치된 winget 클라이언트를 사용합니다. CI에서 사용할 수 없으면 validate-manifests를 로컬에서 실행하세요. 오래된 PowerShell 패키징 스크립트는 은퇴했습니다.

테스트는 결정적 설정/i18n/셸 복구 로직을 다룹니다. 실제 Windows 동작에는 [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md)의 수동 확인이 필요합니다. 설계 노트: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### 작업 영역

하단 독은 있는 모든 모니터에서 보이는 바와 하단 여백만 예약합니다. Windows는 네이티브 작업 표시줄이 단순히 숨겨져 있는 동안에는 그 높이보다 적게 예약하지 않으므로, OpenTaskbar는 독이 실행 중일 때(독 자체가 표시되어 있을 때도) 숨겨진 작업 표시줄도 자동 숨김으로 전환합니다. 원래 상태는 먼저 복구 저널에 기록되며, watchdog이나 `--restore`가 복원합니다.

### 명령줄

| 인수 | 효과 |
| :--- | :--- |
| *(없음)* | 단일 인스턴스 잠금 획득, 보류 중 저널 복구, 설정 로드, 독 실행 |
| `--settings` | 설정 창만 열기; 닫으면 종료 |
| `--restore` | 작업 표시줄/플라이아웃 복구 저널 재생 후 종료 |
| `--extract-icons` | stdin/stdout로 구동되는 아이콘 추출 워커 |
| `--software-render` | 이 실행에서 소프트웨어 렌더링 강제 |
| `--update*` / `action=update*` | 인앱 업데이터가 처리하는 업데이트 토스트 활성화 인수 |

파일 관리자나 패널 시작 모드는 없습니다.

### 데이터 저장 위치

모든 것은 `%LOCALAPPDATA%\OpenTaskbar\` 아래에 있습니다.

| 경로 | 내용 |
| :--- | :--- |
| `settings.json` | 기본 설정, 독 지오메트리, 고정 항목, 위젯 ID, 프로필 |
| `widget-data.json` | Quick Notes, 복구 가능한 노트 초안, Todo 작업, File Drop 경로 참조 |
| `log.txt` | 진단 정보; `log.old.txt`로 순환 |
| `Themes\` | 설치된 테마 팩 |
| `secrets\` | DPAPI로 보호된 제공업체 자격 증명 |
| `rust-cache\icon-cache\` | 추출된 아이콘 |
| `taskbar-state.txt`, `flyout-positions.txt` | 복구 저널 |
| `OpenTaskbarWatchdog.exe` | 충돌 복구를 위해 앱 EXE에서 추출된 런타임 watchdog |

알 수 없는 설정 키는 저장 시 보존되고, 잘못된 JSON은 기본값을 복원하기 전에 백업되며, 비밀 정보는 로그나 `.otbackup` 아카이브에 기록되지 않습니다. 오래된 별도 폴더 레이아웃은 은퇴했습니다. 마이그레이션하려면 전체 백업을 가져오세요.

### 위젯 카탈로그

내장 카탈로그는 `crates/opentaskbar-app/src/widgets/registry.rs`에서 생성되며 43장의 카드를 포함합니다. 시간 및 날씨(시계 및 날짜, Prayer, 날씨, 하루 진행, 스톱워치, 카운트다운), 시스템 및 하드웨어(시스템 통계, 네트워크 속도, 배터리, 블루투스 배터리, 저장소), AI 할당량(Claude, Codex, OpenCode, Copilot, DeepSeek, Ollama, Kimi, OpenRouter, Cursor), 미디어 및 컨트롤(미디어, 오디오, 빠른 설정, 키보드 레이아웃), 생산성(집중, 스크린샷, Quick Notes, Todo, File Drop, 클립보드 기록, Email), 금융(통화, 암호화폐, 주식 시장), 개발자(Git Status, GitHub Activity, Resend, Linear, Supabase, GitHub Notifications, GitHub Activity, GitHub Overview, LeetCode). Folder Stacks와 App Groups는 독 전용 도우미이며 카탈로그 카드가 아닙니다. 바탕 화면 표시는 독 칩이 없는 셸 동작입니다. 사용자 지정 위젯은 별도의 로컬 프로세스로 실행되며 카탈로그에 동적으로 추가됩니다.

### 코드 레이아웃

| 크레이트 | 책임 |
| :--- | :--- |
| `opentaskbar-core` | 설정 스키마, i18n(15개 카탈로그), 경로, 로깅, 결정적 로직 |
| `opentaskbar-shell` | 작업 표시줄 저널, AppBar 예약, 플라이아웃 재배치, watchdog |
| `opentaskbar-app` | DirectComposition 독 및 GPUI 설정 UI, 위젯 카탈로그, Win32 플랫폼 계층 |

번들 리소스는 `resources/fonts/`, `resources/assets/`, `resources/themes/`에 있습니다. 루트에는 `packaging/msix/`, `tools/watchdog/`도 포함됩니다. 사용자 가이드는 `docs/guides/`, 엔지니어링 노트는 `docs/development/`에 있습니다. CI는 `.github/workflows/`에 있습니다. `ci.yml`(fmt, clippy, 테스트, 디버그 빌드, x86 검사, MSRV, 의존성 정책, 소스 및 로케일 게이트)과 `release.yml`(SLSA 증명 패키징 및 선택적 VirusTotal 스캔)입니다.

### 기능 플래그

플래그는 `DockSettings.extra`에서 읽습니다. 기본값은 코드와 일치합니다.

| 플래그 | 기본값 | 효과 |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | 레지스트리 검색 및 트레이 스트립은 네이티브 트레이를 건드리지 않습니다 |
| `native_flyout_reposition` | `true` | 세대 취소 시작/검색/알림 센터 위치 지정; `false`는 저널 전용 레거시 위치 지정을 사용합니다 |
| `enable_vertical_dock` | `true` | 왼쪽/오른쪽 가장자리 활성화; `false`는 아래쪽을 강제합니다 |

테마 편집기, 벤더 배터리 읽기, AI 로그인 흐름은 항상 사용할 수 있습니다. 설정 플래그로 게이트되지 않습니다.

</details>
