//! reference parity for `Services/Settings/WindowsPalette.cs`.
//!
//! Reads the eight RGBA stops of `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Accent\AccentPalette`,
//! falling back to DWM `AccentColor` (ABGR) and `ColorizationColor` (ARGB), and derives ~30 design
//! tokens.
//! **`SystemUsesLightTheme` is authoritative** (OpenTaskbar replaces the taskbar); `AppsUseLightTheme`
//! is only a fallback. `platform::win32::read_system_is_dark()` still reads `AppsUseLightTheme` only —
//! callers that need reference parity must use `system_is_dark()` from this module.
#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr)]
#![allow(clippy::unnested_or_patterns)]

use super::tokens::{Gradient, Rgba, TokenMap, TokenValue};
use opentaskbar_core::settings::AppTheme;

const ACCENT_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
const DWM_KEY: &str = r"Software\Microsoft\Windows\DWM";
const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// A single read of the user's Windows personalization colors.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowsPalette {
    /// Token name → typed value. Empty when Windows exposes no usable accent color.
    tokens: TokenMap,
    dark: bool,
    /// Eight RGBA stops: light3, light2, light1, accent, dark1, dark2, dark3, dark4.
    stops: [Rgba; 8],
    has_accent: bool,
}

impl WindowsPalette {
    #[cfg(test)]
    /// Number of tokens `WindowsPalette.Read` produces (including gradients).
    pub const TOKEN_COUNT: usize = 23;

    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    pub fn dark(&self) -> bool {
        self.dark
    }

    pub fn accent(&self) -> Rgba {
        self.stops[3]
    }

    pub fn stops(&self) -> &[Rgba; 8] {
        &self.stops
    }

    pub fn tokens(&self) -> &TokenMap {
        &self.tokens
    }

    pub fn get(&self, key: &str) -> Option<&TokenValue> {
        self.tokens.get(key)
    }

    pub fn color(&self, key: &str) -> Option<Rgba> {
        match self.tokens.get(key) {
            Some(TokenValue::Solid(c)) | Some(TokenValue::Color(c)) => Some(*c),
            _ => None,
        }
    }

    fn put(&mut self, key: &str, value: TokenValue) {
        self.tokens.insert(key.to_owned(), value);
    }

    fn solid(&mut self, key: &str, color: Rgba, alpha: u8) {
        self.put(key, TokenValue::Solid(color.with_alpha(alpha)));
    }

    fn gradient(&mut self, key: &str, start: Rgba, end: Rgba) {
        self.put(key, TokenValue::Gradient(Gradient::vertical(start, end)));
    }

    fn build(dark: bool, stops: [Rgba; 8], has_accent: bool) -> Self {
        let mut p = Self {
            tokens: TokenMap::new(),
            dark,
            stops,
            has_accent,
        };
        if !has_accent {
            return p;
        }
        let [
            _light3,
            _light2,
            light1,
            accent,
            _dark1,
            _dark2,
            _dark3,
            _dark4,
        ] = stops;
        let foreground = accent.contrast_foreground();
        let overlay = if dark {
            Rgba::from_rgb(255, 255, 255)
        } else {
            Rgba::from_rgb(0, 0, 0)
        };
        let overlay_alpha = if dark { 0x14 } else { 0x0D };
        let strong_alpha = if dark { 0x22 } else { 0x16 };

        // Accent is reserved for interactive controls; chrome surfaces stay neutral.
        p.solid("AccentBrush", accent, 0xFF);
        p.solid("AccentText", foreground, 0xFF);
        p.solid("StrokeFocus", accent, 0xFF);
        p.solid("IndicatorBrush", accent, 0x90);
        p.solid("IndicatorForegroundBrush", foreground, 0xFF);
        p.solid("WidgetAccent", accent, 0xFF);
        p.gradient("WindowsLogoBrush", light1, accent);

        // Windows Settings-style neutral ramp.
        let hex = |s: &str| Rgba::from_hex(s).unwrap_or_default();
        let page = hex(if dark { "#1B2029" } else { "#F3F3F3" });
        let sidebar = hex(if dark { "#171C26" } else { "#EEEEEE" });
        let card = hex(if dark { "#252B37" } else { "#FFFFFF" });
        let border = hex(if dark { "#3A4352" } else { "#E5E5E5" });
        let divider = hex(if dark { "#323A48" } else { "#E8E8E8" });

        p.solid("SettingsBackground", page, 0xFF);
        p.solid("SettingsControl", card, 0xFF);
        p.solid("SettingsControlHover", overlay, overlay_alpha);
        p.solid("SettingsSidebarOverlay", sidebar, 0xFF);
        p.solid("SurfacePopup", card, 0xF7);
        p.solid("StrokeSubtle", border, 0xFF);
        p.solid("MenuDivider", divider, 0xFF);
        p.solid("SurfaceHover", overlay, overlay_alpha);
        p.solid("SurfacePressed", overlay, strong_alpha);
        p.solid("SurfaceSelected", overlay, overlay_alpha);
        p.solid("WidgetCardHover", overlay, if dark { 0x22 } else { 0x18 });
        p.solid("WidgetCardPressed", overlay, if dark { 0x38 } else { 0x2A });

        p.solid(
            "TextPrimary",
            if dark {
                Rgba::from_rgb(243, 244, 246)
            } else {
                Rgba::from_rgb(27, 27, 27)
            },
            0xFF,
        );
        p.solid(
            "TextSecondary",
            if dark {
                Rgba::from_rgb(170, 178, 192)
            } else {
                Rgba::from_rgb(97, 102, 110)
            },
            0xFF,
        );
        // Glass sources; ThemeManager applies each surface's own opacity on top.
        p.gradient(
            "DockMaterial",
            if dark {
                hex("#2B313E")
            } else {
                Rgba::from_rgb(255, 255, 255)
            },
            page,
        );
        p.gradient(
            "MenuMaterial",
            if dark {
                hex("#2A303C")
            } else {
                Rgba::from_rgb(255, 255, 255)
            },
            if dark { hex("#1F2530") } else { hex("#F7F7F7") },
        );
        p
    }

    #[cfg(test)]
    /// Builds a palette from explicit stops (also used by unit tests).
    pub fn from_stops(stops: [Rgba; 8], dark: bool) -> Self {
        Self::build(dark, stops, true)
    }
}

use opentaskbar_core::wide;

#[cfg(windows)]
fn read_binary(subkey: &str, name: &str, buffer: &mut [u8]) -> Option<usize> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW,
    };
    let key = wide(subkey);
    let value = wide(name);
    let mut size = buffer.len() as u32;
    // SAFETY: pointers are valid for the duration of the call; RegGetValueW writes at most `size` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (status == 0 && size as usize <= buffer.len()).then_some(size as usize)
}

#[cfg(windows)]
fn read_dword(subkey: &str, name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let key = wide(subkey);
    let value = wide(name);
    let mut data: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: reading a single DWORD from HKCU into a correctly sized, aligned local.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    (status == 0).then_some(data)
}

#[cfg(not(windows))]
fn read_binary(_: &str, _: &str, _: &mut [u8]) -> Option<usize> {
    None
}

#[cfg(not(windows))]
fn read_dword(_: &str, _: &str) -> Option<u32> {
    None
}

/// Whether the system-wide transparency effects switch is on (the default).
pub fn system_transparency_enabled() -> bool {
    read_dword(PERSONALIZE_KEY, "EnableTransparency") != Some(0)
}

/// Whether windows get the live backdrop: transparency effects are on and energy saver is
/// off. Without it the backdrop brush is solid black.
#[cfg(windows)]
pub fn live_backdrop_available() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut power = SYSTEM_POWER_STATUS::default();
    // SAFETY: the out pointer is a live local structure.
    let known = unsafe { GetSystemPowerStatus(&raw mut power) } != 0;
    let energy_saver = known && power.SystemStatusFlag == 1;
    !energy_saver && system_transparency_enabled()
}

/// Reads the taskbar/System light flag first, then falls back to the apps flag.
/// `ThemeManager.WindowsTheme()` uses exactly this precedence.
pub fn system_is_dark() -> bool {
    system_theme_is_dark(read_dword(PERSONALIZE_KEY, "SystemUsesLightTheme"), || {
        read_dword(PERSONALIZE_KEY, "AppsUseLightTheme")
    })
}

fn system_theme_is_dark(
    system_light: Option<u32>,
    apps_light: impl FnOnce() -> Option<u32>,
) -> bool {
    system_light.or_else(apps_light).unwrap_or(0) == 0
}

/// Resolves a requested theme to a concrete dark/light mode.
pub fn effective_is_dark(theme: AppTheme) -> bool {
    match theme {
        AppTheme::Dark => true,
        AppTheme::Light => false,
        AppTheme::System | AppTheme::Unknown => system_is_dark(),
    }
}

/// Reads the live Windows accent palette. Empty when no accent is available.
pub fn read() -> WindowsPalette {
    read_for(system_is_dark())
}

/// Reads with an explicit light/dark mode (useful for previews and tests).
pub fn read_for(dark: bool) -> WindowsPalette {
    let mut bytes = [0u8; 32];
    let mut stops = [Rgba::from_rgb(0, 0, 0); 8];
    if let Some(len) = read_binary(ACCENT_KEY, "AccentPalette", &mut bytes)
        && len >= 28
    {
        for i in 0..8 {
            stops[i] = Rgba::from_rgb(bytes[i * 4], bytes[i * 4 + 1], bytes[i * 4 + 2]);
        }
        return WindowsPalette::build(dark, stops, true);
    }

    // AccentColor is ABGR; ColorizationColor is ARGB.
    let accent = read_dword(DWM_KEY, "AccentColor")
        .map(|v| Rgba::new(v as u8, (v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8))
        .or_else(|| {
            read_dword(DWM_KEY, "ColorizationColor")
                .map(|v| Rgba::new((v >> 16) as u8, (v >> 8) as u8, v as u8, (v >> 24) as u8))
        });
    let Some(accent) = accent else {
        return WindowsPalette::default();
    };
    stops[3] = accent;
    stops[0] = accent.mix(Rgba::from_rgb(255, 255, 255), 0.75);
    stops[1] = accent.mix(Rgba::from_rgb(255, 255, 255), 0.55);
    stops[2] = accent.mix(Rgba::from_rgb(255, 255, 255), 0.35);
    stops[4] = accent.mix(Rgba::from_rgb(0, 0, 0), 0.25);
    stops[5] = accent.mix(Rgba::from_rgb(0, 0, 0), 0.45);
    stops[6] = accent.mix(Rgba::from_rgb(0, 0, 0), 0.65);
    stops[7] = stops[6];
    WindowsPalette::build(dark, stops, true)
}

#[cfg(test)]
mod tests;
