#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
use crate::dock::dcomp::counters::{Counter, record};
use crate::dock::dcomp::*;
use opentaskbar_ui::motion::{MotionChannel, MotionPreset, ScalarSpringParams};
use windows::Win32::Graphics::DirectComposition::{
    DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, DCOMPOSITION_BORDER_MODE_HARD,
};

/// Off-screen rest position of the glass hover light (window px), matching the
/// glass host's `clear_pointer` parking spot.
const GLASS_LIGHT_PARKED_PX: f32 = -2000.0;

/// Follow of the glass hover light: critically damped (ω=40, ζ=1) so the light
/// glides under a 1-8 kHz pointer without jitter and settles in ~100 ms.
pub(crate) const GLASS_LIGHT_FOLLOW: ScalarSpringParams = ScalarSpringParams {
    omega: 40.0,
    zeta: 1.0,
    min_bound: -100_000.0,
    max_bound: 100_000.0,
    pos_eps: 0.05,
    vel_eps: 1.0,
};

/// Intensity of the glass hover light: the shared `Gentle` settle fades it out
/// softly after the pointer leaves instead of teleporting it away.
pub(crate) const GLASS_LIGHT_FADE: ScalarSpringParams =
    MotionPreset::Gentle.spring(0.0, 1.0, 0.002, 0.004);

/// Motion state of the pointer-driven glass hover light (the glass host's 3D
/// cursor edge light). The position channels are stepped once per frame
/// (pointer-driven, so the compositor cannot predict them); the intensity
/// channel is the `Gentle` hover-exit fade. A settled light reports no
/// motion, which parks the frame producer, strict 0 FPS idle. Applying the
/// state only moves the light's `Offset`/`Intensity` composition properties:
/// the sheen itself is never re-rasterized per frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GlassHoverLight {
    /// Smoothed light position in window px: `[x, y]`.
    pos: [MotionChannel; 2],
    /// Light intensity: `1.0` while the pointer hovers the dock, settling to
    /// `0.0` after it leaves.
    intensity: MotionChannel,
}

impl GlassHoverLight {
    /// A dark light parked off-screen.
    pub(crate) fn new() -> Self {
        Self {
            pos: [
                MotionChannel::new(GLASS_LIGHT_PARKED_PX, GLASS_LIGHT_FOLLOW),
                MotionChannel::new(GLASS_LIGHT_PARKED_PX, GLASS_LIGHT_FOLLOW),
            ],
            intensity: MotionChannel::new(0.0, GLASS_LIGHT_FADE),
        }
    }

    /// Aims the light at the pointer (window px) and lights it up. With motion
    /// off every channel jumps: the light sits exactly on the pointer.
    pub(crate) fn aim(&mut self, x_px: f32, y_px: f32, enabled: bool) {
        self.pos[0].aim(x_px, enabled);
        self.pos[1].aim(y_px, enabled);
        self.intensity.aim(1.0, enabled);
    }

    /// The pointer left the dock: the position freezes and the light fades out
    /// with the `Gentle` settle. With motion off the light switches off at once.
    pub(crate) fn exit(&mut self, enabled: bool) {
        for channel in &mut self.pos {
            channel.jump(channel.value);
        }
        self.intensity.aim(0.0, enabled);
    }

    /// With motion off every channel jumps to its target: the light follows
    /// the pointer 1:1 and switches off the instant it leaves.
    pub(crate) fn snap(&mut self) {
        for channel in &mut self.pos {
            channel.snap();
        }
        self.intensity.snap();
    }

    /// Steps every channel; `true` while the light still glides or fades.
    pub(crate) fn step(&mut self, dt: f32) -> bool {
        let mut moving = false;
        for channel in &mut self.pos {
            moving |= channel.step(dt);
        }
        moving |= self.intensity.step(dt);
        moving
    }

    /// `false` once the light is parked dark: it needs no frames (0 FPS idle).
    pub(crate) fn in_motion(&self) -> bool {
        self.pos[0].active || self.pos[1].active || self.intensity.active
    }

    /// Applies the smoothed state to the glass host: light `Offset` and
    /// `Intensity` properties only, never a re-rasterized surface. Once the
    /// exit fade reaches zero the light is parked off-screen for good.
    pub(crate) fn apply(&self, glass: &mut crate::design::spatial_glass::SpatialGlassHost) {
        glass.set_pointer(self.pos[0].value, self.pos[1].value);
        glass.set_pointer_light_intensity(self.intensity.value);
        if self.intensity.value <= 0.0 && !self.intensity.active {
            glass.clear_pointer();
        }
    }
}

/// Contrast halo drawn behind a single-colour glyph icon, as its own surface
/// on a visual behind the glyph visual. Sized and positioned exactly like the
/// glyph surface, so it inherits the glyph node's transform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlyphHalo {
    /// Slate silhouette behind a light glyph that sits on a light pill.
    Dark,
    /// White silhouette behind a dark glyph that sits on a dark pill.
    Light,
}

/// Picks the halo a glyph tone needs against the current pill tone. A glyph
/// that already contrasts with the pill gets none, so dark pills show white
/// logos bare and light pills show black glyphs bare.
#[must_use]
pub fn glyph_halo(
    tone: opentaskbar_platform::icon_cache::GlyphTone,
    pill_is_dark: bool,
) -> Option<GlyphHalo> {
    use opentaskbar_platform::icon_cache::GlyphTone;
    match (tone, pill_is_dark) {
        (GlyphTone::Light, false) => Some(GlyphHalo::Dark),
        (GlyphTone::Dark, true) => Some(GlyphHalo::Light),
        _ => None,
    }
}

/// Tooltip pill metrics shared by the in-window DirectComposition surface and
/// the dock tooltip popup (`dock::flyouts`), so the two renderers cannot drift.
pub(crate) const TOOLTIP_MAX_W_DIPS: f32 = 440.0;
pub(crate) const TOOLTIP_MIN_W_DIPS: f32 = 48.0;
pub(crate) const TOOLTIP_MIN_H_DIPS: f32 = 26.0;
pub(crate) const TOOLTIP_TEXT_PAD_DIPS: f32 = 11.0;
pub(crate) const TOOLTIP_V_PAD_DIPS: f32 = 10.0;
pub(crate) const TOOLTIP_RADIUS_DIPS: f32 = 8.0;
/// Probe height for measuring a tooltip's text: tall enough that
/// `DWRITE_TEXT_METRICS` reports every explicit line of a multi-line label
/// instead of clipping the layout box before the pill height is derived.
const TOOLTIP_PROBE_H_DIPS: f32 = 4096.0;

impl DcompEngine {
    pub(crate) fn draw_surface(
        &self,
        width: u32,
        height: u32,
        draw_fn: impl FnOnce(&ID2D1DeviceContext, f32, f32) -> Result<()>,
    ) -> Result<IDCompositionSurface> {
        let w = width.max(1);
        let h = height.max(1);
        let surface = unsafe {
            self.dcomp_device.CreateSurface(
                w,
                h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?
        };
        record(Counter::SurfaceCreated);
        self.paint_into(&surface, w, h, draw_fn)?;
        Ok(surface)
    }

    /// Repaints an existing surface in place. Only valid for the same pixel
    /// size the surface was created with; callers own that invariant.
    pub(crate) fn repaint_surface(
        &self,
        surface: &IDCompositionSurface,
        width: u32,
        height: u32,
        draw_fn: impl FnOnce(&ID2D1DeviceContext, f32, f32) -> Result<()>,
    ) -> Result<()> {
        let res = self.paint_into(surface, width.max(1), height.max(1), draw_fn);
        if res.is_ok() {
            // An in-place surface repaint does not call `SetContent`, so mark the
            // engine dirty to guarantee `commit_if_dirty()` flushes the new frame.
            self.dirty.set(true);
        }
        res
    }

    fn paint_into(
        &self,
        surface: &IDCompositionSurface,
        w: u32,
        h: u32,
        draw_fn: impl FnOnce(&ID2D1DeviceContext, f32, f32) -> Result<()>,
    ) -> Result<()> {
        let mut offset = POINT::default();
        let dc: ID2D1DeviceContext = match unsafe { surface.BeginDraw(None, &mut offset) } {
            Ok(dc) => dc,
            Err(error) => {
                self.note_failure(&error);
                log_graphics_error(
                    "DirectComposition BeginDraw failed",
                    format_args!("({w}x{h}): {error}"),
                );
                return Err(error);
            }
        };
        unsafe {
            dc.SetDpi(96.0, 96.0);
            dc.SetTextAntialiasMode(
                windows::Win32::Graphics::Direct2D::D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
            );
            dc.SetTransform(&Matrix3x2::translation(offset.x as f32, offset.y as f32));
            dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        let draw_res = draw_fn(&dc, w as f32, h as f32);
        if let Err(ref err) = draw_res {
            self.note_failure(err);
            log_graphics_error(
                "DirectComposition surface draw failed",
                format_args!("({w}x{h}): {err}"),
            );
        }
        let end_res = unsafe { surface.EndDraw() };
        record(Counter::SurfaceRepainted);
        if let Err(ref err) = end_res {
            self.note_failure(err);
            log_graphics_error(
                "DirectComposition EndDraw failed",
                format_args!("({w}x{h}): {err}"),
            );
        }
        draw_res?;
        end_res
    }

    /// Creates a 3-piece horizontal pill (left cap, 1px stretchable center, right cap) so
    /// widening/narrowing the dock pill during fisheye never redraws any GPU texture.
    /// Includes a subtle vertical depth gradient and a top-edge specular inner highlight.
    /// A flat fill omits the gradient and specular highlight. The explicit border is independent.
    #[allow(clippy::too_many_arguments)]
    pub fn create_pill_nodes(
        &self,
        radius_px: f32,
        pill_h_px: f32,
        bg: (u8, u8, u8, f32),
        border: (u8, u8, u8, f32),
        dpi: f32,
        border_width_dips: f32,
        flat: bool,
    ) -> Result<PillNodes> {
        let paint = PillPaint::new(
            radius_px,
            pill_h_px,
            bg,
            border,
            dpi,
            border_width_dips,
            flat,
        );
        let h = pill_h_px.ceil().max(4.0) as u32;
        let cap_w = (paint.r.ceil() as u32).max(2);

        let left_surf = self.draw_surface(cap_w, h, |dc, w, fh| paint.draw_cap(dc, w, fh, true))?;
        let center_surf = self.draw_surface(1, h, |dc, _w, fh| paint.draw_center(dc, fh))?;
        let right_surf =
            self.draw_surface(cap_w, h, |dc, w, fh| paint.draw_cap(dc, w, fh, false))?;

        let left = self.create_node()?;
        let center = self.create_node()?;
        let right = self.create_node()?;
        // The rounded outline already has Direct2D antialiasing in the textures.
        // Antialiasing the visual edges independently can expose the desktop at
        // the cap/center joins. The center has only one texel along the stretch
        // axis, so it does not need linear interpolation either.
        // SAFETY: These visuals were created on this UI thread above.
        unsafe {
            for node in [&left, &center, &right] {
                node.visual.SetBorderMode(DCOMPOSITION_BORDER_MODE_HARD)?;
            }
            center.visual.SetBitmapInterpolationMode(
                DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            )?;
        }
        left.set_content(Some(&left_surf));
        center.set_content(Some(&center_surf));
        right.set_content(Some(&right_surf));

        Ok(PillNodes {
            left,
            center,
            right,
            cap_w_px: cap_w as f32,
            height_px: h,
            surfaces: [left_surf, center_surf, right_surf],
        })
    }

    /// Repaints a pill in place. The three visual nodes stay attached to their
    /// parent; a surface is recreated only when its pixel size changed (pill
    /// height or the cap radius crossing a device pixel). Returns whether a
    /// surface was recreated.
    #[allow(clippy::too_many_arguments)]
    pub fn repaint_pill_nodes(
        &self,
        pill: &mut PillNodes,
        radius_px: f32,
        pill_h_px: f32,
        bg: (u8, u8, u8, f32),
        border: (u8, u8, u8, f32),
        dpi: f32,
        border_width_dips: f32,
        flat: bool,
    ) -> bool {
        let paint = PillPaint::new(
            radius_px,
            pill_h_px,
            bg,
            border,
            dpi,
            border_width_dips,
            flat,
        );
        let h = pill_h_px.ceil().max(4.0) as u32;
        let cap_w = (paint.r.ceil() as u32).max(2);
        let recreated = h != pill.height_px || cap_w as f32 != pill.cap_w_px;
        let pieces: [(u32, bool); 3] = [(cap_w, true), (1, false), (cap_w, false)];
        for (index, (w, is_left)) in pieces.into_iter().enumerate() {
            let node = match index {
                0 => &pill.left,
                1 => &pill.center,
                _ => &pill.right,
            };
            let draw = |dc: &ID2D1DeviceContext, width: f32, height: f32| match index {
                0 => paint.draw_cap(dc, width, height, is_left),
                1 => paint.draw_center(dc, height),
                _ => paint.draw_cap(dc, width, height, is_left),
            };
            if recreated {
                match self.draw_surface(w, h, draw) {
                    Ok(surface) => {
                        node.set_content(Some(&surface));
                        pill.surfaces[index] = surface;
                    }
                    Err(error) => {
                        opentaskbar_core::log::warn(format!(
                            "Pill surface recreation failed ({w}x{h}): {error}"
                        ));
                        return false;
                    }
                }
            } else if let Err(error) = self.repaint_surface(&pill.surfaces[index], w, h, draw) {
                opentaskbar_core::log::warn(format!(
                    "Pill surface repaint failed ({w}x{h}): {error}"
                ));
            }
        }
        if recreated {
            pill.height_px = h;
            pill.cap_w_px = cap_w as f32;
        }
        recreated
    }

    pub fn create_rounded_rect_surface(
        &self,
        width: u32,
        height: u32,
        radius: f32,
        rgba: (u8, u8, u8, f32),
    ) -> Result<IDCompositionSurface> {
        self.draw_surface(width, height, |dc, w, h| {
            self.paint_rounded_rect(dc, w, h, radius, rgba)
        })
    }

    /// Draws a filled rounded rectangle into any compatible surface.
    pub(crate) fn paint_rounded_rect(
        &self,
        dc: &ID2D1DeviceContext,
        w: f32,
        h: f32,
        radius: f32,
        rgba: (u8, u8, u8, f32),
    ) -> Result<()> {
        let col = color_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
        // SAFETY: the caller supplies a live D2D device context for this surface.
        unsafe {
            let brush = dc.CreateSolidColorBrush(&col, None)?;
            let rx = radius.min(w * 0.5);
            let ry = radius.min(h * 0.5);
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                },
                radiusX: rx,
                radiusY: ry,
            };
            dc.FillRoundedRectangle(&rr, &brush);
        }
        Ok(())
    }

    pub(crate) fn create_keyboard_focus_surface(
        &self,
        width: u32,
        height: u32,
        margin_px: f32,
        stroke_px: f32,
        radius_px: f32,
        color: crate::design::Rgb,
    ) -> Result<IDCompositionSurface> {
        self.draw_surface(width, height, |dc, w, h| unsafe {
            let brush =
                dc.CreateSolidColorBrush(&color_rgba(color.0, color.1, color.2, 1.0), None)?;
            let inset = margin_px + stroke_px * 0.5;
            let shape = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: inset,
                    top: inset,
                    right: (w - inset).max(inset),
                    bottom: (h - inset).max(inset),
                },
                radiusX: radius_px.min(w * 0.5),
                radiusY: radius_px.min(h * 0.5),
            };
            dc.DrawRoundedRectangle(&shape, &brush, stroke_px, None);
            Ok(())
        })
    }

    pub fn create_icon_bubble_surface(
        &self,
        size_px: u32,
        radius_px: f32,
        rgb: (u8, u8, u8),
        opacity: f32,
        frosted: bool,
    ) -> Result<IDCompositionSurface> {
        self.draw_surface(size_px, size_px, |dc, w, h| {
            self.paint_icon_bubble(dc, w, h, radius_px, rgb, opacity, frosted)
        })
    }

    /// Draws the icon-container bubble into any compatible surface.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_icon_bubble(
        &self,
        dc: &ID2D1DeviceContext,
        w: f32,
        h: f32,
        radius_px: f32,
        rgb: (u8, u8, u8),
        opacity: f32,
        frosted: bool,
    ) -> Result<()> {
        let opacity = opacity.clamp(0.0, 1.0);
        let (red, green, blue) = rgb;
        // SAFETY: the caller supplies a live D2D device context for this surface.
        unsafe {
            let inset = 0.6;
            let radius = radius_px.min(w * 0.5).min(h * 0.5);
            let shape = rrect(
                inset,
                inset,
                w - inset,
                h - inset,
                (radius - inset).max(0.0),
            );
            if frosted {
                let fill = linear_grad_brush(
                    dc,
                    (0.0, 0.0),
                    (0.0, h),
                    &[
                        (
                            0.0,
                            color_rgba(
                                red.saturating_add(40),
                                green.saturating_add(40),
                                blue.saturating_add(40),
                                opacity,
                            ),
                        ),
                        (1.0, color_rgba(red, green, blue, opacity * 0.7)),
                    ],
                )?;
                dc.FillRoundedRectangle(&shape, &fill);
            } else {
                let fill =
                    dc.CreateSolidColorBrush(&color_rgba(red, green, blue, opacity), None)?;
                dc.FillRoundedRectangle(&shape, &fill);
            }
            let rim = linear_grad_brush(
                dc,
                (0.0, 0.0),
                (0.0, h),
                &[
                    (0.0, color_rgba(255, 255, 255, opacity * 0.66)),
                    (1.0, color_rgba(255, 255, 255, opacity * 0.15)),
                ],
            )?;
            dc.DrawRoundedRectangle(&shape, &rim, 1.2, None);
            Ok(())
        }
    }

    /// Layered luminous glass pill backdrop for system shell buttons (Start / Search / Task View /
    /// Recycle Bin / Tray): replaces flat hover boxes with a subtle accent-tinted gradient,
    /// crisp inner hairline, and top specular rim distinct from app-icon fisheye.
    pub fn create_shell_pill_surface(
        &self,
        size: u32,
        radius: f32,
        base_rgba: (u8, u8, u8, f32),
        is_dark: bool,
        pressed: bool,
        accent: (u8, u8, u8),
    ) -> Result<IDCompositionSurface> {
        self.draw_surface(size, size, |dc, w, h| {
            self.paint_shell_pill(dc, w, h, radius, base_rgba, is_dark, pressed, accent)
        })
    }

    /// Draws the shell hover/press pill into any compatible surface.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_shell_pill(
        &self,
        dc: &ID2D1DeviceContext,
        w: f32,
        h: f32,
        radius: f32,
        base_rgba: (u8, u8, u8, f32),
        is_dark: bool,
        pressed: bool,
        accent: (u8, u8, u8),
    ) -> Result<()> {
        // SAFETY: the caller supplies a live D2D device context for this surface.
        unsafe {
            let rx = radius.min(w * 0.5);
            let ry = radius.min(h * 0.5);
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 0.5,
                    top: 0.5,
                    right: w - 0.5,
                    bottom: h - 0.5,
                },
                radiusX: rx,
                radiusY: ry,
            };
            let top_alpha = if pressed {
                (base_rgba.3 * 1.15).clamp(0.14, 0.42)
            } else {
                (base_rgba.3 * 1.35).clamp(0.12, 0.34)
            };
            let bot_alpha = (base_rgba.3 * 0.72).clamp(0.05, 0.24);
            let fill = linear_grad_brush(
                dc,
                (0.0, 0.0),
                (0.0, h),
                &[
                    (
                        0.0,
                        color_rgba(base_rgba.0, base_rgba.1, base_rgba.2, top_alpha),
                    ),
                    (
                        1.0,
                        color_rgba(base_rgba.0, base_rgba.1, base_rgba.2, bot_alpha),
                    ),
                ],
            )?;
            dc.FillRoundedRectangle(&rr, &fill);

            // Subtle accent-tinted specular sheen along the upper half on hover.
            if !pressed {
                let tint = linear_grad_brush(
                    dc,
                    (0.0, 0.0),
                    (0.0, h * 0.65),
                    &[
                        (
                            0.0,
                            color_rgba(
                                accent.0,
                                accent.1,
                                accent.2,
                                if is_dark { 0.20 } else { 0.14 },
                            ),
                        ),
                        (1.0, color_rgba(accent.0, accent.1, accent.2, 0.0)),
                    ],
                )?;
                dc.FillRoundedRectangle(&rr, &tint);
            }

            let rim = linear_grad_brush(
                dc,
                (0.0, 0.0),
                (0.0, h),
                &[
                    (
                        0.0,
                        if is_dark {
                            color_rgba(0xff, 0xff, 0xff, if pressed { 0.16 } else { 0.30 })
                        } else {
                            color_rgba(0xff, 0xff, 0xff, if pressed { 0.30 } else { 0.62 })
                        },
                    ),
                    (
                        1.0,
                        if is_dark {
                            color_rgba(
                                accent.0,
                                accent.1,
                                accent.2,
                                if pressed { 0.12 } else { 0.20 },
                            )
                        } else {
                            color_rgba(0x00, 0x00, 0x00, if pressed { 0.14 } else { 0.10 })
                        },
                    ),
                ],
            )?;
            dc.DrawRoundedRectangle(&rr, &rim, 1.0, None);
        }
        Ok(())
    }

    pub fn create_shell_glyph_surface(
        &self,
        kind: ShellGlyph,
        size_px: u32,
        is_dark: bool,
    ) -> Result<IDCompositionSurface> {
        self.create_tinted_shell_glyph_surface(kind, size_px, is_dark, None)
    }

    /// Same as `create_shell_glyph_surface`, in `tint` instead of the theme
    /// colour when one is given.
    pub fn create_tinted_shell_glyph_surface(
        &self,
        kind: ShellGlyph,
        size_px: u32,
        is_dark: bool,
        tint: Option<design::tokens::Rgba>,
    ) -> Result<IDCompositionSurface> {
        self.draw_surface(size_px, size_px, |dc, w, h| {
            self.paint_shell_glyph(dc, w, h, kind, is_dark, tint)
        })
    }

    /// Draws a shell glyph into any compatible square surface.
    pub(crate) fn paint_shell_glyph(
        &self,
        dc: &ID2D1DeviceContext,
        w: f32,
        h: f32,
        kind: ShellGlyph,
        is_dark: bool,
        tint: Option<design::tokens::Rgba>,
    ) -> Result<()> {
        let pal = design::active_palette(is_dark);
        // The surface is square; the layout helper takes its pixel size.
        let size_px = w.round().max(1.0) as u32;
        unsafe {
            if kind == ShellGlyph::Start {
                // 4-pane Start glyph with diagonal sky-to-azure gradient, snapped
                // to whole device pixels so every straight pane edge renders crisp.
                let layout = start_logo_layout_px(size_px.max(1));
                let start = layout.origin;
                let end = layout.origin + 2.0 * layout.pane + layout.gap;
                // The user's own colour paints the logo flat. Otherwise a theme pack
                // or editor logo brush repaints it in its colours.
                let custom_stops = tint.map(|c| {
                    let color = color_rgba(c.r, c.g, c.b, f32::from(c.a) / 255.0);
                    vec![
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color,
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color,
                        },
                    ]
                });
                let stops = custom_stops
                    .or_else(themed_windows_logo_stops)
                    .unwrap_or_else(|| {
                        if is_dark {
                            vec![
                                D2D1_GRADIENT_STOP {
                                    position: 0.0,
                                    color: color_rgba(0x60, 0xcd, 0xff, 1.0),
                                },
                                D2D1_GRADIENT_STOP {
                                    position: 1.0,
                                    color: color_rgba(0x00, 0x78, 0xd4, 1.0),
                                },
                            ]
                        } else {
                            vec![
                                D2D1_GRADIENT_STOP {
                                    position: 0.0,
                                    color: color_rgba(0x00, 0x95, 0xf6, 1.0),
                                },
                                D2D1_GRADIENT_STOP {
                                    position: 1.0,
                                    color: color_rgba(0x00, 0x5f, 0xb8, 1.0),
                                },
                            ]
                        }
                    });
                let coll = dc.CreateGradientStopCollection(
                    &stops,
                    D2D1_COLOR_SPACE_SRGB,
                    D2D1_COLOR_SPACE_SRGB,
                    D2D1_BUFFER_PRECISION_8BPC_UNORM,
                    D2D1_EXTEND_MODE_CLAMP,
                    D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
                )?;
                let brush = dc.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: Vector2 { X: start, Y: start },
                        endPoint: Vector2 { X: end, Y: end },
                    },
                    None,
                    &coll,
                )?;
                let p0 = layout.origin;
                let p1 = layout.origin + layout.pane + layout.gap;
                for (x, y) in [(p0, p0), (p1, p0), (p0, p1), (p1, p1)] {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x,
                            top: y,
                            right: x + layout.pane,
                            bottom: y + layout.pane,
                        },
                        radiusX: layout.radius,
                        radiusY: layout.radius,
                    };
                    dc.FillRoundedRectangle(&rr, &brush);
                }
                return Ok(());
            }

            let app_icon = match kind {
                ShellGlyph::Start => unreachable!(),
                ShellGlyph::Search => AppIcon::Search,
                ShellGlyph::TaskView => AppIcon::TaskView,
                ShellGlyph::NotificationCenter => AppIcon::Bell,
                ShellGlyph::TrayChevron => AppIcon::TrayChevron,
                ShellGlyph::RecycleBinEmpty => AppIcon::RecycleBinEmpty,
                ShellGlyph::RecycleBinFull => AppIcon::RecycleBinFull,
            };
            let theme_color = if kind == ShellGlyph::RecycleBinFull {
                pal.accent
            } else {
                pal.text_primary
            };
            let (color, alpha) = tint.map_or((theme_color, 0.96), |c| {
                ((c.r, c.g, c.b), 0.96 * f32::from(c.a) / 255.0)
            });
            let glyph_size = (w * 0.78).max(12.0);
            draw_fluent_glyph_d2d(
                self,
                dc,
                app_icon,
                D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                },
                glyph_size,
                color,
                alpha,
            )?;
            Ok(())
        }
    }

    /// Pure artwork surface for an extracted icon: no disc, no halo baked in.
    /// Contrast help for single-colour glyphs lives on the separate
    /// [`Self::create_glyph_backdrop_surface`] layer behind this surface, so
    /// pictorial artwork (folders, Recycle Bin, document icons) can never
    /// pick up a square behind it.
    pub fn create_app_icon_surface(&self, raw: &RawIcon) -> Result<IDCompositionSurface> {
        self.create_scaled_icon_surface(raw, raw.width, raw.height)
    }

    /// Draws `raw` scaled into an `out_w x out_h` px surface (e.g. an app overlay badge at dock DPI).
    pub fn create_scaled_icon_surface(
        &self,
        raw: &RawIcon,
        out_w: u32,
        out_h: u32,
    ) -> Result<IDCompositionSurface> {
        // Convert straight BGRA32 to premultiplied BGRA32 once at upload time.
        let mut premul = raw.pixels.to_vec();
        for px in premul.as_chunks_mut::<4>().0 {
            let a = u16::from(px[3]);
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else if a < 255 {
                px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
                px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
                px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
            }
        }
        let source = (raw.width.max(1), raw.height.max(1));
        let out = (out_w.max(1), out_h.max(1));
        if let Some(filtered) = shrink_premultiplied(&premul, source, out) {
            return self.create_premultiplied_bitmap_surface(&filtered, out.0, out.1, out.0, out.1);
        }
        self.create_premultiplied_bitmap_surface(&premul, source.0, source.1, out.0, out.1)
    }

    /// Silhouette halo surface for a glyph icon: the icon's alpha shape
    /// dilated by ~3% of its edge, filled with the halo colour. Same pixel
    /// size as the glyph surface so both visuals share one transform; the
    /// dock composites this behind the glyph, never baked into it.
    pub fn create_glyph_backdrop_surface(
        &self,
        raw: &RawIcon,
        halo: GlyphHalo,
    ) -> Result<IDCompositionSurface> {
        let (w, h) = (raw.width.max(1), raw.height.max(1));
        let radius = (w.min(h) / 32).clamp(1, 4);
        let silhouette =
            opentaskbar_platform::icon_cache::dilated_alpha_silhouette(&raw.pixels, w, h, radius);
        // Halo colour in straight BGRA plus its straight-alpha scale.
        let (hb, hg, hr, scale) = match halo {
            GlyphHalo::Dark => (0x55u16, 0x41u16, 0x33u16, 0.92f64),
            GlyphHalo::Light => (0xffu16, 0xffu16, 0xffu16, 0.95f64),
        };
        let mut premul = vec![0u8; silhouette.len() * 4];
        for (px, alpha) in premul
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(silhouette.iter())
        {
            let a = (f64::from(*alpha) * scale).round() as u16;
            px[0] = ((hb * a + 127) / 255) as u8;
            px[1] = ((hg * a + 127) / 255) as u8;
            px[2] = ((hr * a + 127) / 255) as u8;
            px[3] = a as u8;
        }
        self.create_premultiplied_bitmap_surface(&premul, w, h, w, h)
    }

    fn create_premultiplied_bitmap_surface(
        &self,
        premul: &[u8],
        w: u32,
        h: u32,
        out_w: u32,
        out_h: u32,
    ) -> Result<IDCompositionSurface> {
        self.draw_surface(out_w.max(1), out_h.max(1), |dc, fw, fh| unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let Some(pitch) = bgra_upload_pitch(w, h, premul.len()) else {
                // Invalid dimensions or a short buffer would make D2D read past
                // the allocation; skip the icon rather than risking OOB access.
                return Ok(());
            };
            let bitmap = dc.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(premul.as_ptr().cast()),
                pitch,
                &props,
            )?;
            dc.DrawBitmap(
                &bitmap,
                Some(&D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: fw,
                    bottom: fh,
                }),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
            Ok(())
        })
    }

    /// Fallback app tile: the first letter of the label on a themed neutral tile.
    ///
    /// `palette` is the active palette, so theme packs, editor overrides and the
    /// Windows accent reach the tile instead of a fixed slate identity.
    pub fn create_fallback_tile_surface(
        &self,
        letter: &str,
        size_px: u32,
        palette: &design::Palette,
    ) -> Result<IDCompositionSurface> {
        let wide: Vec<u16> = letter.encode_utf16().collect();
        self.draw_surface(size_px, size_px, |dc, w, h| unsafe {
            let bg = dc.CreateSolidColorBrush(
                &color_rgba(
                    palette.elevated.0,
                    palette.elevated.1,
                    palette.elevated.2,
                    0.95,
                ),
                None,
            )?;
            let bd = dc.CreateSolidColorBrush(
                &color_rgba(
                    palette.border_rgb.0,
                    palette.border_rgb.1,
                    palette.border_rgb.2,
                    0.9,
                ),
                None,
            )?;
            let fg = dc.CreateSolidColorBrush(
                &color_rgba(
                    palette.text_primary.0,
                    palette.text_primary.1,
                    palette.text_primary.2,
                    1.0,
                ),
                None,
            )?;
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 1.0,
                    top: 1.0,
                    right: w - 1.0,
                    bottom: h - 1.0,
                },
                radiusX: w * 0.22,
                radiusY: h * 0.22,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            dc.DrawRoundedRectangle(&rr, &bd, 1.0, None);
            let fallback_format = self.fallback_format.borrow().clone();
            dc.DrawText(
                &wide,
                &fallback_format,
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                },
                &fg,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
            Ok(())
        })
    }

    /// Shaped tooltip layout for `text`, reused by height measurement and drawing.
    fn tooltip_layout(&self, text: &str) -> Result<IDWriteTextLayout> {
        if let Some(layout) = self.tooltip_layouts.borrow_mut().get_mut(text) {
            return Ok(layout.clone());
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the factory and tooltip format are live COM objects owned by this engine.
        let tooltip_format = self.tooltip_format.borrow().clone();
        let layout = unsafe {
            self.dwrite_factory.CreateTextLayout(
                &wide,
                &tooltip_format,
                TOOLTIP_MAX_W_DIPS - TOOLTIP_TEXT_PAD_DIPS * 2.0,
                TOOLTIP_PROBE_H_DIPS,
            )
        }?;
        self.tooltip_layouts
            .borrow_mut()
            .insert(text.to_owned(), layout.clone());
        Ok(layout)
    }

    /// Tooltip pill height in DIPs for `text`, from the same DirectWrite
    /// metrics the in-window surface uses (no wrapping; explicit lines kept).
    /// The dock tooltip popup shares it so both renderers agree exactly.
    pub(crate) fn tooltip_height_dips(&self, text: &str) -> Option<f32> {
        let layout = self.tooltip_layout(text).ok()?;
        // Re-apply the probe constraints: a cached layout may have been resized
        // for drawing since it was shaped.
        unsafe {
            let _ = layout.SetMaxWidth(TOOLTIP_MAX_W_DIPS - TOOLTIP_TEXT_PAD_DIPS * 2.0);
            let _ = layout.SetMaxHeight(TOOLTIP_PROBE_H_DIPS);
        }
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: the layout is live and the metrics struct is local.
        unsafe {
            layout.GetMetrics(&mut metrics).ok()?;
        }
        Some(
            (metrics.height + TOOLTIP_V_PAD_DIPS)
                .max(TOOLTIP_MIN_H_DIPS)
                .ceil(),
        )
    }

    /// Creates a crisp DirectWrite tooltip pill surface and returns `(surface, width_dips, height_dips)`.
    pub fn create_tooltip_surface(
        &self,
        text: &str,
        dpi: f32,
        is_dark: bool,
        border_rgb: Rgb,
        border_width_dips: f32,
    ) -> Result<(IDCompositionSurface, f32, f32)> {
        let layout = self.tooltip_layout(text)?;
        // Measure at the probe constraints, whatever the cached layout was last used for.
        unsafe {
            let _ = layout.SetMaxWidth(TOOLTIP_MAX_W_DIPS - TOOLTIP_TEXT_PAD_DIPS * 2.0);
            let _ = layout.SetMaxHeight(TOOLTIP_PROBE_H_DIPS);
        }
        // Multi-line labels read as a list: keep every line on the same left
        // edge instead of centering each one. Single-line pills hug their text,
        // so their look is unchanged.
        unsafe {
            layout.SetTextAlignment(
                windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            // The format is created once at startup; set the base direction per
            // layout so a runtime language switch still shapes the tooltip.
            layout.SetReadingDirection(if opentaskbar_core::i18n::direction().is_rtl() {
                windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            })?;
        }
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            layout.GetMetrics(&mut metrics)?;
        }
        let w_dips = (metrics.widthIncludingTrailingWhitespace + TOOLTIP_TEXT_PAD_DIPS * 2.0)
            .clamp(TOOLTIP_MIN_W_DIPS, TOOLTIP_MAX_W_DIPS)
            .ceil();
        let h_dips = (metrics.height + TOOLTIP_V_PAD_DIPS)
            .max(TOOLTIP_MIN_H_DIPS)
            .ceil();
        unsafe {
            layout.SetMaxWidth((w_dips - TOOLTIP_TEXT_PAD_DIPS * 2.0).max(16.0))?;
            layout.SetMaxHeight(h_dips)?;
        }
        let w_px = (w_dips * dpi).ceil() as u32;
        let h_px = (h_dips * dpi).ceil() as u32;

        // Tooltips are a popup surface: follow the live theme (surface, ink)
        // while the caller keeps its explicit border colour.
        let pal = design::active_palette_with_border(is_dark, Some(border_rgb));
        let (bg_c, bd_c, fg_c) = (
            color_rgba(pal.surface.0, pal.surface.1, pal.surface.2, 0.96),
            color_rgba(pal.border_rgb.0, pal.border_rgb.1, pal.border_rgb.2, 0.90),
            color_rgba(
                pal.text_primary.0,
                pal.text_primary.1,
                pal.text_primary.2,
                1.0,
            ),
        );

        let surface = self.draw_surface(w_px, h_px, |dc, w, h| unsafe {
            let bg = dc.CreateSolidColorBrush(&bg_c, None)?;
            let bd = dc.CreateSolidColorBrush(&bd_c, None)?;
            let fg = dc.CreateSolidColorBrush(&fg_c, None)?;
            let bw = (border_width_dips * dpi).max(0.0);
            let half_bw = bw * 0.5;
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: half_bw,
                    top: half_bw,
                    right: w - half_bw,
                    bottom: h - half_bw,
                },
                radiusX: TOOLTIP_RADIUS_DIPS * dpi,
                radiusY: TOOLTIP_RADIUS_DIPS * dpi,
            };
            dc.FillRoundedRectangle(&rr, &bg);
            if bw > 0.0 {
                dc.DrawRoundedRectangle(&rr, &bd, bw, None);
            }

            // Scale DirectWrite DIPs into physical pixels while preserving the DComp atlas offset.
            let mut prev = Matrix3x2::identity();
            dc.GetTransform(&mut prev);
            dc.SetTransform(&Matrix3x2 {
                M11: dpi,
                M12: 0.0,
                M21: 0.0,
                M22: dpi,
                M31: prev.M31,
                M32: prev.M32,
            });
            dc.DrawTextLayout(
                Vector2 {
                    X: TOOLTIP_TEXT_PAD_DIPS,
                    Y: 0.0,
                },
                &layout,
                &fg,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
            Ok(())
        })?;

        Ok((surface, w_dips, h_dips))
    }
}

/// Whole-device-pixel layout for the 4-pane Start glyph inside a square
/// `size_px x size_px` surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StartLogoLayout {
    pub origin: f32,
    pub pane: f32,
    pub gap: f32,
    pub radius: f32,
}

/// Computes pixel-aligned pane coordinates for the 4-pane Start glyph.
///
/// Matching `gap` parity to `size_px` keeps `size_px - (2 * pane + gap)` even
/// so every straight edge lands on a whole device pixel with identical outer
/// margins on all four sides across 100/125/150/200% DPI scales.
pub(crate) fn start_logo_layout_px(size_px: u32) -> StartLogoLayout {
    if size_px < 4 {
        let pane = (size_px / 2).max(1) as f32;
        return StartLogoLayout {
            origin: 0.0,
            pane,
            gap: 0.0,
            radius: 0.0,
        };
    }
    let s = size_px as f32 / 24.0;
    let ideal_gap = (1.6 * s).max(1.0);
    let parity = size_px % 2;
    let max_gap = size_px.saturating_sub(2).max(1);
    let low_gap = {
        let mut g = (ideal_gap.floor() as u32).max(1);
        if g % 2 != parity {
            g = if g > 1 { g - 1 } else { g + 1 };
        }
        g.min(max_gap)
    };
    let high_gap = if low_gap + 2 <= max_gap {
        low_gap + 2
    } else {
        low_gap
    };
    let gap = if (high_gap as f32 - ideal_gap).abs() < (low_gap as f32 - ideal_gap).abs() {
        high_gap
    } else {
        low_gap
    };
    let max_pane = (size_px.saturating_sub(gap) / 2).max(1);
    let ideal_pane = ((19.0 * s - gap as f32) * 0.5).round().max(1.0) as u32;
    let pane = ideal_pane.min(max_pane);
    let total = 2 * pane + gap;
    let origin = size_px.saturating_sub(total) / 2;
    let radius = (1.6 * s).min(pane as f32 * 0.5);
    StartLogoLayout {
        origin: origin as f32,
        pane: pane as f32,
        gap: gap as f32,
        radius,
    }
}

/// Shared paint inputs for the three pieces of a dock pill. Kept as one value
/// so a repaint and a fresh creation can never derive different colours.
struct PillPaint {
    r: f32,
    bw: f32,
    stroke_w: f32,
    stroke_half: f32,
    top_bg: D2D1_COLOR_F,
    bot_bg: D2D1_COLOR_F,
    bd_col: D2D1_COLOR_F,
    spec_alpha: f32,
    spec_col: D2D1_COLOR_F,
    border_alpha: f32,
}

impl PillPaint {
    fn new(
        radius_px: f32,
        pill_h_px: f32,
        bg: (u8, u8, u8, f32),
        border: (u8, u8, u8, f32),
        dpi: f32,
        border_width_dips: f32,
        flat: bool,
    ) -> Self {
        let is_dark = (u16::from(bg.0) + u16::from(bg.1) + u16::from(bg.2)) < 384;
        let top_bg = if flat {
            color_rgba(bg.0, bg.1, bg.2, bg.3)
        } else {
            color_rgba(
                bg.0.saturating_add(if is_dark { 10 } else { 6 }),
                bg.1.saturating_add(if is_dark { 10 } else { 6 }),
                bg.2.saturating_add(if is_dark { 12 } else { 6 }),
                bg.3,
            )
        };
        let spec_alpha = if flat || bg.3 <= 0.0 {
            0.0
        } else if is_dark {
            0.14
        } else {
            0.72
        };
        let stroke_w = (border_width_dips * dpi).max(0.0);
        Self {
            r: radius_px.clamp(0.0, (pill_h_px * 0.5).max(0.0)),
            // Specular hairline thickness: never below one device pixel, so the
            // highlight stays visible at sub-100% dock scales.
            bw: dpi.max(1.0),
            stroke_w,
            stroke_half: stroke_w * 0.5,
            top_bg,
            bot_bg: color_rgba(bg.0, bg.1, bg.2, bg.3),
            bd_col: color_rgba(border.0, border.1, border.2, border.3),
            spec_alpha,
            spec_col: color_rgba(0xff, 0xff, 0xff, spec_alpha),
            border_alpha: border.3,
        }
    }

    /// One rounded cap. Fill owns the whole surface; specular and stroke sit on
    /// their own inner path so the border never pulls the fill inward (BUG-01).
    /// The inner edge stays open so it joins the center piece seamlessly.
    fn draw_cap(&self, dc: &ID2D1DeviceContext, w: f32, fh: f32, is_left: bool) -> Result<()> {
        unsafe {
            let bg_brush = linear_grad_brush(
                dc,
                (0.0, 0.0),
                (0.0, fh),
                &[(0.0, self.top_bg), (1.0, self.bot_bg)],
            )?;
            let bd_brush = dc.CreateSolidColorBrush(&self.bd_col, None)?;
            let spec_brush = linear_grad_brush(
                dc,
                (0.0, self.bw),
                (0.0, (fh * 0.62).max(self.bw + 1.0)),
                &[
                    (0.0, color_rgba(0xff, 0xff, 0xff, self.spec_alpha)),
                    (0.55, color_rgba(0xff, 0xff, 0xff, self.spec_alpha * 0.36)),
                    (1.0, color_rgba(0xff, 0xff, 0xff, 0.0)),
                ],
            )?;
            let r = self.r;
            let (fill_l, fill_r, spec_l, spec_r, stroke_l, stroke_r) = if is_left {
                (
                    0.0,
                    w + r * 2.0,
                    self.bw,
                    w + r * 2.0,
                    self.stroke_half,
                    w + r * 2.0,
                )
            } else {
                (
                    -(r * 2.0),
                    w,
                    -(r * 2.0),
                    w - self.bw,
                    -(r * 2.0),
                    w - self.stroke_half,
                )
            };
            let rr = rrect(fill_l, 0.0, fill_r, fh, r);
            let spec_rr = rrect(
                spec_l,
                self.bw,
                spec_r,
                fh - self.bw,
                (r - self.bw).max(0.5),
            );
            let stroke_rr = rrect(
                stroke_l,
                self.stroke_half,
                stroke_r,
                fh - self.stroke_half,
                (r - self.stroke_half).max(0.5),
            );
            dc.PushAxisAlignedClip(
                &rect(0.0, 0.0, w, fh),
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            dc.FillRoundedRectangle(&rr, &bg_brush);
            if self.spec_alpha > 0.0 {
                dc.DrawRoundedRectangle(&spec_rr, &spec_brush, self.bw, None);
            }
            if self.border_alpha > 0.0 && self.stroke_w > 0.0 {
                dc.DrawRoundedRectangle(&stroke_rr, &bd_brush, self.stroke_w, None);
            }
            dc.PopAxisAlignedClip();
        }
        Ok(())
    }

    /// The 1px stretchable middle strip.
    fn draw_center(&self, dc: &ID2D1DeviceContext, fh: f32) -> Result<()> {
        unsafe {
            let bg_brush = linear_grad_brush(
                dc,
                (0.0, 0.0),
                (0.0, fh),
                &[(0.0, self.top_bg), (1.0, self.bot_bg)],
            )?;
            let bd_brush = dc.CreateSolidColorBrush(&self.bd_col, None)?;
            let spec_brush = dc.CreateSolidColorBrush(&self.spec_col, None)?;
            dc.FillRectangle(&rect(0.0, 0.0, 1.0, fh), &bg_brush);
            if self.spec_alpha > 0.0 {
                dc.DrawLine(
                    Vector2 { X: 0.0, Y: self.bw },
                    Vector2 { X: 1.0, Y: self.bw },
                    &spec_brush,
                    self.bw,
                    None,
                );
            }
            if self.border_alpha > 0.0 && self.stroke_w > 0.0 {
                for y in [self.stroke_half, fh - self.stroke_half] {
                    dc.DrawLine(
                        Vector2 { X: 0.0, Y: y },
                        Vector2 { X: 1.0, Y: y },
                        &bd_brush,
                        self.stroke_w,
                        None,
                    );
                }
            }
        }
        Ok(())
    }
}

/// Filters premultiplied BGRA artwork down to `out` before it is drawn 1:1.
///
/// The bitmap draw samples linearly without mipmaps, so shrinking a badge or a
/// live tray icon there drops source pixels. Returns `None` when nothing
/// shrinks, or for a buffer that does not match its size.
fn shrink_premultiplied(premul: &[u8], source: (u32, u32), out: (u32, u32)) -> Option<Vec<u8>> {
    if out.0 > source.0 || out.1 > source.1 || out == source {
        return None;
    }
    // Every channel is filtered alike, so the BGRA order does not matter here.
    let mut pixels = opentaskbar_platform::icon_resample::resize_lanczos3(
        premul,
        source.0 as usize,
        source,
        out,
    )?;
    // The filter overshoots at hard edges; premultiplied colour never exceeds alpha.
    for px in pixels.as_chunks_mut::<4>().0 {
        let alpha = px[3];
        for channel in &mut px[..3] {
            *channel = (*channel).min(alpha);
        }
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_platform::icon_cache::GlyphTone;

    #[test]
    fn shrinking_artwork_keeps_every_source_column() {
        // One opaque white column in every fourth, 64 px down to 16: each output
        // pixel covers exactly one of them. Linear sampling alone reads two of
        // the four source columns and loses the stroke or doubles it.
        let source = 64_u32;
        let mut premul = vec![0u8; (source * source * 4) as usize];
        for (index, px) in premul.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if (index as u32 % source).is_multiple_of(4) {
                *px = [255; 4];
            }
        }
        let out = shrink_premultiplied(&premul, (source, source), (16, 16)).expect("shrinks");
        assert_eq!(out.len(), 16 * 16 * 4);
        for x in 4..12 {
            let alpha = out[(8 * 16 + x) * 4 + 3];
            assert!(
                (48..=80).contains(&alpha),
                "column {x} must keep a quarter of the stroke, got {alpha}"
            );
        }
    }

    #[test]
    fn shrinking_artwork_stays_premultiplied() {
        // Red tile on a transparent ground: hard edges make the filter overshoot.
        let source = 48_u32;
        let mut premul = vec![0u8; (source * source * 4) as usize];
        for (index, px) in premul.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (index as u32 % source, index as u32 / source);
            if (12..36).contains(&x) && (12..36).contains(&y) {
                *px = [0, 0, 255, 255];
            }
        }
        let out = shrink_premultiplied(&premul, (source, source), (18, 18)).expect("shrinks");
        assert!(
            out.as_chunks::<4>()
                .0
                .iter()
                .all(|px| px[..3].iter().all(|channel| *channel <= px[3]))
        );
        assert_eq!(out[(9 * 18 + 9) * 4..][..4], [0, 0, 255, 255]);
    }

    #[test]
    fn artwork_is_prefiltered_only_when_it_shrinks() {
        let premul = vec![255u8; 16 * 16 * 4];
        assert!(shrink_premultiplied(&premul, (16, 16), (16, 16)).is_none());
        assert!(shrink_premultiplied(&premul, (16, 16), (24, 24)).is_none());
        assert!(shrink_premultiplied(&premul, (16, 16), (8, 24)).is_none());
        assert!(
            shrink_premultiplied(&premul, (32, 32), (16, 16)).is_none(),
            "a short buffer is left to the upload check"
        );
    }

    #[test]
    fn glyph_halo_only_when_glyph_fights_the_pill_tone() {
        // White glyph: dark halo on a light pill, bare on a dark pill.
        assert_eq!(glyph_halo(GlyphTone::Light, false), Some(GlyphHalo::Dark));
        assert_eq!(glyph_halo(GlyphTone::Light, true), None);
        // Black glyph: light halo on a dark pill, bare on a light pill.
        assert_eq!(glyph_halo(GlyphTone::Dark, true), Some(GlyphHalo::Light));
        assert_eq!(glyph_halo(GlyphTone::Dark, false), None);
        // Pictorial / mid-tone icons never get a halo on either pill.
        assert_eq!(glyph_halo(GlyphTone::None, true), None);
        assert_eq!(glyph_halo(GlyphTone::None, false), None);
    }

    #[test]
    fn glass_light_tunings_match_the_spec() {
        // Critically damped pointer follow: ω=40, ζ=1.
        assert_eq!(
            (GLASS_LIGHT_FOLLOW.omega, GLASS_LIGHT_FOLLOW.zeta),
            (40.0, 1.0)
        );
        // Hover-exit intensity fade: the shared Gentle settle.
        assert_eq!((GLASS_LIGHT_FADE.omega, GLASS_LIGHT_FADE.zeta), (16.0, 1.0));
        assert_eq!(
            MotionPreset::Gentle.omega_zeta(),
            (GLASS_LIGHT_FADE.omega, GLASS_LIGHT_FADE.zeta)
        );
    }

    #[test]
    fn glass_light_smooths_high_rate_pointer_jitter() {
        let mut light = GlassHoverLight::new();
        light.aim(200.0, 50.0, true);
        let dt = 1.0 / 240.0;
        let mut frames = 0;
        while light.step(dt) {
            frames += 1;
            assert!(frames < 2400, "the approach never settled");
        }
        assert!((light.pos[0].value - 200.0).abs() < 0.05);
        assert_eq!(light.intensity.value, 1.0);

        // An 8 kHz pointer's ±6 px noise around a steady position: the light
        // must glide under it, never frame-chase the jitter.
        let mut max_frame_step = 0.0_f32;
        let mut prev = light.pos[0].value;
        for step in 0..120 {
            let jitter = if step % 2 == 0 { 6.0 } else { -6.0 };
            light.aim(200.0 + jitter, 50.0, true);
            light.step(dt);
            max_frame_step = max_frame_step.max((light.pos[0].value - prev).abs());
            prev = light.pos[0].value;
        }
        assert!(
            max_frame_step < 2.0,
            "pointer jitter leaked into the light: {max_frame_step}"
        );
        assert!(
            (light.pos[0].value - 200.0).abs() < 6.0,
            "the light stays on the pointer"
        );
    }

    #[test]
    fn glass_light_exit_fades_gently_to_zero_then_idles() {
        let mut light = GlassHoverLight::new();
        light.aim(200.0, 50.0, true);
        let dt = 1.0 / 60.0;
        let mut frames = 0;
        while light.step(dt) {
            frames += 1;
            assert!(frames < 600, "hover never settled");
        }
        assert_eq!(light.intensity.value, 1.0);

        light.exit(true);
        assert_eq!(light.intensity.target, 0.0);
        assert!(light.intensity.active, "the exit must fade, not snap");
        let mut fade_frames = 0;
        while light.step(dt) {
            fade_frames += 1;
            assert!(fade_frames < 600, "the Gentle fade never settled");
        }
        assert_eq!(light.intensity.value, 0.0);
        assert!(
            !light.in_motion(),
            "a dark parked light must not request frames"
        );
        assert!(fade_frames > 3, "the fade must be smooth, not instant");
        assert!(!light.step(dt), "a settled light requests no frames");
    }

    #[test]
    fn glass_light_reduced_motion_jumps_and_never_steps() {
        let mut light = GlassHoverLight::new();
        light.aim(313.0, 99.0, false);
        assert_eq!(
            (
                light.pos[0].value,
                light.pos[1].value,
                light.intensity.value
            ),
            (313.0, 99.0, 1.0)
        );
        assert!(!light.in_motion());
        light.exit(false);
        assert_eq!(light.intensity.value, 0.0);
        assert!(!light.in_motion());
        assert!(!light.step(1.0 / 60.0), "reduced motion must not step");
    }

    #[test]
    fn start_logo_layout_snaps_all_pane_edges_symmetrically_across_sizes() {
        for size_px in 14..=120 {
            let layout = start_logo_layout_px(size_px);
            let p0 = layout.origin;
            let p1 = layout.origin + layout.pane + layout.gap;
            let end = p1 + layout.pane;
            assert_eq!(
                p0.fract(),
                0.0,
                "size {size_px}: origin must be a whole pixel"
            );
            assert_eq!(
                layout.pane.fract(),
                0.0,
                "size {size_px}: pane must be a whole pixel"
            );
            assert_eq!(
                layout.gap.fract(),
                0.0,
                "size {size_px}: gap must be a whole pixel"
            );
            assert_eq!(
                (size_px as f32 - end),
                p0,
                "size {size_px}: margins must be symmetric"
            );
            assert!(layout.pane >= 1.0 && layout.gap >= 1.0);
            assert!(layout.radius >= 0.0 && layout.radius <= layout.pane * 0.5);
            let target_total = 19.0 * (size_px as f32 / 24.0);
            assert!(
                ((end - p0) - target_total).abs() <= 2.0,
                "size {size_px}: snapped total {} drifted too far from {target_total}",
                end - p0
            );
        }
        // Degenerate tiny surfaces stay inside bounds without panicking.
        for tiny in 0..=6 {
            let layout = start_logo_layout_px(tiny);
            let total = layout.origin + 2.0 * layout.pane + layout.gap;
            assert!(total <= tiny.max(1) as f32 || tiny < 2);
        }
    }
}
