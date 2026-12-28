//! Exact `Design/Icons/Brand.xaml` AI provider vector logos rendered natively via Direct2D
//! `ID2D1PathGeometry` (zero external SVG crate dependencies, crisp at any DPI).
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    D2D1_FILL_MODE_ALTERNATE, D2D1_FILL_MODE_WINDING,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_QUADRATIC_BEZIER_SEGMENT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, ID2D1Factory1,
    ID2D1PathGeometry, ID2D1RenderTarget, ID2D1StrokeStyle,
};
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use super::Rgb;

/// Minimal four-corner screen capture viewfinder icon (24x24 viewBox, filled 2px corner brackets).
pub const SCREENSHOT_CAPTURE_PATH: &str = "F1 \
M3 8.5V5.5C3 4.12 4.12 3 5.5 3H8.5V5H5.5C5.22 5 5 5.22 5 5.5V8.5H3Z \
M15.5 3H18.5C19.88 3 21 4.12 21 5.5V8.5H19V5.5C19 5.22 18.78 5 18.5 5H15.5V3Z \
M21 15.5V18.5C21 19.88 19.88 21 18.5 21H15.5V19H18.5C18.78 19 19 18.78 19 18.5V15.5H21Z \
M8.5 21H5.5C4.12 21 3 19.88 3 18.5V15.5H5V18.5C5 18.78 5.22 19 5.5 19H8.5V21Z";

/// Twitch glitch mark (24x24 viewBox): speech-bubble silhouette with two eye cut-outs.
pub const TWITCH_PATH: &str = "F0 \
M3 2 L19 2 L21 5 L21 15 L16 20 L13 20 L10 23 L10 20 L3 20 Z \
M8 7 L10 7 L10 14 L8 14 Z \
M13 7 L15 7 L15 14 L13 14 Z";

/// GitHub Octicon `git-pull-request` (16x16 viewBox, alternate fill for hollow nodes).
pub const GITHUB_PR_PATH: &str = "F0 \
M 1.5 3.25 a 2.25 2.25 0 1 1 3 2.122 v 5.256 a 2.251 2.251 0 1 1 -1.5 0 V 5.372 A 2.25 2.25 0 0 1 1.5 3.25 Z \
m 5.677 -0.177 L 9.573 0.677 A 0.25 0.25 0 0 1 10 0.854 V 2.5 h 1 A 2.5 2.5 0 0 1 13.5 5 v 5.628 a 2.251 2.251 0 1 1 -1.5 0 V 5 a 1 1 0 0 0 -1 -1 h -1 v 1.646 a 0.25 0.25 0 0 1 -0.427 0.177 L 7.177 3.427 a 0.25 0.25 0 0 1 0 -0.354 Z \
M 3.75 2.5 a 0.75 0.75 0 1 0 0 1.5 a 0.75 0.75 0 0 0 0 -1.5 Z \
m 0 9.5 a 0.75 0.75 0 1 0 0 1.5 a 0.75 0.75 0 0 0 0 -1.5 Z \
m 8.25 0.75 a 0.75 0.75 0 1 0 1.5 0 a 0.75 0.75 0 0 0 -1.5 0 Z";

/// GitHub Octicon `issue-opened` (16x16 viewBox, ring with center dot).
pub const GITHUB_ISSUE_PATH: &str = "F0 \
M 8 9.5 a 1.5 1.5 0 1 0 0 -3 a 1.5 1.5 0 0 0 0 3 Z \
M 8 0 a 8 8 0 1 1 0 16 A 8 8 0 0 1 8 0 Z \
M 1.5 8 a 6.5 6.5 0 1 0 13 0 a 6.5 6.5 0 0 0 -13 0 Z";

/// GitHub Octicon `star-fill` (16x16 viewBox).
pub const GITHUB_STAR_PATH: &str = "F1 \
M 8 0.25 a 0.75 0.75 0 0 1 0.673 0.418 l 1.882 3.815 l 4.21 0.612 a 0.75 0.75 0 0 1 0.416 1.279 l -3.046 2.97 l 0.719 4.192 a 0.751 0.751 0 0 1 -1.088 0.791 L 8 12.347 l -3.766 1.98 a 0.75 0.75 0 0 1 -1.088 -0.79 l 0.72 -4.194 L 0.818 6.374 a 0.75 0.75 0 0 1 0.416 -1.28 l 4.21 -0.611 L 7.327 0.668 A 0.75 0.75 0 0 1 8 0.25 Z";

/// GitHub Octicon `git-branch` (16x16 viewBox, alternate fill for hollow nodes).
pub const GIT_BRANCH_PATH: &str = "F0 \
M 9.5 3.25 a 2.25 2.25 0 1 1 3 2.122 V 6 A 2.5 2.5 0 0 1 10 8.5 H 6 a 1 1 0 0 0 -1 1 v 1.128 a 2.251 2.251 0 1 1 -1.5 0 V 5.372 a 2.25 2.25 0 1 1 1.5 0 v 1.836 A 2.493 2.493 0 0 1 6 7 h 4 a 1 1 0 0 0 1 -1 v -0.628 A 2.25 2.25 0 0 1 9.5 3.25 Z \
M 4.25 2.5 a 0.75 0.75 0 1 0 0 1.5 a 0.75 0.75 0 0 0 0 -1.5 Z \
m 0 9.5 a 0.75 0.75 0 1 0 0 1.5 a 0.75 0.75 0 0 0 0 -1.5 Z \
m 7.5 -9.5 a 0.75 0.75 0 1 0 0 1.5 a 0.75 0.75 0 0 0 0 -1.5 Z";

/// Kick iconic block-pixel `K` mark (24x24 viewBox, exact 8x9 unit geometry).
pub const KICK_PATH: &str = "F1 \
M2 0.75 H9.5 V5.75 H12 V3.25 H14.5 V0.75 H22 \
V8.25 H19.5 V10.75 H17 V13.25 H19.5 V15.75 H22 \
V23.25 H14.5 V20.75 H12 V18.25 H9.5 V23.25 H2 Z";

/// Instagram camera glyph (24x24 viewBox, alternate fill for rounded frame, lens ring and flash dot).
pub const SOCIAL_INSTAGRAM_PATH: &str = "F0 \
M7.8 2h8.4C19.4 2 22 4.6 22 7.8v8.4c0 3.2-2.6 5.8-5.8 5.8H7.8C4.6 22 2 19.4 2 16.2V7.8C2 4.6 4.6 2 7.8 2Z \
M7.8 4.2C5.8 4.2 4.2 5.8 4.2 7.8v8.4c0 2 1.6 3.6 3.6 3.6h8.4c2 0 3.6-1.6 3.6-3.6V7.8c0-2-1.6-3.6-3.6-3.6H7.8Z \
M12 7.2A4.8 4.8 0 1 1 12 16.8A4.8 4.8 0 1 1 12 7.2Z \
M12 9.2A2.8 2.8 0 1 0 12 14.8A2.8 2.8 0 1 0 12 9.2Z \
M17.2 5.6A1.1 1.1 0 1 1 17.2 7.8A1.1 1.1 0 1 1 17.2 5.6Z";

/// X (Twitter) official geometric mark (24x24 viewBox, alternate fill for inner hollow stroke).
pub const SOCIAL_X_PATH: &str = "F0 \
M18.9 1.15h3.68l-8.04 9.19L24 22.85h-7.4l-5.8-7.58-6.64 7.58H0.47l8.6-9.83L0 1.15h7.6l5.24 6.93z \
M17.61 20.64h2.04L6.49 3.24H4.3z";

/// Exact `StreamGeometry` path data from `Design/Icons/Brand.xaml`.
pub fn brand_path_data(provider_id: &str) -> Option<&'static str> {
    match provider_id {
        "twitch" | "social_twitch" => Some(TWITCH_PATH),
        "kick" | "social_kick" => Some(KICK_PATH),
        "social_instagram" => Some(SOCIAL_INSTAGRAM_PATH),
        "social_x" => Some(SOCIAL_X_PATH),
        "aiusage_claude" => Some(
            "F1 m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z",
        ),
        "aiusage_codex" => Some(
            "F0 M8.086.457a 6.105 6.105 0 0 1 3.046 -.415c1.333.153 2.521.72 3.564 1.7a .117 .117 0 0 0 .107 .029c1.408-.346 2.762-.224 4.061.366l.063.03.154.076c1.357.703 2.33 1.77 2.918 3.198.278.679.418 1.388.421 2.126a 5.655 5.655 0 0 1 -.18 1.631 .167 .167 0 0 0 .04 .155 5.982 5.982 0 0 1 1.578 2.891c.385 1.901-.01 3.615-1.183 5.14l-.182.22a 6.063 6.063 0 0 1 -2.934 1.851 .162 .162 0 0 0 -.108 .102c-.255.736-.511 1.364-.987 1.992-1.199 1.582-2.962 2.462-4.948 2.451-1.583-.008-2.986-.587-4.21-1.736a .145 .145 0 0 0 -.14 -.032c-.518.167-1.04.191-1.604.185a 5.924 5.924 0 0 1 -2.595 -.622 6.058 6.058 0 0 1 -2.146 -1.781c-.203-.269-.404-.522-.551-.821a 7.74 7.74 0 0 1 -.495 -1.283 6.11 6.11 0 0 1 -.017 -3.064 .166 .166 0 0 0 .008 -.074 .115 .115 0 0 0 -.037 -.064 5.958 5.958 0 0 1 -1.38 -2.202 5.196 5.196 0 0 1 -.333 -1.589 6.915 6.915 0 0 1 .188 -2.132c.45-1.484 1.309-2.648 2.577-3.493.282-.188.55-.334.802-.438.286-.12.573-.22.861-.304a .129 .129 0 0 0 .087 -.087A 6.016 6.016 0 0 1 5.635 2.31C6.315 1.464 7.132.846 8.086.457zm-.804 7.85a .848 .848 0 0 0 -1.473 .842l1.694 2.965-1.688 2.848a .849 .849 0 0 0 1.46 .864l1.94-3.272a .849 .849 0 0 0 .007 -.854l-1.94-3.393zm5.446 6.24a .849 .849 0 0 0 0 1.695h4.848a .849 .849 0 0 0 0 -1.696h-4.848z",
        ),
        "aiusage_opencode" => Some("F0 M16 6H8v12h8V6zm4 16H4V2h16v20z"),
        "aiusage_copilot" => Some(
            "F1 M23.922 16.997C23.061 18.492 18.063 22.02 12 22.02 5.937 22.02.939 18.492.078 16.997A.641.641 0 0 1 0 16.741v-2.869a.883.883 0 0 1 .053-.22c.372-.935 1.347-2.292 2.605-2.656.167-.429.414-1.055.644-1.517a10.098 10.098 0 0 1-.052-1.086c0-1.331.282-2.499 1.132-3.368.397-.406.89-.717 1.474-.952C7.255 2.937 9.248 1.98 11.978 1.98c2.731 0 4.767.957 6.166 2.093.584.235 1.077.546 1.474.952.85.869 1.132 2.037 1.132 3.368 0 .368-.014.733-.052 1.086.23.462.477 1.088.644 1.517 1.258.364 2.233 1.721 2.605 2.656a.841.841 0 0 1 .053.22v2.869a.641.641 0 0 1-.078.256Zm-11.75-5.992h-.344a4.359 4.359 0 0 1-.355.508c-.77.947-1.918 1.492-3.508 1.492-1.725 0-2.989-.359-3.782-1.259a2.137 2.137 0 0 1-.085-.104L4 11.746v6.585c1.435.779 4.514 2.179 8 2.179 3.486 0 6.565-1.4 8-2.179v-6.585l-.098-.104s-.033.045-.085.104c-.793.9-2.057 1.259-3.782 1.259-1.59 0-2.738-.545-3.508-1.492a4.359 4.359 0 0 1-.355-.508Zm2.328 3.25c.549 0 1 .451 1 1v2c0 .549-.451 1-1 1-.549 0-1-.451-1-1v-2c0-.549.451-1 1-1Zm-5 0c.549 0 1 .451 1 1v2c0 .549-.451 1-1 1-.549 0-1-.451-1-1v-2c0-.549.451-1 1-1Zm3.313-6.185c.136 1.057.403 1.913.878 2.497.442.544 1.134.938 2.344.938 1.573 0 2.292-.337 2.657-.751.384-.435.558-1.15.558-2.361 0-1.14-.243-1.847-.705-2.319-.477-.488-1.319-.862-2.824-1.025-1.487-.161-2.192.138-2.533.529-.269.307-.437.808-.438 1.578v.021c0 .265.021.562.063.893Zm-1.626 0c.042-.331.063-.628.063-.894v-.02c-.001-.77-.169-1.271-.438-1.578-.341-.391-1.046-.69-2.533-.529-1.505.163-2.347.537-2.824 1.025-.462.472-.705 1.179-.705 2.319 0 1.211.175 1.926.558 2.361.365.414 1.084.751 2.657.751 1.21 0 1.902-.394 2.344-.938.475-.584.742-1.44.878-2.497Z",
        ),
        "aiusage_kimi" => {
            Some("M3,4 L7,4 L7,12 L15,4 L21,4 L13,12 L21,21 L15,21 L9,15 L7,17 L7,21 L3,21 Z")
        }
        "aiusage_ollama" => Some(
            "M4,22 L5,16 Q3,13 5,10 L6,8 Q4,1 7,1 Q9,1 10,7 L13,7 Q14,1 16,1 Q19,2 16,9 L20,12 Q22,16 17,17 L14,17 L14,22 Z",
        ),
        "aiusage_deepseek" => Some(
            "F1 M23.748 4.651c-.254-.124-.364.113-.512.233-.051.04-.094.09-.137.137-.372.397-.806.657-1.373.626-.829-.046-1.537.214-2.163.848-.133-.782-.575-1.248-1.247-1.548-.352-.155-.708-.311-.955-.65-.172-.24-.219-.509-.305-.774-.055-.16-.11-.323-.293-.35-.2-.031-.278.136-.356.276-.313.572-.434 1.202-.422 1.84.027 1.436.633 2.58 1.838 3.393.137.094.172.187.129.323-.082.28-.18.553-.266.833-.055.179-.137.218-.328.14a5.5 5.5 0 0 1-1.737-1.179c-.857-.828-1.631-1.743-2.597-2.46a12 12 0 0 0-.689-.47c-.985-.957.13-1.743.387-1.836.27-.098.094-.433-.778-.428-.872.003-1.67.295-2.687.685a3 3 0 0 1-.465.136 9.6 9.6 0 0 0-2.883-.101c-1.885.21-3.39 1.1-4.497 2.622C.082 8.776-.231 10.854.152 13.02c.403 2.284 1.568 4.175 3.36 5.653 1.857 1.533 3.997 2.284 6.438 2.14 1.482-.085 3.132-.284 4.994-1.86.47.234.962.328 1.78.398.629.058 1.235-.031 1.705-.129.735-.155.684-.836.418-.961-2.155-1.004-1.682-.595-2.112-.926 1.095-1.295 2.768-3.598 3.284-6.733.05-.346.115-.834.108-1.114-.004-.171.035-.238.23-.257a4.2 4.2 0 0 0 1.545-.475c1.397-.763 1.96-2.016 2.093-3.517.02-.23-.004-.467-.247-.588M11.58 18.168c-2.088-1.642-3.101-2.183-3.52-2.16-.39.024-.32.472-.234.763.09.288.207.487.371.74.114.167.192.416-.113.603-.673.416-1.842-.14-1.897-.168-1.361-.801-2.5-1.86-3.301-3.306-.775-1.393-1.225-2.888-1.299-4.482-.02-.385.094-.522.477-.592a4.7 4.7 0 0 1 1.53-.038c2.131.311 3.946 1.264 5.467 2.774.868.86 1.525 1.887 2.202 2.89.72 1.066 1.494 2.082 2.48 2.915.348.291.626.513.892.677-.802.09-2.14.109-3.055-.615zm1.001-6.44a.306.306 0 0 1 .415-.287.3.3 0 0 1 .113.074.3.3 0 0 1 .086.214c0 .17-.136.307-.308.307a.303.303 0 0 1-.306-.307m3.11 1.596c-.2.081-.4.151-.591.16a1.25 1.25 0 0 1-.798-.254c-.274-.23-.47-.358-.551-.758a1.7 1.7 0 0 1 .015-.588c.07-.327-.007-.537-.238-.727-.188-.156-.426-.199-.689-.199a.6.6 0 0 1-.254-.078.253.253 0 0 1-.114-.358 1 1 0 0 1 .192-.21c.356-.202.767-.136 1.146.016.352.144.618.408 1.001.782.392.451.462.576.685.915.176.264.336.536.446.848.066.194-.02.353-.25.45",
        ),
        "aiusage_openrouter" => Some(
            "F1 M16.778 1.844v1.919q-.569-.026-1.138-.032-.708-.008-1.415.037c-1.93.126-4.023.728-6.149 2.237-2.911 2.066-2.731 1.95-4.14 2.75-.396.223-1.342.574-2.185.798-.841.225-1.753.333-1.751.333v4.229s.768.108 1.61.333c.842.224 1.789.575 2.185.799 1.41.798 1.228.683 4.14 2.75 2.126 1.509 4.22 2.11 6.148 2.236.88.058 1.716.041 2.555.005v1.918l7.222-4.168-7.222-4.17v2.176c-.86.038-1.611.065-2.278.021-1.364-.09-2.417-.357-3.979-1.465-2.244-1.593-2.866-2.027-3.68-2.508.889-.518 1.449-.906 3.822-2.59 1.56-1.109 2.614-1.377 3.978-1.466.667-.044 1.418-.017 2.278.02v2.176L24 6.014Z",
        ),
        "aiusage_cursor" => Some(
            "F1 M11.503 .131 1.891 5.678a .84 .84 0 0 0 -.42 .726v11.188c 0 .3 .162 .575 .42 .724l9.609 5.55a 1 1 0 0 0 .998 0l9.61 -5.55a .84 .84 0 0 0 .42 -.724V6.404a .84 .84 0 0 0 -.42 -.726L12.497 .131a 1.01 1.01 0 0 0 -.996 0M2.657 6.338h18.55c .263 0 .43 .287 .297 .515L12.23 22.918c -.062 .107 -.229 .064 -.229 -.06V12.335a .59 .59 0 0 0 -.295 -.51l-9.11 -5.257c -.109 -.063 -.064 -.23 .061 -.23",
        ),
        "dev_resend" => Some(
            "F0 M4 3H14C18 3 20 5 20 9C20 12 18 14 15 14L21 21H16L10 14H8V21H4Z M8 7V10H14C15 10 16 9.5 16 8.5C16 7.5 15 7 14 7Z",
        ),
        "dev_linear" => Some(
            "F1 M24 12A12 12 0 0 0 0.6 8.2L15.8 23.4A12 12 0 0 0 24 12Z M0 10.5C-0.2 12 -0.1 13.2 0.2 14.5L9.5 23.8C10.7 24.1 12.2 24.1 13.5 24Z M1.3 17.9A12 12 0 0 0 6.1 22.7Z",
        ),
        "dev_supabase" => Some(
            "F1 M12.7 1.8C12.9 0.7 11.5 0.1 10.8 1L1.8 12.5C1.1 13.4 1.8 14.6 2.9 14.6H10V22C10 23.1 11.4 23.6 12.1 22.7L22.1 10C22.8 9.1 22.2 7.8 21 7.8H13Z",
        ),
        "dev_github_notifications"
        | "dev_github_activity"
        | "dev_github_overview"
        | "githubactivity" => Some(
            "F1 M12 0C5.37 0 0 5.37 0 12C0 17.3 3.44 21.8 8.21 23.39C8.81 23.5 9.03 23.13 9.03 22.81V20.58C5.67 21.31 4.97 19.16 4.97 19.16C4.42 17.77 3.63 17.4 3.63 17.4C2.54 16.66 3.71 16.67 3.71 16.67C4.91 16.75 5.55 17.9 5.55 17.9C6.62 19.73 8.35 19.2 9.03 18.89C9.14 18.12 9.45 17.6 9.79 17.3C7.11 17 4.29 15.96 4.29 11.35C4.29 10.04 4.76 8.97 5.53 8.13C5.4 7.83 4.99 6.61 5.64 4.96C5.64 4.96 6.65 4.64 8.94 6.19C10.86 5.66 13.14 5.66 15.06 6.19C17.35 4.64 18.36 4.96 18.36 4.96C19.01 6.61 18.6 7.83 18.47 8.13C19.24 8.97 19.71 10.04 19.71 11.35C19.71 15.97 16.89 17 14.2 17.3C14.64 17.68 15.02 18.4 15.02 19.53V22.81C15.02 23.13 15.24 23.51 15.85 23.39C20.6 21.8 24 17.3 24 12C24 5.37 18.63 0 12 0Z",
        ),
        "gitstatus" => Some(GIT_BRANCH_PATH),
        "dev_leetcode" => Some(
            "F1 M13.4 1L5.1 9.2C2.1 12.2 2.1 16.9 5.1 19.9L7.3 22.1C9.8 24.6 13.9 24.6 16.4 22.1L19 19.5L16.8 17.3L14.2 19.9C12.9 21.2 10.8 21.2 9.5 19.9L7.3 17.7C5.5 15.9 5.5 13.2 7.3 11.4L9.1 9.6C11 7.8 13 7.9 14.6 9.4L17.1 11.9L19.3 9.7L16.8 7.2C15.4 5.8 13.6 5 11.7 5.1L15.6 3.2Z M10.5 13H22V16H10.5Z",
        ),
        "dev_plausible" => Some(
            "F0 M4 21V9.5C4 5.36 7.36 2 11.5 2H13.5C17.64 2 21 5.36 21 9.5C21 13.64 17.64 17 13.5 17H9V21H4Z M9 12.5H13.2C14.86 12.5 16.2 11.16 16.2 9.5C16.2 7.84 14.86 6.5 13.2 6.5H11.5C10.12 6.5 9 7.62 9 9V12.5Z",
        ),
        "dev_datafast" => Some(
            "F1 M3 15.5C3 14.67 3.67 14 4.5 14H7.5C8.33 14 9 14.67 9 15.5V21H3V15.5Z M10 10.5C10 9.67 10.67 9 11.5 9H14.5C15.33 9 16 9.67 16 10.5V21H10V10.5Z M17 4.5C17 3.67 17.67 3 18.5 3H20.5C21.33 3 22 3.67 22 4.5V21H17V4.5Z M3.5 10.2L12.8 3.2L11.6 7.1L15.2 6.3L6.2 12.8L7.4 9.1L3.5 10.2Z",
        ),
        "dev_dub" => Some(
            "F1 M9.5 6H7C3.69 6 1 8.69 1 12C1 15.31 3.69 18 7 18H9.5V15H7C5.34 15 4 13.66 4 12C4 10.34 5.34 9 7 9H9.5V6Z M14.5 6H17C20.31 6 23 8.69 23 12C23 15.31 20.31 18 17 18H14.5V15H17C18.66 15 20 13.66 20 12C20 10.34 18.66 9 17 9H14.5V6Z M7.5 10.5H16.5V13.5H7.5V10.5Z",
        ),
        "social_youtube" => Some(
            "F0 M23.5 6.2a 3.02 3.02 0 0 0 -2.12 -2.14C19.5 3.55 12 3.55 12 3.55s-7.5 0-9.38.51A 3.02 3.02 0 0 0 .5 6.2C0 8.07 0 12 0 12s0 3.93.5 5.81a 3.02 3.02 0 0 0 2.12 2.14c1.88.5 9.38.5 9.38.5s7.5 0 9.38-.5a 3.02 3.02 0 0 0 2.12 -2.14C24 15.93 24 12 24 12s0-3.93-.5-5.81ZM9.55 15.57V8.43L15.82 12l-6.27 3.57Z",
        ),
        "fin_total_revenue" => Some(
            "F1 M3 18.5V14.5H6.5V18.5H3Z M9 18.5V11H12.5V18.5H9Z M15 18.5V7.5H18.5V18.5H15Z M2 20H22V22H2V20Z M4 10.5L10 6.5L14 8.5L20 3.5V7H22V1.5H16.5V3.5H18.6L13.7 6.8L9.8 4.8L3 9.2L4 10.5Z",
        ),
        "fin_stripe" => Some(
            "F1 M13.976 9.15c-2.172-.806-3.356-1.426-3.356-2.409 0-.831.683-1.305 1.901-1.305 2.227 0 4.515.858 6.09 1.631l.89-5.494C18.252.975 15.697 0 12.165 0 9.667 0 7.589.654 6.104 1.872 4.56 3.147 3.757 4.992 3.757 7.218c0 4.039 2.467 5.76 6.476 7.219 2.585.92 3.445 1.574 3.445 2.583 0 .98-.84 1.545-2.354 1.545-1.875 0-4.965-.921-6.99-2.109l-.9 5.555C5.175 22.99 8.385 24 11.714 24c2.641 0 4.843-.624 6.328-1.813 1.664-1.305 2.525-3.236 2.525-5.732 0-4.128-2.524-5.851-6.591-7.305Z",
        ),
        "fin_polar" => Some(
            "F0 M12 1A11 11 0 1 0 12 23A11 11 0 1 0 12 1Z M12 4.5A7.5 7.5 0 1 1 12 19.5A7.5 7.5 0 1 1 12 4.5Z M12 6.5L13.6 10.4L17.5 12L13.6 13.6L12 17.5L10.4 13.6L6.5 12L10.4 10.4Z",
        ),
        "fin_lemon_squeezy" => Some(
            "F1 M18.8 5.2C15.8 2.2 10.5 2.4 6.8 6.1C3.1 9.8 2.9 15.1 5.9 18.1C8.9 21.1 14.2 20.9 17.9 17.2C21.6 13.5 21.8 8.2 18.8 5.2ZM16.4 15.7C13.7 18.4 9.7 18.7 7.4 16.4C5.1 14.1 5.4 10.1 8.1 7.4C10.8 4.7 14.8 4.4 17.1 6.7C19.4 9 19.1 13 16.4 15.7ZM19.5 3.5L22 2L20.5 4.5L19.5 3.5ZM2 22L4.5 19.5L3.5 18.5L2 22Z",
        ),
        "fin_paddle" => Some(
            "F0 M5 2H14.5C18.64 2 22 5.36 22 9.5C22 13.64 18.64 17 14.5 17H9.5V22H5V2ZM9.5 6.5V12.5H14.3C16.07 12.5 17.5 11.16 17.5 9.5C17.5 7.84 16.07 6.5 14.3 6.5H9.5Z",
        ),
        "fin_gumroad" => Some(
            "F0 M12 2C6.48 2 2 6.48 2 12C2 17.52 6.48 22 12 22C17.52 22 22 17.52 22 12V10.5H12V14.5H17.3C16.6 16.55 14.55 18 12 18C8.69 18 6 15.31 6 12C6 8.69 8.69 6 12 6C13.66 6 15.16 6.67 16.24 7.76L19.07 4.93C17.26 3.12 14.76 2 12 2Z",
        ),
        "fin_dodo" => Some(
            "F0 M4 3H13C18.52 3 22 6.8 22 12C22 17.2 18.52 21 13 21H4V3ZM8.5 7V17H12.8C15.9 17 17.5 15.05 17.5 12C17.5 8.95 15.9 7 12.8 7H8.5Z",
        ),
        "fin_shopify" => Some(
            "F0 M18.8 6.2L17.4 6.1C17.1 3.7 15.2 2 12.8 2C10.9 2 9.4 3.1 8.7 4.7L6.3 5.4L4 21.5L16.8 23L20.8 21.8L18.8 6.2ZM12.8 3.9C14.1 3.9 15.1 4.8 15.4 6L10.3 5.6C10.8 4.6 11.7 3.9 12.8 3.9ZM11.9 18.2C10.5 18.2 9.3 17.7 8.5 17L9.3 15.1C10 15.6 10.9 16 11.8 16C12.7 16 13.3 15.6 13.3 15C13.3 14.3 12.7 14 11.5 13.5C9.8 12.9 8.8 12 8.8 10.4C8.8 8.7 10.2 7.5 12.3 7.5C13.4 7.5 14.3 7.8 15 8.2L14.2 10.1C13.6 9.8 12.9 9.5 12.2 9.5C11.4 9.5 11 9.9 11 10.4C11 11 11.6 11.3 12.8 11.8C14.5 12.4 15.5 13.3 15.5 14.9C15.5 16.9 14.1 18.2 11.9 18.2Z",
        ),
        _ => None,
    }
}

/// Vector silhouette (24x24 viewBox) for supported Crypto widget assets.
#[must_use]
pub fn crypto_brand_path(symbol: &str) -> Option<&'static str> {
    match symbol.trim().to_ascii_uppercase().as_str() {
        // Bitcoin (B with vertical strokes)
        "BTC" => Some(
            "F0 M9 2H11V4.5H13V2H15V4.6C17.4 5.1 19 6.7 19 9C19 10.6 18.1 11.9 16.7 12.6C18.5 13.3 19.6 14.8 19.6 16.7C19.6 19.3 17.7 21 15 21.4V23.5H13V21.5H11V23.5H9V21.5H6V19H8V5H6V2.5H9V2Z M11 7V11.2H14C15.2 11.2 16 10.4 16 9.1C16 7.8 15.2 7 14 7H11Z M11 13.6V18.8H14.5C15.9 18.8 16.7 17.9 16.7 16.2C16.7 14.5 15.9 13.6 14.5 13.6H11Z",
        ),
        // Ethereum (diamond)
        "ETH" => Some(
            "F1 M12 1.5L5.2 12.4L12 16.4L18.8 12.4L12 1.5Z M5.2 13.9L12 22.5L18.8 13.9L12 17.9L5.2 13.9Z",
        ),
        // Solana (three slanted bars)
        "SOL" => Some(
            "F1 M5.2 6.5L7.4 4.3H20.5L18.3 6.5H5.2Z M3.5 13.1L5.7 10.9H18.8L16.6 13.1H3.5Z M5.2 19.7L7.4 17.5H20.5L18.3 19.7H5.2Z",
        ),
        // XRP (crossing arcs)
        "XRP" => Some(
            "F1 M3.5 4H7L12 9.4L17 4H20.5L14.2 10.8C13 12.1 11 12.1 9.8 10.8L3.5 4Z M3.5 20H7L12 14.6L17 20H20.5L14.2 13.2C13 11.9 11 11.9 9.8 13.2L3.5 20Z",
        ),
        // Cardano (starburst dot cluster)
        "ADA" => Some(
            "F1 M12 8.8A3.2 3.2 0 1 0 12 15.2A3.2 3.2 0 1 0 12 8.8Z M12 2A1.7 1.7 0 1 0 12 5.4A1.7 1.7 0 1 0 12 2Z M12 18.6A1.7 1.7 0 1 0 12 22A1.7 1.7 0 1 0 12 18.6Z M3.5 6.8A1.7 1.7 0 1 0 3.5 10.2A1.7 1.7 0 1 0 3.5 6.8Z M20.5 6.8A1.7 1.7 0 1 0 20.5 10.2A1.7 1.7 0 1 0 20.5 6.8Z M3.5 13.8A1.7 1.7 0 1 0 3.5 17.2A1.7 1.7 0 1 0 3.5 13.8Z M20.5 13.8A1.7 1.7 0 1 0 20.5 17.2A1.7 1.7 0 1 0 20.5 13.8Z",
        ),
        // Dogecoin (D with horizontal bar)
        "DOGE" => Some(
            "F0 M6 4H12.8C17.4 4 20.5 7.2 20.5 12C20.5 16.8 17.4 20 12.8 20H6V13.5H4V10.5H6V4Z M9.2 7V10.5H13.5V13.5H9.2V17H12.6C15.5 17 17.2 15.1 17.2 12C17.2 8.9 15.5 7 12.6 7H9.2Z",
        ),
        // BNB (diamond cluster)
        "BNB" => Some(
            "F1 M12 9.4L14.6 12L12 14.6L9.4 12Z M12 4.2L16.7 8.9L15 10.6L12 7.6L9 10.6L7.3 8.9Z M12 19.8L16.7 15.1L15 13.4L12 16.4L9 13.4L7.3 15.1Z M4.2 12L5.9 10.3L7.6 12L5.9 13.7Z M19.8 12L18.1 10.3L16.4 12L18.1 13.7Z",
        ),
        // Avalanche (A-peak + triangle)
        "AVAX" => Some(
            "F1 M11.3 5.5C11.6 4.9 12.4 4.9 12.7 5.5L15 9.6L10.2 18H6C5.3 18 4.9 17.3 5.2 16.7Z M15.8 12.3C16.1 11.7 16.9 11.7 17.2 12.3L19.4 16.7C19.7 17.3 19.3 18 18.6 18H14.3C13.6 18 13.2 17.3 13.5 16.7Z",
        ),
        _ => None,
    }
}

/// Brand accent color for supported Crypto widget assets.
#[must_use]
pub fn crypto_brand_color(symbol: &str) -> Option<Rgb> {
    match symbol.trim().to_ascii_uppercase().as_str() {
        "BTC" => Some((0xf7, 0x93, 0x1a)),
        "ETH" => Some((0x62, 0x7e, 0xea)),
        "SOL" => Some((0x14, 0xf1, 0x95)),
        "XRP" => Some((0x00, 0xaa, 0xe4)),
        "ADA" => Some((0x3b, 0x82, 0xf6)),
        "DOGE" => Some((0xe1, 0xb3, 0x3b)),
        "BNB" => Some((0xf3, 0xba, 0x2f)),
        "AVAX" => Some((0xe8, 0x41, 0x42)),
        _ => None,
    }
}

/// Vector silhouette (24x24 viewBox) for fiat currencies and gold (`USD`, `EUR`, `GBP`, `TRY`, `JPY`, `XAU`).
#[must_use]
pub fn currency_brand_path(code: &str) -> Option<&'static str> {
    let base = code.split('/').next().unwrap_or(code).trim();
    match base.to_ascii_uppercase().as_str() {
        "USD" | "CAD" | "AUD" => Some(
            "F1 M11 3H13V5.2C15.1 5.5 16.7 6.8 17 8.8H14.6C14.3 7.7 13.4 7.1 12.1 7.1C10.6 7.1 9.6 7.8 9.6 8.9C9.6 9.9 10.4 10.5 12.3 10.9C15.2 11.6 17.2 12.6 17.2 15.1C17.2 17.3 15.5 18.7 13 19V21H11V19C8.6 18.6 7 17.2 6.8 15H9.2C9.4 16.3 10.5 17.1 12.1 17.1C13.7 17.1 14.8 16.4 14.8 15.2C14.8 14.1 14 13.5 11.9 13C9.2 12.3 7.2 11.4 7.2 9C7.2 6.9 8.8 5.5 11 5.2V3Z",
        ),
        "EUR" => Some(
            "F1 M17.2 7.4C15.9 6.3 14.3 5.7 12.6 5.7C9.7 5.7 7.5 7.4 6.9 10H14.8V11.8H6.7C6.65 12.1 6.65 12.4 6.7 12.7H13.6V14.5H7.1C7.8 16.9 9.9 18.3 12.6 18.3C14.3 18.3 15.9 17.7 17.2 16.6V19.1C15.8 19.9 14.3 20.4 12.4 20.4C8.4 20.4 5.5 18 4.8 14.5H3V12.7H4.5C4.45 12.4 4.45 12.1 4.5 11.8H3V10H4.7C5.4 6.2 8.4 3.6 12.5 3.6C14.3 3.6 15.9 4.1 17.2 4.9V7.4Z",
        ),
        "GBP" => Some(
            "F1 M16.8 17.8V20H6.2V18.1C7.4 17.1 8 15.8 8 14.2V13H6V11.1H8V9.2C8 6 10.2 3.8 13.3 3.8C15.3 3.8 16.8 4.6 17.7 5.8L15.9 7.3C15.2 6.4 14.3 5.9 13.3 5.9C11.5 5.9 10.4 7.2 10.4 9.2V11.1H14.8V13H10.4V14.2C10.4 15.6 10 16.8 9.2 17.8H16.8Z",
        ),
        "TRY" => Some(
            "F1 M9.5 4H12V7.2L16.5 5.8V7.8L12 9.2V10.8L16.5 9.4V11.4L12 12.8V17.4C14.8 17 16.8 14.9 17.2 12H19.6C19.1 16.6 15.5 19.8 10.5 20H9.5V13.6L6.5 14.5V12.5L9.5 11.6V10L6.5 10.9V8.9L9.5 8V4Z",
        ),
        "JPY" | "CNY" => Some(
            "F1 M5.5 4H8.3L12 10.2L15.7 4H18.5L13.5 11.8H17V13.6H13.2V15.4H17V17.2H13.2V20H10.8V17.2H7V15.4H10.8V13.6H7V11.8H10.5L5.5 4Z",
        ),
        "RUB" => Some(
            "F0 M8 4H13.8C17.2 4 19.4 6.1 19.4 9.1C19.4 12.1 17.2 14.2 13.8 14.2H10.6V16H15.8V17.8H10.6V20.5H8V17.8H5.8V16H8V14.2H5.8V12.2H8V4Z M10.6 6.2V12H13.6C15.5 12 16.8 10.9 16.8 9.1C16.8 7.3 15.5 6.2 13.6 6.2H10.6Z",
        ),
        "XAU" | "GOLD" => Some("F1 M6.5 9H17.5L20 17H4L6.5 9Z M8.5 6H15.5L16.8 8.2H7.2L8.5 6Z"),
        _ => None,
    }
}

/// Brand medallion color for fiat currencies and gold.
#[must_use]
pub fn currency_brand_color(code: &str) -> Option<Rgb> {
    let base = code.split('/').next().unwrap_or(code).trim();
    match base.to_ascii_uppercase().as_str() {
        "USD" | "CAD" | "AUD" => Some((0x1f, 0x9d, 0x55)),
        "EUR" => Some((0x2e, 0x5b, 0xd8)),
        "GBP" => Some((0x6d, 0x28, 0xd9)),
        "TRY" => Some((0xdc, 0x26, 0x26)),
        "JPY" | "CNY" => Some((0xe1, 0x1d, 0x48)),
        "RUB" => Some((0x3b, 0x82, 0xf6)),
        "XAU" | "GOLD" => Some((0xd9, 0xa5, 0x20)),
        _ => None,
    }
}

/// Resolves a vector logo and brand color for a finance flyout header title
/// (e.g. `"ETH/USD"`, `"USD/TRY"`, `"RUB/TRY"`, `"NVDA"`).
#[must_use]
pub fn finance_hero_logo(title: &str) -> Option<(&'static str, Rgb)> {
    let symbol = title.split('/').next().unwrap_or(title).trim();
    if symbol.is_empty() {
        return None;
    }
    if let Some(path) = crypto_brand_path(symbol) {
        return Some((
            path,
            crypto_brand_color(symbol).unwrap_or((0x62, 0x7e, 0xea)),
        ));
    }
    if let Some(path) = currency_brand_path(symbol) {
        return Some((
            path,
            currency_brand_color(symbol).unwrap_or((0x1f, 0x9d, 0x55)),
        ));
    }
    if let Some(path) = stock_brand_path(symbol) {
        return Some((
            path,
            stock_brand_color(symbol).unwrap_or((0x3b, 0x82, 0xf6)),
        ));
    }
    None
}

/// Vector silhouette (24x24 viewBox) for well-known public stock tickers.
#[must_use]
pub fn stock_brand_path(symbol: &str) -> Option<&'static str> {
    match symbol.trim().to_ascii_uppercase().as_str() {
        "SPOT" => Some(
            "F1 M3 7C8 4 16 4 22 8L20.5 10.4C15 7 8 7 4 9.5ZM4 12C9 9.5 16 10 20 13L18.8 15C14 12.5 9 12 5 14ZM6 16.5C10 14.5 15 15 18 17L17 19C14 17 10 17 7 18.6Z",
        ),
        "AAPL" => Some(
            "F1 M16.4 12.7C16.4 10.2 18.4 8.9 18.5 8.8C17.3 7.1 15.5 6.8 14.9 6.8C13.4 6.6 11.9 7.7 11.1 7.7C10.3 7.7 9.1 6.8 7.8 6.8C6.1 6.8 4.5 7.8 3.7 9.3C1.9 12.4 3.2 17 4.9 19.5C5.8 20.7 6.8 22.1 8.1 22C9.4 21.9 9.9 21.2 11.4 21.2C12.9 21.2 13.4 22 14.7 22C16.1 22 17 20.8 17.8 19.5C18.8 18.1 19.2 16.7 19.2 16.6C19.2 16.5 16.4 15.5 16.4 12.7Z M14 5.1C14.7 4.2 15.2 3 15 1.8C14 1.9 12.7 2.5 12 3.4C11.4 4.1 10.8 5.4 11 6.5C12.1 6.6 13.3 6 14 5.1Z",
        ),
        "MSFT" => Some(
            "F1 M3 3H11.2V11.2H3V3Z M12.8 3H21V11.2H12.8V3Z M3 12.8H11.2V21H3V12.8Z M12.8 12.8H21V21H12.8V12.8Z",
        ),
        "NVDA" => Some(
            "F0 M2 12C4.5 7.8 8.3 5.5 12.6 5.5C16.7 5.5 19.9 7.7 22 11.2C19.6 15.6 15.9 18.5 11.5 18.5C7.3 18.5 4.1 16.1 2 12Z M5.6 12C7.3 14.7 9.5 16 12.1 16C14.9 16 17.2 14.2 18.7 11.4C17.1 9.2 14.9 8 12.3 8C9.6 8 7.3 9.4 5.6 12Z M12.2 10A2 2 0 1 0 12.2 14A2 2 0 1 0 12.2 10Z",
        ),
        "GOOGL" | "GOOG" => Some(
            "F1 M12.2 10.2V14.2H17.8C17.5 16 15.8 18.5 12.2 18.5C8.9 18.5 6.2 15.7 6.2 12C6.2 8.3 8.9 5.5 12.2 5.5C14.1 5.5 15.4 6.3 16.1 7L18.9 4.3C17.1 2.7 14.9 1.8 12.2 1.8C6.6 1.8 2 6.4 2 12C2 17.6 6.6 22.2 12.2 22.2C18.1 22.2 22 18 22 12.2C22 11.5 21.9 10.8 21.8 10.2H12.2Z",
        ),
        "TSLA" => Some(
            "F1 M3 5.5C7.5 4.1 16.5 4.1 21 5.5L20 7.4C16.8 6.4 14.2 6.3 12 7.5C9.8 6.3 7.2 6.4 4 7.4L3 5.5Z M9.5 8.8H14.5L12 21L9.5 8.8Z",
        ),
        "AMD" => Some("F1 M4 4H20V20L15.2 15.2V8.8H8.8L4 4Z M4 14L8.8 9.2V15.2H14.8L10 20H4V14Z"),
        "NFLX" => Some("F1 M6 2H10.2L14 13.6V2H18V22H13.8L10 10.4V22H6V2Z"),
        "META" => Some(
            "F0 M6.8 6C3.9 6 2 8.7 2 12.4C2 15.9 3.7 18 6.3 18C8.3 18 9.7 16.7 11.4 13.9L12 12.9L12.6 13.9C14.3 16.7 15.7 18 17.7 18C20.3 18 22 15.9 22 12.4C22 8.7 20.1 6 17.2 6C15.1 6 13.6 7.5 12 10.1C10.4 7.5 8.9 6 6.8 6Z M6.7 8.8C7.9 8.8 8.9 9.8 10.2 12C8.9 14.2 7.8 15.2 6.5 15.2C5.4 15.2 4.7 14.1 4.7 12.3C4.7 10.2 5.5 8.8 6.7 8.8Z M17.3 8.8C18.5 8.8 19.3 10.2 19.3 12.3C19.3 14.1 18.6 15.2 17.5 15.2C16.2 15.2 15.1 14.2 13.8 12C15.1 9.8 16.1 8.8 17.3 8.8Z",
        ),
        "AMZN" => Some(
            "F1 M3.5 16.2C7.8 19.3 13.8 19.8 18.8 17.6L19.6 19.1C14.1 21.8 7.2 21.2 2.4 17.6L3.5 16.2Z M17.8 15.2L21.8 16.3L20.5 20.2L18.8 19.5L19.5 17.4L17.3 16.8L17.8 15.2Z M12.4 5.5C9.4 5.5 7.4 7.1 7.1 9.4H10C10.2 8.4 11 7.8 12.2 7.8C13.5 7.8 14.2 8.5 14.2 9.6V10.1H11.5C8.5 10.1 6.8 11.4 6.8 13.6C6.8 15.6 8.3 16.9 10.5 16.9C12.2 16.9 13.4 16.2 14.3 15.1L14.6 16.6H17.2V9.8C17.2 7 15.4 5.5 12.4 5.5Z",
        ),
        _ => None,
    }
}

/// Brand accent color for well-known public stock tickers.
#[must_use]
pub fn stock_brand_color(symbol: &str) -> Option<Rgb> {
    match symbol.trim().to_ascii_uppercase().as_str() {
        "SPOT" => Some((0x1d, 0xb9, 0x54)),
        "AAPL" => Some((0xe2, 0xe8, 0xf0)),
        "MSFT" => Some((0x38, 0xbd, 0xf8)),
        "NVDA" => Some((0x76, 0xb9, 0x00)),
        "GOOGL" | "GOOG" => Some((0x42, 0x85, 0xf4)),
        "TSLA" => Some((0xe3, 0x19, 0x37)),
        "AMD" => Some((0xed, 0x1c, 0x24)),
        "NFLX" => Some((0xe5, 0x09, 0x14)),
        "META" => Some((0x06, 0x68, 0xe1)),
        "AMZN" => Some((0xff, 0x99, 0x00)),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
pub enum PathOp {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    QuadTo(f32, f32, f32, f32),
    ArcTo {
        rx: f32,
        ry: f32,
        rot: f32,
        large: bool,
        sweep: bool,
        x: f32,
        y: f32,
    },
    Close,
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\r' | b'\n' | b',' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn has_number(&mut self) -> bool {
        matches!(self.peek(), Some(b'0'..=b'9' | b'.' | b'-' | b'+'))
    }

    fn next_f32(&mut self) -> Option<f32> {
        self.skip_ws();
        let start = self.pos;
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'-' | b'+') {
            self.pos += 1;
        }
        let mut seen_dot = false;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'0'..=b'9' => self.pos += 1,
                b'.' if !seen_dot => {
                    seen_dot = true;
                    self.pos += 1;
                }
                _ => break,
            }
        }
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
            self.pos += 1;
            if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'-' | b'+') {
                self.pos += 1;
            }
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        if self.pos == start {
            return None;
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f32>()
            .ok()
    }

    fn next_flag(&mut self) -> Option<bool> {
        self.skip_ws();
        let b = *self.bytes.get(self.pos)?;
        if b == b'0' || b == b'1' {
            self.pos += 1;
            Some(b == b'1')
        } else {
            None
        }
    }
}

pub fn parse_stream_geometry(data: &str) -> (bool, Vec<PathOp>, usize) {
    let mut p = Parser::new(data);
    let mut winding = true;
    if p.peek() == Some(b'F') {
        p.pos += 1;
        if let Some(flag) = p.next_flag() {
            winding = flag;
        }
    }
    // Hard cap keeps malformed or pathologically long path data from stalling a UI thread.
    const MAX_PATH_OPS: usize = 8192;
    let mut ops = Vec::with_capacity(64);
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    let (mut last_cp_x, mut last_cp_y) = (0.0f32, 0.0f32);
    let mut last_cmd = b' ';

    while let Some(b) = p.peek() {
        if ops.len() >= MAX_PATH_OPS {
            break;
        }
        let cmd = if b.is_ascii_alphabetic() {
            p.pos += 1;
            b
        } else {
            match last_cmd {
                b'M' => b'L',
                b'm' => b'l',
                other => other,
            }
        };
        match cmd {
            b'M' | b'm' => {
                let (Some(x), Some(y)) = (p.next_f32(), p.next_f32()) else {
                    break;
                };
                if cmd == b'm' {
                    cx += x;
                    cy += y;
                } else {
                    cx = x;
                    cy = y;
                }
                sx = cx;
                sy = cy;
                ops.push(PathOp::MoveTo(cx, cy));
                last_cmd = cmd;
            }
            b'L' | b'l' => {
                let (Some(x), Some(y)) = (p.next_f32(), p.next_f32()) else {
                    break;
                };
                if cmd == b'l' {
                    cx += x;
                    cy += y;
                } else {
                    cx = x;
                    cy = y;
                }
                ops.push(PathOp::LineTo(cx, cy));
                last_cmd = cmd;
            }
            b'H' | b'h' => {
                let Some(x) = p.next_f32() else { break };
                cx = if cmd == b'h' { cx + x } else { x };
                ops.push(PathOp::LineTo(cx, cy));
                last_cmd = cmd;
            }
            b'V' | b'v' => {
                let Some(y) = p.next_f32() else { break };
                cy = if cmd == b'v' { cy + y } else { y };
                ops.push(PathOp::LineTo(cx, cy));
                last_cmd = cmd;
            }
            b'C' | b'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    p.next_f32(),
                    p.next_f32(),
                    p.next_f32(),
                    p.next_f32(),
                    p.next_f32(),
                    p.next_f32(),
                ) else {
                    break;
                };
                let (ax1, ay1, ax2, ay2, ax, ay) = if cmd == b'c' {
                    (cx + x1, cy + y1, cx + x2, cy + y2, cx + x, cy + y)
                } else {
                    (x1, y1, x2, y2, x, y)
                };
                ops.push(PathOp::CubicTo(ax1, ay1, ax2, ay2, ax, ay));
                last_cp_x = ax2;
                last_cp_y = ay2;
                cx = ax;
                cy = ay;
                last_cmd = cmd;
            }
            b'S' | b's' => {
                let (Some(x2), Some(y2), Some(x), Some(y)) =
                    (p.next_f32(), p.next_f32(), p.next_f32(), p.next_f32())
                else {
                    break;
                };
                let (ax1, ay1) = if matches!(last_cmd, b'C' | b'c' | b'S' | b's') {
                    (2.0 * cx - last_cp_x, 2.0 * cy - last_cp_y)
                } else {
                    (cx, cy)
                };
                let (ax2, ay2, ax, ay) = if cmd == b's' {
                    (cx + x2, cy + y2, cx + x, cy + y)
                } else {
                    (x2, y2, x, y)
                };
                ops.push(PathOp::CubicTo(ax1, ay1, ax2, ay2, ax, ay));
                last_cp_x = ax2;
                last_cp_y = ay2;
                cx = ax;
                cy = ay;
                last_cmd = cmd;
            }
            b'Q' | b'q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) =
                    (p.next_f32(), p.next_f32(), p.next_f32(), p.next_f32())
                else {
                    break;
                };
                let (ax1, ay1, ax, ay) = if cmd == b'q' {
                    (cx + x1, cy + y1, cx + x, cy + y)
                } else {
                    (x1, y1, x, y)
                };
                ops.push(PathOp::QuadTo(ax1, ay1, ax, ay));
                last_cp_x = ax1;
                last_cp_y = ay1;
                cx = ax;
                cy = ay;
                last_cmd = cmd;
            }
            b'A' | b'a' => {
                let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(x), Some(y)) = (
                    p.next_f32(),
                    p.next_f32(),
                    p.next_f32(),
                    p.next_flag(),
                    p.next_flag(),
                    p.next_f32(),
                    p.next_f32(),
                ) else {
                    break;
                };
                let (ax, ay) = if cmd == b'a' {
                    (cx + x, cy + y)
                } else {
                    (x, y)
                };
                ops.push(PathOp::ArcTo {
                    rx: rx.abs(),
                    ry: ry.abs(),
                    rot,
                    large,
                    sweep,
                    x: ax,
                    y: ay,
                });
                cx = ax;
                cy = ay;
                last_cmd = cmd;
            }
            b'Z' | b'z' => {
                ops.push(PathOp::Close);
                cx = sx;
                cy = sy;
                // Close takes no coordinates and must never repeat implicitly for a trailing number.
                last_cmd = b' ';
            }
            _ => {
                if !p.has_number() {
                    p.pos += 1;
                } else {
                    break;
                }
            }
        }
    }
    (winding, ops, p.pos)
}

unsafe fn build_path_geometry(factory: &ID2D1Factory1, data: &str) -> Result<ID2D1PathGeometry> {
    let (winding, ops, consumed) = parse_stream_geometry(data);
    // Never silently draw a truncated icon: user-supplied `WidgetIcon::PathData`
    // goes through this path, and partial parsing used to draw half a shape.
    if consumed != data.len() {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    unsafe {
        let geom = factory.CreatePathGeometry()?;
        let sink = geom.Open()?;
        sink.SetFillMode(if winding {
            D2D1_FILL_MODE_WINDING
        } else {
            D2D1_FILL_MODE_ALTERNATE
        });
        let mut figure_open = false;
        for op in ops {
            match op {
                PathOp::MoveTo(x, y) => {
                    if figure_open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    }
                    sink.BeginFigure(Vector2 { X: x, Y: y }, D2D1_FIGURE_BEGIN_FILLED);
                    figure_open = true;
                }
                PathOp::LineTo(x, y) => {
                    if figure_open {
                        sink.AddLine(Vector2 { X: x, Y: y });
                    }
                }
                PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                    if figure_open {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: Vector2 { X: x1, Y: y1 },
                            point2: Vector2 { X: x2, Y: y2 },
                            point3: Vector2 { X: x, Y: y },
                        });
                    }
                }
                PathOp::QuadTo(x1, y1, x, y) => {
                    if figure_open {
                        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                            point1: Vector2 { X: x1, Y: y1 },
                            point2: Vector2 { X: x, Y: y },
                        });
                    }
                }
                PathOp::ArcTo {
                    rx,
                    ry,
                    rot,
                    large,
                    sweep,
                    x,
                    y,
                } => {
                    if figure_open {
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: Vector2 { X: x, Y: y },
                            size: D2D_SIZE_F {
                                width: rx,
                                height: ry,
                            },
                            rotationAngle: rot,
                            sweepDirection: if sweep {
                                D2D1_SWEEP_DIRECTION_CLOCKWISE
                            } else {
                                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                            },
                            arcSize: if large {
                                D2D1_ARC_SIZE_LARGE
                            } else {
                                D2D1_ARC_SIZE_SMALL
                            },
                        });
                    }
                }
                PathOp::Close => {
                    if figure_open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        figure_open = false;
                    }
                }
            }
        }
        if figure_open {
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
        sink.Close()?;
        Ok(geom.into())
    }
}

unsafe fn build_outline_geometry(factory: &ID2D1Factory1, data: &str) -> Result<ID2D1PathGeometry> {
    let (_, ops, consumed) = parse_stream_geometry(data);
    if consumed != data.len() || ops.is_empty() {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    unsafe {
        let geometry = factory.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        let mut figure_open = false;
        for op in ops {
            match op {
                PathOp::MoveTo(x, y) => {
                    if figure_open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(Vector2 { X: x, Y: y }, D2D1_FIGURE_BEGIN_HOLLOW);
                    figure_open = true;
                }
                PathOp::LineTo(x, y) => {
                    if figure_open {
                        sink.AddLine(Vector2 { X: x, Y: y });
                    }
                }
                PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                    if figure_open {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: Vector2 { X: x1, Y: y1 },
                            point2: Vector2 { X: x2, Y: y2 },
                            point3: Vector2 { X: x, Y: y },
                        });
                    }
                }
                PathOp::QuadTo(x1, y1, x, y) => {
                    if figure_open {
                        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                            point1: Vector2 { X: x1, Y: y1 },
                            point2: Vector2 { X: x, Y: y },
                        });
                    }
                }
                PathOp::ArcTo {
                    rx,
                    ry,
                    rot,
                    large,
                    sweep,
                    x,
                    y,
                } => {
                    if figure_open {
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: Vector2 { X: x, Y: y },
                            size: D2D_SIZE_F {
                                width: rx,
                                height: ry,
                            },
                            rotationAngle: rot,
                            sweepDirection: if sweep {
                                D2D1_SWEEP_DIRECTION_CLOCKWISE
                            } else {
                                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                            },
                            arcSize: if large {
                                D2D1_ARC_SIZE_LARGE
                            } else {
                                D2D1_ARC_SIZE_SMALL
                            },
                        });
                    }
                }
                PathOp::Close => {
                    if figure_open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        figure_open = false;
                    }
                }
            }
        }
        if figure_open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close()?;
        Ok(geometry.into())
    }
}

/// Bound on path geometries cached per thread. A geometry is immutable and
/// device-independent, but parsing the path data and building the COM object
/// on every chip paint (up to 15 Hz for animated widget icons) is not free.
const PATH_GEOMETRY_CACHE_CAPACITY: usize = 64;

/// Bounded LRU keyed by `(path-data hash, outline)`.
struct GeometryLru<V> {
    entries: HashMap<(u64, bool), (u64, V)>,
    clock: u64,
}

impl<V> Default for GeometryLru<V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
        }
    }
}

impl<V> GeometryLru<V> {
    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    fn clear(&mut self) {
        self.entries.clear();
    }

    fn get(&mut self, key: (u64, bool)) -> Option<&V> {
        self.clock = self.clock.wrapping_add(1);
        let (stamp, value) = self.entries.get_mut(&key)?;
        *stamp = self.clock;
        Some(value)
    }

    fn insert(&mut self, key: (u64, bool), value: V) {
        self.clock = self.clock.wrapping_add(1);
        self.entries.insert(key, (self.clock, value));
        while self.entries.len() > PATH_GEOMETRY_CACHE_CAPACITY {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (stamp, _))| *stamp)
                .map(|(key, _)| *key)
            else {
                return;
            };
            self.entries.remove(&oldest);
        }
    }
}

/// Per-thread geometry cache bound to one Direct2D factory. D2D objects are
/// thread-affine, so the cache is thread-local; a recreated factory (dock,
/// island or flyout engine rebuilt) clears it before any entry is reused.
#[derive(Default)]
struct PathGeometryCache {
    factory: usize,
    lru: GeometryLru<ID2D1PathGeometry>,
}

impl PathGeometryCache {
    fn lru_for(&mut self, factory: &ID2D1Factory1) -> &mut GeometryLru<ID2D1PathGeometry> {
        let identity = factory.as_raw() as usize;
        if self.factory != identity {
            self.factory = identity;
            self.lru.clear();
        }
        &mut self.lru
    }
}

thread_local! {
    static PATH_GEOMETRIES: RefCell<PathGeometryCache> =
        RefCell::new(PathGeometryCache::default());
}

fn path_geometry_hash(data: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in data.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Builds a path geometry once per `(factory generation, path data, outline)`
/// and hands out shared COM references afterwards.
fn cached_path_geometry(
    factory: &ID2D1Factory1,
    data: &str,
    outline: bool,
) -> Result<ID2D1PathGeometry> {
    let key = (path_geometry_hash(data), outline);
    PATH_GEOMETRIES.with(|slot| {
        let mut cache = slot.borrow_mut();
        let lru = cache.lru_for(factory);
        if let Some(geometry) = lru.get(key) {
            return Ok(geometry.clone());
        }
        let geometry = unsafe {
            if outline {
                build_outline_geometry(factory, data)
            } else {
                build_path_geometry(factory, data)
            }
        }?;
        lru.insert(key, geometry.clone());
        Ok(geometry)
    })
}

/// Draws the exact `Brand.xaml` vector silhouette uniformly centered inside `dest`.
///
/// # Safety
/// `factory` and `dc` must be live Direct2D objects usable from the calling
/// thread, and `dest` must describe a finite target rectangle.
pub unsafe fn draw_brand_logo(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    provider_id: &str,
    dest: D2D_RECT_F,
    color: Rgb,
    alpha: f32,
) -> Result<()> {
    let Some(data) = brand_path_data(provider_id) else {
        return Ok(());
    };
    unsafe { draw_path_data_logo(factory, dc, data, dest, color, alpha) }
}

/// Draws arbitrary `StreamGeometry` path data (Lucide-style `M… L… C… Z`) into `dest`.
/// Used by built-in brand logos and by user-supplied widget icons; no SVG crate needed.
///
/// # Safety
/// actory and dc must be live Direct2D objects usable from the calling
/// thread, and dest must describe a finite target rectangle.
pub unsafe fn draw_path_data_logo(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    data: &str,
    dest: D2D_RECT_F,
    color: Rgb,
    alpha: f32,
) -> Result<()> {
    unsafe {
        let geom = cached_path_geometry(factory, data, false)?;
        let bounds = geom.GetBounds(None)?;
        let bw = (bounds.right - bounds.left).max(0.01);
        let bh = (bounds.bottom - bounds.top).max(0.01);
        let dw = (dest.right - dest.left).max(1.0);
        let dh = (dest.bottom - dest.top).max(1.0);
        let scale = (dw / bw).min(dh / bh);
        let tx = dest.left + (dw - bw * scale) * 0.5 - bounds.left * scale;
        let ty = dest.top + (dh - bh * scale) * 0.5 - bounds.top * scale;

        let mut prev = Matrix3x2::default();
        dc.GetTransform(&mut prev);
        let local = Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: tx,
            M32: ty,
        };
        // Compose local transform before existing DPI transform (`local * prev`).
        let combined = Matrix3x2 {
            M11: local.M11 * prev.M11 + local.M12 * prev.M21,
            M12: local.M11 * prev.M12 + local.M12 * prev.M22,
            M21: local.M21 * prev.M11 + local.M22 * prev.M21,
            M22: local.M21 * prev.M12 + local.M22 * prev.M22,
            M31: local.M31 * prev.M11 + local.M32 * prev.M21 + prev.M31,
            M32: local.M31 * prev.M12 + local.M32 * prev.M22 + prev.M32,
        };
        dc.SetTransform(&combined);
        // Restore on every exit path, including the `?` on brush creation below.
        let _restore = super::d2d::TransformGuard::new(&prev, |m: &Matrix3x2| dc.SetTransform(m));
        let brush = dc.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: f32::from(color.0) / 255.0,
                g: f32::from(color.1) / 255.0,
                b: f32::from(color.2) / 255.0,
                a: alpha.clamp(0.0, 1.0),
            },
            None,
        )?;
        dc.FillGeometry(&geom, &brush, None);
        Ok(())
    }
}

/// Side of the square viewport every Lucide path is drawn in.
const LUCIDE_VIEWPORT: f32 = 24.0;

/// Draws an open Lucide-style outline path with a caller-owned Direct2D stroke style.
///
/// # Safety
/// actory and dc must be live Direct2D objects usable from the calling
/// thread, and dest must describe a finite target rectangle.
pub unsafe fn draw_path_data_stroke(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    data: &str,
    dest: D2D_RECT_F,
    color: Rgb,
    stroke_style: &ID2D1StrokeStyle,
    scale_factor: f32,
) -> Result<()> {
    unsafe {
        let geometry = cached_path_geometry(factory, data, true)?;
        let dw = (dest.right - dest.left).max(1.0);
        let dh = (dest.bottom - dest.top).max(1.0);
        // Figma's vertical cards place standard 24-unit Lucide vectors in an 18 DIP slot.
        let scale = (dw.min(dh) / 18.0) * scale_factor;
        // Centre the viewport, not the geometry: outline paths have no filled area, and
        // Direct2D reports infinite bounds for them.
        let tx = (dest.left + dest.right) * 0.5 - LUCIDE_VIEWPORT * scale * 0.5;
        let ty = (dest.top + dest.bottom) * 0.5 - LUCIDE_VIEWPORT * scale * 0.5;

        let mut prev = Matrix3x2::default();
        dc.GetTransform(&mut prev);
        let combined = Matrix3x2 {
            M11: scale * prev.M11,
            M12: scale * prev.M12,
            M21: scale * prev.M21,
            M22: scale * prev.M22,
            M31: tx * prev.M11 + ty * prev.M21 + prev.M31,
            M32: tx * prev.M12 + ty * prev.M22 + prev.M32,
        };
        dc.SetTransform(&combined);
        let _restore =
            super::d2d::TransformGuard::new(&prev, |matrix: &Matrix3x2| dc.SetTransform(matrix));
        let brush = dc.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: f32::from(color.0) / 255.0,
                g: f32::from(color.1) / 255.0,
                b: f32::from(color.2) / 255.0,
                a: 1.0,
            },
            None,
        )?;
        dc.DrawGeometry(&geometry, &brush, 2.0, Some(stroke_style));
    }
    Ok(())
}

/// Draws a scaled filled Lucide silhouette in an 18 DIP icon slot.
///
/// # Safety
/// actory and dc must be live Direct2D objects usable from the calling
/// thread, and dest must describe a finite target rectangle.
pub unsafe fn draw_path_data_fill_scaled(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    data: &str,
    dest: D2D_RECT_F,
    color: Rgb,
    alpha: f32,
    scale_factor: f32,
) -> Result<()> {
    unsafe {
        let geometry = cached_path_geometry(factory, data, false)?;
        let bounds = geometry.GetBounds(None)?;
        let dw = (dest.right - dest.left).max(1.0);
        let dh = (dest.bottom - dest.top).max(1.0);
        let scale = (dw.min(dh) / 18.0) * scale_factor;
        let tx = (dest.left + dest.right) * 0.5 - (bounds.left + bounds.right) * scale * 0.5;
        let ty = (dest.top + dest.bottom) * 0.5 - (bounds.top + bounds.bottom) * scale * 0.5;

        let mut prev = Matrix3x2::default();
        dc.GetTransform(&mut prev);
        let combined = Matrix3x2 {
            M11: scale * prev.M11,
            M12: scale * prev.M12,
            M21: scale * prev.M21,
            M22: scale * prev.M22,
            M31: tx * prev.M11 + ty * prev.M21 + prev.M31,
            M32: tx * prev.M12 + ty * prev.M22 + prev.M32,
        };
        dc.SetTransform(&combined);
        let _restore =
            super::d2d::TransformGuard::new(&prev, |matrix: &Matrix3x2| dc.SetTransform(matrix));
        let brush = dc.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: f32::from(color.0) / 255.0,
                g: f32::from(color.1) / 255.0,
                b: f32::from(color.2) / 255.0,
                a: alpha.clamp(0.0, 1.0),
            },
            None,
        )?;
        dc.FillGeometry(&geometry, &brush, None);
    }
    Ok(())
}

/// Draws a 24x24 `viewBox` outline SVG path centered in `dest` with explicit
/// `alpha` and 24-unit `stroke_width` (for example `1.85`), using a rounded
/// cap/join stroke style when provided.
///
/// # Safety
/// `factory` and `dc` must be live Direct2D objects usable from the calling
/// thread, and `dest` must describe a finite target rectangle.
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_path_data_stroke_24(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    data: &str,
    dest: D2D_RECT_F,
    color: Rgb,
    alpha: f32,
    stroke_style: Option<&ID2D1StrokeStyle>,
    stroke_width_24: f32,
) -> Result<()> {
    unsafe {
        let geometry = build_outline_geometry(factory, data)?;
        let dw = (dest.right - dest.left).max(1.0);
        let dh = (dest.bottom - dest.top).max(1.0);
        let scale = dw.min(dh) / 24.0;
        let tx = (dest.left + dest.right) * 0.5 - 12.0 * scale;
        let ty = (dest.top + dest.bottom) * 0.5 - 12.0 * scale;

        let mut prev = Matrix3x2::default();
        dc.GetTransform(&mut prev);
        let combined = Matrix3x2 {
            M11: scale * prev.M11,
            M12: scale * prev.M12,
            M21: scale * prev.M21,
            M22: scale * prev.M22,
            M31: tx * prev.M11 + ty * prev.M21 + prev.M31,
            M32: tx * prev.M12 + ty * prev.M22 + prev.M32,
        };
        dc.SetTransform(&combined);
        let _restore =
            super::d2d::TransformGuard::new(&prev, |matrix: &Matrix3x2| dc.SetTransform(matrix));
        let brush = dc.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: f32::from(color.0) / 255.0,
                g: f32::from(color.1) / 255.0,
                b: f32::from(color.2) / 255.0,
                a: alpha.clamp(0.0, 1.0),
            },
            None,
        )?;
        dc.DrawGeometry(&geometry, &brush, stroke_width_24.max(0.5), stroke_style);
    }
    Ok(())
}

/// Draws a filled `view_box x view_box` SVG path centered inside `dest`.
///
/// # Safety
/// `factory` and `dc` must be live Direct2D objects usable from the calling
/// thread, and `dest` must describe a finite target rectangle.
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_path_data_fill_viewbox(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    data: &str,
    view_box: f32,
    dest: D2D_RECT_F,
    color: Rgb,
    alpha: f32,
) -> Result<()> {
    unsafe {
        let geometry = build_path_geometry(factory, data)?;
        let vb = view_box.max(1.0);
        let dw = (dest.right - dest.left).max(1.0);
        let dh = (dest.bottom - dest.top).max(1.0);
        let scale = dw.min(dh) / vb;
        let half = vb * 0.5;
        let tx = (dest.left + dest.right) * 0.5 - half * scale;
        let ty = (dest.top + dest.bottom) * 0.5 - half * scale;

        let mut prev = Matrix3x2::default();
        dc.GetTransform(&mut prev);
        let combined = Matrix3x2 {
            M11: scale * prev.M11,
            M12: scale * prev.M12,
            M21: scale * prev.M21,
            M22: scale * prev.M22,
            M31: tx * prev.M11 + ty * prev.M21 + prev.M31,
            M32: tx * prev.M12 + ty * prev.M22 + prev.M32,
        };
        dc.SetTransform(&combined);
        let _restore =
            super::d2d::TransformGuard::new(&prev, |matrix: &Matrix3x2| dc.SetTransform(matrix));
        let brush = dc.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: f32::from(color.0) / 255.0,
                g: f32::from(color.1) / 255.0,
                b: f32::from(color.2) / 255.0,
                a: alpha.clamp(0.0, 1.0),
            },
            None,
        )?;
        dc.FillGeometry(&geometry, &brush, None);
    }
    Ok(())
}

/// Draws a clockwise circular arc starting at `start_rad` (where `-PI/2` is
/// 12 o'clock) spanning `sweep_rad` (`0..=TAU`). Full circles draw cleanly via
/// `DrawEllipse` so Direct2D never collapses start==end.
///
/// # Safety
/// `factory` and `dc` must be live Direct2D objects usable from the calling thread.
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_circular_arc(
    factory: &ID2D1Factory1,
    dc: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    radius: f32,
    start_rad: f32,
    sweep_rad: f32,
    color: D2D1_COLOR_F,
    stroke_width: f32,
    stroke_style: Option<&ID2D1StrokeStyle>,
) -> Result<()> {
    use std::f32::consts::TAU;
    use windows::Win32::Graphics::Direct2D::{
        D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_ELLIPSE,
        D2D1_SWEEP_DIRECTION_CLOCKWISE,
    };

    if radius <= 0.1 || stroke_width <= 0.0 || sweep_rad <= 0.001 {
        return Ok(());
    }
    unsafe {
        let brush = dc.CreateSolidColorBrush(&color, None)?;
        if sweep_rad >= TAU - 0.004 {
            let ell = D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: radius,
                radiusY: radius,
            };
            dc.DrawEllipse(&ell, &brush, stroke_width, stroke_style);
            return Ok(());
        }
        let end_rad = start_rad + sweep_rad;
        let sx = cx + start_rad.cos() * radius;
        let sy = cy + start_rad.sin() * radius;
        let ex = cx + end_rad.cos() * radius;
        let ey = cy + end_rad.sin() * radius;
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(Vector2 { X: sx, Y: sy }, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: Vector2 { X: ex, Y: ey },
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if sweep_rad > std::f32::consts::PI {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        dc.DrawGeometry(&path, &brush, stroke_width, stroke_style);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
