//! Dynamic Island productivity widgets: compact capsules and expanded cards for
//! World Clock (flip clock), Sticky Notes, Clipboard History and Keep Awake.
//! Flat surfaces, 1 DIP hairlines and the accent only on the primary control.

use crate::dock::dcomp::*;
use crate::dock::dynamic_island::IslandDetailLayout;
use crate::widgets::island_productivity::{ProductivityChip, ProductivityDetail};
use opentaskbar_core::i18n as loc;
use windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush;

type Rect = (f32, f32, f32, f32);

const NOTE_GLYPH: &str = "\u{E70B}";
const CLIPBOARD_GLYPH: &str = "\u{E8C8}";
const AWAKE_GLYPH: &str = "\u{EC32}";
const CHECK_GLYPH: &str = "\u{E73E}";

/// Theme colors shared by the compact capsules and expanded cards.
struct Theme {
    base: Rgb,
    primary: Rgb,
    secondary: Rgb,
    accent: Rgb,
    ok: Rgb,
    warm: Rgb,
    tile: Rgb,
    tile_text: Rgb,
    hinge: (Rgb, f32),
    is_dark: bool,
}

impl Theme {
    fn new(is_dark: bool) -> Self {
        let pal = design::active_palette(is_dark);
        Self {
            base: if is_dark {
                (0xff, 0xff, 0xff)
            } else {
                (0x0f, 0x14, 0x1e)
            },
            primary: pal.text_primary,
            secondary: pal.text_secondary,
            accent: pal.accent,
            ok: pal.success,
            warm: pal.warning,
            tile: if is_dark {
                (0x2b, 0x2e, 0x35)
            } else {
                (0x23, 0x26, 0x2d)
            },
            tile_text: (0xf3, 0xf4, 0xf6),
            hinge: ((0x00, 0x00, 0x00), if is_dark { 0.7 } else { 0.55 }),
            is_dark,
        }
    }

    /// Neutral wash: `0.05` rows, `0.09` tracks and tiles, `0.07` hairlines.
    fn wash(&self, alpha: f32) -> D2D1_COLOR_F {
        let alpha = if self.is_dark { alpha } else { alpha * 0.9 };
        color_rgba(self.base.0, self.base.1, self.base.2, alpha)
    }
}

fn to_rect(r: Rect) -> D2D_RECT_F {
    rect(r.0, r.1, r.2, r.3)
}

/// Linearly blends two RGB colours (`t` clamped to `0.0..=1.0`).
fn lerp_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let blend = |x: u8, y: u8| -> u8 {
        (f32::from(x) + (f32::from(y) - f32::from(x)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (blend(a.0, b.0), blend(a.1, b.1), blend(a.2, b.2))
}

pub(super) fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Paints the productivity drawing calls with one device context and engine.
struct Painter<'a> {
    engine: &'a DcompEngine,
    dc: &'a ID2D1RenderTarget,
    ink: Theme,
}

impl Painter<'_> {
    unsafe fn brush(&self, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
        // SAFETY: `dc` is the live render target of the surface being drawn.
        unsafe { self.dc.CreateSolidColorBrush(&raw const color, None) }
    }

    unsafe fn solid(&self, rgb: Rgb, alpha: f32) -> Result<ID2D1SolidColorBrush> {
        // SAFETY: see `brush`.
        unsafe { self.brush(color_rgba(rgb.0, rgb.1, rgb.2, alpha)) }
    }

    unsafe fn fill(&self, r: Rect, radius: f32, color: D2D1_COLOR_F) -> Result<()> {
        // SAFETY: see `brush`.
        unsafe {
            let brush = self.brush(color)?;
            self.dc
                .FillRoundedRectangle(&rrect(r.0, r.1, r.2, r.3, radius), &brush);
        }
        Ok(())
    }

    /// One-DIP rounded outline.
    unsafe fn ring(&self, r: Rect, radius: f32, rgb: Rgb, alpha: f32) -> Result<()> {
        // SAFETY: see `brush`.
        unsafe {
            let brush = self.solid(rgb, alpha)?;
            let rect = rrect(r.0 + 0.5, r.1 + 0.5, r.2 - 0.5, r.3 - 0.5, radius);
            self.dc
                .DrawRoundedRectangle(&raw const rect, &brush, 1.0, None);
        }
        Ok(())
    }

    /// Right-aligned header chip: whether the system may sleep, and until when not.
    unsafe fn awake_status(&self, r: Rect, active: bool, ends: &str) -> Result<()> {
        let mut label = format!(
            "{}: {}",
            loc::t(loc::Key::SleepComputer),
            loc::t(if active {
                "AwakeSleepBlocked"
            } else {
                "AwakeSleepNormal"
            })
        );
        if !ends.is_empty() {
            label = format!("{label} \u{B7} {ends}");
        }
        let fmt = self.format(11.0, true, 0)?;
        let width = (self.measure(&label, &fmt) + 16.0).min(r.2 - r.0);
        let cy = (r.1 + r.3) * 0.5;
        let chip = (r.2 - width, cy - 10.0, r.2, cy + 10.0);
        let color = if active {
            self.ink.accent
        } else {
            self.ink.secondary
        };
        // SAFETY: see `brush`.
        unsafe {
            self.fill(
                chip,
                8.0,
                color_rgba(color.0, color.1, color.2, if active { 0.18 } else { 0.12 }),
            )?;
            let text = self.solid(color, 0.98)?;
            self.text(&label, &fmt, chip, &text)
        }
    }

    fn format(&self, size: f32, bold: bool, align: u8) -> Result<IDWriteTextFormat> {
        self.engine.cached_text_format(
            design::fonts::scaled_size(size).min(size * 1.25),
            bold,
            align,
        )
    }

    /// Single-line monospace format for code-like clips, reused from the engine cache.
    fn mono_format(&self, size: f32) -> Result<IDWriteTextFormat> {
        self.engine.cached_text_format_with_mono(
            design::fonts::scaled_size(size).min(size * 1.25),
            false,
            true,
            1,
        )
    }

    /// Draws `text` inside `r` with tabular figures, trimmed with an ellipsis.
    unsafe fn text(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        r: Rect,
        brush: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        // SAFETY: forwarded to `text_aligned` on the live render target.
        unsafe { self.text_aligned(text, fmt, r, brush, false) }
    }

    /// Draws `text` inside `r`, optionally centering actual glyph ink vertically.
    unsafe fn text_aligned(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        r: Rect,
        brush: &ID2D1SolidColorBrush,
        center_ink: bool,
    ) -> Result<()> {
        if text.is_empty() || r.2 - r.0 < 1.0 || r.3 - r.1 < 1.0 {
            return Ok(());
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: DirectWrite layout drawn onto the live render target.
        unsafe {
            let layout =
                self.engine
                    .dwrite_factory
                    .CreateTextLayout(&wide, fmt, r.2 - r.0, r.3 - r.1)?;
            let _ = layout.SetTypography(
                &self.engine.tnum_typo,
                windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: u32::try_from(wide.len()).unwrap_or(u32::MAX),
                },
            );
            let y = if center_ink {
                r.1 + crate::dock::dcomp::text::text_ink_center_offset(&layout)
            } else {
                r.1
            };
            self.dc.DrawTextLayout(
                Vector2 { X: r.0, Y: y },
                &layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }

    fn measure(&self, text: &str, fmt: &IDWriteTextFormat) -> f32 {
        self.engine.measure_chip_text(text, fmt, 40.0)
    }

    unsafe fn glyph(&self, glyph: &str, r: Rect, size: f32, color: Rgb, alpha: f32) -> Result<()> {
        // SAFETY: see `brush`.
        unsafe { draw_fluent_str_d2d(self.engine, self.dc, glyph, to_rect(r), size, color, alpha) }
    }

    /// Track-and-knob switch; `on` uses `on_color`.
    unsafe fn switch(&self, r: Rect, on: bool, on_color: Rgb) -> Result<()> {
        // SAFETY: forwarded to `switch_with_alpha` on the live render target.
        unsafe { self.switch_with_alpha(r, on, on_color, 1.0) }
    }

    /// Track-and-knob switch with an explicit overall opacity (`0.0..=1.0`).
    unsafe fn switch_with_alpha(&self, r: Rect, on: bool, on_color: Rgb, alpha: f32) -> Result<()> {
        let alpha = alpha.clamp(0.0, 1.0);
        if alpha <= 0.005 {
            return Ok(());
        }
        let height = r.3 - r.1;
        let radius = height * 0.5;
        // SAFETY: see `brush`.
        unsafe {
            if on {
                self.fill(
                    r,
                    radius,
                    color_rgba(on_color.0, on_color.1, on_color.2, alpha),
                )?;
            } else {
                self.fill(r, radius, self.ink.wash(0.14 * alpha))?;
            }
            let knob = radius - 2.0;
            let cx = if on { r.2 - radius } else { r.0 + radius };
            let shadow = self.brush(color_rgba(0, 0, 0, 0.18 * alpha))?;
            let center = |dy: f32| D2D1_ELLIPSE {
                point: Vector2 {
                    X: cx,
                    Y: r.1 + radius + dy,
                },
                radiusX: knob,
                radiusY: knob,
            };
            self.dc.FillEllipse(&center(0.5), &shadow);
            let white = self.solid((0xff, 0xff, 0xff), alpha)?;
            self.dc.FillEllipse(&center(0.0), &white);
        }
        Ok(())
    }

    /// 1 DIP separator across `left..right` at `y`.
    unsafe fn hairline(&self, left: f32, right: f32, y: f32) -> Result<()> {
        // SAFETY: see `brush`.
        unsafe {
            let brush = self.brush(self.ink.wash(0.08))?;
            self.dc
                .FillRectangle(&rect(left, y.floor(), right, y.floor() + 1.0), &brush);
        }
        Ok(())
    }

    /// One flip tile: split face, hinge line and centered digits.
    unsafe fn flip_tile(
        &self,
        r: Rect,
        digits: &str,
        fmt: &IDWriteTextFormat,
        radius: f32,
    ) -> Result<()> {
        let (hinge, alpha) = self.ink.hinge;
        // SAFETY: see `brush`.
        unsafe {
            self.fill(
                r,
                radius,
                color_rgba(self.ink.tile.0, self.ink.tile.1, self.ink.tile.2, 1.0),
            )?;
            let ink = self.solid(self.ink.tile_text, 1.0)?;
            self.text(digits, fmt, r, &ink)?;
            let mid = ((r.1 + r.3) * 0.5).floor();
            let line = self.solid(hinge, alpha)?;
            self.dc
                .FillRectangle(&rect(r.0, mid, r.2, mid + 1.0), &line);
        }
        Ok(())
    }
}

struct FlipLayout {
    left: f32,
    tile_w: f32,
    tile_h: f32,
    gap: f32,
    colon_w: f32,
}

const FLIP_CLOCK_DURATION: std::time::Duration = std::time::Duration::from_millis(360);

#[derive(Clone, Debug)]
struct FlipClockAnim {
    digits: [char; 4],
    prev_digits: [char; 4],
    started: [Option<std::time::Instant>; 4],
}

impl FlipClockAnim {
    fn new(digits: [char; 4]) -> Self {
        Self {
            digits,
            prev_digits: digits,
            started: [None; 4],
        }
    }

    fn update(&mut self, next: [char; 4], now: std::time::Instant) {
        for i in 0..4 {
            if next[i] != self.digits[i] {
                self.prev_digits[i] = self.digits[i];
                self.digits[i] = next[i];
                self.started[i] = Some(now);
            } else if let Some(t0) = self.started[i]
                && now.saturating_duration_since(t0) >= FLIP_CLOCK_DURATION
            {
                self.started[i] = None;
                self.prev_digits[i] = self.digits[i];
            }
        }
    }

    fn progress(&self, index: usize, now: std::time::Instant) -> Option<(char, f32)> {
        let t0 = self.started[index]?;
        let elapsed = now.saturating_duration_since(t0);
        if elapsed >= FLIP_CLOCK_DURATION {
            return None;
        }
        let raw = (elapsed.as_secs_f32() / FLIP_CLOCK_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        Some((self.prev_digits[index], flip_clock_ease(raw)))
    }

    fn is_active(&self, _now: std::time::Instant) -> bool {
        // Stay active until `update()` observes `>= FLIP_CLOCK_DURATION` and clears
        // `started[i]`, so the compositor always paints the final resting frame.
        self.started.iter().any(Option::is_some)
    }
}

fn flip_clock_ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
    }
}

thread_local! {
    static FLIP_CLOCK_ANIMS: std::cell::RefCell<std::collections::HashMap<String, FlipClockAnim>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Returns `true` while any World Clock flip-clock digit is mid-fold.
pub(crate) fn flip_clock_anim_active(now: std::time::Instant) -> bool {
    FLIP_CLOCK_ANIMS.with(|map| map.borrow().values().any(|anim| anim.is_active(now)))
}

fn step_flip_clock_anim(
    key: &str,
    digits: [char; 4],
    now: std::time::Instant,
) -> [Option<(char, f32)>; 4] {
    FLIP_CLOCK_ANIMS.with(|map| {
        let mut map = map.borrow_mut();
        if map.len() > 32 && !map.contains_key(key) {
            map.retain(|_, anim| anim.is_active(now));
        }
        let anim = map
            .entry(key.to_owned())
            .or_insert_with(|| FlipClockAnim::new(digits));
        anim.update(digits, now);
        [
            anim.progress(0, now),
            anim.progress(1, now),
            anim.progress(2, now),
            anim.progress(3, now),
        ]
    })
}

fn flip_layout(width: f32, height: f32) -> FlipLayout {
    let tile_h = if height <= 34.0 {
        ((height - 8.0).clamp(16.0, 22.0) * 0.5).floor() * 2.0
    } else if height <= 42.0 {
        22.0
    } else {
        24.0
    };
    let natural_w = (tile_h * 0.625).round();
    let scale = ((width - 4.0) / (4.0 * natural_w + 14.0)).clamp(0.0, 1.0);
    let tile_w = (natural_w * scale).floor();
    let gap = (2.0 * scale).floor();
    let colon_w = (6.0 * scale).floor();
    let total = 4.0 * tile_w + 4.0 * gap + colon_w;
    FlipLayout {
        left: ((width - total) * 0.5).round(),
        tile_w,
        tile_h,
        gap,
        colon_w,
    }
}

#[test]
fn flip_clock_keeps_all_four_digits_inside_a_shrunken_chip() {
    for (width, height) in [(66.0, 40.0), (54.0, 48.0), (96.0, 40.0)] {
        let layout = flip_layout(width, height);
        let right = layout.left + 4.0 * (layout.tile_w + layout.gap) + layout.colon_w;
        assert!(layout.tile_w >= 9.0);
        assert!(layout.left >= 2.0 && right <= width);
    }
}

#[test]
fn flip_clock_anim_stays_active_until_resting_frame_is_drawn() {
    let t0 = std::time::Instant::now();
    let mut anim = FlipClockAnim::new(['1', '7', '0', '9']);
    assert!(!anim.is_active(t0));
    anim.update(['1', '7', '1', '0'], t0);
    assert!(anim.is_active(t0));
    assert!(anim.progress(2, t0).is_some());
    assert!(anim.progress(3, t0).is_some());

    let after = t0 + FLIP_CLOCK_DURATION;
    assert!(anim.progress(2, after).is_none());
    // Must remain active until `update()` clears `started` on the final resting draw.
    assert!(anim.is_active(after));
    anim.update(['1', '7', '1', '0'], after);
    assert!(!anim.is_active(after));
}

impl DcompEngine {
    /// Draws a compact productivity capsule inside `width × height` DIPs.
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw` with the DPI transform applied.
    pub(crate) unsafe fn draw_productivity_chip(
        &self,
        dc: &ID2D1RenderTarget,
        chip: &ProductivityChip,
        width: f32,
        height: f32,
        is_dark: bool,
    ) -> Result<()> {
        // SAFETY: forwarded to `draw_productivity_chip_with_awake_crossfade`.
        unsafe {
            self.draw_productivity_chip_with_awake_crossfade(dc, chip, None, width, height, is_dark)
        }
    }

    /// Draws a compact productivity capsule with an optional Keep Awake crossfade.
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw` with the DPI transform applied.
    pub(crate) unsafe fn draw_productivity_chip_with_awake_crossfade(
        &self,
        dc: &ID2D1RenderTarget,
        chip: &ProductivityChip,
        awake_crossfade: Option<&opentaskbar_ui::chip_spec::AwakeChipCrossfade>,
        width: f32,
        height: f32,
        is_dark: bool,
    ) -> Result<()> {
        let p = Painter {
            engine: self,
            dc,
            ink: Theme::new(is_dark),
        };
        let cy = height * 0.5;
        let compact = height <= 42.0;
        let pad = if compact { 10.0 } else { 12.0 };
        let primary = |alpha| unsafe { p.solid(p.ink.primary, alpha) };
        // SAFETY: every call draws on the caller's live render target.
        unsafe {
            match chip {
                ProductivityChip::FlipClock {
                    hours,
                    minutes,
                    tooltip,
                } => {
                    let FlipLayout {
                        left: mut x,
                        tile_w,
                        tile_h,
                        gap,
                        colon_w,
                    } = flip_layout(width, height);
                    let top = ((height - tile_h) * 0.5).round();
                    let mid = top + (tile_h * 0.5).floor();
                    let font_sz = if tile_h >= 24.0 {
                        15.0
                    } else if tile_h >= 22.0 {
                        13.5
                    } else {
                        (tile_h * 0.62).clamp(10.0, 13.5)
                    };
                    let fmt = p.format(font_sz.min(tile_w + 1.0), true, 0)?;
                    let card_rgb = if is_dark {
                        (0x2b, 0x2e, 0x35)
                    } else {
                        (0xe6, 0xea, 0xf0)
                    };
                    let face_top = color_rgba(card_rgb.0, card_rgb.1, card_rgb.2, 1.0);
                    let face_bot_shade = color_rgba(0, 0, 0, if is_dark { 0.18 } else { 0.06 });
                    let hinge_col = if is_dark {
                        color_rgba(0x0f, 0x10, 0x13, 0.88)
                    } else {
                        color_rgba(0xec, 0xee, 0xf1, 0.90)
                    };
                    let ink = primary(0.98)?;
                    let colon_brush = p.solid(p.ink.secondary, 0.85)?;
                    let hinge_brush = p.brush(hinge_col)?;
                    let bot_brush = p.brush(face_bot_shade)?;
                    let mut chars = ['0'; 4];
                    for (slot, ch) in chars
                        .iter_mut()
                        .zip(hours.chars().chain(minutes.chars()).take(4))
                    {
                        *slot = ch;
                    }
                    let flips = step_flip_clock_anim(tooltip, chars, std::time::Instant::now());
                    let mut digit_buf = [0u8; 4];
                    let mut old_buf = [0u8; 4];
                    let mut prev_transform = windows_numerics::Matrix3x2::default();
                    dc.GetTransform(&raw mut prev_transform);
                    for (index, digit) in chars.into_iter().enumerate() {
                        if index == 2 {
                            // Draw two crisp symmetric colon dots centered in the colon slot.
                            let cx = x + colon_w * 0.5;
                            let dot_r = if tile_h >= 22.0 { 1.15 } else { 1.0 };
                            let dot_dy = (tile_h * 0.16).round().max(2.5);
                            for dy in [-dot_dy, dot_dy] {
                                dc.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 { X: cx, Y: mid + dy },
                                        radiusX: dot_r,
                                        radiusY: dot_r,
                                    },
                                    &colon_brush,
                                );
                            }
                            x += colon_w + gap;
                        }
                        let tile = (x, top, x + tile_w, top + tile_h);
                        let digit_str = digit.encode_utf8(&mut digit_buf);
                        if let Some((old_digit, progress)) = flips[index] {
                            let old_str = old_digit.encode_utf8(&mut old_buf);
                            // Static top half reveals the incoming digit; static bottom half holds the outgoing digit.
                            p.fill(tile, 4.0, face_top)?;
                            dc.PushAxisAlignedClip(
                                &rect(tile.0, tile.1, tile.2, mid),
                                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            );
                            p.text_aligned(digit_str, &fmt, tile, &ink, true)?;
                            dc.PopAxisAlignedClip();

                            dc.PushAxisAlignedClip(
                                &rect(tile.0, mid, tile.2, tile.3),
                                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            );
                            dc.FillRoundedRectangle(
                                &rrect(tile.0, tile.1, tile.2, tile.3, 4.0),
                                &bot_brush,
                            );
                            p.text_aligned(old_str, &fmt, tile, &ink, true)?;
                            dc.PopAxisAlignedClip();

                            // Mechanical folding flap scaled vertically about the center hinge `mid`.
                            let (is_top_flap, scale_y, shade_alpha, flap_str) = if progress < 0.5 {
                                let phase = progress * 2.0;
                                (true, (1.0 - phase).max(0.02), phase * 0.35, old_str)
                            } else {
                                let phase = (progress - 0.5) * 2.0;
                                (false, phase.max(0.02), (1.0 - phase) * 0.28, digit_str)
                            };
                            let fold = windows_numerics::Matrix3x2 {
                                M11: 1.0,
                                M12: 0.0,
                                M21: 0.0,
                                M22: scale_y,
                                M31: 0.0,
                                M32: mid * (1.0 - scale_y),
                            };
                            let combined = windows_numerics::Matrix3x2 {
                                M11: fold.M11 * prev_transform.M11 + fold.M12 * prev_transform.M21,
                                M12: fold.M11 * prev_transform.M12 + fold.M12 * prev_transform.M22,
                                M21: fold.M21 * prev_transform.M11 + fold.M22 * prev_transform.M21,
                                M22: fold.M21 * prev_transform.M12 + fold.M22 * prev_transform.M22,
                                M31: fold.M31 * prev_transform.M11
                                    + fold.M32 * prev_transform.M21
                                    + prev_transform.M31,
                                M32: fold.M31 * prev_transform.M12
                                    + fold.M32 * prev_transform.M22
                                    + prev_transform.M32,
                            };
                            dc.SetTransform(&raw const combined);
                            let clip = if is_top_flap {
                                rect(tile.0, tile.1, tile.2, mid)
                            } else {
                                rect(tile.0, mid, tile.2, tile.3)
                            };
                            dc.PushAxisAlignedClip(
                                &raw const clip,
                                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            );
                            p.fill(tile, 4.0, face_top)?;
                            if !is_top_flap {
                                dc.FillRoundedRectangle(
                                    &rrect(tile.0, tile.1, tile.2, tile.3, 4.0),
                                    &bot_brush,
                                );
                            }
                            p.text_aligned(flap_str, &fmt, tile, &ink, true)?;
                            let fold_shade = p.brush(color_rgba(0, 0, 0, shade_alpha))?;
                            dc.FillRoundedRectangle(
                                &rrect(tile.0, tile.1, tile.2, tile.3, 4.0),
                                &fold_shade,
                            );
                            dc.PopAxisAlignedClip();
                            dc.SetTransform(&raw const prev_transform);
                        } else {
                            p.fill(tile, 4.0, face_top)?;
                            dc.PushAxisAlignedClip(
                                &rect(tile.0, mid, tile.2, tile.3),
                                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            );
                            dc.FillRoundedRectangle(
                                &rrect(tile.0, tile.1, tile.2, tile.3, 4.0),
                                &bot_brush,
                            );
                            dc.PopAxisAlignedClip();
                            p.text_aligned(digit_str, &fmt, tile, &ink, true)?;
                        }
                        dc.FillRectangle(&rect(tile.0, mid, tile.2, mid + 1.0), &hinge_brush);
                        x += tile_w + gap;
                    }
                }
                ProductivityChip::Notes { latest, count } => {
                    let dir = opentaskbar_ui::direction::direction();
                    let flip = |l: f32, r: f32| {
                        opentaskbar_ui::direction::mirror_span(dir, 0.0, width, l, r)
                    };
                    let (gl, gr) = flip(pad, pad + 16.0);
                    p.glyph(
                        NOTE_GLYPH,
                        (gl, cy - 9.0, gr, cy + 9.0),
                        14.5,
                        p.ink.warm,
                        0.96,
                    )?;
                    let badge_fmt = p.format(10.5, true, 0)?;
                    let label = count.to_string();
                    let badge_h = if compact { 18.0 } else { 20.0 };
                    let badge_w = (p.measure(&label, &badge_fmt) + 12.0).max(19.0);
                    let badge_r = width - pad;
                    let (bl, br) = flip(badge_r - badge_w, badge_r);
                    let badge = (bl, cy - badge_h * 0.5, br, cy + badge_h * 0.5);
                    p.fill(badge, badge_h * 0.5, p.ink.wash(0.09))?;
                    let muted = p.solid(p.ink.secondary, 0.95)?;
                    p.text(&label, &badge_fmt, badge, &muted)?;
                    let text_l = pad + 22.0;
                    let (tl, tr) = flip(text_l, (badge_r - badge_w - 7.0).max(text_l + 12.0));
                    p.text(
                        latest,
                        &p.format(12.5, false, 1)?,
                        (tl, 0.0, tr, height),
                        &primary(0.98)?,
                    )?;
                }
                ProductivityChip::Clipboard { latest } => {
                    let dir = opentaskbar_ui::direction::direction();
                    let flip = |l: f32, r: f32| {
                        opentaskbar_ui::direction::mirror_span(dir, 0.0, width, l, r)
                    };
                    let (gl, gr) = flip(pad, pad + 16.0);
                    p.glyph(
                        CLIPBOARD_GLYPH,
                        (gl, cy - 9.0, gr, cy + 9.0),
                        14.5,
                        p.ink.secondary,
                        0.96,
                    )?;
                    let text_l = pad + 22.0;
                    let (tl, tr) = flip(text_l, (width - pad).max(text_l + 12.0));
                    p.text(
                        latest,
                        &p.mono_format(11.5)?,
                        (tl, 0.0, tr, height),
                        &primary(0.98)?,
                    )?;
                }
                ProductivityChip::Awake { countdown, mood } => {
                    let awake_pad = crate::widgets::awake::chip_side_pad(height);
                    let icon_l = awake_pad;
                    let text_l = icon_l
                        + crate::widgets::awake::CHIP_ICON_WIDTH
                        + crate::widgets::awake::CHIP_ICON_TEXT_GAP;
                    let draw_layer = |layer_mood: crate::widgets::CaffeineMood,
                                      text: &str,
                                      alpha: f32|
                     -> Result<()> {
                        if layer_mood.is_active() {
                            // ON state: coffee icon + duration/infinity only, no switch, equal side pads.
                            let text_r = (width - awake_pad + 0.5).min(width);
                            if text_r - text_l >= 6.0 {
                                let ink = p.solid(p.ink.primary, 0.98 * alpha)?;
                                p.text(
                                    text,
                                    &p.format(12.5, true, 1)?,
                                    (text_l, 0.0, text_r, height),
                                    &ink,
                                )?;
                            }
                        } else if let Some(switch) =
                            crate::widgets::awake::chip_switch_bounds(width, height)
                        {
                            // OFF state: compact icon + label + inline toggle switch, no dead space.
                            p.switch_with_alpha(switch, false, p.ink.ok, alpha)?;
                            if switch.0 - text_l >= 19.0 {
                                let text_r =
                                    (switch.0 - crate::widgets::awake::CHIP_TEXT_SWITCH_GAP + 0.5)
                                        .min(switch.0 - 4.0);
                                let ink = p.solid(p.ink.secondary, 0.95 * alpha)?;
                                p.text(
                                    text,
                                    &p.format(12.5, true, 1)?,
                                    (text_l, 0.0, text_r, height),
                                    &ink,
                                )?;
                            }
                        }
                        Ok(())
                    };

                    if let Some(cf) = awake_crossfade.filter(|cf| cf.progress < 0.999) {
                        let t = cf.progress.clamp(0.0, 1.0);
                        let from_col =
                            crate::widgets::awake::chip_icon_color(cf.from.mood, is_dark);
                        let to_col = crate::widgets::awake::chip_icon_color(cf.to.mood, is_dark);
                        let icon_col = lerp_rgb(from_col, to_col, t);
                        let from_a = if cf.from.mood.is_active() { 0.98 } else { 0.96 };
                        let to_a = if cf.to.mood.is_active() { 0.98 } else { 0.96 };
                        let icon_a = from_a + (to_a - from_a) * t;
                        p.glyph(
                            AWAKE_GLYPH,
                            (icon_l, cy - 9.0, icon_l + 16.0, cy + 9.0),
                            14.5,
                            icon_col,
                            icon_a,
                        )?;
                        if cf.from == cf.to {
                            draw_layer(cf.to.mood, &cf.to.text, 1.0)?;
                        } else {
                            let out_a = smoothstep(1.0 - t / 0.45);
                            let in_a = smoothstep((t - 0.35) / 0.65);
                            if out_a > 0.01 {
                                draw_layer(cf.from.mood, &cf.from.text, out_a)?;
                            }
                            if in_a > 0.01 {
                                draw_layer(cf.to.mood, &cf.to.text, in_a)?;
                            }
                        }
                    } else {
                        let icon_col = crate::widgets::awake::chip_icon_color(*mood, is_dark);
                        let icon_only = if mood.is_active() {
                            width < text_l + 6.0 + awake_pad
                        } else {
                            crate::widgets::awake::chip_switch_bounds(width, height).is_none()
                        };
                        if icon_only {
                            p.glyph(
                                AWAKE_GLYPH,
                                (0.0, cy - 9.0, width, cy + 9.0),
                                15.0,
                                icon_col,
                                if mood.is_active() { 0.98 } else { 0.86 },
                            )?;
                            return Ok(());
                        }
                        p.glyph(
                            AWAKE_GLYPH,
                            (icon_l, cy - 9.0, icon_l + 16.0, cy + 9.0),
                            14.5,
                            icon_col,
                            if mood.is_active() { 0.98 } else { 0.96 },
                        )?;
                        draw_layer(*mood, countdown, 1.0)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Draws an expanded productivity card in panel-local coordinates.
    ///
    /// # Safety
    /// `dc` must be between `BeginDraw` and `EndDraw` with the DPI transform applied.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn draw_productivity_detail(
        &self,
        dc: &ID2D1RenderTarget,
        detail: &ProductivityDetail,
        title: &str,
        layout: &IslandDetailLayout,
        hovered: Option<usize>,
        pressed: Option<usize>,
        is_dark: bool,
    ) -> Result<()> {
        let p = Painter {
            engine: self,
            dc,
            ink: Theme::new(is_dark),
        };
        let (pl, pt) = (layout.panel.0, layout.panel.1);
        let local = |r: Rect| (r.0 - pl, r.1 - pt, r.2 - pl, r.3 - pt);
        let state_wash = |index: usize| {
            if pressed == Some(index) {
                Some(p.ink.wash(0.09))
            } else if hovered == Some(index) {
                Some(p.ink.wash(0.05))
            } else {
                None
            }
        };
        // SAFETY: every call draws on the caller's live render target.
        unsafe {
            let primary = p.solid(p.ink.primary, 0.98)?;
            let muted = p.solid(p.ink.secondary, 0.95)?;
            p.text(
                title,
                &p.format(13.0, true, 1)?,
                local(layout.title),
                &primary,
            )?;
            let body = p.format(13.0, false, 1)?;
            let meta_right = p.format(12.0, false, 2)?;
            match detail {
                ProductivityDetail::WorldClock { date, cities } => {
                    p.text(date, &meta_right, local(layout.subtitle), &muted)?;
                    let name_fmt = p.format(13.0, true, 0)?;
                    let offset_fmt = p.format(12.0, false, 0)?;
                    for (city, &column) in cities.iter().zip(&layout.rows) {
                        let c = local(column);
                        let tile_w = ((c.2 - c.0 - 12.0) * 0.5).clamp(28.0, 46.0);
                        let tile_h = (tile_w * 56.0 / 46.0).round();
                        let digits = p.format(tile_w * 30.0 / 46.0, true, 0)?;
                        let flip_w = tile_w * 2.0 + 12.0;
                        let left = ((c.0 + c.2 - flip_w) * 0.5).round();
                        let top = c.1;
                        p.flip_tile(
                            (left, top, left + tile_w, top + tile_h),
                            &city.hours,
                            &digits,
                            8.0,
                        )?;
                        let right = left + tile_w + 12.0;
                        p.flip_tile(
                            (right, top, right + tile_w, top + tile_h),
                            &city.minutes,
                            &digits,
                            8.0,
                        )?;
                        let dot = p.solid(p.ink.secondary, 0.8)?;
                        let cx = left + tile_w + 6.0;
                        for dy in [-4.0, 4.0] {
                            let cy = top + tile_h * 0.5 + dy;
                            dc.FillRoundedRectangle(
                                &rrect(cx - 2.0, cy - 2.0, cx + 2.0, cy + 2.0, 2.0),
                                &dot,
                            );
                        }
                        let name_top = top + tile_h + 8.0;
                        p.text(
                            &city.name,
                            &name_fmt,
                            (c.0, name_top, c.2, name_top + 18.0),
                            &primary,
                        )?;
                        p.text(
                            &city.offset,
                            &offset_fmt,
                            (c.0, name_top + 18.0, c.2, name_top + 34.0),
                            &muted,
                        )?;
                    }
                }
                ProductivityDetail::Notes {
                    notes,
                    empty,
                    placeholder,
                    submit,
                } => {
                    let meta_fmt = p.format(12.0, false, 2)?;
                    for (index, (note, &row)) in notes.iter().zip(&layout.rows).enumerate() {
                        let r = local(row);
                        if let Some(wash) = state_wash(index) {
                            p.fill(r, 12.0, wash)?;
                        } else if index > 0 {
                            p.hairline(r.0 + 8.0, r.2 - 8.0, r.1)?;
                        }
                        let meta_w = if note.meta.is_empty() {
                            0.0
                        } else {
                            p.measure(&note.meta, &meta_fmt) + 12.0
                        };
                        let dir = opentaskbar_ui::direction::direction();
                        let span = |l: f32, r_end: f32| {
                            opentaskbar_ui::direction::mirror_span(dir, r.0, r.2, l, r_end)
                        };
                        let (tl, tr) = span(r.0 + 8.0, r.2 - 8.0 - meta_w);
                        p.text(&note.text, &body, (tl, r.1, tr, r.3), &primary)?;
                        let (ml, mr) = span(r.2 - 8.0 - meta_w, r.2 - 8.0);
                        p.text(&note.meta, &meta_fmt, (ml, r.1, mr, r.3), &muted)?;
                    }
                    if notes.is_empty() {
                        p.text(empty, &body, local(layout.headline), &muted)?;
                    }
                    if let Some(&compose) = layout.buttons.last() {
                        let index = layout.buttons.len() - 1;
                        let r = local(compose);
                        let wash = if pressed == Some(index) || hovered == Some(index) {
                            p.ink.wash(0.09)
                        } else {
                            p.ink.wash(0.05)
                        };
                        p.fill(r, 12.0, wash)?;
                        let label_fmt = p.format(12.0, true, 0)?;
                        let label = format!("{submit} \u{21B5}");
                        let send_w = p.measure(&label, &label_fmt) + 22.0;
                        let dir = opentaskbar_ui::direction::direction();
                        let (sl, sr) = opentaskbar_ui::direction::mirror_span(
                            dir,
                            r.0,
                            r.2,
                            r.2 - 6.0 - send_w,
                            r.2 - 6.0,
                        );
                        let send = (sl, r.1 + 6.0, sr, r.3 - 6.0);
                        let accent = p.ink.accent;
                        let alpha = if pressed == Some(index) { 0.82 } else { 1.0 };
                        p.fill(send, 8.0, color_rgba(accent.0, accent.1, accent.2, alpha))?;
                        let white = p.solid((0xff, 0xff, 0xff), 1.0)?;
                        p.text(&label, &label_fmt, send, &white)?;
                        let (pl, pr) = opentaskbar_ui::direction::mirror_span(
                            dir,
                            r.0,
                            r.2,
                            r.0 + 12.0,
                            r.2 - 6.0 - send_w - 8.0,
                        );
                        p.text(placeholder, &body, (pl, r.1, pr, r.3), &muted)?;
                    }
                }
                ProductivityDetail::Clipboard {
                    clips,
                    empty,
                    copied_label,
                } => {
                    let mono = p.mono_format(12.0)?;
                    let ok_fmt = p.format(12.0, false, 1)?;
                    let ok = p.solid(p.ink.ok, 1.0)?;
                    let ok_w = p.measure(copied_label, &ok_fmt) + 20.0;
                    for (index, (clip, &row)) in clips.iter().zip(&layout.rows).enumerate() {
                        let r = local(row);
                        if let Some(wash) = state_wash(index) {
                            p.fill(r, 12.0, wash)?;
                        } else if index > 0 && state_wash(index - 1).is_none() {
                            p.hairline(r.0 + 8.0, r.2 - 8.0, r.1)?;
                        }
                        let text_right = if clip.copied {
                            r.2 - 12.0 - ok_w
                        } else {
                            r.2 - 8.0
                        };
                        let fmt = if clip.mono { &mono } else { &body };
                        p.text(&clip.text, fmt, (r.0 + 8.0, r.1, text_right, r.3), &primary)?;
                        if clip.copied {
                            let left = r.2 - 8.0 - ok_w;
                            let cy = (r.1 + r.3) * 0.5;
                            p.glyph(
                                CHECK_GLYPH,
                                (left, cy - 7.0, left + 14.0, cy + 7.0),
                                11.0,
                                p.ink.ok,
                                1.0,
                            )?;
                            p.text(
                                copied_label,
                                &ok_fmt,
                                (left + 18.0, r.1, r.2 - 8.0, r.3),
                                &ok,
                            )?;
                        }
                    }
                    if clips.is_empty() {
                        p.text(empty, &body, local(layout.headline), &muted)?;
                    }
                }
                ProductivityDetail::Awake {
                    countdown,
                    active,
                    ends,
                    presets,
                    keep_display_label,
                    keep_display,
                } => {
                    let [time, status, track, option] = [0, 1, 2, 3].map(|i| {
                        layout
                            .rows
                            .get(i)
                            .copied()
                            .map_or((0.0, 0.0, 0.0, 0.0), local)
                    });
                    let time_ink = if *active { &primary } else { &muted };
                    if *active {
                        let ring = (time.0 - 6.0, time.1, time.2, time.3);
                        p.ring(ring, 10.0, p.ink.accent, 0.35)?;
                    }
                    p.text(countdown, &p.format(32.0, true, 1)?, time, time_ink)?;
                    p.awake_status(status, *active, ends)?;
                    if let Some(&switch) = layout.buttons.first() {
                        p.switch(local(switch), *active, p.ink.accent)?;
                    }
                    p.fill(track, 10.0, p.ink.wash(0.09))?;
                    let pill_fmt = p.format(12.0, false, 0)?;
                    let pill_bold = p.format(12.0, true, 0)?;
                    let selected_fill = if is_dark {
                        color_rgba(0xff, 0xff, 0xff, 0.14)
                    } else {
                        color_rgba(0xff, 0xff, 0xff, 1.0)
                    };
                    for (offset, (preset, &pill)) in presets
                        .iter()
                        .zip(layout.buttons.iter().skip(1))
                        .enumerate()
                    {
                        let r = local(pill);
                        if preset.selected {
                            p.fill(r, 8.0, selected_fill)?;
                            p.text(&preset.label, &pill_bold, r, &primary)?;
                        } else {
                            if let Some(wash) = state_wash(offset + 1) {
                                p.fill(r, 8.0, wash)?;
                            }
                            p.text(&preset.label, &pill_fmt, r, &muted)?;
                        }
                    }
                    p.hairline(option.0, option.2, option.1)?;
                    let row = (option.0, option.1 + 1.0, option.2, option.3);
                    p.text(
                        keep_display_label,
                        &body,
                        (row.0, row.1, row.2 - 52.0, row.3),
                        &primary,
                    )?;
                    let cy = (row.1 + row.3) * 0.5;
                    p.switch(
                        (row.2 - 40.0, cy - 12.0, row.2, cy + 12.0),
                        *keep_display,
                        p.ink.accent,
                    )?;
                }
            }
        }
        Ok(())
    }
}
