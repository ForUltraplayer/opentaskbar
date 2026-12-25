#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or)]
use crate::atmosphere::SurfaceAtmosphere;
use crate::flyout::*;

/// Stopwatch header dial: case radius, center inset from the right edge and
/// center height (DIPs), plus the hero width kept clear beside the dial.
const STOPWATCH_DIAL_RADIUS_DIPS: f32 = 38.0;
const STOPWATCH_DIAL_RIGHT_INSET_DIPS: f32 = 60.0;
const STOPWATCH_DIAL_CENTER_Y_DIPS: f32 = 64.0;
const STOPWATCH_HERO_POCKET_DIPS: f32 = 104.0;

impl FlyoutState<'_> {
    pub(crate) fn paint(&mut self) {
        // SAFETY: `self.hwnd` is this flyout's own window, painted on its owner thread.
        unsafe {
            let hwnd = self.hwnd;
            let mut buffer = self.buffer.take();
            let mut dcomp_fg = self.dcomp_fg.take();
            let has_dcomp_fg = dcomp_fg.is_some();
            paint_buffered_d2d(hwnd, &mut buffer, dcomp_fg.as_mut(), |d2d, w, h| {
                self.paint_surface(d2d, w, h, has_dcomp_fg);
            });
            self.buffer = buffer;
            self.dcomp_fg = dcomp_fg;
        }
    }

    pub(crate) fn paint_surface(&mut self, d2d: &mut DcD2d, w: i32, h: i32, has_dcomp_fg: bool) {
        let dpi = self.dpi;
        let sf = |v: f32| v * dpi;
        let s = |v: f32| (v * dpi).round() as i32;
        let hover_t = |id: u32| self.hover_t.get(&id).copied().unwrap_or(0.0);
        let is_team_b = is_team_b_panel(&self.spec);
        let pad = s(flyout_pad_dips(&self.spec));
        let pad_f = pad as f32;
        let right_pad = pad;
        let card_r = sf(10.0);
        let pill_r = sf(8.0);
        let surface_atmosphere = !is_team_b
            && matches!(
                self.spec.atmosphere,
                Some(
                    SurfaceAtmosphere::Clock(_)
                        | SurfaceAtmosphere::Weather(..)
                        | SurfaceAtmosphere::WorldClock { .. }
                        | SurfaceAtmosphere::Battery { .. }
                        | SurfaceAtmosphere::Caffeine(_)
                        | SurfaceAtmosphere::Market(_)
                )
            );
        let analytics_header =
            matches!(self.spec.atmosphere, Some(SurfaceAtmosphere::Analytics(_)));
        let true_black = (surface_atmosphere || analytics_header || is_team_b)
            && opentaskbar_design::theme::ThemeManager::get_surface(
                opentaskbar_design::theme::SurfaceKind::Widget,
            )
            .background
                == opentaskbar_core::settings::SurfaceBackground::TrueBlack;
        let is_dark = self.is_dark || true_black;
        let border = self.border;
        let use_spatial_glass = has_dcomp_fg && border.glass_config.enabled;
        let focused_id = self
            .keyboard_index
            .and_then(|index| self.targets.get(index))
            .map(|target| target.id);
        let hovered_id = self.hovered_id;
        let power_mode_anim = self.power_mode_anim.as_ref();
        let grid_active_id = self.tray_ui.active_id(hovered_id, focused_id);
        let hover_pt = self.hover_pt;
        let row_drag = self.row_drag;
        let editing_state = &self.editing;
        let keyboard_index = self.keyboard_index;
        let targets = &self.targets;
        let spec = &self.spec;
        let content_top_px = self.content_top_px;
        let viewport_h_px = self.viewport_h_px;
        let content_h_px = self.content_h_px;
        let scroll_y = self.scroll_y;
        let max_s = self.max_scroll();
        let fixed = self.fixed_clipboard_height();
        let strip_scroll_x = self.strip_scroll_x;
        let max_strip_sx = self.max_strip_scroll_x();
        let strip_content_w_px = self.strip_content_w_px;
        let process_bounds = self.process_bounds;
        let process_scroll_y = self.process_scroll_y;
        let calendar_offset = self.calendar_scroll.offset();
        let spatial_glass = &mut self.spatial_glass;
        let icon_bitmaps = &mut self.icon_bitmaps;
        let screen_time_anim = self.screen_time_anim.as_deref();
        let wireless_battery_anim = self.wireless_battery_anim.as_deref();
        let tooltip_fit = &mut self.tray_ui.tooltip;
        let _ = self.shadow_rings;

        let mut pal = opentaskbar_design::active_palette_with_border(is_dark, Some(border.rgb));
        if use_spatial_glass && border.glass_config.frosted.is_some() {
            // The frosted body lets more of the backdrop through than the stock palette
            // expects from its secondary text.
            pal.text_secondary = FrostedBody::secondary_ink(is_dark);
        }
        let pal = pal;
        // Theme packs / editor tokens tint glass cards and hovers with the live palette;
        // the stock theme keeps the neutral white veils below.
        let themed = opentaskbar_design::theme::has_active_theme_customization();
        let border_w = (border.width_dips * dpi).clamp(1.0, 2.0);
        let system_colors = crate::win32::forced_window_colors();
        let surface_c = if let Some((_, base)) = system_colors {
            d2d_rgba(base, 1.0)
        } else if true_black {
            d2d_rgba((0, 0, 0), 1.0)
        } else if surface_atmosphere && border.glass_mode {
            d2d_rgba(
                if themed {
                    pal.surface
                } else {
                    SurfaceAtmosphere::glass_base(is_dark)
                },
                SurfaceAtmosphere::GLASS_BASE_ALPHA,
            )
        } else if use_spatial_glass {
            d2d_rgba(pal.surface, if is_dark { 0.24 } else { 0.12 })
        } else if border.glass_mode {
            d2d_rgba(pal.surface, border.glass_tint_alpha.clamp(0.18, 0.48))
        } else {
            d2d_rgba(pal.surface, 1.0)
        };
        let card_bg = if let Some((_, base)) = system_colors {
            d2d_rgba(base, 1.0)
        } else if border.glass_mode {
            d2d_rgba(pal.elevated, if is_dark { 0.42 } else { 0.62 })
        } else {
            d2d_rgba(pal.elevated, 1.0)
        };
        let hover_bg = if let Some((ink, _)) = system_colors {
            d2d_rgba(ink, 0.14)
        } else if border.glass_mode {
            d2d_rgba(pal.hover, if is_dark { 0.62 } else { 0.80 })
        } else {
            d2d_rgba(pal.hover, 1.0)
        };
        let border_col = d2d_rgba(pal.border_rgb, if is_dark { 0.85 } else { 1.0 });
        let subtle_border = d2d_rgba(pal.border_rgb, if is_dark { 0.55 } else { 0.85 });
        let accent = d2d_rgba(pal.widget_accent, 1.0);
        let interaction_accent = d2d_rgba(pal.accent, 1.0);
        let sel_fill = d2d_rgba(pal.selected_fill, 1.0);
        let sel_stroke = d2d_rgba(pal.selected_stroke, 1.0);
        let sel_fg = d2d_rgba(pal.selected_fg, 1.0);
        let success = d2d_rgba(pal.success, 1.0);
        let on_success = d2d_rgba(
            if is_dark {
                (0x10, 0x1a, 0x16)
            } else {
                (0xff, 0xff, 0xff)
            },
            1.0,
        );
        let primary_fill = if themed {
            d2d_rgba(pal.accent, if is_dark { 0.30 } else { 1.0 })
        } else if is_dark {
            sel_fill
        } else {
            interaction_accent
        };
        let primary_stroke = if themed {
            d2d_rgba(pal.accent, 1.0)
        } else if is_dark {
            sel_stroke
        } else {
            interaction_accent
        };
        let primary_fg = if is_dark {
            d2d_rgba(pal.text_primary, 1.0)
        } else {
            d2d_rgba((0xff, 0xff, 0xff), 1.0)
        };
        let system_ink = system_colors.map(|(ink, _)| ink);
        let atmosphere = spec
            .atmosphere
            .filter(|_| system_ink.is_none())
            .map(|p| (p, p.palette(is_dark)));
        let header_ink = system_ink.or_else(|| atmosphere.map(|_| SurfaceAtmosphere::ink(is_dark)));
        let builtin_header = atmosphere.filter(|(scene, _)| scene.has_builtin_header());
        // Stopwatch: a crafted header dial (mood, palette and the elapsed time read
        // back from the hero readout), a split hero and a mood-tinted primary button.
        let stopwatch_dial = if is_team_b {
            None
        } else {
            atmosphere.and_then(|(scene, sky)| {
                let SurfaceAtmosphere::Stopwatch(mood) = scene else {
                    return None;
                };
                let elapsed_cs = spec.blocks.iter().find_map(|block| match block {
                    FlyoutBlock::Hero { value, .. } => stopwatch_elapsed_cs(value),
                    _ => None,
                });
                Some((mood, sky, elapsed_cs.unwrap_or(0)))
            })
        };
        let battery = atmosphere.and_then(|(scene, sky)| {
            let SurfaceAtmosphere::Battery {
                percent,
                charging,
                flowing,
            } = scene
            else {
                return None;
            };
            let phase = if flowing {
                (self.anim_start.elapsed().as_secs_f32() / 3.2).fract()
            } else {
                0.0
            };
            Some((percent, charging, phase, sky))
        });
        let header_title_fg =
            builtin_header.map(|_| d2d_rgba(SurfaceAtmosphere::ink(is_dark), 1.0));
        let header_subtitle_fg =
            builtin_header.map(|_| d2d_rgba(SurfaceAtmosphere::builtin_subtitle_ink(is_dark), 1.0));
        // Preserve theme-pack text pairs on calendar cells, tiles and forecast rows.
        let ink = if matches!(
            spec.atmosphere,
            Some(
                SurfaceAtmosphere::Prayer(_)
                    | SurfaceAtmosphere::Analytics(_)
                    | SurfaceAtmosphere::MediaCover { .. },
            )
        ) || (surface_atmosphere && !themed)
        {
            header_ink
        } else {
            system_ink
        };
        let text_fg = d2d_rgba(ink.unwrap_or(pal.text_primary), 1.0);
        let muted_fg = d2d_rgba(ink.unwrap_or(pal.text_secondary), 1.0);
        let dim_fg = if matches!(spec.atmosphere, Some(SurfaceAtmosphere::Clock(_))) {
            let dim = if border.glass_mode && !themed {
                SurfaceAtmosphere::secondary_glass_ink(is_dark, pal.text_secondary)
            } else {
                pal.text_secondary
            };
            d2d_rgba(system_ink.unwrap_or(dim), 1.0)
        } else {
            d2d_rgba(pal.text_secondary, 0.72)
        };
        let danger_bg = d2d_rgba(pal.danger_hover_bg, 1.0);
        let danger_stroke = d2d_rgba(pal.danger, 0.72);
        let danger_fg = d2d_rgba(pal.danger_fg, 1.0);
        let sep_col = d2d_rgba(pal.sep_rgb, if is_dark { 0.85 } else { 1.0 });
        let scroll_col = d2d_rgba(pal.text_secondary, 0.45);
        let track_col = d2d_rgba(pal.border_rgb, 1.0);
        let thumb_core = d2d_rgba((0xff, 0xff, 0xff), 1.0);
        let thumb_halo = d2d_rgba(pal.widget_accent, 0.22);

        let weather_phase = if decorative_motion_enabled() && !self.hwnd.is_null() {
            (self.anim_start.elapsed().as_secs_f32() / 2.4).fract()
        } else {
            0.0
        };
        let well_bg = d2d_rgba(pal.canvas, 1.0);
        let mut draw = |d2d: &mut DcD2d, w: i32, h: i32| {
            let wf = w as f32;
            let hf_win = h as f32;
            let content_w = (w - pad - right_pad).max(s(120.0));
            let content_wf = content_w as f32;
            let mut team_b_ctx = super::team_b::TeamBPaintCtx::new(
                dpi,
                is_dark,
                pad,
                content_w,
                hovered_id,
                focused_id,
                editing_state.as_ref(),
                system_ink,
                &pal,
            );
            if is_dark
                && system_ink.is_none()
                && matches!(
                    spec.blocks.first(),
                    Some(FlyoutBlock::Gallery {
                        item: GalleryItem::Surface(GallerySurface::Weather),
                        ..
                    })
                )
            {
                team_b_ctx.sub_fg = d2d_rgba(pal.text_secondary, 1.0);
            }
            if let Some(glass) = spatial_glass {
                glass.sync_rect(0.0, 0.0, wf, hf_win, sf(14.0).round(), dpi, 0.0, 0.0);
            }
            if is_team_b {
                super::team_b::paint_team_b_surface(
                    d2d,
                    wf,
                    hf_win,
                    sf(14.0),
                    spec,
                    border,
                    use_spatial_glass || self.hwnd.is_null(),
                    system_colors,
                    true_black,
                    &pal,
                    atmosphere,
                );
            } else if use_spatial_glass {
                d2d.clear(d2d_rgba((0, 0, 0), 0.0));
                d2d.fill_rrect(0.0, 0.0, wf, hf_win, sf(14.0), surface_c);
            } else {
                d2d.clear(surface_c);
            }

            if !is_team_b && let Some((scene, sky)) = atmosphere {
                if let SurfaceAtmosphere::Weather(kind, _) = scene {
                    // Continuous full-surface diagonal blue gradient matching the owner's
                    // #weather design (`linear-gradient(162deg, #476581 0, #2c4257 38%, #1d2a39 78%)`).
                    // SAFETY: brushes belong to the active DC render target for this frame.
                    unsafe {
                        let _painted =
                            paint_weather_surface_gradient(d2d, wf, h as f32, sf(14.0), is_dark);
                    }
                    if decorative_motion_enabled() {
                        paint_weather_header_cues(d2d, wf, dpi, kind, is_dark, weather_phase);
                    }
                } else if matches!(
                    scene,
                    SurfaceAtmosphere::QuickNetworkWifi
                        | SurfaceAtmosphere::QuickNetworkBluetooth
                        | SurfaceAtmosphere::Audio(_)
                        | SurfaceAtmosphere::Storage(_)
                ) {
                    if !true_black && !border.glass_mode {
                        // SAFETY: the bound render target outlives the local gradient brush.
                        unsafe {
                            let _painted =
                                paint_gallery_panel_gradient(d2d, wf, hf_win, scene, is_dark);
                        }
                    }
                } else {
                    let progress = builtin_motif_progress(spec);
                    // SAFETY: all brushes and the temporary layer belong to the current DC render target.
                    unsafe {
                        let _painted =
                            paint_atmosphere_header(d2d, wf, dpi, scene, sky, is_dark, progress);
                    }
                }
            }
            if let Some((mood, sky, elapsed_cs)) = stopwatch_dial {
                // SAFETY: the factory and DC render target belong to this live paint pass.
                unsafe {
                    let _painted = crate::atmosphere_motif::draw_stopwatch_motif(
                        d2d.factory(),
                        d2d.target(),
                        (
                            wf - sf(STOPWATCH_DIAL_RIGHT_INSET_DIPS),
                            sf(STOPWATCH_DIAL_CENTER_Y_DIPS),
                        ),
                        sf(STOPWATCH_DIAL_RADIUS_DIPS),
                        mood,
                        elapsed_cs,
                        sky,
                        is_dark,
                    );
                }
            }
            // Keep the status readable on work areas too narrow for both columns.
            let cell_width = if let Some((percent, charging, phase, sky)) = battery
                && content_wf >= sf(272.0)
                && scroll_y == 0
            {
                let _painted = crate::atmosphere_motif::draw_battery_cell(
                    d2d,
                    (wf - sf(66.0), sf(66.0)),
                    dpi,
                    percent,
                    charging,
                    phase,
                    sky,
                    is_dark,
                );
                sf(92.0)
            } else {
                0.0
            };

            // Header title + optional subtitle. Reserve a right-hand pocket only for
            // Prayer motifs (Clock and Weather render beside the hero).
            let has_header_motif = matches!(spec.atmosphere, Some(SurfaceAtmosphere::Prayer(_)));
            let header_action = spec.blocks.iter().find_map(|block| match block {
                FlyoutBlock::HeaderAction { id, glyph, label } => Some((*id, *glyph, label)),
                _ => None,
            });
            let dir = crate::direction::direction();
            let header_right = if has_header_motif {
                wf - sf(54.0)
            } else if header_action.is_some() {
                wf - pad_f - sf(30.0)
            } else {
                wf - pad_f - cell_width
            };
            let (header_l, header_r) =
                crate::direction::mirror_span(dir, 0.0, wf, pad_f, header_right);
            if let Some((id, glyph, _)) = header_action {
                let rect = header_action_rect(w, pad, dpi);
                let active = hovered_id.or(focused_id) == Some(id);
                // A resting chip keeps the header action (e.g. the grid/list
                // switch) visible as a control instead of appearing only on
                // hover; hovering or focusing deepens it.
                d2d.fill_rrect_bordered(
                    rect.left as f32,
                    rect.top as f32,
                    rect.right as f32,
                    rect.bottom as f32,
                    sf(7.0),
                    if active { hover_bg } else { card_bg },
                    if active { subtle_border } else { border_col },
                    sf(1.0),
                );
                if let Some(glyph) = char::from_u32(u32::from(glyph)) {
                    d2d.draw_glyph(
                        glyph,
                        d2d_rect(
                            rect.left as f32,
                            rect.top as f32,
                            rect.right as f32,
                            rect.bottom as f32,
                        ),
                        sf(14.0),
                        if active { text_fg } else { muted_fg },
                    );
                }
            }
            if !spec.title.is_empty() {
                d2d.draw_text(
                    &spec.title,
                    d2d_rect(header_l, pad_f, header_r, pad_f + sf(22.0)),
                    sf(14.5),
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    TextAlign::Start,
                    header_title_fg.unwrap_or(text_fg),
                    false,
                );
                let action_label: Option<std::borrow::Cow<'_, str>> =
                    spec.blocks.iter().find_map(|block| match block {
                        FlyoutBlock::AppRow {
                            identity,
                            pin_id,
                            stop_id,
                            close_id,
                            pinned,
                            ..
                        } => {
                            let active = hovered_id.or(focused_id);
                            let is_tray_row = identity.is_some() || stop_id.is_some();
                            if active == Some(*pin_id) && is_tray_row {
                                Some(std::borrow::Cow::Borrowed(loc::t(if *pinned {
                                    "UnpinTrayIcon"
                                } else {
                                    "PinTrayIcon"
                                })))
                            } else if active.is_some() && active == *stop_id {
                                Some(std::borrow::Cow::Borrowed(loc::t(loc::Key::Terminate)))
                            } else if is_tray_row && active.is_some() && active == *close_id {
                                Some(std::borrow::Cow::Borrowed(loc::t(loc::Key::CloseWindow)))
                            } else {
                                None
                            }
                        }
                        FlyoutBlock::HeaderAction { id, label, .. } => (hovered_id.or(focused_id)
                            == Some(*id))
                        .then_some(std::borrow::Cow::Borrowed(label.as_str())),
                        FlyoutBlock::QuoteRow { pin_id, pinned, .. } => {
                            let active = hovered_id.or(focused_id);
                            (active == Some(*pin_id)).then(|| {
                                std::borrow::Cow::Borrowed(loc::t(if *pinned {
                                    "CryptoPinnedToDock"
                                } else {
                                    "CryptoPinToDock"
                                }))
                            })
                        }
                        _ => None,
                    });
                if let Some(sub) = action_label.as_deref().or(spec.subtitle.as_deref()) {
                    d2d.draw_text(
                        sub,
                        d2d_rect(header_l, pad_f + sf(23.0), header_r, pad_f + sf(41.0)),
                        sf(11.5),
                        DWRITE_FONT_WEIGHT_NORMAL,
                        TextAlign::Start,
                        header_subtitle_fg.unwrap_or(muted_fg),
                        false,
                    );
                }
            }
            if let Some(FlyoutBlock::WirelessBatteryPanel(panel)) = spec.blocks.first() {
                super::wireless_battery::paint_wireless_battery_header(
                    d2d,
                    panel,
                    wireless_battery_anim,
                    hovered_id,
                    w,
                    pad,
                    content_w,
                    dpi,
                    is_dark,
                    &pal,
                );
            }

            let clip_top = content_top_px;
            let clip_bottom = content_top_px + viewport_h_px;
            unsafe {
                d2d.target().PushAxisAlignedClip(
                    &d2d_rect(0.0, clip_top as f32, wf, clip_bottom as f32),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }

            // Reserve a pocket beside (and scrolling with) the first hero's right-hand value
            // for Clock (Date) and Weather only.
            let hero_motif = |d2d: &DcD2d, right: f32, center_y: f32| {
                if let Some((
                    scene @ (SurfaceAtmosphere::Clock(_) | SurfaceAtmosphere::Weather(..)),
                    sky,
                )) = atmosphere
                    && content_wf >= sf(250.0)
                {
                    let _painted = draw_header_motif(
                        d2d,
                        (right - sf(18.0), center_y),
                        sf(1.4),
                        scene,
                        sky,
                        is_dark,
                    );
                    sf(36.0)
                } else {
                    0.0
                }
            };
            let hero_fg = d2d_rgba(header_ink.unwrap_or(pal.text_primary), 1.0);
            let hero_sub = d2d_rgba(header_ink.unwrap_or(pal.text_secondary), 1.0);
            let mut y = content_top_px - if fixed > 0 { 0 } else { scroll_y };
            let mut in_text_list = false;
            for (block_index, block) in spec.blocks.iter().enumerate() {
                if fixed > 0
                    && !in_text_list
                    && matches!(block, FlyoutBlock::ClipboardItemRow { .. })
                {
                    in_text_list = true;
                    y -= scroll_y;
                    // SAFETY: the list is the final group and the clip is popped after the loop.
                    unsafe {
                        d2d.target().PushAxisAlignedClip(
                            &d2d_rect(
                                pad_f,
                                (content_top_px + fixed) as f32,
                                pad_f + content_wf,
                                clip_bottom as f32,
                            ),
                            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        );
                    }
                }
                let block_h = block_height_px_for_width(block, dpi, content_w);
                if !block_intersects_viewport(y, y + block_h, clip_top, clip_bottom) {
                    y += block_h;
                    continue;
                }
                let yf = y as f32;
                match block {
                    FlyoutBlock::Hero { value, caption, .. }
                        if stopwatch_dial.is_some() && value.contains('.') =>
                    {
                        // Stopwatch hero: a 40 DIP tabular `mm:ss` with smaller, muted
                        // centiseconds on the same baseline, kept clear of the header dial.
                        let val_h = s(46.0);
                        let (top, bottom) = (yf, yf + val_h as f32);
                        let right_limit = (pad_f + content_wf - sf(STOPWATCH_HERO_POCKET_DIPS))
                            .max(pad_f + sf(120.0));
                        let (clock, centis) =
                            value.rsplit_once('.').unwrap_or((value.as_str(), ""));
                        let main_px = sf(40.0);
                        let centis_px = main_px * 0.7;
                        let clock_w =
                            d2d.measure_text_width(clock, main_px, DWRITE_FONT_WEIGHT_BOLD, true);
                        d2d.draw_text(
                            clock,
                            d2d_rect(pad_f, top, right_limit, bottom),
                            main_px,
                            DWRITE_FONT_WEIGHT_BOLD,
                            TextAlign::Start,
                            hero_fg,
                            true,
                        );
                        // Both runs are vertically centred; shift the smaller one down so
                        // the baselines meet (Segoe UI baseline sits ~0.41 em below centre).
                        let drop = (main_px - centis_px) * 0.41;
                        let hero_muted = d2d_rgba(header_ink.unwrap_or(pal.text_secondary), 0.62);
                        d2d.draw_text(
                            &format!(".{centis}"),
                            d2d_rect(pad_f + clock_w, top + drop, right_limit, bottom + drop),
                            centis_px,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            hero_muted,
                            true,
                        );
                        if let Some(cap) = caption {
                            // Mood dot + state caption (Ready / Running / Paused).
                            let cap_top = bottom + sf(2.0);
                            let cap_bottom = bottom + sf(20.0);
                            let dot_r = sf(3.5);
                            if let Some((_, sky, _)) = stopwatch_dial {
                                d2d.fill_circle(
                                    pad_f + dot_r,
                                    (cap_top + cap_bottom) * 0.5,
                                    dot_r,
                                    d2d_rgba(sky.accent, 1.0),
                                );
                            }
                            d2d.draw_text(
                                cap,
                                d2d_rect(
                                    pad_f + dot_r * 2.0 + sf(6.0),
                                    cap_top,
                                    right_limit,
                                    cap_bottom,
                                ),
                                sf(12.0),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                hero_sub,
                                false,
                            );
                            y += val_h + s(22.0);
                        } else {
                            y += val_h + s(6.0);
                        }
                    }
                    FlyoutBlock::Hero {
                        value,
                        caption,
                        centered,
                        large,
                        right_meta,
                    } => {
                        let pt = if battery.is_some() {
                            44.0
                        } else if *large {
                            38.0
                        } else {
                            28.0
                        };
                        let val_h = if *large { s(46.0) } else { s(34.0) };
                        let align = if *centered {
                            TextAlign::Center
                        } else {
                            TextAlign::Start
                        };
                        let right_limit = if right_meta.is_some() {
                            pad_f + content_wf - sf(68.0)
                        } else {
                            pad_f + content_wf
                        };
                        let right_limit = right_limit
                            - cell_width
                            - hero_motif(d2d, right_limit, yf + val_h as f32 * 0.5);
                        d2d.draw_text(
                            value,
                            d2d_rect(pad_f, yf, right_limit, yf + val_h as f32),
                            sf(pt),
                            DWRITE_FONT_WEIGHT_BOLD,
                            align,
                            hero_fg,
                            true,
                        );
                        if let Some(meta) = right_meta {
                            let pill_w = sf(64.0).min(content_wf * 0.35);
                            let pill_h = sf(22.0);
                            let pl = pad_f + content_wf - pill_w;
                            let pt_y = yf + ((val_h as f32) - pill_h) * 0.5;
                            d2d.fill_rrect_bordered(
                                pl,
                                pt_y,
                                pl + pill_w,
                                pt_y + pill_h,
                                sf(6.0),
                                card_bg,
                                subtle_border,
                                1.0,
                            );
                            d2d.draw_text(
                                meta,
                                d2d_rect(pl + sf(4.0), pt_y, pl + pill_w - sf(4.0), pt_y + pill_h),
                                sf(10.5),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Center,
                                hero_sub,
                                true,
                            );
                        }
                        if let Some(cap) = caption {
                            d2d.draw_text(
                                cap,
                                d2d_rect(
                                    pad_f,
                                    yf + val_h as f32 + sf(2.0),
                                    pad_f + content_wf - cell_width,
                                    yf + val_h as f32 + sf(20.0),
                                ),
                                sf(12.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                align,
                                hero_sub,
                                false,
                            );
                            y += val_h + s(22.0);
                        } else {
                            y += val_h + s(6.0);
                        }
                    }
                    FlyoutBlock::HeroHeader {
                        glyph,
                        glyph_color,
                        title,
                        subtitle,
                        right_value,
                    } => {
                        let well = sf(44.0);
                        let is_finance_glyph = matches!(*glyph, 0xe945 | 0xe8c7 | 0xe9d2);
                        let brand_logo = is_finance_glyph
                            .then(|| opentaskbar_design::brand_paths::finance_hero_logo(title))
                            .flatten();
                        let icon_rgb = system_ink
                            .or_else(|| brand_logo.map(|(_, rgb)| rgb))
                            .unwrap_or(*glyph_color);
                        let dir = crate::direction::direction();
                        let m_hero = |l: f32, r: f32| {
                            crate::direction::mirror_span(dir, pad_f, pad_f + content_wf, l, r)
                        };
                        let (well_l, well_r) = m_hero(pad_f, pad_f + well);
                        let well_fill = d2d_rgba(icon_rgb, if is_dark { 0.16 } else { 0.13 });
                        let well_stroke = d2d_rgba(icon_rgb, if is_dark { 0.34 } else { 0.28 });
                        d2d.fill_rrect_bordered(
                            well_l,
                            yf,
                            well_r,
                            yf + well,
                            sf(12.0),
                            well_fill,
                            well_stroke,
                            1.0,
                        );
                        let drew_brand = brand_logo.is_some_and(|(path, _)| {
                            let inset = sf(10.0);
                            d2d.draw_brand_path(
                                path,
                                d2d_rect(
                                    well_l + inset,
                                    yf + inset,
                                    well_r - inset,
                                    yf + well - inset,
                                ),
                                icon_rgb,
                                1.0,
                            )
                        });
                        if !drew_brand {
                            if is_finance_glyph
                                && let Some(ch) = title
                                    .split('/')
                                    .next()
                                    .and_then(|s| s.trim().chars().find(|c| c.is_alphanumeric()))
                            {
                                let mono = ch.to_uppercase().to_string();
                                d2d.draw_text(
                                    &mono,
                                    d2d_rect(well_l, yf, well_r, yf + well),
                                    sf(20.0),
                                    DWRITE_FONT_WEIGHT_BOLD,
                                    TextAlign::Center,
                                    d2d_rgba(icon_rgb, 1.0),
                                    false,
                                );
                            } else {
                                let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E706}');
                                d2d.draw_glyph(
                                    ch,
                                    d2d_rect(well_l, yf, well_r, yf + well),
                                    sf(22.0),
                                    d2d_rgba(icon_rgb, 1.0),
                                );
                            }
                        }

                        let art_reserve = 0.0;
                        // Size the right-hand value by measurement: the largest face whose
                        // text fits half the row wins, so prices and status strings are
                        // never clipped at a fixed 82 DIP box.
                        let right_cap = content_wf * 0.5;
                        let (rv_size, right_w) =
                            right_value.as_deref().map_or((sf(26.0), 0.0), |rv| {
                                let sizes = [26.0, 20.0, 16.0, 13.0];
                                let mut chosen = (sf(sizes[sizes.len() - 1]), right_cap);
                                for size in sizes {
                                    let width = d2d.measure_text_width(
                                        rv,
                                        sf(size),
                                        DWRITE_FONT_WEIGHT_BOLD,
                                        true,
                                    ) + sf(8.0);
                                    if width <= right_cap {
                                        chosen = (sf(size), width.max(sf(40.0)));
                                        break;
                                    }
                                }
                                chosen
                            });
                        let raw_text_l = pad_f + well + sf(12.0);
                        let raw_text_r =
                            (pad_f + content_wf - right_w - art_reserve).max(raw_text_l + sf(40.0));
                        let raw_value_l = raw_text_r;
                        let raw_text_r = raw_text_r - hero_motif(d2d, raw_text_r, yf + well * 0.5);
                        let (text_l, text_r) = m_hero(raw_text_l, raw_text_r);
                        let (val_l, val_r) = m_hero(raw_value_l, pad_f + content_wf);
                        if let Some(sub) = subtitle {
                            d2d.draw_text(
                                title,
                                d2d_rect(text_l, yf + sf(2.0), text_r, yf + sf(24.0)),
                                sf(15.0),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                hero_fg,
                                false,
                            );
                            d2d.draw_text(
                                sub,
                                d2d_rect(text_l, yf + sf(24.0), text_r, yf + sf(42.0)),
                                sf(12.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                hero_sub,
                                false,
                            );
                        } else {
                            d2d.draw_text(
                                title,
                                d2d_rect(text_l, yf, text_r, yf + well),
                                sf(15.0),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                hero_fg,
                                false,
                            );
                        }
                        if let Some(rv) = right_value {
                            d2d.draw_text(
                                rv,
                                d2d_rect(val_l, yf, val_r, yf + well),
                                rv_size,
                                DWRITE_FONT_WEIGHT_BOLD,
                                TextAlign::End,
                                hero_fg,
                                true,
                            );
                        }
                        y += s(52.0);
                    }
                    FlyoutBlock::CalendarGrid {
                        year,
                        month,
                        weeks,
                        today,
                        selected,
                        view,
                        prev_month_id,
                        title_id,
                        next_month_id,
                        day_id_base,
                        marked_cells,
                        note_cells,
                        ics_cells,
                        labels,
                        ..
                    } if is_team_b => {
                        super::team_b::paint_team_b_calendar_grid(
                            d2d,
                            &team_b_ctx,
                            &mut y,
                            *year,
                            *month,
                            *weeks,
                            calendar_offset,
                            *today,
                            *selected,
                            *view,
                            *prev_month_id,
                            *title_id,
                            *next_month_id,
                            *day_id_base,
                            *marked_cells,
                            *note_cells,
                            *ics_cells,
                            labels,
                        );
                    }
                    FlyoutBlock::CalendarGrid {
                        year,
                        month,
                        weeks,
                        today,
                        selected,
                        view,
                        prev_year_id,
                        prev_month_id,
                        title_id,
                        next_month_id,
                        next_year_id,
                        day_id_base,
                        marked_cells,
                        note_cells,
                        ics_cells,
                        labels,
                    } => {
                        let nav_h = s(30.0);
                        let nav_hf = nav_h as f32;
                        let btn_w = s(28.0);
                        let gap = s(2.0);
                        let right = pad + content_w;
                        let nav_btns = if crate::direction::direction().is_rtl() {
                            [
                                (*prev_year_id, '\u{E76C}', true, right - btn_w, right),
                                (
                                    *prev_month_id,
                                    '\u{E76C}',
                                    false,
                                    right - btn_w * 2 - gap,
                                    right - btn_w - gap,
                                ),
                                (
                                    *next_month_id,
                                    '\u{E76B}',
                                    false,
                                    pad + btn_w + gap,
                                    pad + btn_w * 2 + gap,
                                ),
                                (*next_year_id, '\u{E76B}', true, pad, pad + btn_w),
                            ]
                        } else {
                            [
                                (*prev_year_id, '\u{E76B}', true, pad, pad + btn_w),
                                (
                                    *prev_month_id,
                                    '\u{E76B}',
                                    false,
                                    pad + btn_w + gap,
                                    pad + btn_w * 2 + gap,
                                ),
                                (
                                    *next_month_id,
                                    '\u{E76C}',
                                    false,
                                    right - btn_w * 2 - gap,
                                    right - btn_w - gap,
                                ),
                                (*next_year_id, '\u{E76C}', true, right - btn_w, right),
                            ]
                        };
                        for (id, glyph, double, l, r) in nav_btns {
                            let lf = l as f32;
                            let rf = r as f32;
                            let hov = hovered_id == Some(id);
                            if hov {
                                d2d.fill_rrect(lf, yf, rf, yf + nav_hf, sf(7.0), hover_bg);
                            }
                            let fg = if hov { text_fg } else { muted_fg };
                            if double {
                                let shift = if crate::direction::direction().is_rtl() {
                                    -sf(2.6)
                                } else {
                                    sf(2.6)
                                };
                                d2d.draw_glyph(
                                    glyph,
                                    d2d_rect(lf - shift, yf, rf - shift, yf + nav_hf),
                                    sf(9.5),
                                    fg,
                                );
                                d2d.draw_glyph(
                                    glyph,
                                    d2d_rect(lf + shift, yf, rf + shift, yf + nav_hf),
                                    sf(9.5),
                                    fg,
                                );
                            } else {
                                d2d.draw_glyph(
                                    glyph,
                                    d2d_rect(lf, yf, rf, yf + nav_hf),
                                    sf(11.0),
                                    fg,
                                );
                            }
                        }
                        let tl = (pad + btn_w * 2 + gap * 2) as f32;
                        let tr = (right - btn_w * 2 - gap * 2) as f32;
                        if hovered_id == Some(*title_id) {
                            d2d.fill_rrect(tl, yf, tr, yf + nav_hf, sf(7.0), hover_bg);
                        }
                        let decade_start = (*year / 10) * 10;
                        let title_str = match view {
                            CalendarView::Days => {
                                telemetry::format_month_year(loc::language(), *year, *month)
                            }
                            CalendarView::Months => year.to_string(),
                            CalendarView::Years => {
                                format!("{decade_start} \u{2013} {}", decade_start + 9)
                            }
                        };
                        d2d.draw_text(
                            &title_str,
                            d2d_rect(tl, yf, tr, yf + nav_hf),
                            sf(opentaskbar_design::fonts::scaled_role_size(
                                opentaskbar_design::tokens::TypeRole::ChipPrimary,
                            )),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Center,
                            text_fg,
                            true,
                        );
                        y += nav_h + s(8.0);

                        let sel_tint = d2d_rgba(pal.accent, if is_dark { 0.16 } else { 0.12 });
                        let amber_dot = d2d_rgba(pal.warning, 1.0);

                        match view {
                            CalendarView::Days => {
                                // Weekday headers follow the user's culture (`FirstDayOfWeek`).
                                let cell_w = content_w / 7;
                                let first_day = weeks.first_weekday();
                                let cal_dir = crate::direction::direction();
                                let order = calendar_weekday_order(first_day);
                                for (i, &dow_idx) in order.iter().enumerate() {
                                    let dow = weekday_short_label(dow_idx);
                                    let vis_i = crate::direction::grid_col(cal_dir, i, 7) as i32;
                                    let cl = (pad + vis_i * cell_w) as f32;
                                    let cr = (pad + (vis_i + 1) * cell_w) as f32;
                                    let is_weekend = matches!(dow_idx, 0 | 6);
                                    let hdr_fg = if is_weekend { dim_fg } else { muted_fg };
                                    d2d.draw_text(
                                        &dow,
                                        d2d_rect(cl, y as f32, cr, y as f32 + sf(18.0)),
                                        sf(10.5),
                                        DWRITE_FONT_WEIGHT_MEDIUM,
                                        TextAlign::Center,
                                        hdr_fg,
                                        false,
                                    );
                                }
                                y += s(20.0);

                                let cell_h = s(32.0);
                                let cell_r = sf(8.0);

                                for cell in 0..42i32 {
                                    let row = cell / 7;
                                    let col =
                                        crate::direction::grid_col(cal_dir, (cell % 7) as usize, 7)
                                            as i32;
                                    let Some((cy, cm, cd)) = weeks.date(cell as u32) else {
                                        continue;
                                    };
                                    let in_month = (cy, cm) == (*year, *month);
                                    let is_today = (cy, cm, cd) == *today;
                                    let is_sel = selected.is_some_and(|sel| sel == (cy, cm, cd))
                                        && !is_today;
                                    let id = day_id_base + cell as u32;
                                    let is_hov = hovered_id == Some(id);

                                    let l = (pad + col * cell_w) as f32 + sf(2.0);
                                    let t = (y + row * cell_h) as f32 + sf(2.0);
                                    let r = (pad + (col + 1) * cell_w) as f32 - sf(2.0);
                                    let b = (y + (row + 1) * cell_h) as f32 - sf(2.0);

                                    if is_today {
                                        d2d.fill_rrect_bordered(
                                            l,
                                            t,
                                            r,
                                            b,
                                            cell_r,
                                            primary_fill,
                                            primary_stroke,
                                            border_w,
                                        );
                                    } else if is_sel {
                                        d2d.fill_rrect_bordered(
                                            l,
                                            t,
                                            r,
                                            b,
                                            cell_r,
                                            sel_tint,
                                            interaction_accent,
                                            1.2,
                                        );
                                    } else if is_hov {
                                        d2d.fill_rrect(l, t, r, b, cell_r, hover_bg);
                                    }

                                    let fg = if is_today {
                                        primary_fg
                                    } else if in_month {
                                        text_fg
                                    } else {
                                        dim_fg
                                    };
                                    let weight = if is_today || is_sel {
                                        DWRITE_FONT_WEIGHT_SEMI_BOLD
                                    } else {
                                        DWRITE_FONT_WEIGHT_NORMAL
                                    };
                                    let ds = cd.to_string();
                                    d2d.draw_text(
                                        &ds,
                                        d2d_rect(l, t, r, b),
                                        sf(12.0),
                                        weight,
                                        TextAlign::Center,
                                        fg,
                                        true,
                                    );
                                    if in_month && let Some(label) = labels.get(cd as usize - 1) {
                                        if !label.badge.is_empty() {
                                            d2d.draw_text(
                                                label.badge,
                                                d2d_rect(r - sf(12.0), t, r, t + sf(13.0)),
                                                sf(9.0),
                                                DWRITE_FONT_WEIGHT_MEDIUM,
                                                TextAlign::Center,
                                                fg,
                                                false,
                                            );
                                        }
                                        if label.highlighted {
                                            d2d.fill_circle(
                                                l + sf(5.0),
                                                t + sf(5.0),
                                                sf(2.0),
                                                if is_today {
                                                    primary_fg
                                                } else {
                                                    interaction_accent
                                                },
                                            );
                                        }
                                    }
                                    let has_note = note_cells & (1 << cell) != 0;
                                    let has_rem = marked_cells & (1 << cell) != 0;
                                    let dot_y = b - sf(3.8);
                                    let dot_r = sf(1.8);
                                    let cx = (l + r) / 2.0;
                                    let note_col = if is_today {
                                        primary_fg
                                    } else {
                                        interaction_accent
                                    };
                                    let has_ics = ics_cells & (1 << cell) != 0;
                                    let rem_col = if is_today && !has_note {
                                        primary_fg
                                    } else {
                                        amber_dot
                                    };
                                    let dots = [
                                        has_note.then_some(note_col),
                                        has_rem.then_some(rem_col),
                                        has_ics.then_some(success),
                                    ];
                                    let count = dots.iter().flatten().count();
                                    let mut x = cx - (count as f32 - 1.0) * sf(2.8);
                                    for color in dots.into_iter().flatten() {
                                        d2d.fill_circle(x, dot_y, dot_r, color);
                                        x += sf(5.6);
                                    }
                                }
                                y += 6 * cell_h + s(6.0);
                            }
                            CalendarView::Months | CalendarView::Years => {
                                let total_h = s(20.0) + 6 * s(32.0);
                                let tile_w = content_w / 4;
                                let tile_h = total_h / 3;
                                let tile_r = sf(10.0);
                                for idx in 0..12i32 {
                                    let row = idx / 4;
                                    let col = idx % 4;
                                    let id = day_id_base + idx as u32;
                                    let is_hov = hovered_id == Some(id);
                                    let l = (pad + col * tile_w) as f32 + sf(4.0);
                                    let t = (y + row * tile_h) as f32 + sf(4.0);
                                    let r = (pad + (col + 1) * tile_w) as f32 - sf(4.0);
                                    let b = (y + (row + 1) * tile_h) as f32 - sf(4.0);

                                    let (label, is_current, is_selected, in_range) = if *view
                                        == CalendarView::Months
                                    {
                                        let m = (idx + 1) as u32;
                                        let full = telemetry::month_name(m);
                                        let short: String = full.chars().take(3).collect();
                                        (
                                            short,
                                            *year == today.0 && m == today.1,
                                            selected.is_some_and(|s| s.0 == *year && s.1 == m)
                                                && !(*year == today.0 && m == today.1),
                                            true,
                                        )
                                    } else {
                                        let yr = decade_start - 1 + idx;
                                        (
                                            yr.to_string(),
                                            yr == today.0,
                                            selected.is_some_and(|s| s.0 == yr) && yr != today.0,
                                            (decade_start..decade_start + 10).contains(&yr),
                                        )
                                    };

                                    if is_current {
                                        d2d.fill_rrect_bordered(
                                            l,
                                            t,
                                            r,
                                            b,
                                            tile_r,
                                            primary_fill,
                                            primary_stroke,
                                            border_w,
                                        );
                                    } else if is_selected {
                                        d2d.fill_rrect_bordered(
                                            l,
                                            t,
                                            r,
                                            b,
                                            tile_r,
                                            sel_tint,
                                            interaction_accent,
                                            1.2,
                                        );
                                    } else if is_hov {
                                        d2d.fill_rrect(l, t, r, b, tile_r, hover_bg);
                                    } else {
                                        d2d.fill_rrect(l, t, r, b, tile_r, card_bg);
                                    }

                                    let fg = if is_current {
                                        primary_fg
                                    } else if in_range {
                                        text_fg
                                    } else {
                                        dim_fg
                                    };
                                    let weight = if is_current || is_selected {
                                        DWRITE_FONT_WEIGHT_SEMI_BOLD
                                    } else {
                                        DWRITE_FONT_WEIGHT_MEDIUM
                                    };
                                    d2d.draw_text(
                                        &label,
                                        d2d_rect(l, t, r, b),
                                        sf(12.5),
                                        weight,
                                        TextAlign::Center,
                                        fg,
                                        true,
                                    );
                                }
                                y += total_h + s(6.0);
                            }
                        }
                    }
                    FlyoutBlock::AudioSliderSection {
                        label,
                        device_name,
                        value_text,
                        ratio,
                        muted,
                        mute_id,
                        slider_id: _,
                        icon,
                        compact,
                    } => {
                        let is_input = !*compact && is_audio_input_label(label);
                        let mute_hov = hovered_id == Some(*mute_id) || focused_id == Some(*mute_id);

                        let slash_col = if is_dark {
                            d2d_rgba((0xff, 0xac, 0xa5), 1.0)
                        } else {
                            danger_fg
                        };

                        if *compact {
                            // Single-line 42 DIP app mixer row matching gallery `.mix`.
                            let row_h = s(AUDIO_COMPACT_ROW_DIPS);
                            let row_hf = row_h as f32;
                            let (mute_l_px, app_l_px, app_r_px, out_l_px) =
                                audio_compact_row_bounds(pad, content_w, dpi);
                            let (slider_l_px, slider_r_px) =
                                audio_compact_slider_bounds(pad, content_w, dpi);
                            let mute_sz = sf(AUDIO_COMPACT_ICON_DIPS);
                            let mute_l = mute_l_px as f32;
                            let mute_t = yf + (row_hf - mute_sz) * 0.5;
                            if mute_hov {
                                d2d.fill_rrect(
                                    mute_l,
                                    mute_t,
                                    mute_l + mute_sz,
                                    mute_t + mute_sz,
                                    sf(6.0),
                                    hover_bg,
                                );
                            }
                            let icon_sz = sf(23.0);
                            let icon_l = mute_l + (mute_sz - icon_sz) * 0.5;
                            let icon_t = mute_t + (mute_sz - icon_sz) * 0.5;
                            if let Some(ic) = icon {
                                icon_bitmaps.draw_revision_icon(
                                    d2d,
                                    ic.width,
                                    ic.height,
                                    &ic.bgra,
                                    d2d_rect(icon_l, icon_t, icon_l + icon_sz, icon_t + icon_sz),
                                );
                            } else {
                                d2d.draw_glyph(
                                    '\u{E7F5}',
                                    d2d_rect(mute_l, mute_t, mute_l + mute_sz, mute_t + mute_sz),
                                    sf(16.0),
                                    if *muted { muted_fg } else { text_fg },
                                );
                            }
                            if *muted {
                                let inset = sf(3.0);
                                // Shadow under-stroke then crisp diagonal slash (gallery -45deg).
                                d2d.draw_line(
                                    mute_l + inset,
                                    mute_t + mute_sz - inset + sf(1.0),
                                    mute_l + mute_sz - inset,
                                    mute_t + inset + sf(1.0),
                                    d2d_rgba((0, 0, 0), 0.72),
                                    sf(2.2).max(2.0),
                                );
                                d2d.draw_line(
                                    mute_l + inset,
                                    mute_t + mute_sz - inset,
                                    mute_l + mute_sz - inset,
                                    mute_t + inset,
                                    slash_col,
                                    sf(2.0).max(1.8),
                                );
                            }
                            let title_text = if device_name.is_empty() {
                                label.as_str()
                            } else {
                                device_name.as_str()
                            };
                            d2d.draw_text(
                                title_text,
                                d2d_rect(app_l_px as f32, yf, app_r_px as f32, yf + row_hf),
                                sf(14.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            let slider_l = slider_l_px as f32;
                            let slider_w = (slider_r_px - slider_l_px).max(1) as f32;
                            draw_panel_slider(
                                d2d,
                                slider_l,
                                slider_w,
                                yf + row_hf * 0.5,
                                *ratio,
                                dpi,
                                interaction_accent,
                                track_col,
                            );
                            d2d.draw_text(
                                value_text,
                                d2d_rect(out_l_px as f32, yf, pad_f + content_wf, yf + row_hf),
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Right,
                                muted_fg,
                                true,
                            );
                            y += audio_slider_section_height_px(true, dpi);
                        } else {
                            // Full Output / Microphone device section matching gallery `.devices`.
                            d2d.draw_text(
                                label,
                                d2d_rect(pad_f, yf, pad_f + content_wf, yf + sf(16.0)),
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                            let well_t = yf + sf(23.0);
                            let well_h = sf(38.0);
                            let picker_id = if *mute_id == 1 { 6 } else { 7 };
                            let has_picker = audio_slider_has_picker(*mute_id);
                            let picker_hot = has_picker
                                && (hovered_id == Some(picker_id) || focused_id == Some(picker_id));
                            d2d.fill_rrect_bordered(
                                pad_f,
                                well_t,
                                pad_f + content_wf,
                                well_t + well_h,
                                pill_r,
                                if picker_hot { hover_bg } else { well_bg },
                                if picker_hot {
                                    border_col
                                } else {
                                    subtle_border
                                },
                                1.0,
                            );
                            let text_r = if has_picker {
                                pad_f + content_wf - sf(28.0)
                            } else {
                                pad_f + content_wf - sf(10.0)
                            };
                            d2d.draw_text(
                                device_name,
                                d2d_rect(pad_f + sf(11.0), well_t, text_r, well_t + well_h),
                                sf(14.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            if has_picker {
                                d2d.draw_glyph(
                                    '\u{E70D}',
                                    d2d_rect(
                                        pad_f + content_wf - sf(26.0),
                                        well_t,
                                        pad_f + content_wf - sf(8.0),
                                        well_t + well_h,
                                    ),
                                    sf(10.5),
                                    muted_fg,
                                );
                            }

                            let row_t = yf + sf(70.0);
                            let row_h = sf(34.0);
                            let mute_sz = sf(AUDIO_DEVICE_MUTE_DIPS);
                            let mute_t = row_t + (row_h - mute_sz) * 0.5;
                            if mute_hov {
                                d2d.fill_rrect(
                                    pad_f,
                                    mute_t,
                                    pad_f + mute_sz,
                                    mute_t + mute_sz,
                                    sf(6.0),
                                    hover_bg,
                                );
                            }
                            let dev_glyph = if is_input {
                                '\u{E720}'
                            } else if device_name.to_ascii_lowercase().contains("head")
                                || device_name.to_ascii_lowercase().contains("kulakl")
                                || device_name.to_ascii_lowercase().contains("buds")
                                || device_name.to_ascii_lowercase().contains("xm")
                            {
                                '\u{E995}'
                            } else {
                                '\u{E7F5}'
                            };
                            d2d.draw_glyph(
                                dev_glyph,
                                d2d_rect(pad_f, mute_t, pad_f + mute_sz, mute_t + mute_sz),
                                sf(18.0),
                                if *muted { muted_fg } else { interaction_accent },
                            );
                            if *muted {
                                let inset = sf(3.0);
                                d2d.draw_line(
                                    pad_f + inset,
                                    mute_t + mute_sz - inset + sf(1.0),
                                    pad_f + mute_sz - inset,
                                    mute_t + inset + sf(1.0),
                                    d2d_rgba((0, 0, 0), 0.72),
                                    sf(2.2).max(2.0),
                                );
                                d2d.draw_line(
                                    pad_f + inset,
                                    mute_t + mute_sz - inset,
                                    pad_f + mute_sz - inset,
                                    mute_t + inset,
                                    slash_col,
                                    sf(2.0).max(1.8),
                                );
                            }
                            let (slider_l_px, slider_r_px) =
                                audio_device_slider_bounds(pad, content_w, dpi);
                            let slider_l = slider_l_px as f32;
                            let slider_w = (slider_r_px - slider_l_px).max(1) as f32;
                            draw_panel_slider(
                                d2d,
                                slider_l,
                                slider_w,
                                row_t + row_h * 0.5,
                                *ratio,
                                dpi,
                                interaction_accent,
                                track_col,
                            );
                            let out_l = pad_f + content_wf - sf(AUDIO_OUTPUT_W_DIPS);
                            d2d.draw_text(
                                value_text,
                                d2d_rect(out_l, row_t, pad_f + content_wf, row_t + row_h),
                                sf(14.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Right,
                                text_fg,
                                true,
                            );
                            y += audio_slider_section_height_px(false, dpi);
                        }
                    }
                    FlyoutBlock::BrightnessSlider {
                        slider_id,
                        name,
                        badge,
                        value_text,
                        ratio,
                        is_internal,
                        supported,
                        unavailable_hint,
                    } => {
                        let card_h = if *supported { s(64.0) } else { s(54.0) };
                        let card_hf = card_h as f32;
                        d2d.fill_rrect_bordered(
                            pad_f,
                            yf,
                            pad_f + content_wf,
                            yf + card_hf,
                            card_r,
                            card_bg,
                            subtle_border,
                            1.0,
                        );
                        let icon_sz = sf(20.0);
                        let icon_l = pad_f + sf(10.0);
                        let icon_t = yf + sf(7.0);
                        let icon_bg = if *supported {
                            d2d_rgba(pal.accent, if is_dark { 0.18 } else { 0.13 })
                        } else {
                            d2d_rgba(pal.text_secondary, if is_dark { 0.14 } else { 0.12 })
                        };
                        d2d.fill_rrect(
                            icon_l,
                            icon_t,
                            icon_l + icon_sz,
                            icon_t + icon_sz,
                            sf(6.0),
                            icon_bg,
                        );
                        let mon_glyph = if *is_internal { '\u{E7F8}' } else { '\u{E7F4}' };
                        d2d.draw_glyph(
                            mon_glyph,
                            d2d_rect(icon_l, icon_t, icon_l + icon_sz, icon_t + icon_sz),
                            sf(11.0),
                            if *supported { accent } else { muted_fg },
                        );

                        let val_l = pad_f + content_wf - sf(52.0);
                        let val_r = pad_f + content_wf - sf(10.0);
                        d2d.draw_text(
                            value_text,
                            d2d_rect(val_l, yf + sf(7.0), val_r, yf + sf(27.0)),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Right,
                            if *supported { text_fg } else { muted_fg },
                            true,
                        );

                        let title_l = pad_f + sf(38.0);
                        let mut title_r = val_l - sf(6.0);
                        if let Some(badge_text) = badge.as_deref().filter(|b| !b.is_empty()) {
                            let badge_w =
                                action_row_badge_width(badge_text, content_wf, dpi).min(sf(68.0));
                            let badge_r = val_l - sf(6.0);
                            let badge_l = (badge_r - badge_w).max(title_l + sf(40.0));
                            if badge_r - badge_l >= sf(28.0) {
                                let badge_t = yf + sf(8.0);
                                let badge_b = badge_t + sf(18.0);
                                d2d.fill_rrect_bordered(
                                    badge_l,
                                    badge_t,
                                    badge_r,
                                    badge_b,
                                    sf(5.0),
                                    card_bg,
                                    subtle_border,
                                    1.0,
                                );
                                d2d.draw_text(
                                    badge_text,
                                    d2d_rect(badge_l, badge_t, badge_r, badge_b),
                                    sf(10.0),
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    TextAlign::Center,
                                    muted_fg,
                                    false,
                                );
                                title_r = badge_l - sf(6.0);
                            }
                        }

                        d2d.draw_text(
                            name,
                            d2d_rect(title_l, yf + sf(7.0), title_r.max(title_l), yf + sf(27.0)),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            TextAlign::Start,
                            if *supported { text_fg } else { muted_fg },
                            false,
                        );

                        if *supported {
                            let row_top_f = yf + sf(32.0);
                            let row_h_f = sf(26.0);
                            d2d.draw_glyph(
                                '\u{E706}',
                                d2d_rect(
                                    pad_f + sf(10.0),
                                    row_top_f,
                                    pad_f + sf(30.0),
                                    row_top_f + row_h_f,
                                ),
                                sf(12.5),
                                muted_fg,
                            );
                            let slider_l = pad_f + sf(36.0);
                            let slider_w = (pad_f + content_wf - sf(10.0) - slider_l).max(sf(40.0));
                            let slider_hot_t = hover_t(*slider_id);
                            draw_slider_track(
                                d2d,
                                slider_l,
                                slider_w,
                                row_top_f + sf(13.0),
                                *ratio,
                                slider_hot_t,
                                dpi,
                                track_col,
                                accent,
                                accent,
                                thumb_core,
                                thumb_halo,
                            );
                        } else if let Some(hint) = unavailable_hint.as_deref() {
                            d2d.draw_glyph(
                                '\u{E706}',
                                d2d_rect(
                                    pad_f + sf(10.0),
                                    yf + sf(30.0),
                                    pad_f + sf(30.0),
                                    yf + sf(48.0),
                                ),
                                sf(11.0),
                                muted_fg,
                            );
                            d2d.draw_text(
                                hint,
                                d2d_rect(
                                    title_l,
                                    yf + sf(30.0),
                                    pad_f + content_wf - sf(10.0),
                                    yf + sf(48.0),
                                ),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                        }

                        y += brightness_slider_height_px(*supported, dpi);
                    }
                    FlyoutBlock::AppTileGrid(tiles) => {
                        let (cols, tile_w, tile_h, gap, total_h) =
                            app_tile_grid_metrics_px(tiles.len(), content_w, dpi);
                        let tile_wf = tile_w as f32;
                        let tile_hf = tile_h as f32;
                        for (i, tile) in tiles.iter().enumerate() {
                            let col = (i % cols) as i32;
                            let row = (i / cols) as i32;
                            let left = (pad + col * (tile_w + gap)) as f32;
                            let top = (y + row * (tile_h + gap)) as f32;
                            let drag_target = row_drag
                                .is_some_and(|drag| drag.to == Some(i) || drag.id == tile.id);
                            let hovered = hovered_id == Some(tile.id)
                                || focused_id == Some(tile.id)
                                || drag_target;
                            // No mandatory tile surface: only a hover/focus
                            // fill (theme hover color + radius), never a card.
                            if hovered {
                                d2d.fill_rrect(
                                    left,
                                    top,
                                    left + tile_wf,
                                    top + tile_hf,
                                    card_r,
                                    hover_bg,
                                );
                            }
                            let cx = left + tile_wf * 0.5;
                            let icon_size = sf(36.0);
                            let icon_x = cx - icon_size * 0.5;
                            let icon_y = top + sf(8.0);
                            if let Some(icon) = &tile.icon {
                                icon_bitmaps.draw_revision_icon(
                                    d2d,
                                    icon.width,
                                    icon.height,
                                    &icon.bgra,
                                    d2d_rect(
                                        icon_x,
                                        icon_y,
                                        icon_x + icon_size,
                                        icon_y + icon_size,
                                    ),
                                );
                            } else {
                                d2d.draw_glyph(
                                    '\u{E81E}',
                                    d2d_rect(
                                        icon_x,
                                        icon_y,
                                        icon_x + icon_size,
                                        icon_y + icon_size,
                                    ),
                                    sf(20.0),
                                    muted_fg,
                                );
                            }
                            let label_y = icon_y + icon_size + sf(3.0);
                            d2d.draw_text(
                                &tile.title,
                                d2d_rect(
                                    left + sf(4.0),
                                    label_y,
                                    left + tile_wf - sf(4.0),
                                    label_y + sf(15.0),
                                ),
                                sf(11.5),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Center,
                                if hovered { text_fg } else { muted_fg },
                                false,
                            );
                            if tile.running {
                                d2d.fill_circle(
                                    cx,
                                    top + tile_hf - sf(5.0),
                                    sf(2.0),
                                    d2d_rgba(pal.accent, 1.0),
                                );
                            }
                        }
                        y += total_h;
                    }
                    FlyoutBlock::MetricTiles(tiles) => {
                        let cols = metric_tile_columns(tiles.len(), dpi, content_w);
                        let tile_h = s(48.0);
                        let tile_hf = tile_h as f32;
                        let gap = s(8.0);
                        let tw = ((content_w - gap * (cols as i32 - 1)) / cols as i32).max(s(80.0));
                        for (i, (lbl, val)) in tiles.iter().enumerate() {
                            let col = (i % cols) as i32;
                            let row = (i / cols) as i32;
                            let l = (pad + col * (tw + gap)) as f32;
                            let t = (y + row * (tile_h + gap)) as f32;
                            let twf = tw as f32;
                            d2d.fill_rrect_bordered(
                                l,
                                t,
                                l + twf,
                                t + tile_hf,
                                card_r,
                                card_bg,
                                subtle_border,
                                1.0,
                            );
                            d2d.draw_text(
                                lbl,
                                d2d_rect(
                                    l + sf(10.0),
                                    t + sf(6.0),
                                    l + twf - sf(10.0),
                                    t + sf(21.0),
                                ),
                                sf(10.5),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                            d2d.draw_text(
                                val,
                                d2d_rect(
                                    l + sf(10.0),
                                    t + sf(22.0),
                                    l + twf - sf(10.0),
                                    t + tile_hf - sf(6.0),
                                ),
                                sf(opentaskbar_design::fonts::scaled_role_size(
                                    opentaskbar_design::tokens::TypeRole::ChipPrimary,
                                )),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                text_fg,
                                true,
                            );
                        }
                        y += block_h;
                    }
                    FlyoutBlock::MetricColumns(columns) => {
                        let col_w = content_wf / columns.len().max(1) as f32;
                        for (index, (label, value)) in columns.iter().enumerate() {
                            let left = pad_f + index as f32 * col_w;
                            let inset_l = if index > 0 { left + sf(10.0) } else { left };
                            let right = (left + col_w - sf(8.0)).max(inset_l + sf(20.0));
                            if index > 0 {
                                d2d.draw_line(
                                    left,
                                    yf + sf(4.0),
                                    left,
                                    yf + sf(58.0),
                                    sep_col,
                                    1.0,
                                );
                            }
                            d2d.draw_text(
                                label,
                                d2d_rect(inset_l, yf, right, yf + sf(18.0)),
                                sf(12.0),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                            let avail_w = (right - inset_l).max(sf(20.0));
                            let mut val_size = 30.0_f32;
                            for candidate in [30.0, 24.0, 20.0, 16.0] {
                                val_size = candidate;
                                if d2d.measure_text_width(
                                    value,
                                    sf(candidate),
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    true,
                                ) <= avail_w
                                {
                                    break;
                                }
                            }
                            d2d.draw_text(
                                value,
                                d2d_rect(inset_l, yf + sf(22.0), right, yf + sf(61.0)),
                                sf(val_size),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                text_fg,
                                true,
                            );
                        }
                        y += s(72.0);
                    }
                    FlyoutBlock::IconMetricTiles(tiles) => {
                        let rows = tiles.len().div_ceil(2) as i32;
                        let tile_h = s(50.0);
                        let tile_hf = tile_h as f32;
                        let gap = s(8.0);
                        let tw = ((content_w - gap) / 2).max(s(80.0));
                        let twf = tw as f32;
                        let well = sf(28.0);
                        for (i, (glyph, tint, lbl, val)) in tiles.iter().enumerate() {
                            let is_full_last = tiles.len() % 2 == 1 && i + 1 == tiles.len();
                            let col = if is_full_last { 0 } else { (i % 2) as i32 };
                            let row = (i / 2) as i32;
                            let l = (pad + col * (tw + gap)) as f32;
                            let w = if is_full_last { content_wf } else { twf };
                            let t = (y + row * (tile_h + gap)) as f32;
                            d2d.fill_rrect_bordered(
                                l,
                                t,
                                l + w,
                                t + tile_hf,
                                card_r,
                                card_bg,
                                subtle_border,
                                1.0,
                            );
                            let icon_rgb = system_ink.unwrap_or(*tint);
                            let well_l = l + sf(9.0);
                            let well_t = t + (tile_hf - well) * 0.5;
                            d2d.fill_rrect(
                                well_l,
                                well_t,
                                well_l + well,
                                well_t + well,
                                sf(7.0),
                                d2d_rgba(icon_rgb, if is_dark { 0.16 } else { 0.13 }),
                            );
                            let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E943}');
                            d2d.draw_glyph(
                                ch,
                                d2d_rect(well_l, well_t, well_l + well, well_t + well),
                                sf(13.0),
                                d2d_rgba(icon_rgb, 1.0),
                            );
                            let text_l = well_l + well + sf(9.0);
                            let text_r = (l + w - sf(8.0)).max(text_l + sf(20.0));
                            d2d.draw_text(
                                lbl,
                                d2d_rect(text_l, t + sf(7.0), text_r, t + sf(22.0)),
                                sf(10.5),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                            d2d.draw_text(
                                val,
                                d2d_rect(text_l, t + sf(22.0), text_r, t + tile_hf - sf(6.0)),
                                sf(13.5),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                text_fg,
                                true,
                            );
                        }
                        y += rows * tile_h + (rows - 1).max(0) * gap + s(6.0);
                    }
                    FlyoutBlock::SparkCardGrid(cards) => {
                        let rows = cards.len().div_ceil(2) as i32;
                        let card_h = s(98.0);
                        let card_hf = card_h as f32;
                        let gap = s(8.0);
                        let cw = ((content_w - gap) / 2).max(s(96.0));
                        let cwf = cw as f32;
                        let inset = sf(10.0);
                        for (i, card) in cards.iter().enumerate() {
                            let is_full_last = cards.len() % 2 == 1 && i + 1 == cards.len();
                            let col = if is_full_last { 0 } else { (i % 2) as i32 };
                            let row = (i / 2) as i32;
                            let l = (pad + col * (cw + gap)) as f32;
                            let w = if is_full_last { content_wf } else { cwf };
                            let t = (y + row * (card_h + gap)) as f32;
                            d2d.fill_rrect_bordered(
                                l,
                                t,
                                l + w,
                                t + card_hf,
                                card_r,
                                card_bg,
                                subtle_border,
                                1.0,
                            );
                            let inner_l = l + inset;
                            let inner_r = (l + w - inset).max(inner_l + sf(24.0));
                            let inner_w = inner_r - inner_l;
                            let accent_rgb = system_ink.unwrap_or(card.accent);

                            if card.series.is_empty() {
                                // Hero-style metric card (e.g. Uptime) matching the 2x2 rhythm.
                                d2d.draw_text(
                                    &card.title,
                                    d2d_rect(inner_l, t + sf(9.0), inner_r, t + sf(24.0)),
                                    sf(11.0),
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    TextAlign::Start,
                                    muted_fg,
                                    false,
                                );
                                d2d.draw_text(
                                    &card.value,
                                    d2d_rect(inner_l, t + sf(32.0), inner_r, t + sf(62.0)),
                                    sf(19.0),
                                    DWRITE_FONT_WEIGHT_BOLD,
                                    TextAlign::Start,
                                    text_fg,
                                    true,
                                );
                                if let Some(sub) = &card.subtitle {
                                    d2d.draw_text(
                                        sub,
                                        d2d_rect(
                                            inner_l,
                                            t + sf(66.0),
                                            inner_r,
                                            t + card_hf - sf(8.0),
                                        ),
                                        sf(10.5),
                                        DWRITE_FONT_WEIGHT_NORMAL,
                                        TextAlign::Start,
                                        muted_fg,
                                        false,
                                    );
                                }
                                continue;
                            }

                            // Header row: title (left), optional badge pill, value (right).
                            let measured_val_w = d2d.measure_text_width(
                                &card.value,
                                sf(12.5),
                                DWRITE_FONT_WEIGHT_BOLD,
                                true,
                            ) + sf(4.0);
                            let val_w = measured_val_w.clamp(sf(34.0), inner_w * 0.56);
                            let val_l = inner_r - val_w;
                            let title_r = if let Some(badge) = &card.badge {
                                let badge_w = sf(44.0).min((inner_w - val_w - sf(16.0)).max(0.0));
                                if badge_w >= sf(26.0) {
                                    let badge_r = val_l - sf(4.0);
                                    let badge_l = badge_r - badge_w;
                                    let badge_t = t + sf(8.0);
                                    let badge_b = t + sf(25.0);
                                    d2d.fill_rrect(
                                        badge_l,
                                        badge_t,
                                        badge_r,
                                        badge_b,
                                        sf(5.0),
                                        d2d_rgba(accent_rgb, if is_dark { 0.18 } else { 0.14 }),
                                    );
                                    d2d.draw_text(
                                        badge,
                                        d2d_rect(badge_l, badge_t, badge_r, badge_b),
                                        sf(10.0),
                                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                        TextAlign::Center,
                                        d2d_rgba(accent_rgb, 1.0),
                                        true,
                                    );
                                    (badge_l - sf(4.0)).max(inner_l + sf(20.0))
                                } else {
                                    (val_l - sf(4.0)).max(inner_l + sf(20.0))
                                }
                            } else {
                                (val_l - sf(4.0)).max(inner_l + sf(20.0))
                            };
                            d2d.draw_text(
                                &card.title,
                                d2d_rect(inner_l, t + sf(8.0), title_r, t + sf(25.0)),
                                sf(11.5),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            d2d.draw_text(
                                &card.value,
                                d2d_rect(val_l, t + sf(8.0), inner_r, t + sf(25.0)),
                                sf(12.5),
                                DWRITE_FONT_WEIGHT_BOLD,
                                TextAlign::Right,
                                d2d_rgba(accent_rgb, 1.0),
                                true,
                            );

                            // Model / capacity subtitle line.
                            if let Some(sub) = &card.subtitle {
                                d2d.draw_text(
                                    sub,
                                    d2d_rect(inner_l, t + sf(26.0), inner_r, t + sf(41.0)),
                                    sf(10.0),
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    TextAlign::Start,
                                    muted_fg,
                                    false,
                                );
                            }

                            // Inline sparkline plot.
                            let plot_top = t + sf(47.0);
                            let plot_bot = t + card_hf - sf(10.0);
                            let plot_h = (plot_bot - plot_top).max(sf(16.0));
                            let plot_mid = plot_top + plot_h * 0.5;
                            d2d.draw_line(inner_l, plot_top, inner_r, plot_top, subtle_border, 1.0);
                            d2d.draw_line(inner_l, plot_mid, inner_r, plot_mid, subtle_border, 1.0);
                            d2d.draw_line(inner_l, plot_bot, inner_r, plot_bot, sep_col, 1.0);

                            let points = &card.series;
                            let (low, raw_peak) = points
                                .iter()
                                .copied()
                                .fold((0.0f32, 0.0f32), |(lo, hi), point| {
                                    (lo.min(point), hi.max(point))
                                });
                            let high = if low >= 0.0 && raw_peak <= 1.0 {
                                raw_peak.max(0.25)
                            } else {
                                raw_peak.max(low + 0.01)
                            };
                            let col = d2d_rgba(accent_rgb, 1.0);
                            let px = |idx: usize| {
                                inner_l
                                    + if points.len() == 1 {
                                        inner_w
                                    } else {
                                        idx as f32 * inner_w / (points.len() - 1) as f32
                                    }
                            };
                            let py = |v: f32| {
                                plot_bot
                                    - ((v - low) / (high - low)).clamp(0.0, 1.0)
                                        * (plot_h - sf(3.0))
                            };
                            if points.len() == 1 {
                                d2d.fill_circle(
                                    inner_l + inner_w * 0.5,
                                    py(points[0]),
                                    sf(2.2).max(2.0),
                                    col,
                                );
                            } else {
                                for idx in 1..points.len() {
                                    d2d.draw_line(
                                        px(idx - 1),
                                        py(points[idx - 1]),
                                        px(idx),
                                        py(points[idx]),
                                        col,
                                        sf(1.6).max(1.2),
                                    );
                                }
                                if let Some(&last) = points.last() {
                                    d2d.fill_circle(
                                        px(points.len() - 1),
                                        py(last),
                                        sf(2.2).max(2.0),
                                        col,
                                    );
                                }
                            }
                        }
                        y += rows * card_h + (rows - 1).max(0) * gap + s(6.0);
                    }
                    FlyoutBlock::HeatmapGrid {
                        label,
                        palette,
                        rows,
                        cols,
                        cells,
                        less_label,
                        more_label,
                    } => {
                        let (cell_px, gap_px, card_h, total_h) =
                            heatmap_grid_metrics_px(*rows, *cols, content_w, dpi);
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f, yf, pad_f + content_wf, yf + sf(18.0)),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        let card_top = yf + sf(22.0);
                        let card_hf = card_h as f32;
                        d2d.fill_rrect_bordered(
                            pad_f,
                            card_top,
                            pad_f + content_wf,
                            card_top + card_hf,
                            card_r,
                            card_bg,
                            subtle_border,
                            1.0,
                        );
                        let rows_i = usize::from((*rows).max(1));
                        let cols_i = usize::from((*cols).max(1));
                        let cell_f = cell_px as f32;
                        let gap_f = gap_px as f32;
                        let grid_w =
                            cols_i as f32 * cell_f + (cols_i.saturating_sub(1)) as f32 * gap_f;
                        let grid_h =
                            rows_i as f32 * cell_f + (rows_i.saturating_sub(1)) as f32 * gap_f;
                        let ox = pad_f + (content_wf - grid_w) * 0.5;
                        let oy = card_top + sf(10.0);
                        let cr = (cell_f * 0.24).clamp(sf(1.5), sf(3.5));
                        for col in 0..cols_i {
                            for row in 0..rows_i {
                                let idx = col * rows_i + row;
                                let level = cells.get(idx).copied().unwrap_or(0).min(4);
                                let (rgb, alpha) = palette.level_rgba(level, is_dark);
                                let x = ox + col as f32 * (cell_f + gap_f);
                                let cy_cell = oy + row as f32 * (cell_f + gap_f);
                                d2d.fill_rrect(
                                    x,
                                    cy_cell,
                                    x + cell_f,
                                    cy_cell + cell_f,
                                    cr,
                                    d2d_rgba(rgb, alpha),
                                );
                            }
                        }
                        // Right-aligned Less [0][1][2][3][4] More legend.
                        let legend_y = oy + grid_h + sf(8.0);
                        let legend_h = sf(14.0);
                        let sw = sf(9.0);
                        let sw_gap = sf(3.0);
                        let swatches_w = 5.0 * sw + 4.0 * sw_gap;
                        let more_w = sf(44.0);
                        let less_w = sf(44.0);
                        let right_edge = (ox + grid_w).min(pad_f + content_wf - sf(10.0));
                        let more_l = right_edge - more_w;
                        let sw_l = more_l - sf(4.0) - swatches_w;
                        let less_l = sw_l - sf(4.0) - less_w;
                        d2d.draw_text(
                            less_label,
                            d2d_rect(less_l, legend_y, sw_l - sf(4.0), legend_y + legend_h),
                            sf(9.5),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Right,
                            muted_fg,
                            false,
                        );
                        let sw_top = legend_y + (legend_h - sw) * 0.5;
                        for level in 0..=4u8 {
                            let (rgb, alpha) = palette.level_rgba(level, is_dark);
                            let sx = sw_l + f32::from(level) * (sw + sw_gap);
                            d2d.fill_rrect(
                                sx,
                                sw_top,
                                sx + sw,
                                sw_top + sw,
                                sf(2.0),
                                d2d_rgba(rgb, alpha),
                            );
                        }
                        d2d.draw_text(
                            more_label,
                            d2d_rect(more_l, legend_y, right_edge, legend_y + legend_h),
                            sf(9.5),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            muted_fg,
                            false,
                        );
                        y += total_h;
                    }
                    FlyoutBlock::BadgeRow {
                        id,
                        code,
                        title,
                        active,
                    } => {
                        let h = s(38.0);
                        let hf = h as f32;
                        let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                        if hovered || *active {
                            d2d.fill_rrect_bordered(
                                pad_f,
                                yf,
                                pad_f + content_wf,
                                yf + hf,
                                pill_r,
                                if hovered { hover_bg } else { card_bg },
                                if *active { sel_stroke } else { subtle_border },
                                1.0,
                            );
                        }
                        let bw = sf(34.0);
                        let bh = sf(24.0);
                        let bx = pad_f + sf(8.0);
                        let by = yf + (hf - bh) * 0.5;
                        d2d.fill_rrect_bordered(
                            bx,
                            by,
                            bx + bw,
                            by + bh,
                            sf(6.0),
                            if *active { primary_fill } else { card_bg },
                            if *active {
                                primary_stroke
                            } else {
                                subtle_border
                            },
                            1.0,
                        );
                        let code_fg = if *active { primary_fg } else { text_fg };
                        if let Some(ch) = is_single_pua_glyph(code) {
                            d2d.draw_glyph(
                                ch,
                                d2d_rect(bx, by, bx + bw, by + bh),
                                sf(13.0),
                                code_fg,
                            );
                        } else {
                            d2d.draw_text(
                                code,
                                d2d_rect(bx, by, bx + bw, by + bh),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Center,
                                code_fg,
                                true,
                            );
                        }
                        let right_inset = if *active { sf(28.0) } else { sf(10.0) };
                        d2d.draw_text(
                            title,
                            d2d_rect(
                                bx + bw + sf(10.0),
                                yf,
                                pad_f + content_wf - right_inset,
                                yf + hf,
                            ),
                            sf(12.5),
                            if *active {
                                DWRITE_FONT_WEIGHT_SEMI_BOLD
                            } else {
                                DWRITE_FONT_WEIGHT_NORMAL
                            },
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        if *active {
                            d2d.draw_glyph(
                                '\u{E73E}',
                                d2d_rect(
                                    pad_f + content_wf - sf(26.0),
                                    yf,
                                    pad_f + content_wf - sf(6.0),
                                    yf + hf,
                                ),
                                sf(12.0),
                                accent,
                            );
                        }
                        y += h + s(4.0);
                    }
                    FlyoutBlock::CheckRow {
                        id,
                        check_id,
                        delete_id,
                        text,
                        done,
                        active,
                        ..
                    } => {
                        let h = check_row_height_px(text, dpi, content_w);
                        let hf = h as f32;
                        let dragged =
                            row_drag.is_some_and(|drag| drag.id == *id && drag.to.is_some());
                        let delete_hot =
                            hovered_id == Some(*delete_id) || focused_id == Some(*delete_id);
                        let box_hot =
                            hovered_id == Some(*check_id) || focused_id == Some(*check_id);
                        let hovered = hovered_id == Some(*id) || dragged;
                        let row_hot = hovered || delete_hot || box_hot;
                        if *done {
                            // A ticked item turns light green as a whole.
                            d2d.fill_rrect_bordered(
                                pad_f,
                                yf,
                                pad_f + content_wf,
                                yf + hf,
                                pill_r,
                                d2d_rgba(pal.success, if row_hot { 0.24 } else { 0.16 }),
                                if *active || dragged {
                                    sel_stroke
                                } else {
                                    d2d_rgba(pal.success, 0.45)
                                },
                                1.0,
                            );
                        } else if row_hot || *active {
                            d2d.fill_rrect_bordered(
                                pad_f,
                                yf,
                                pad_f + content_wf,
                                yf + hf,
                                pill_r,
                                if hovered { hover_bg } else { card_bg },
                                if *active || dragged {
                                    sel_stroke
                                } else {
                                    subtle_border
                                },
                                1.0,
                            );
                        }
                        let row_l = pad_f;
                        let row_r = pad_f + content_wf;
                        let mspan =
                            |l: f32, r: f32| crate::direction::mirror_span(dir, row_l, row_r, l, r);
                        // Drag handle (`GripperBarHorizontal`) at inline-start.
                        let handle_w = sf(26.0);
                        let (hl, hr) = mspan(pad_f + sf(4.0), pad_f + handle_w);
                        d2d.draw_glyph(
                            '\u{E76F}',
                            d2d_rect(hl, yf, hr, yf + hf),
                            sf(12.0),
                            if hovered { text_fg } else { muted_fg },
                        );
                        // Tick box at inline-end: an empty rounded square, or a green
                        // one with a tick.
                        let box_sz = sf(18.0);
                        let box_l = row_r - sf(CHECK_BOX_HIT_DIPS);
                        let (c_box_l, _) = mspan(box_l, row_r);
                        let bx = c_box_l + (sf(CHECK_BOX_HIT_DIPS) - box_sz) * 0.5;
                        let by = yf + (hf - box_sz) * 0.5;
                        if *done {
                            d2d.fill_rrect(bx, by, bx + box_sz, by + box_sz, sf(5.0), success);
                            d2d.draw_glyph(
                                '\u{E73E}',
                                d2d_rect(bx, by, bx + box_sz, by + box_sz),
                                sf(11.0),
                                on_success,
                            );
                        } else {
                            d2d.stroke_rrect(
                                bx,
                                by,
                                bx + box_sz,
                                by + box_sz,
                                sf(5.0),
                                if box_hot { success } else { border_col },
                                if box_hot { 2.0 } else { 1.5 },
                            );
                        }
                        // Delete button (`Cancel`), shown while the row is hovered,
                        // edited or focused.
                        let delete_l = box_l - sf(CHECK_DELETE_HIT_DIPS);
                        let (dl, dr) = mspan(delete_l, box_l);
                        if row_hot || *active || focused_id == Some(*delete_id) {
                            if delete_hot {
                                d2d.fill_rrect(
                                    dl + sf(3.0),
                                    yf + sf(6.0),
                                    dr - sf(3.0),
                                    yf + hf - sf(6.0),
                                    sf(6.0),
                                    danger_bg,
                                );
                            }
                            d2d.draw_glyph(
                                '\u{E711}',
                                d2d_rect(dl, yf, dr, yf + hf),
                                sf(11.0),
                                if delete_hot { danger_fg } else { muted_fg },
                            );
                        }
                        // The whole item wraps onto as many lines as the row grew for,
                        // centered in the row.
                        let line_h = sf(CHECK_LINE_DIPS);
                        let text_l = pad_f + sf(CHECK_HANDLE_DIPS);
                        let (tl, tr) = mspan(text_l, delete_l);
                        let lines = check_row_wrapped_lines(text, dpi, content_w);
                        let text_top = yf + ((hf - lines as f32 * line_h) * 0.5).max(0.0);
                        d2d.draw_wrapped_text(
                            text,
                            d2d_rect(tl, text_top, tr, yf + hf),
                            sf(CHECK_TEXT_DIPS),
                            if *active {
                                DWRITE_FONT_WEIGHT_SEMI_BOLD
                            } else {
                                DWRITE_FONT_WEIGHT_NORMAL
                            },
                            TextAlign::Start,
                            text_fg,
                        );
                        y += h + s(4.0);
                    }
                    FlyoutBlock::StatusHeader {
                        title,
                        status_label,
                        status_color,
                        action_id,
                        action_label,
                    } => {
                        let h = s(28.0);
                        let hf = h as f32;
                        d2d.draw_text(
                            title,
                            d2d_rect(pad_f, yf, pad_f + content_wf - sf(90.0), yf + hf),
                            sf(12.5),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        let right_edge = if let (Some(id), Some(lbl)) = (*action_id, action_label) {
                            let bw = sf(64.0);
                            let bl = pad_f + content_wf - bw;
                            let hovered = hovered_id == Some(id) || focused_id == Some(id);
                            d2d.fill_rrect_bordered(
                                bl,
                                yf + sf(2.0),
                                pad_f + content_wf,
                                yf + hf - sf(2.0),
                                sf(6.0),
                                if hovered { hover_bg } else { card_bg },
                                subtle_border,
                                1.0,
                            );
                            d2d.draw_text(
                                lbl,
                                d2d_rect(bl, yf, pad_f + content_wf, yf + hf),
                                sf(10.5),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Center,
                                text_fg,
                                false,
                            );
                            bl - sf(8.0)
                        } else {
                            pad_f + content_wf
                        };
                        let status_l = pad_f + content_wf * 0.33;
                        d2d.draw_text(
                            status_label,
                            d2d_rect(status_l, yf, right_edge, yf + hf),
                            sf(11.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Right,
                            muted_fg,
                            false,
                        );
                        let dot_r = sf(3.2).max(2.5);
                        let status_w = d2d
                            .measure_text_width(
                                status_label,
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                false,
                            )
                            .min((right_edge - status_l).max(0.0));
                        let dot_x = (right_edge - status_w - sf(8.0)).max(pad_f + dot_r);
                        d2d.fill_circle(dot_x, yf + hf * 0.5, dot_r, d2d_rgba(*status_color, 1.0));
                        y += h + s(6.0);
                    }
                    FlyoutBlock::ToggleGrid(tiles) => {
                        let tile_h = s(52.0);
                        let tile_hf = tile_h as f32;
                        let gap = s(8.0);
                        let (cols, tw) = toggle_grid_layout(content_w, gap, s(80.0));
                        let rows = tiles.len().div_ceil(cols) as i32;
                        let twf = tw as f32;
                        for (i, (id, title, state_lbl, active)) in tiles.iter().enumerate() {
                            let col = (i % cols) as i32;
                            let row = (i / cols) as i32;
                            let left = (pad + col * (tw + gap)) as f32;
                            let top = (y + row * (tile_h + gap)) as f32;
                            let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                            let (fill, bd) = if *active {
                                (sel_fill, sel_stroke)
                            } else if hovered {
                                (hover_bg, border_col)
                            } else {
                                (card_bg, subtle_border)
                            };
                            d2d.fill_rrect_bordered(
                                left,
                                top,
                                left + twf,
                                top + tile_hf,
                                card_r,
                                fill,
                                bd,
                                border_w,
                            );
                            d2d.draw_text(
                                title,
                                d2d_rect(
                                    left + sf(11.0),
                                    top + sf(8.0),
                                    left + twf - sf(10.0),
                                    top + sf(26.0),
                                ),
                                sf(12.5),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                if *active { sel_fg } else { text_fg },
                                false,
                            );
                            d2d.draw_text(
                                state_lbl,
                                d2d_rect(
                                    left + sf(11.0),
                                    top + sf(27.0),
                                    left + twf - sf(10.0),
                                    top + tile_hf - sf(7.0),
                                ),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                        }
                        y += rows * tile_h + (rows - 1).max(0) * gap + s(6.0);
                    }
                    FlyoutBlock::IconToggleGrid(tiles) => {
                        let tile_h = s(56.0);
                        let tile_hf = tile_h as f32;
                        let gap = s(8.0);
                        let (cols, tw) = toggle_grid_layout(content_w, gap, s(80.0));
                        let rows = tiles.len().div_ceil(cols) as i32;
                        let twf = tw as f32;
                        for (i, (id, glyph, title, state_lbl, active)) in tiles.iter().enumerate() {
                            let col = (i % cols) as i32;
                            let row = (i / cols) as i32;
                            let left = (pad + col * (tw + gap)) as f32;
                            let top = (y + row * (tile_h + gap)) as f32;
                            let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                            let (fill, bd) = if *active {
                                (sel_fill, sel_stroke)
                            } else if hovered {
                                (hover_bg, border_col)
                            } else {
                                (card_bg, subtle_border)
                            };
                            d2d.fill_rrect_bordered(
                                left,
                                top,
                                left + twf,
                                top + tile_hf,
                                card_r,
                                fill,
                                bd,
                                border_w,
                            );
                            let well = sf(30.0);
                            let wl = left + sf(10.0);
                            let wt = top + (tile_hf - well) * 0.5;
                            let well_bg = if *active {
                                d2d_rgba(pal.accent, if is_dark { 0.24 } else { 0.16 })
                            } else {
                                d2d_rgba(pal.text_secondary, if is_dark { 0.12 } else { 0.10 })
                            };
                            d2d.fill_rrect(wl, wt, wl + well, wt + well, sf(8.0), well_bg);
                            let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E713}');
                            d2d.draw_glyph(
                                ch,
                                d2d_rect(wl, wt, wl + well, wt + well),
                                sf(14.0),
                                if *active { sel_fg } else { muted_fg },
                            );
                            let tl = wl + well + sf(9.0);
                            let tr = left + twf - sf(8.0);
                            d2d.draw_text(
                                title,
                                d2d_rect(tl, top + sf(9.0), tr, top + sf(27.0)),
                                sf(12.0),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                if *active { sel_fg } else { text_fg },
                                false,
                            );
                            d2d.draw_text(
                                state_lbl,
                                d2d_rect(tl, top + sf(28.0), tr, top + tile_hf - sf(8.0)),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                        }
                        y += rows * tile_h + (rows - 1).max(0) * gap + s(6.0);
                    }
                    FlyoutBlock::GlyphStatRow {
                        glyph,
                        glyph_color,
                        icon,
                        label,
                        detail,
                        value,
                    } => {
                        let h = s(30.0);
                        let hf = h as f32;
                        let icon_sz = sf(20.0);
                        let it = yf + (hf - icon_sz) * 0.5;
                        if let Some(ic) = icon {
                            icon_bitmaps.draw_revision_icon(
                                d2d,
                                ic.width,
                                ic.height,
                                &ic.bgra,
                                d2d_rect(pad_f, it, pad_f + icon_sz, it + icon_sz),
                            );
                        } else {
                            let well_sz = sf(22.0);
                            let wt = yf + (hf - well_sz) * 0.5;
                            let icon_rgb = system_ink.unwrap_or(*glyph_color);
                            d2d.fill_rrect(
                                pad_f,
                                wt,
                                pad_f + well_sz,
                                wt + well_sz,
                                sf(6.0),
                                d2d_rgba(icon_rgb, if is_dark { 0.15 } else { 0.12 }),
                            );
                            let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E706}');
                            d2d.draw_glyph(
                                ch,
                                d2d_rect(pad_f, wt, pad_f + well_sz, wt + well_sz),
                                sf(12.0),
                                d2d_rgba(icon_rgb, 1.0),
                            );
                        }
                        let text_l = pad_f + sf(22.0) + sf(9.0);
                        let val_w = sf(78.0);
                        let mid_r = (pad_f + content_wf - val_w).max(text_l + sf(40.0));
                        let combined = match detail {
                            Some(d) if !d.is_empty() => format!("{label} · {d}"),
                            _ => label.clone(),
                        };
                        d2d.draw_text(
                            &combined,
                            d2d_rect(text_l, yf, mid_r, yf + hf),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        d2d.draw_text(
                            value,
                            d2d_rect(mid_r, yf, pad_f + content_wf, yf + hf),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Right,
                            text_fg,
                            true,
                        );
                        y += h;
                    }
                    FlyoutBlock::ProcessTable {
                        name_header_id,
                        cpu_header_id,
                        gpu_header_id,
                        memory_header_id,
                        name_header,
                        cpu_header,
                        gpu_header,
                        memory_header,
                        sorted,
                        ascending,
                        accent: table_accent_opt,
                        rows,
                    } => {
                        let header_h = sf(PROCESS_TABLE_HEADER_HEIGHT_DIPS);
                        let cpu_w = sf(PROCESS_TABLE_CPU_WIDTH_DIPS);
                        let gpu_w = if gpu_header.is_some() {
                            sf(PROCESS_TABLE_GPU_WIDTH_DIPS)
                        } else {
                            0.0
                        };
                        let mem_w = sf(PROCESS_TABLE_MEMORY_WIDTH_DIPS);
                        let mem_left_f = pad_f + content_wf - mem_w;
                        let gpu_left_f = mem_left_f - gpu_w;
                        let cpu_left_f = gpu_left_f - cpu_w;
                        let accent_rgb =
                            system_ink.unwrap_or_else(|| table_accent_opt.unwrap_or(pal.success));
                        let active_col = d2d_rgba(accent_rgb, 1.0);
                        let chevron = if *ascending { '\u{E70E}' } else { '\u{E70D}' };
                        let draw_sort_header =
                            |d2d: &mut DcD2d,
                             label: &str,
                             rect: windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F,
                             align: TextAlign,
                             active: bool,
                             hovered: bool| {
                                let col = if active || hovered {
                                    active_col
                                } else {
                                    muted_fg
                                };
                                if !active {
                                    d2d.draw_text(
                                        label,
                                        rect,
                                        sf(13.16),
                                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                        align,
                                        col,
                                        false,
                                    );
                                    return;
                                }
                                let chev_w = sf(13.16);
                                let gap = sf(4.0);
                                let txt_w = d2d
                                    .measure_text_width(
                                        label,
                                        sf(13.16),
                                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                        false,
                                    )
                                    .min((rect.right - rect.left - chev_w - gap).max(0.0));
                                match align {
                                    TextAlign::Left | TextAlign::Start => {
                                        let txt_r = rect.left + txt_w;
                                        d2d.draw_text(
                                            label,
                                            d2d_rect(
                                                rect.left,
                                                rect.top,
                                                txt_r + sf(2.0),
                                                rect.bottom,
                                            ),
                                            sf(13.16),
                                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                            TextAlign::Left,
                                            col,
                                            false,
                                        );
                                        d2d.draw_glyph(
                                            chevron,
                                            d2d_rect(
                                                txt_r + gap,
                                                rect.top,
                                                (txt_r + gap + chev_w).min(rect.right),
                                                rect.bottom,
                                            ),
                                            sf(12.0),
                                            col,
                                        );
                                    }
                                    TextAlign::Right | TextAlign::Center | TextAlign::End => {
                                        let chev_l = rect.right - chev_w;
                                        d2d.draw_text(
                                            label,
                                            d2d_rect(
                                                rect.left,
                                                rect.top,
                                                chev_l - gap,
                                                rect.bottom,
                                            ),
                                            sf(13.16),
                                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                            TextAlign::Right,
                                            col,
                                            false,
                                        );
                                        d2d.draw_glyph(
                                            chevron,
                                            d2d_rect(chev_l, rect.top, rect.right, rect.bottom),
                                            sf(12.0),
                                            col,
                                        );
                                    }
                                }
                            };
                        draw_sort_header(
                            d2d,
                            name_header,
                            d2d_rect(pad_f, yf, (cpu_left_f - sf(4.0)).max(pad_f), yf + header_h),
                            TextAlign::Left,
                            *sorted == ProcessTableSort::Name,
                            hovered_id == Some(*name_header_id)
                                || focused_id == Some(*name_header_id),
                        );
                        draw_sort_header(
                            d2d,
                            cpu_header,
                            d2d_rect(cpu_left_f, yf, gpu_left_f - sf(4.0), yf + header_h),
                            TextAlign::Right,
                            *sorted == ProcessTableSort::Cpu,
                            hovered_id == Some(*cpu_header_id)
                                || focused_id == Some(*cpu_header_id),
                        );
                        if let Some(gpu_header) = gpu_header {
                            draw_sort_header(
                                d2d,
                                gpu_header,
                                d2d_rect(gpu_left_f, yf, mem_left_f - sf(4.0), yf + header_h),
                                TextAlign::Right,
                                *sorted == ProcessTableSort::Gpu,
                                hovered_id == Some(*gpu_header_id)
                                    || focused_id == Some(*gpu_header_id),
                            );
                        }
                        draw_sort_header(
                            d2d,
                            memory_header,
                            d2d_rect(mem_left_f, yf, pad_f + content_wf, yf + header_h),
                            TextAlign::Right,
                            *sorted == ProcessTableSort::Memory,
                            hovered_id == Some(*memory_header_id)
                                || focused_id == Some(*memory_header_id),
                        );
                        let row_sep = d2d_rgba(
                            if is_dark { (255, 255, 255) } else { (0, 0, 0) },
                            if is_dark { 0.09 } else { 0.10 },
                        );
                        let row_hover_fill =
                            d2d_rgba(if is_dark { (255, 255, 255) } else { (0, 0, 0) }, 0.03);
                        let load_fill = d2d_rgba(accent_rgb, if is_dark { 0.14 } else { 0.13 });
                        let row_h = sf(PROCESS_TABLE_ROW_HEIGHT_DIPS);
                        let visible_h = process_bounds.map_or(0, |b| b.visible_h_px);
                        let max_process_s = process_bounds.map_or(0, |b| b.max_scroll_px());
                        let body_top = yf + header_h;
                        let body_bottom = body_top + visible_h as f32;
                        if visible_h > 0 {
                            // Only the row window scrolls; the header above stays fixed.
                            // SAFETY: balances the pop after the row loop.
                            unsafe {
                                d2d.target().PushAxisAlignedClip(
                                    &d2d_rect(pad_f, body_top, pad_f + content_wf, body_bottom),
                                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                );
                            }
                        }
                        let mut cy = body_top - process_scroll_y as f32;
                        for row in rows {
                            if cy + row_h <= body_top {
                                cy += row_h;
                                continue;
                            }
                            if cy >= body_bottom {
                                break;
                            }
                            d2d.draw_line(pad_f, cy, pad_f + content_wf, cy, row_sep, 1.0);
                            if hover_pt.is_some_and(|(hx, hy)| {
                                hx >= pad_f
                                    && hx <= pad_f + content_wf
                                    && hy >= cy
                                    && hy < cy + row_h
                            }) {
                                d2d.fill_rect(
                                    pad_f,
                                    cy + 1.0,
                                    pad_f + content_wf,
                                    cy + row_h,
                                    row_hover_fill,
                                );
                            }
                            let icon_sz = sf(18.0);
                            let it = cy + (row_h - icon_sz) * 0.5;
                            if let Some(ic) = &row.icon {
                                icon_bitmaps.draw_revision_icon(
                                    d2d,
                                    ic.width,
                                    ic.height,
                                    &ic.bgra,
                                    d2d_rect(pad_f, it, pad_f + icon_sz, it + icon_sz),
                                );
                            } else if let Some(glyph) = row
                                .fallback_glyph
                                .and_then(|code| char::from_u32(u32::from(code)))
                            {
                                d2d.draw_glyph(
                                    glyph,
                                    d2d_rect(pad_f, it, pad_f + icon_sz, it + icon_sz),
                                    sf(18.0),
                                    muted_fg,
                                );
                            }
                            let text_l = pad_f + icon_sz + sf(8.0);
                            d2d.draw_text(
                                &row.label,
                                d2d_rect(
                                    text_l,
                                    cy,
                                    (cpu_left_f - sf(6.0)).max(text_l),
                                    cy + row_h,
                                ),
                                sf(13.16),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            if let Some(cpu) = &row.cpu {
                                let col1_fg = row
                                    .col1_color
                                    .map(|c| d2d_rgba(system_ink.unwrap_or(c), 1.0))
                                    .unwrap_or(text_fg);
                                d2d.draw_text(
                                    cpu,
                                    d2d_rect(cpu_left_f, cy, gpu_left_f - sf(4.0), cy + row_h),
                                    sf(13.16),
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    TextAlign::Right,
                                    col1_fg,
                                    true,
                                );
                            }
                            if gpu_header.is_some()
                                && let Some(gpu) = &row.gpu
                            {
                                d2d.draw_text(
                                    gpu,
                                    d2d_rect(gpu_left_f, cy, mem_left_f - sf(4.0), cy + row_h),
                                    sf(13.16),
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    TextAlign::Right,
                                    text_fg,
                                    true,
                                );
                            }
                            let cell_l = mem_left_f + sf(4.0);
                            let cell_r = pad_f + content_wf;
                            let cell_w = (cell_r - cell_l).max(0.0);
                            if let Some(share) = row.share.filter(|s| s.is_finite() && *s > 0.0) {
                                let bar_w = (cell_w * share.clamp(0.0, 1.0)).max(sf(2.0));
                                let bar_t = cy + sf(9.5);
                                let bar_b = cy + row_h - sf(9.5);
                                d2d.fill_rrect(
                                    cell_l,
                                    bar_t,
                                    (cell_l + bar_w).min(cell_r),
                                    bar_b,
                                    sf(4.0),
                                    load_fill,
                                );
                            }
                            let col2_fg = row
                                .col2_color
                                .map(|c| d2d_rgba(system_ink.unwrap_or(c), 1.0))
                                .unwrap_or(text_fg);
                            d2d.draw_text(
                                &row.memory,
                                d2d_rect(cell_l, cy, cell_r - sf(5.0), cy + row_h),
                                sf(13.16),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Right,
                                col2_fg,
                                true,
                            );
                            cy += row_h;
                        }
                        if visible_h > 0 {
                            // SAFETY: balances the clip above.
                            unsafe {
                                d2d.target().PopAxisAlignedClip();
                            }
                        }
                        if max_process_s > 0 {
                            let track_h = visible_h as f32;
                            let content_h =
                                process_bounds.map_or(track_h, |b| b.content_h_px as f32);
                            // A work-area-capped window can be shorter than the
                            // 24 DIP minimum thumb; `clamp` panics when min > max.
                            let thumb_h = (track_h * track_h / content_h)
                                .clamp(sf(24.0).min(track_h), track_h);
                            let ratio = process_scroll_y as f32 / max_process_s as f32;
                            let thumb_top = body_top + (track_h - thumb_h) * ratio;
                            let sb_w = sf(4.0).max(3.0);
                            let base_left = pad_f + content_wf - sb_w;
                            let sb_left = crate::direction::inline_offset(
                                crate::direction::direction(),
                                wf,
                                sb_w,
                                base_left,
                            );
                            d2d.fill_rrect(
                                sb_left,
                                thumb_top,
                                sb_left + sb_w,
                                thumb_top + thumb_h,
                                sb_w * 0.5,
                                scroll_col,
                            );
                        }
                        y += block_h;
                    }
                    FlyoutBlock::GlyphActionRow {
                        id,
                        glyph,
                        glyph_color,
                        title,
                        subtitle,
                        badge,
                    } => {
                        let h = if subtitle.is_some() { s(44.0) } else { s(38.0) };
                        let hf = h as f32;
                        let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                        d2d.fill_rrect_bordered(
                            pad_f,
                            yf,
                            pad_f + content_wf,
                            yf + hf,
                            card_r,
                            if hovered { hover_bg } else { card_bg },
                            if hovered { border_col } else { subtle_border },
                            1.0,
                        );
                        let well = sf(28.0);
                        let wl = pad_f + sf(8.0);
                        let wt = yf + (hf - well) * 0.5;
                        d2d.fill_rrect(
                            wl,
                            wt,
                            wl + well,
                            wt + well,
                            sf(7.0),
                            d2d_rgba(*glyph_color, if is_dark { 0.16 } else { 0.13 }),
                        );
                        let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E8B7}');
                        d2d.draw_glyph(
                            ch,
                            d2d_rect(wl, wt, wl + well, wt + well),
                            sf(14.0),
                            d2d_rgba(*glyph_color, 1.0),
                        );
                        let text_l = wl + well + sf(10.0);
                        let right_reserve = if badge.is_some() { sf(68.0) } else { sf(24.0) };
                        let text_r = (pad_f + content_wf - right_reserve).max(text_l + sf(40.0));
                        if let Some(sub) = subtitle {
                            d2d.draw_text(
                                title,
                                d2d_rect(text_l, yf + sf(4.0), text_r, yf + sf(22.0)),
                                sf(12.5),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            d2d.draw_text(
                                sub,
                                d2d_rect(text_l, yf + sf(22.0), text_r, yf + hf - sf(4.0)),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                        } else {
                            d2d.draw_text(
                                title,
                                d2d_rect(text_l, yf, text_r, yf + hf),
                                sf(12.5),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                        }
                        if let Some(b) = badge {
                            d2d.draw_text(
                                b,
                                d2d_rect(text_r, yf, pad_f + content_wf - sf(22.0), yf + hf),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Right,
                                muted_fg,
                                true,
                            );
                        }
                        let chev_char = crate::direction::glyph("\u{E76C}")
                            .chars()
                            .next()
                            .unwrap_or('\u{E76C}');
                        let (chev_l, chev_r) = crate::direction::mirror_span(
                            crate::direction::direction(),
                            pad_f,
                            pad_f + content_wf,
                            pad_f + content_wf - sf(22.0),
                            pad_f + content_wf - sf(6.0),
                        );
                        d2d.draw_glyph(
                            chev_char,
                            d2d_rect(chev_l, yf, chev_r, yf + hf),
                            sf(10.0),
                            if hovered { text_fg } else { muted_fg },
                        );
                        y += h + s(5.0);
                    }
                    FlyoutBlock::WifiNetworkRow {
                        id,
                        ssid,
                        signal_bars,
                        secured,
                        connected,
                        detail,
                        expanded,
                    } => {
                        let h = block_h;
                        let inset = sf(if *connected { 14.0 } else { 11.0 });
                        let hf = h as f32;
                        let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                        if *connected && !*expanded {
                            d2d.fill_rrect(
                                pad_f,
                                yf,
                                pad_f + content_wf,
                                yf + hf,
                                card_r,
                                if is_dark {
                                    d2d_rgba(
                                        (0x7f, 0xce, 0xed),
                                        if hovered { 0.078 } else { 0.071 },
                                    )
                                } else {
                                    d2d_rgba(pal.accent, if hovered { 0.14 } else { 0.09 })
                                },
                            );
                        } else if *expanded || hovered {
                            d2d.fill_rrect(
                                pad_f,
                                yf,
                                pad_f + content_wf,
                                yf + hf,
                                sf(8.0),
                                if hovered {
                                    hover_bg
                                } else if is_dark {
                                    d2d_rgba((0xff, 0xff, 0xff), 0.05)
                                } else {
                                    d2d_rgba((0x00, 0x00, 0x00), 0.04)
                                },
                            );
                        }
                        // Four ascending signal bars matching gallery `.signal`.
                        let lit = (u32::from(*signal_bars).min(5) * 4).div_ceil(5).max(1) as usize;
                        let bar_base_y = yf + hf * 0.5 + sf(9.0);
                        let bar_lit_col = text_fg;
                        let bar_dim_col =
                            d2d_rgba(if is_dark { (255, 255, 255) } else { (0, 0, 0) }, 0.20);
                        for i in 0..4usize {
                            let bh = sf(4.56 * (i + 1) as f32);
                            let bx = pad_f
                                + sf(if *connected { 14.0 } else { 9.0 })
                                + i as f32 * sf(6.0);
                            d2d.fill_rrect(
                                bx,
                                bar_base_y - bh,
                                bx + sf(4.0),
                                bar_base_y,
                                sf(1.2),
                                if i < lit { bar_lit_col } else { bar_dim_col },
                            );
                        }
                        let text_l = pad_f + sf(if *connected { 48.0 } else { 43.0 });
                        let right_reserve = if *connected || *secured {
                            sf(44.0)
                        } else {
                            sf(26.0)
                        };
                        let text_r = (pad_f + content_wf - right_reserve).max(text_l + sf(40.0));
                        if let Some(sub) = detail.as_deref() {
                            d2d.draw_text(
                                ssid,
                                d2d_rect(text_l, yf + inset, text_r, yf + inset + sf(20.0)),
                                sf(14.0),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            d2d.draw_text(
                                sub,
                                d2d_rect(
                                    text_l,
                                    yf + inset + sf(22.0),
                                    text_r,
                                    yf + inset + sf(40.0),
                                ),
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                        } else {
                            d2d.draw_text(
                                ssid,
                                d2d_rect(text_l, yf, text_r, yf + hf),
                                sf(14.0),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                        }
                        if *connected {
                            d2d.draw_glyph(
                                '\u{E73E}',
                                d2d_rect(
                                    pad_f + content_wf - sf(42.0),
                                    yf,
                                    pad_f + content_wf - sf(26.0),
                                    yf + hf,
                                ),
                                sf(12.0),
                                muted_fg,
                            );
                        } else if *secured {
                            d2d.draw_glyph(
                                '\u{E72E}',
                                d2d_rect(
                                    pad_f + content_wf - sf(42.0),
                                    yf,
                                    pad_f + content_wf - sf(26.0),
                                    yf + hf,
                                ),
                                sf(13.0),
                                muted_fg,
                            );
                        }
                        d2d.draw_glyph(
                            if *expanded { '\u{E70E}' } else { '\u{E70D}' },
                            d2d_rect(
                                pad_f + content_wf - sf(24.0),
                                yf,
                                pad_f + content_wf - sf(8.0),
                                yf + hf,
                            ),
                            sf(12.6),
                            if hovered || *expanded {
                                text_fg
                            } else {
                                muted_fg
                            },
                        );
                        if !*expanded
                            && matches!(
                                spec.blocks.get(block_index + 1),
                                Some(FlyoutBlock::WifiNetworkRow { .. })
                            )
                        {
                            d2d.draw_line(
                                pad_f,
                                yf + hf - 0.5,
                                pad_f + content_wf,
                                yf + hf - 0.5,
                                subtle_border,
                                1.0,
                            );
                        }
                        y += h;
                    }
                    FlyoutBlock::BluetoothPeerRow {
                        id,
                        name,
                        battery,
                        glyph,
                        device_type,
                        connected,
                        expanded,
                    } => {
                        let h = block_h;
                        let inset = sf(11.0);
                        let hf = h as f32;
                        let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                        if *expanded || hovered {
                            d2d.fill_rrect(
                                pad_f,
                                yf,
                                pad_f + content_wf,
                                yf + hf,
                                sf(8.0),
                                if hovered {
                                    hover_bg
                                } else if is_dark {
                                    d2d_rgba((0xff, 0xff, 0xff), 0.05)
                                } else {
                                    d2d_rgba((0x00, 0x00, 0x00), 0.04)
                                },
                            );
                        }
                        let kind_glyph = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E702}');
                        d2d.draw_glyph(
                            kind_glyph,
                            d2d_rect(pad_f + sf(8.0), yf, pad_f + sf(34.0), yf + hf),
                            sf(22.0),
                            muted_fg,
                        );
                        let text_l = pad_f + sf(43.0);
                        let show_battery = *connected && battery.is_some();
                        let right_reserve = if show_battery { sf(78.0) } else { sf(26.0) };
                        let text_r = (pad_f + content_wf - right_reserve).max(text_l + sf(40.0));
                        if let Some(sub) = device_type.as_deref() {
                            d2d.draw_text(
                                name,
                                d2d_rect(text_l, yf + inset, text_r, yf + inset + sf(20.0)),
                                sf(14.0),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            d2d.draw_text(
                                sub,
                                d2d_rect(
                                    text_l,
                                    yf + inset + sf(22.0),
                                    text_r,
                                    yf + inset + sf(40.0),
                                ),
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                        } else {
                            d2d.draw_text(
                                name,
                                d2d_rect(text_l, yf, text_r, yf + hf),
                                sf(14.0),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                        }
                        if let Some(percent) = battery.filter(|_| *connected) {
                            let percent = percent.min(100);
                            let bat_r = pad_f + content_wf - sf(28.0);
                            let bat_l = bat_r - sf(46.0);
                            d2d.draw_text(
                                &loc::t(loc::Key::Percent.args(&[&percent.to_string()])),
                                d2d_rect(bat_l, yf + sf(18.0), bat_r, yf + sf(36.0)),
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Right,
                                muted_fg,
                                true,
                            );
                            let bar_t = yf + sf(42.0);
                            let bar_h = sf(4.0).max(3.0);
                            d2d.fill_rrect(
                                bat_l,
                                bar_t,
                                bat_r,
                                bar_t + bar_h,
                                bar_h * 0.5,
                                track_col,
                            );
                            let fill_w = (bat_r - bat_l) * (f32::from(percent) / 100.0);
                            if fill_w > 0.5 {
                                d2d.fill_rrect(
                                    bat_l,
                                    bar_t,
                                    bat_l + fill_w,
                                    bar_t + bar_h,
                                    bar_h * 0.5,
                                    // Battery level is status data, not an
                                    // interaction accent.
                                    d2d_rgba(pal.widget_blue, 1.0),
                                );
                            }
                        }
                        d2d.draw_glyph(
                            if *expanded { '\u{E70E}' } else { '\u{E70D}' },
                            d2d_rect(
                                pad_f + content_wf - sf(24.0),
                                yf,
                                pad_f + content_wf - sf(8.0),
                                yf + hf,
                            ),
                            sf(12.6),
                            if hovered || *expanded {
                                text_fg
                            } else {
                                muted_fg
                            },
                        );
                        if !*expanded
                            && matches!(
                                spec.blocks.get(block_index + 1),
                                Some(FlyoutBlock::BluetoothPeerRow { .. })
                            )
                        {
                            d2d.draw_line(
                                pad_f,
                                yf + hf - 0.5,
                                pad_f + content_wf,
                                yf + hf - 0.5,
                                subtle_border,
                                1.0,
                            );
                        }
                        y += h;
                    }
                    FlyoutBlock::QuickSettingsGrid(tiles) => {
                        let (tile_w, total_h, col_gap) =
                            quick_settings_grid_metrics_px(tiles, content_w, dpi);
                        let tile_wf = tile_w as f32;
                        let btn_h = sf(QUICK_TILE_BUTTON_DIPS);
                        let more_w = sf(QUICK_TILE_MORE_W_DIPS);
                        let tile_r = sf(9.0);
                        let active_fill = if is_dark {
                            d2d_rgba((0x34, 0x47, 0x60), 1.0)
                        } else {
                            sel_fill
                        };
                        let active_hover = if is_dark {
                            d2d_rgba((0x41, 0x57, 0x75), 1.0)
                        } else {
                            sel_fill
                        };
                        let active_bd = if is_dark {
                            d2d_rgba((0x82, 0xb4, 0xff), 0.46)
                        } else {
                            sel_stroke
                        };
                        let active_fg = if is_dark {
                            d2d_rgba((0xa6, 0xcb, 0xff), 1.0)
                        } else {
                            sel_fg
                        };
                        let idle_fill = if is_dark {
                            d2d_rgba((0xff, 0xff, 0xff), 0.022)
                        } else {
                            card_bg
                        };
                        let idle_hover = if is_dark {
                            d2d_rgba((0xff, 0xff, 0xff), 0.078)
                        } else {
                            hover_bg
                        };

                        for (index, tile) in tiles.iter().enumerate() {
                            let (left_px, top_px) =
                                quick_tile_origin(tiles, index, pad, y, tile_w, col_gap, dpi);
                            let l = left_px as f32;
                            let t = top_px as f32;
                            let r = l + tile_wf;
                            let b = t + btn_h;
                            let main_hot =
                                hovered_id == Some(tile.id) || focused_id == Some(tile.id);
                            let more_hot = tile.more_id.is_some_and(|mid| {
                                hovered_id == Some(mid) || focused_id == Some(mid)
                            });
                            let base_fill = if tile.active { active_fill } else { idle_fill };
                            let base_bd = if tile.active {
                                active_bd
                            } else {
                                subtle_border
                            };
                            let icon_fg = if tile.active { active_fg } else { text_fg };

                            if tile.more_id.is_some() {
                                let split_x = (r - more_w).max(l + sf(24.0));
                                d2d.fill_rrect_bordered(
                                    l, t, r, b, tile_r, base_fill, base_bd, 1.0,
                                );
                                if main_hot {
                                    d2d.fill_rrect(
                                        l + 1.0,
                                        t + 1.0,
                                        split_x,
                                        b - 1.0,
                                        tile_r - 1.0,
                                        if tile.active {
                                            active_hover
                                        } else {
                                            idle_hover
                                        },
                                    );
                                }
                                if more_hot {
                                    d2d.fill_rrect(
                                        split_x,
                                        t + 1.0,
                                        r - 1.0,
                                        b - 1.0,
                                        tile_r - 1.0,
                                        if tile.active {
                                            active_hover
                                        } else {
                                            idle_hover
                                        },
                                    );
                                }
                                d2d.draw_line(split_x, t + 1.0, split_x, b - 1.0, base_bd, 1.0);
                                let ch =
                                    char::from_u32(u32::from(tile.glyph)).unwrap_or('\u{E713}');
                                d2d.draw_glyph(ch, d2d_rect(l, t, split_x, b), sf(20.0), icon_fg);
                                d2d.draw_glyph(
                                    '\u{E76C}',
                                    d2d_rect(split_x, t, r, b),
                                    sf(13.0),
                                    icon_fg,
                                );
                            } else {
                                let fill = if tile.active {
                                    if main_hot { active_hover } else { active_fill }
                                } else if main_hot {
                                    idle_hover
                                } else {
                                    idle_fill
                                };
                                d2d.fill_rrect_bordered(l, t, r, b, tile_r, fill, base_bd, 1.0);
                                let ch =
                                    char::from_u32(u32::from(tile.glyph)).unwrap_or('\u{E713}');
                                d2d.draw_glyph(ch, d2d_rect(l, t, r, b), sf(20.0), icon_fg);
                            }

                            let label_t = b + sf(QUICK_TILE_INSET_DIPS);
                            let label_b = label_t + sf(QUICK_TILE_LABEL_DIPS * 2.0);
                            d2d.draw_wrapped_text(
                                &tile.label,
                                d2d_rect(l, label_t, r, label_b),
                                sf(12.88),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Center,
                                if tile.active && tile.more_id.is_none() {
                                    active_fg
                                } else {
                                    text_fg
                                },
                            );
                        }
                        y += total_h;
                    }
                    FlyoutBlock::InlineSlider {
                        id: _,
                        glyph,
                        label,
                        value_text,
                        ratio,
                        enabled,
                    } => {
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f, yf, pad_f + content_wf - sf(56.0), yf + sf(20.0)),
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        d2d.draw_text(
                            value_text,
                            d2d_rect(
                                pad_f + content_wf - sf(56.0),
                                yf,
                                pad_f + content_wf,
                                yf + sf(20.0),
                            ),
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Right,
                            if *enabled { text_fg } else { muted_fg },
                            true,
                        );
                        let row_t = yf + sf(24.0);
                        let row_h = sf(24.0);
                        let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E706}');
                        d2d.draw_glyph(
                            ch,
                            d2d_rect(pad_f, row_t, pad_f + sf(22.0), row_t + row_h),
                            sf(18.0),
                            if *enabled { text_fg } else { muted_fg },
                        );
                        let slider_l = pad_f + sf(28.0);
                        let slider_w = (pad_f + content_wf - slider_l).max(sf(40.0));
                        let fill_c = if *enabled {
                            interaction_accent
                        } else {
                            muted_fg
                        };
                        draw_panel_slider(
                            d2d,
                            slider_l,
                            slider_w,
                            row_t + row_h * 0.5,
                            if *enabled { *ratio } else { 0.0 },
                            dpi,
                            fill_c,
                            track_col,
                        );
                        y += s(52.0);
                    }
                    FlyoutBlock::RadioHeader {
                        back_id,
                        glyph,
                        glyph_color,
                        title,
                        toggle_id,
                        enabled,
                        accent: tone_rgb,
                    } => {
                        let row_h = sf(34.0);
                        let mut x = pad_f;
                        if let Some(back) = *back_id {
                            let back_hot = hovered_id == Some(back) || focused_id == Some(back);
                            if back_hot {
                                d2d.fill_rrect(x, yf, x + row_h, yf + row_h, sf(7.0), hover_bg);
                            }
                            d2d.draw_glyph(
                                '\u{E72B}',
                                d2d_rect(x, yf, x + row_h, yf + row_h),
                                sf(14.5),
                                if back_hot { text_fg } else { muted_fg },
                            );
                            x += row_h + sf(10.0);
                        }
                        let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E701}');
                        d2d.draw_glyph(
                            ch,
                            d2d_rect(x, yf, x + sf(22.0), yf + row_h),
                            sf(20.0),
                            d2d_rgba(*glyph_color, 1.0),
                        );
                        let sw_w = sf(44.0);
                        let sw_l = pad_f + content_wf - sw_w;
                        d2d.draw_text(
                            title,
                            d2d_rect(
                                x + sf(30.0),
                                yf,
                                (sw_l - sf(8.0)).max(x + sf(40.0)),
                                yf + row_h,
                            ),
                            sf(15.82),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        // Gallery `.radio` 44×23 DIP pill toggle switch.
                        let sw_h = sf(23.0);
                        let sw_t = yf + (row_h - sw_h) * 0.5;
                        let sw_r = sw_h * 0.5;
                        let sw_hot =
                            hovered_id == Some(*toggle_id) || focused_id == Some(*toggle_id);
                        let track_fill = if *enabled {
                            d2d_rgba(*tone_rgb, 1.0)
                        } else if is_dark {
                            d2d_rgba((0x66, 0x70, 0x7c), 1.0)
                        } else {
                            d2d_rgba((0x9a, 0xa3, 0xb0), 1.0)
                        };
                        d2d.fill_rrect(sw_l, sw_t, sw_l + sw_w, sw_t + sw_h, sw_r, track_fill);
                        if sw_hot {
                            d2d.stroke_rrect(
                                sw_l,
                                sw_t,
                                sw_l + sw_w,
                                sw_t + sw_h,
                                sw_r,
                                text_fg,
                                1.2,
                            );
                        }
                        let knob_r = sf(7.5);
                        let knob_cx = if *enabled {
                            sw_l + sw_w - sf(4.0) - knob_r
                        } else {
                            sw_l + sf(4.0) + knob_r
                        };
                        let knob_cy = sw_t + sw_h * 0.5;
                        let knob_col = if *enabled && is_dark {
                            d2d_rgba((0x17, 0x20, 0x2a), 1.0)
                        } else {
                            d2d_rgba((0xff, 0xff, 0xff), 1.0)
                        };
                        d2d.fill_circle(knob_cx, knob_cy, knob_r, knob_col);
                        y += block_h;
                    }
                    FlyoutBlock::EmptyState {
                        glyph,
                        label,
                        detail,
                    } => {
                        let block_h = if detail.is_some() { s(98.0) } else { s(84.0) };
                        let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E77F}');
                        d2d.draw_glyph(
                            ch,
                            d2d_rect(pad_f, yf + sf(14.0), pad_f + content_wf, yf + sf(48.0)),
                            sf(28.0),
                            muted_fg,
                        );
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f, yf + sf(52.0), pad_f + content_wf, yf + sf(72.0)),
                            sf(12.5),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Center,
                            muted_fg,
                            false,
                        );
                        if let Some(sub) = detail.as_deref() {
                            d2d.draw_text(
                                sub,
                                d2d_rect(pad_f, yf + sf(72.0), pad_f + content_wf, yf + sf(90.0)),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Center,
                                dim_fg,
                                false,
                            );
                        }
                        y += block_h;
                    }
                    FlyoutBlock::ClipboardItemRow { id, text, .. } => {
                        let bottom = yf + block_h as f32;
                        if hovered_id == Some(*id) || focused_id == Some(*id) {
                            d2d.fill_rrect(
                                pad_f,
                                yf,
                                pad_f + content_wf,
                                bottom,
                                sf(5.0),
                                hover_bg,
                            );
                        }
                        d2d.draw_text(
                            text,
                            d2d_rect(pad_f + sf(11.0), yf, pad_f + content_wf - sf(11.0), bottom),
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        y += block_h;
                    }
                    FlyoutBlock::StatRow { label, value } => {
                        let h = s(24.0);
                        let hf = h as f32;
                        let is_section_heading = value.is_empty();
                        let value_w = if value.is_empty() {
                            0.0
                        } else {
                            d2d.measure_text_width(
                                value,
                                sf(if is_gallery_panel(spec) { 14.0 } else { 12.0 }),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                true,
                            )
                        };
                        let value_l =
                            (pad_f + content_wf - value_w - sf(2.0)).max(pad_f + content_wf * 0.35);
                        d2d.draw_text(
                            label,
                            d2d_rect(
                                pad_f,
                                yf,
                                if is_section_heading {
                                    pad_f + content_wf
                                } else {
                                    (value_l - sf(8.0)).max(pad_f + sf(24.0))
                                },
                                yf + hf,
                            ),
                            if is_gallery_panel(spec) {
                                sf(14.0)
                            } else if is_team_b && is_section_heading {
                                sf(13.8)
                            } else if is_section_heading {
                                sf(11.5)
                            } else {
                                sf(if is_gallery_panel(spec) { 14.0 } else { 12.0 })
                            },
                            if is_section_heading {
                                DWRITE_FONT_WEIGHT_SEMI_BOLD
                            } else {
                                DWRITE_FONT_WEIGHT_NORMAL
                            },
                            TextAlign::Start,
                            if is_team_b && is_section_heading {
                                team_b_ctx.text_fg
                            } else if is_gallery_panel(spec) && is_section_heading {
                                text_fg
                            } else {
                                muted_fg
                            },
                            false,
                        );
                        if !value.is_empty() {
                            d2d.draw_text(
                                value,
                                d2d_rect(value_l, yf, pad_f + content_wf, yf + hf),
                                sf(if is_gallery_panel(spec) { 14.0 } else { 12.0 }),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Right,
                                text_fg,
                                true,
                            );
                        }
                        y += h;
                    }
                    FlyoutBlock::ProgressBar {
                        label,
                        value_text,
                        ratio,
                        tone,
                    } => {
                        let compact = label.is_empty() && value_text.is_empty();
                        let bar_top = if compact {
                            yf + sf(4.0)
                        } else {
                            let value_w = d2d.measure_text_width(
                                value_text,
                                sf(11.5),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                true,
                            );
                            let value_l = (pad_f + content_wf - value_w - sf(2.0))
                                .max(pad_f + content_wf * 0.35);
                            d2d.draw_text(
                                label,
                                d2d_rect(
                                    pad_f,
                                    yf,
                                    (value_l - sf(8.0)).max(pad_f + sf(24.0)),
                                    yf + sf(16.0),
                                ),
                                sf(11.5),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                            d2d.draw_text(
                                value_text,
                                d2d_rect(value_l, yf, pad_f + content_wf, yf + sf(16.0)),
                                sf(11.5),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Right,
                                text_fg,
                                true,
                            );
                            yf + sf(21.0)
                        };
                        let bar_h = sf(6.0).max(5.0);
                        let bar_r = bar_h * 0.5;
                        let tb_track = if is_team_b && is_dark {
                            d2d_rgba((0xff, 0xff, 0xff), 0.086)
                        } else {
                            track_col
                        };
                        d2d.fill_rrect(
                            pad_f,
                            bar_top,
                            pad_f + content_wf,
                            bar_top + bar_h,
                            bar_r,
                            tb_track,
                        );
                        let fill_w = content_wf * ratio.clamp(0.0, 1.0);
                        if fill_w > sf(2.0) {
                            let meter_rgb = match tone {
                                BarTone::Accent => pal.widget_accent,
                                BarTone::Usage => opentaskbar_design::meter_color(&pal, *ratio),
                                BarTone::Level => opentaskbar_design::level_color(&pal, *ratio),
                            };
                            d2d.fill_rrect(
                                pad_f,
                                bar_top,
                                pad_f + fill_w.max(bar_h),
                                bar_top + bar_h,
                                bar_r,
                                d2d_rgba(meter_rgb, 1.0),
                            );
                        }
                        y += if compact { s(16.0) } else { s(34.0) };
                    }
                    FlyoutBlock::MiniProgressBar {
                        label,
                        value_text,
                        ratio,
                        tone,
                    } => {
                        let row_h = s(18.0);
                        let row_hf = row_h as f32;
                        let value_w = d2d
                            .measure_text_width(
                                value_text,
                                sf(10.5),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                true,
                            )
                            .max(sf(28.0));
                        let label_w = (content_wf * 0.34).clamp(sf(44.0), sf(84.0));
                        let gap = sf(6.0);
                        let bar_l = pad_f + label_w + gap;
                        let bar_r = (pad_f + content_wf - value_w - gap).max(bar_l + sf(24.0));
                        let bar_w = (bar_r - bar_l).max(sf(16.0));
                        let bar_h = sf(4.0).max(3.0);
                        let bar_r_rad = bar_h * 0.5;
                        let bar_top = yf + (row_hf - bar_h) * 0.5;

                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f, yf, pad_f + label_w, yf + row_hf),
                            sf(10.5),
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            TextAlign::Start,
                            muted_fg,
                            false,
                        );
                        d2d.fill_rrect(
                            bar_l,
                            bar_top,
                            bar_l + bar_w,
                            bar_top + bar_h,
                            bar_r_rad,
                            track_col,
                        );
                        let fill_w = bar_w * ratio.clamp(0.0, 1.0);
                        if fill_w > sf(1.5) {
                            let meter_rgb = match tone {
                                BarTone::Accent => pal.widget_accent,
                                BarTone::Usage => opentaskbar_design::meter_color(&pal, *ratio),
                                BarTone::Level => opentaskbar_design::level_color(&pal, *ratio),
                            };
                            d2d.fill_rrect(
                                bar_l,
                                bar_top,
                                bar_l + fill_w.max(bar_h).min(bar_w),
                                bar_top + bar_h,
                                bar_r_rad,
                                d2d_rgba(meter_rgb, 1.0),
                            );
                        }
                        d2d.draw_text(
                            value_text,
                            d2d_rect(bar_r + gap, yf, pad_f + content_wf, yf + row_hf),
                            sf(10.5),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Right,
                            text_fg,
                            true,
                        );
                        y += row_h;
                    }
                    FlyoutBlock::ActionRow {
                        id,
                        title,
                        subtitle,
                        badge,
                        icon,
                        destructive,
                    } => {
                        let h = if subtitle.is_some() { s(42.0) } else { s(34.0) };
                        let hf = h as f32;
                        let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                        let (fill, bd) = if hovered {
                            if *destructive {
                                (danger_bg, danger_stroke)
                            } else {
                                (hover_bg, border_col)
                            }
                        } else {
                            (card_bg, subtle_border)
                        };
                        d2d.fill_rrect_bordered(
                            pad_f,
                            yf,
                            pad_f + content_wf,
                            yf + hf,
                            pill_r,
                            fill,
                            bd,
                            1.0,
                        );

                        let mut text_left = pad_f + sf(11.0);
                        if let Some(ic) = icon {
                            let isz = sf(18.0);
                            let iy = yf + (hf - isz) * 0.5;
                            icon_bitmaps.draw_revision_icon(
                                d2d,
                                ic.width,
                                ic.height,
                                &ic.bgra,
                                d2d_rect(pad_f + sf(9.0), iy, pad_f + sf(9.0) + isz, iy + isz),
                            );
                            text_left = pad_f + sf(35.0);
                        }
                        let right_edge = pad_f + content_wf - sf(10.0);
                        let badge_text = badge.as_deref().filter(|b| !b.is_empty());
                        let badge_left = badge_text.map(|b| {
                            let badge_w = action_row_badge_width(b, content_wf, dpi);
                            (right_edge - badge_w).max(text_left + sf(48.0))
                        });
                        let right_limit = match badge_left {
                            Some(bl) => (bl - sf(8.0)).max(text_left + sf(40.0)),
                            None => right_edge,
                        };
                        d2d.draw_text(
                            title,
                            d2d_rect(
                                text_left,
                                yf + if subtitle.is_some() { sf(3.0) } else { 0.0 },
                                right_limit,
                                yf + if subtitle.is_some() { sf(21.0) } else { hf },
                            ),
                            sf(12.5),
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            TextAlign::Start,
                            if *destructive { danger_fg } else { text_fg },
                            false,
                        );
                        if let Some(sub) = subtitle {
                            d2d.draw_text(
                                sub,
                                d2d_rect(text_left, yf + sf(21.0), right_limit, yf + hf - sf(3.0)),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                        }
                        if let (Some(b), Some(bl)) = (badge_text, badge_left) {
                            d2d.draw_text(
                                b,
                                d2d_rect(bl, yf, right_edge, yf + hf),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Right,
                                muted_fg,
                                true,
                            );
                        }
                        y += h + s(4.0);
                    }
                    FlyoutBlock::AppRow {
                        id,
                        identity,
                        title,
                        icon,
                        pin_id,
                        pinned,
                        stop_id,
                        close_id,
                    } => {
                        let [app, pin, stop, close] = app_row_targets_for(
                            pad,
                            pad + content_w,
                            y,
                            dpi,
                            stop_id.is_some(),
                            close_id.is_some(),
                        );
                        let row_hovered = hovered_id == Some(*id)
                            || focused_id == Some(*id)
                            || hovered_id == Some(*pin_id)
                            || (*stop_id).is_some_and(|sid| hovered_id == Some(sid))
                            || (*close_id).is_some_and(|cid| hovered_id == Some(cid));
                        if row_hovered {
                            // The hover pill bleeds 4 DIP into the side margins so the
                            // icon and the action pills stay aligned with the header.
                            d2d.fill_rrect(
                                app.left as f32 - sf(4.0),
                                yf,
                                close.right as f32 + sf(4.0),
                                app.bottom as f32,
                                pill_r,
                                hover_bg,
                            );
                        }
                        let is_text_only_row =
                            identity.is_none() && stop_id.is_none() && icon.is_none();
                        let icon_size = sf(22.0);
                        let icon_x = app.left as f32;
                        let icon_y = yf + ((app.bottom - y) as f32 - icon_size) * 0.5;
                        if let Some(icon) = icon {
                            icon_bitmaps.draw_revision_icon(
                                d2d,
                                icon.width,
                                icon.height,
                                &icon.bgra,
                                d2d_rect(icon_x, icon_y, icon_x + icon_size, icon_y + icon_size),
                            );
                        } else if !is_text_only_row {
                            d2d.draw_glyph(
                                '\u{E81E}',
                                d2d_rect(icon_x, icon_y, icon_x + icon_size, icon_y + icon_size),
                                sf(15.0),
                                muted_fg,
                            );
                        }
                        let text_left = if is_text_only_row {
                            app.left as f32 + sf(4.0)
                        } else {
                            app.left as f32 + sf(32.0)
                        };
                        let text_right = if is_text_only_row && !row_hovered {
                            if *pinned {
                                pin.left as f32 - sf(6.0)
                            } else {
                                close.right as f32 - sf(4.0)
                            }
                        } else {
                            app.right as f32 - sf(6.0)
                        };
                        d2d.draw_text(
                            title,
                            d2d_rect(text_left, yf, text_right, app.bottom as f32),
                            sf(12.5),
                            // NORMAL (400), not MEDIUM: the 500-weight Inter
                            // face is the one that resolves to symbol-like
                            // glyphs on Windows 10 (issue #424); 400 is the
                            // face that renders correctly there.
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );

                        for (btn_id, rect, glyph, selected, fill, ink) in [
                            (
                                Some(*pin_id),
                                pin,
                                if *pinned { '\u{E718}' } else { '\u{E840}' },
                                *pinned,
                                sel_fill,
                                sel_fg,
                            ),
                            // Stop is the explicit force-terminate action. It uses the
                            // Power glyph (same as the "Terminate" context-menu icon)
                            // on a danger (red) fill so it reads as destructive at a
                            // glance, distinct from the graceful-close X beside it.
                            (*stop_id, stop, '\u{E7E8}', false, danger_bg, danger_fg),
                            (
                                *close_id,
                                close,
                                '\u{E711}',
                                false,
                                if identity.is_none() && stop_id.is_none() {
                                    danger_bg
                                } else {
                                    hover_bg
                                },
                                if identity.is_none() && stop_id.is_none() {
                                    danger_fg
                                } else {
                                    text_fg
                                },
                            ),
                        ] {
                            let Some(btn_id) = btn_id else { continue };
                            if is_text_only_row && !row_hovered && !selected {
                                continue;
                            }
                            let active = hovered_id == Some(btn_id) || focused_id == Some(btn_id);
                            // 30x30 DIP pill: full target width, 6 DIP vertical inset
                            // inside the 42 DIP row. Stop uses the danger (red) fill;
                            // graceful close stays neutral.
                            let inset = sf(6.0);
                            if active || selected {
                                d2d.fill_rrect(
                                    rect.left as f32,
                                    yf + inset,
                                    rect.right as f32,
                                    rect.bottom as f32 - inset,
                                    sf(7.0),
                                    fill,
                                );
                            }
                            d2d.draw_glyph(
                                glyph,
                                d2d_rect(
                                    rect.left as f32,
                                    yf,
                                    rect.right as f32,
                                    rect.bottom as f32,
                                ),
                                if *stop_id == Some(btn_id) {
                                    sf(13.0)
                                } else {
                                    sf(12.0)
                                },
                                if active || selected { ink } else { muted_fg },
                            );
                        }
                        y = app.bottom + s(3.0);
                    }
                    FlyoutBlock::HeaderAction { .. } => {}
                    FlyoutBlock::TrayIconGrid(cells) => {
                        let grid = tray_grid_metrics_px(cells.len(), content_w, dpi);
                        for (index, cell) in cells.iter().enumerate() {
                            let rect = grid.cell_rect(index, pad, y);
                            let (l, t) = (rect.left as f32, rect.top as f32);
                            let (r, b) = (rect.right as f32, rect.bottom as f32);
                            if hovered_id.or(focused_id) == Some(cell.id) {
                                d2d.fill_rrect(l, t, r, b, pill_r, hover_bg);
                            }
                            let size = sf(TRAY_GRID_ICON_DIPS).min(r - l);
                            let ix = (l + (r - l - size) * 0.5).round();
                            let iy = (t + (b - t - size) * 0.5).round();
                            let icon_rect = d2d_rect(ix, iy, ix + size, iy + size);
                            if let Some(icon) = &cell.icon {
                                icon_bitmaps.draw_revision_icon(
                                    d2d,
                                    icon.width,
                                    icon.height,
                                    &icon.bgra,
                                    icon_rect,
                                );
                            } else {
                                d2d.draw_glyph('\u{E81E}', icon_rect, sf(16.0), muted_fg);
                            }
                        }
                        y += grid.height;
                    }
                    FlyoutBlock::QuoteRow {
                        id,
                        pin_id,
                        monogram,
                        color_rgb,
                        name,
                        ticker,
                        price,
                        change,
                        change_positive,
                        pinned,
                        selected,
                    } => {
                        let [body, pin] = quote_row_targets(pad, pad + content_w, y, dpi);
                        let row_hf = (body.bottom - y) as f32;
                        let pin_active = hovered_id == Some(*pin_id) || focused_id == Some(*pin_id);
                        let row_hovered =
                            hovered_id == Some(*id) || focused_id == Some(*id) || pin_active;
                        if *selected {
                            d2d.fill_rrect(
                                body.left as f32 - sf(4.0),
                                yf + sf(1.0),
                                pin.right as f32 + sf(4.0),
                                body.bottom as f32 - sf(1.0),
                                pill_r,
                                d2d_rgba(pal.widget_accent, if is_dark { 0.16 } else { 0.12 }),
                            );
                        } else if row_hovered {
                            d2d.fill_rrect(
                                body.left as f32 - sf(4.0),
                                yf + sf(1.0),
                                pin.right as f32 + sf(4.0),
                                body.bottom as f32 - sf(1.0),
                                pill_r,
                                hover_bg,
                            );
                        }

                        // Deterministic clean-room monogram disk (no third-party brand logos).
                        let rgb = (
                            ((*color_rgb >> 16) & 0xFF) as u8,
                            ((*color_rgb >> 8) & 0xFF) as u8,
                            (*color_rgb & 0xFF) as u8,
                        );
                        let circle_r = sf(14.0);
                        let cx = body.left as f32 + sf(16.0);
                        let cy = yf + row_hf * 0.5;
                        d2d.fill_circle(
                            cx,
                            cy,
                            circle_r,
                            d2d_rgba(rgb, if is_dark { 0.90 } else { 0.94 }),
                        );
                        d2d.draw_text(
                            monogram,
                            d2d_rect(cx - circle_r, cy - circle_r, cx + circle_r, cy + circle_r),
                            sf(10.5),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Center,
                            d2d_rgba((0xff, 0xff, 0xff), 1.0),
                            false,
                        );

                        let text_left = body.left as f32 + sf(38.0);
                        let price_w = sf(94.0);
                        let name_right =
                            (body.right as f32 - price_w - sf(8.0)).max(text_left + sf(36.0));
                        d2d.draw_text(
                            name,
                            d2d_rect(text_left, yf + sf(4.0), name_right, yf + sf(23.0)),
                            sf(12.5),
                            if *selected {
                                DWRITE_FONT_WEIGHT_SEMI_BOLD
                            } else {
                                DWRITE_FONT_WEIGHT_NORMAL
                            },
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        d2d.draw_text(
                            ticker,
                            d2d_rect(text_left, yf + sf(22.0), name_right, yf + sf(39.0)),
                            sf(10.5),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            muted_fg,
                            false,
                        );

                        let num_left = name_right + sf(4.0);
                        let num_right = body.right as f32 - sf(6.0);
                        d2d.draw_text(
                            price,
                            d2d_rect(num_left, yf + sf(4.0), num_right, yf + sf(23.0)),
                            sf(12.5),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Right,
                            text_fg,
                            true,
                        );
                        let change_col = match change_positive {
                            Some(true) => d2d_rgba(pal.success, 1.0),
                            Some(false) => d2d_rgba(pal.danger, 1.0),
                            None => muted_fg,
                        };
                        d2d.draw_text(
                            change,
                            d2d_rect(num_left, yf + sf(22.0), num_right, yf + sf(39.0)),
                            sf(10.5),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Right,
                            change_col,
                            true,
                        );

                        // Right-side pin button: always visible when pinned, otherwise revealed on hover.
                        if *pinned || row_hovered {
                            let inset = sf(7.0);
                            if *pinned || pin_active {
                                d2d.fill_rrect(
                                    pin.left as f32,
                                    yf + inset,
                                    pin.right as f32,
                                    pin.bottom as f32 - inset,
                                    sf(7.0),
                                    if *pinned { sel_fill } else { hover_bg },
                                );
                            }
                            let pin_glyph = if *pinned { '\u{E840}' } else { '\u{E718}' };
                            let pin_ink = if *pinned {
                                sel_fg
                            } else if pin_active {
                                text_fg
                            } else {
                                muted_fg
                            };
                            d2d.draw_glyph(
                                pin_glyph,
                                d2d_rect(pin.left as f32, yf, pin.right as f32, pin.bottom as f32),
                                sf(12.0),
                                pin_ink,
                            );
                        }
                        y = body.bottom;
                    }
                    FlyoutBlock::ButtonBar(buttons) if is_team_b => {
                        super::team_b::paint_team_b_button_bar(d2d, &team_b_ctx, &mut y, buttons);
                    }
                    FlyoutBlock::ButtonBar(buttons) => {
                        let h = s(button_bar_height_dips(buttons));
                        let hf = h as f32;
                        let gap = s(6.0);
                        let bw = button_bar_button_width(buttons, content_w, gap, dpi);
                        let peer_actions = buttons.len() == 2
                            && matches!(spec.blocks.first(), Some(FlyoutBlock::RadioHeader { .. }));
                        for (i, button) in buttons.iter().enumerate() {
                            let FlyoutButton {
                                id,
                                label,
                                primary,
                                disabled,
                                tone,
                                ..
                            } = button;
                            let (offset, bw) = if peer_actions {
                                peer_button_bounds(buttons, i, content_w, dpi)
                            } else {
                                (i as i32 * (bw + gap), bw)
                            };
                            let left = (pad + offset) as f32;
                            let bwf = bw as f32;
                            let pad_x = sf(if peer_actions { 10.0 } else { 12.0 })
                                .min((bwf - sf(8.0)).max(0.0) * 0.5);
                            let hovered =
                                !*disabled && (hovered_id == Some(*id) || focused_id == Some(*id));
                            let stopwatch_tint = stopwatch_dial
                                .filter(|_| *primary && !*disabled && tone.is_none())
                                .map(|(_, sky, _)| sky.accent);
                            let alpha = if *disabled { 0.45 } else { 1.0 };
                            let (fill, bd, fg) = if let Some(rgb) = tone {
                                let rgb = system_ink.unwrap_or(*rgb);
                                if *primary {
                                    let luma = 0.299 * f32::from(rgb.0)
                                        + 0.587 * f32::from(rgb.1)
                                        + 0.114 * f32::from(rgb.2);
                                    let ink = if luma > 140.0 {
                                        (0x18, 0x16, 0x10)
                                    } else {
                                        (0xff, 0xff, 0xff)
                                    };
                                    let bg_alpha = if *disabled {
                                        0.45
                                    } else if hovered {
                                        0.92
                                    } else {
                                        1.0
                                    };
                                    (
                                        d2d_rgba(rgb, bg_alpha),
                                        d2d_rgba(rgb, bg_alpha),
                                        d2d_rgba(ink, alpha),
                                    )
                                } else {
                                    let fill = if hovered {
                                        d2d_rgba(rgb, if is_dark { 0.12 } else { 0.10 })
                                    } else if is_dark {
                                        d2d_rgba((255, 255, 255), 0.03)
                                    } else {
                                        card_bg
                                    };
                                    (
                                        fill,
                                        d2d_rgba(rgb, if is_dark { 0.28 } else { 0.42 } * alpha),
                                        d2d_rgba(rgb, alpha),
                                    )
                                }
                            } else if let Some(tint) = stopwatch_tint {
                                // Stopwatch Start/Pause wears the mood colour (turquoise
                                // running, amber paused, blue ready) as a tinted glass pill.
                                let fill_alpha = match (is_dark, hovered) {
                                    (true, true) => 0.44,
                                    (true, false) => 0.32,
                                    (false, true) => 0.3,
                                    (false, false) => 0.2,
                                };
                                (
                                    d2d_rgba(tint, fill_alpha),
                                    d2d_rgba(tint, if is_dark { 0.85 } else { 1.0 }),
                                    if is_dark { primary_fg } else { text_fg },
                                )
                            } else if *primary {
                                let mut f = if hovered && is_dark {
                                    d2d_rgba((0x2b, 0x40, 0x61), 1.0)
                                } else {
                                    primary_fill
                                };
                                let mut b = primary_stroke;
                                let mut t = primary_fg;
                                if *disabled {
                                    f.a *= 0.45;
                                    b.a *= 0.45;
                                    t.a *= 0.45;
                                }
                                (f, b, t)
                            } else if hovered {
                                (hover_bg, border_col, text_fg)
                            } else {
                                let mut f = card_bg;
                                let mut b = subtle_border;
                                let mut t = text_fg;
                                if *disabled {
                                    f.a *= 0.45;
                                    b.a *= 0.45;
                                    t.a *= 0.45;
                                }
                                (f, b, t)
                            };
                            d2d.fill_rrect_bordered(
                                left,
                                yf,
                                left + bwf,
                                yf + hf,
                                pill_r,
                                fill,
                                bd,
                                border_w,
                            );
                            // A button with a glyph draws it as a small icon before the text,
                            // the pair centred together.
                            if let Some(glyph) =
                                button.glyph.and_then(|g| char::from_u32(u32::from(g)))
                            {
                                let icon_w = sf(if is_gallery_panel(spec) { 18.0 } else { 14.0 });
                                let gap_w = sf(if is_gallery_panel(spec) { 8.0 } else { 6.0 });
                                let text_w = d2d
                                    .measure_text_width(
                                        label,
                                        sf(if peer_actions {
                                            13.0
                                        } else if is_gallery_panel(spec) {
                                            14.0
                                        } else {
                                            12.0
                                        }),
                                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                        false,
                                    )
                                    .min((bwf - pad_x * 2.0 - icon_w - gap_w).max(0.0));
                                let start =
                                    left + ((bwf - icon_w - gap_w - text_w) * 0.5).max(pad_x);
                                d2d.draw_glyph(
                                    glyph,
                                    d2d_rect(start, yf, start + icon_w, yf + hf),
                                    sf(if is_gallery_panel(spec) { 18.0 } else { 13.0 }),
                                    fg,
                                );
                                d2d.draw_text(
                                    label,
                                    d2d_rect(
                                        start + icon_w + gap_w,
                                        yf,
                                        left + bwf - pad_x,
                                        yf + hf,
                                    ),
                                    sf(if peer_actions {
                                        13.0
                                    } else if is_gallery_panel(spec) {
                                        14.0
                                    } else {
                                        12.0
                                    }),
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    TextAlign::Start,
                                    fg,
                                    false,
                                );
                                continue;
                            }
                            d2d.draw_text(
                                label,
                                d2d_rect(left + pad_x, yf, left + bwf - pad_x, yf + hf),
                                sf(if peer_actions {
                                    13.0
                                } else if is_gallery_panel(spec) {
                                    14.0
                                } else {
                                    12.0
                                }),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Center,
                                fg,
                                false,
                            );
                        }
                        y += h + s(6.0);
                    }
                    FlyoutBlock::FullWidthButton { id, label, primary } => {
                        let h = s(38.0);
                        let hf = h as f32;
                        let hot = hovered_id == Some(*id) || focused_id == Some(*id);
                        let (fill, bd, fg) = if *primary {
                            if is_dark {
                                (
                                    d2d_rgba((0xa6, 0xcb, 0xff), if hot { 1.0 } else { 0.94 }),
                                    d2d_rgba((0xa6, 0xcb, 0xff), 1.0),
                                    d2d_rgba((0x11, 0x22, 0x38), 1.0),
                                )
                            } else {
                                (
                                    d2d_rgba(pal.accent, if hot { 0.92 } else { 1.0 }),
                                    d2d_rgba(pal.accent, 1.0),
                                    d2d_rgba((0xff, 0xff, 0xff), 1.0),
                                )
                            }
                        } else if is_dark {
                            (
                                d2d_rgba((0xff, 0xff, 0xff), if hot { 0.078 } else { 0.031 }),
                                d2d_rgba((0xff, 0xff, 0xff), 0.09),
                                text_fg,
                            )
                        } else {
                            (
                                d2d_rgba((0x00, 0x00, 0x00), if hot { 0.08 } else { 0.04 }),
                                d2d_rgba((0x00, 0x00, 0x00), if hot { 0.18 } else { 0.12 }),
                                text_fg,
                            )
                        };
                        d2d.fill_rrect_bordered(
                            pad_f,
                            yf,
                            pad_f + content_wf,
                            yf + hf,
                            sf(8.0),
                            fill,
                            bd,
                            1.0,
                        );
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f + sf(12.0), yf, pad_f + content_wf - sf(12.0), yf + hf),
                            sf(14.0),
                            if *primary {
                                DWRITE_FONT_WEIGHT_SEMI_BOLD
                            } else {
                                DWRITE_FONT_WEIGHT_MEDIUM
                            },
                            TextAlign::Center,
                            fg,
                            false,
                        );
                        y += h;
                    }
                    FlyoutBlock::TransportBar(buttons) => {
                        let primaries: Vec<bool> = buttons.iter().map(|b| b.2).collect();
                        // The primary button is an inverted disc (light on dark, dark on
                        // light), as music players draw play / pause.
                        let disc_fg = if is_dark {
                            d2d_rgba((0x14, 0x14, 0x16), 1.0)
                        } else {
                            d2d_rgba((0xff, 0xff, 0xff), 1.0)
                        };
                        for ((id, glyph, primary), (left, top, size)) in buttons
                            .iter()
                            .zip(transport_bar_boxes(&primaries, pad, content_w, y, dpi))
                        {
                            let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                            let (l, t, sz) = (left as f32, top as f32, size as f32);
                            let (cx, cy, r) = (l + sz * 0.5, t + sz * 0.5, sz * 0.5);
                            let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E768}');
                            if *primary {
                                d2d.fill_circle(
                                    cx,
                                    cy,
                                    if hovered { r + sf(1.5) } else { r },
                                    text_fg,
                                );
                                d2d.draw_glyph(
                                    ch,
                                    d2d_rect(l, t, l + sz, t + sz),
                                    sf(18.0),
                                    disc_fg,
                                );
                            } else {
                                if hovered {
                                    d2d.fill_circle(cx, cy, r, hover_bg);
                                }
                                d2d.draw_glyph(
                                    ch,
                                    d2d_rect(l, t, l + sz, t + sz),
                                    sf(17.0),
                                    if hovered { text_fg } else { muted_fg },
                                );
                            }
                        }
                        y += s(TRANSPORT_BAR_HEIGHT_DIPS);
                    }
                    FlyoutBlock::SeekSlider {
                        id,
                        label,
                        position_secs,
                        duration_secs,
                        ratio,
                    } => {
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f, yf, pad_f + content_wf * 0.5, yf + sf(18.0)),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        let times = format!(
                            "{} / {}",
                            format_clock(*position_secs),
                            format_clock(*duration_secs)
                        );
                        d2d.draw_text(
                            &times,
                            d2d_rect(
                                pad_f + content_wf * 0.5,
                                yf,
                                pad_f + content_wf,
                                yf + sf(18.0),
                            ),
                            sf(11.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Right,
                            muted_fg,
                            true,
                        );
                        draw_slider_track_with_policy(
                            d2d,
                            pad_f,
                            content_wf,
                            yf + sf(29.0),
                            *ratio,
                            hover_t(*id),
                            dpi,
                            track_col,
                            accent,
                            accent,
                            thumb_core,
                            thumb_halo,
                            crate::direction::SliderDirectionPolicy::AlwaysLtr,
                        );
                        y += s(44.0);
                    }
                    FlyoutBlock::TextInput {
                        id,
                        label,
                        value,
                        numeric,
                        password,
                        ..
                    } => {
                        let inline_placeholder = label.strip_prefix('\u{E721}');
                        if inline_placeholder.is_none() {
                            d2d.draw_text(
                                label,
                                d2d_rect(pad_f, yf, pad_f + content_wf, yf + sf(16.0)),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                        }
                        let box_top = yf
                            + if label.is_empty() || inline_placeholder.is_some() {
                                sf(2.0)
                            } else {
                                sf(18.0)
                            };
                        let box_h = sf(if inline_placeholder.is_some() {
                            38.0
                        } else {
                            32.0
                        });
                        let editing = editing_state.as_ref().is_some_and(|(eid, _)| eid == id);
                        let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                        d2d.fill_rrect_bordered(
                            pad_f,
                            box_top,
                            pad_f + content_wf,
                            box_top + box_h,
                            pill_r,
                            if inline_placeholder.is_some() {
                                well_bg
                            } else if editing || hovered {
                                hover_bg
                            } else {
                                card_bg
                            },
                            border_col,
                            1.0,
                        );
                        let shown = if editing {
                            let buf = editing_state
                                .as_ref()
                                .map(|(_, b)| b.as_str())
                                .unwrap_or("");
                            if *password {
                                format!(
                                    "{}|",
                                    opentaskbar_core::text::mask_secret_graphemes(buf, '\u{2022}')
                                )
                            } else {
                                format!("{buf}|")
                            }
                        } else if *password {
                            opentaskbar_core::text::mask_secret_graphemes(value, '\u{2022}')
                        } else if value.is_empty()
                            && let Some(ph) = inline_placeholder
                        {
                            ph.to_owned()
                        } else {
                            value.clone()
                        };
                        let dir = crate::direction::direction();
                        let text_start_pad = if inline_placeholder.is_some() {
                            sf(12.0)
                        } else {
                            sf(10.0)
                        };
                        let text_end_pad = if *numeric { sf(28.0) } else { sf(10.0) };
                        let (tl, tr) = crate::direction::mirror_span(
                            dir,
                            pad_f,
                            pad_f + content_wf,
                            pad_f + text_start_pad,
                            pad_f + content_wf - text_end_pad,
                        );
                        let text_rect = d2d_rect(tl, box_top, tr, box_top + box_h);
                        let input_fg = if editing { text_fg } else { muted_fg };
                        // While typing, a value wider than the box scrolls so its end
                        // (where the caret is) stays visible instead of being cut off.
                        let overflow = if editing {
                            d2d.measure_text_width(
                                &shown,
                                sf(if inline_placeholder.is_some() {
                                    14.0
                                } else {
                                    12.5
                                }),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                *numeric,
                            ) - (text_rect.right - text_rect.left)
                        } else {
                            0.0
                        };
                        if overflow > 0.0 {
                            unsafe {
                                d2d.target().PushAxisAlignedClip(
                                    &text_rect,
                                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                );
                            }
                            let (shift_l, shift_r) = if dir.is_rtl() {
                                (text_rect.left, text_rect.right + overflow + sf(1.0))
                            } else {
                                (text_rect.left - overflow - sf(1.0), text_rect.right)
                            };
                            d2d.draw_text(
                                &shown,
                                d2d_rect(shift_l, text_rect.top, shift_r, text_rect.bottom),
                                sf(if inline_placeholder.is_some() {
                                    14.0
                                } else {
                                    12.5
                                }),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                input_fg,
                                *numeric,
                            );
                            unsafe {
                                d2d.target().PopAxisAlignedClip();
                            }
                        } else {
                            d2d.draw_text(
                                &shown,
                                text_rect,
                                sf(if inline_placeholder.is_some() {
                                    14.0
                                } else {
                                    12.5
                                }),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                input_fg,
                                *numeric,
                            );
                        }
                        if *numeric {
                            let (gl, gr) = crate::direction::mirror_span(
                                dir,
                                pad_f,
                                pad_f + content_wf,
                                pad_f + content_wf - sf(26.0),
                                pad_f + content_wf - sf(6.0),
                            );
                            d2d.draw_glyph(
                                '\u{E916}',
                                d2d_rect(gl, box_top, gr, box_top + box_h),
                                sf(12.0),
                                muted_fg,
                            );
                        }
                        y += if inline_placeholder.is_some() {
                            s(50.0)
                        } else {
                            s(56.0)
                        };
                    }
                    FlyoutBlock::TextArea {
                        id, label, value, ..
                    } => {
                        let area_h = text_area_height_px(value, dpi, content_w);
                        let box_top = yf + sf(26.0);
                        let box_bottom = yf + area_h as f32;
                        let editing = editing_state.as_ref().is_some_and(|(eid, _)| eid == id);
                        let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f, yf, pad_f + content_wf, yf + sf(16.0)),
                            sf(11.0),
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            TextAlign::Start,
                            muted_fg,
                            false,
                        );
                        d2d.fill_rrect_bordered(
                            pad_f,
                            box_top,
                            pad_f + content_wf,
                            box_bottom,
                            pill_r,
                            if editing || hovered {
                                hover_bg
                            } else {
                                card_bg
                            },
                            if editing { accent } else { border_col },
                            if editing { 1.5 } else { 1.0 },
                        );
                        let shown = if editing {
                            let buffer = editing_state
                                .as_ref()
                                .map(|(_, buffer)| buffer.as_str())
                                .unwrap_or("");
                            format!("{buffer}|")
                        } else {
                            value.clone()
                        };
                        d2d.draw_text(
                            &shown,
                            d2d_rect(
                                pad_f + sf(9.0),
                                box_top + sf(5.0),
                                pad_f + content_wf - sf(9.0),
                                box_bottom - sf(5.0),
                            ),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            if editing { text_fg } else { muted_fg },
                            false,
                        );
                        y += area_h;
                    }
                    FlyoutBlock::DropZone { id, label } => {
                        let zone_h = block_h as f32;
                        let zone_top = yf;
                        let zone_bottom = zone_top + zone_h;
                        let zone_r = card_r;
                        let zone_hot = hovered_id == Some(*id) || focused_id == Some(*id);
                        let fill = if is_dark {
                            d2d_rgba((0x88, 0xbb, 0xff), if zone_hot { 0.035 } else { 0.027 })
                        } else {
                            d2d_rgba(pal.accent, if zone_hot { 0.12 } else { 0.06 })
                        };
                        let dash_col = if is_dark {
                            d2d_rgba((0x8c, 0xa4, 0xc6), 1.0)
                        } else {
                            d2d_rgba(pal.accent, 0.70)
                        };
                        d2d.fill_rrect(
                            pad_f,
                            zone_top,
                            pad_f + content_wf,
                            zone_bottom,
                            zone_r,
                            fill,
                        );
                        d2d.stroke_dashed_rrect(
                            pad_f,
                            zone_top,
                            pad_f + content_wf,
                            zone_bottom,
                            zone_r,
                            dash_col,
                            sf(1.0).max(1.0),
                        );
                        d2d.draw_glyph(
                            '\u{E896}',
                            d2d_rect(
                                pad_f + content_wf * 0.5 - sf(18.0),
                                zone_top + sf(33.0),
                                pad_f + content_wf * 0.5 + sf(18.0),
                                zone_top + sf(61.0),
                            ),
                            sf(28.0),
                            interaction_accent,
                        );
                        d2d.draw_text(
                            label,
                            d2d_rect(
                                pad_f + sf(10.0),
                                zone_top + sf(69.0),
                                pad_f + content_wf - sf(10.0),
                                zone_bottom - sf(33.0),
                            ),
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Center,
                            text_fg,
                            false,
                        );
                        y += block_h;
                    }
                    FlyoutBlock::FileReferenceRow {
                        remove_id,
                        title,
                        remove_label,
                        ..
                    } => {
                        let h = sf(38.0);
                        let right = pad_f + content_wf;
                        let left = right
                            - if remove_label.is_some() {
                                sf(64.0)
                            } else {
                                sf(30.0)
                            };
                        let hot = hovered_id == Some(*remove_id) || focused_id == Some(*remove_id);
                        d2d.draw_text(
                            title,
                            d2d_rect(pad_f, yf, left - sf(10.0), yf + h),
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        d2d.fill_rrect_bordered(
                            left,
                            yf,
                            right,
                            yf + h,
                            pill_r,
                            if hot { hover_bg } else { card_bg },
                            subtle_border,
                            1.0,
                        );
                        d2d.draw_text(
                            remove_label.as_deref().unwrap_or("×"),
                            d2d_rect(left, yf, right, yf + h),
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            TextAlign::Center,
                            text_fg,
                            false,
                        );
                        y += block_h;
                    }
                    FlyoutBlock::Chart {
                        label,
                        series,
                        accent: series_accent,
                    } => {
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f, yf, pad_f + content_wf, yf + sf(16.0)),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        let plot_top = yf + sf(18.0);
                        let plot_h = sf(42.0);
                        let plot_bot = plot_top + plot_h;
                        let plot_mid = plot_top + plot_h * 0.5;
                        d2d.draw_line(
                            pad_f,
                            plot_top,
                            pad_f + content_wf,
                            plot_top,
                            subtle_border,
                            1.0,
                        );
                        d2d.draw_line(
                            pad_f,
                            plot_mid,
                            pad_f + content_wf,
                            plot_mid,
                            subtle_border,
                            1.0,
                        );
                        d2d.draw_line(pad_f, plot_bot, pad_f + content_wf, plot_bot, sep_col, 1.0);

                        let palette_colors = [
                            *series_accent,
                            pal.widget_blue,
                            pal.warning,
                            pal.success,
                            pal.danger,
                        ];
                        for (series_idx, (_, points)) in series.iter().enumerate() {
                            if points.is_empty() {
                                continue;
                            }
                            let (low, raw_peak) = points
                                .iter()
                                .copied()
                                .fold((0.0f32, 0.0f32), |(lo, hi), point| {
                                    (lo.min(point), hi.max(point))
                                });
                            // Keep low idle percentages (e.g. 3% CPU) proportional instead of
                            // stretching a flat 3% line to the top of the chart.
                            let high = if low >= 0.0 && raw_peak <= 1.0 {
                                raw_peak.max(0.25)
                            } else {
                                raw_peak.max(low + 0.01)
                            };
                            let col =
                                d2d_rgba(palette_colors[series_idx % palette_colors.len()], 1.0);
                            let px = |i: usize| {
                                pad_f
                                    + if points.len() == 1 {
                                        content_wf
                                    } else {
                                        i as f32 * content_wf / (points.len() - 1) as f32
                                    }
                            };
                            let py = |v: f32| {
                                plot_bot
                                    - ((v - low) / (high - low)).clamp(0.0, 1.0)
                                        * (plot_h - sf(3.0))
                            };
                            if low < 0.0 {
                                d2d.draw_line(
                                    pad_f,
                                    py(0.0),
                                    pad_f + content_wf,
                                    py(0.0),
                                    sep_col,
                                    1.0,
                                );
                            }
                            if points.len() == 1 {
                                d2d.fill_circle(
                                    pad_f + content_wf * 0.5,
                                    py(points[0]),
                                    sf(2.4).max(2.0),
                                    col,
                                );
                            } else {
                                for i in 1..points.len() {
                                    d2d.draw_line(
                                        px(i - 1),
                                        py(points[i - 1]),
                                        px(i),
                                        py(points[i]),
                                        col,
                                        sf(1.6).max(1.2),
                                    );
                                }
                                let last_idx = points.len() - 1;
                                d2d.fill_circle(
                                    px(last_idx),
                                    py(points[last_idx]),
                                    sf(2.3).max(1.8),
                                    col,
                                );
                            }
                        }

                        // A single series is already named by the chart title; its legend
                        // would sit right above the next chart's title and read as part of it.
                        let legend = if series.len() > 1 {
                            series.as_slice()
                        } else {
                            &[]
                        };
                        let mut legend_x = pad_f;
                        for (i, (name, _)) in legend.iter().enumerate().take(3) {
                            let swatch = d2d_rgba(palette_colors[i % palette_colors.len()], 1.0);
                            d2d.fill_rrect(
                                legend_x,
                                plot_bot + sf(5.0),
                                legend_x + sf(8.0),
                                plot_bot + sf(11.0),
                                sf(2.0),
                                swatch,
                            );
                            legend_x += sf(12.0);
                            d2d.draw_text(
                                name,
                                d2d_rect(
                                    legend_x,
                                    plot_bot + sf(2.0),
                                    (legend_x + sf(80.0)).min(pad_f + content_wf),
                                    plot_bot + sf(16.0),
                                ),
                                sf(10.5),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                            legend_x += sf(86.0);
                            if legend_x >= pad_f + content_wf {
                                break;
                            }
                        }
                        y += chart_height_px(series.len(), dpi);
                    }
                    FlyoutBlock::HistoryChart {
                        label,
                        points,
                        accent,
                    } => {
                        let valid_pts: Vec<(usize, f32)> = points
                            .iter()
                            .enumerate()
                            .filter_map(|(i, p)| p.filter(|v| v.is_finite()).map(|v| (i, v)))
                            .collect();
                        let range = valid_pts
                            .iter()
                            .map(|(_, v)| *v)
                            .reduce(f32::min)
                            .zip(valid_pts.iter().map(|(_, v)| *v).reduce(f32::max));
                        let plot_top = yf + sf(18.0);
                        let plot_h = sf(44.0);
                        let plot_bot = plot_top + plot_h;
                        let count = points.len().max(1);
                        let x_for = |idx: usize| -> f32 {
                            if count <= 1 {
                                pad_f + content_wf * 0.5
                            } else {
                                pad_f + (idx as f32 / (count - 1) as f32) * content_wf
                            }
                        };
                        let hovered_sample: Option<(usize, f32)> = hover_pt.and_then(|(hx, hy)| {
                            let hit_y = hy >= plot_top - sf(4.0) && hy <= plot_bot + sf(4.0);
                            let hit_x = hx >= pad_f && hx <= pad_f + content_wf;
                            if !hit_x || !hit_y || valid_pts.is_empty() {
                                return None;
                            }
                            valid_pts.iter().copied().min_by(|(ia, _), (ib, _)| {
                                let da = (x_for(*ia) - hx).abs();
                                let db = (x_for(*ib) - hx).abs();
                                da.total_cmp(&db)
                            })
                        });
                        let fmt_val = |v: f32| -> String {
                            if v.abs() >= 1.0 {
                                format!("{v:.2}")
                            } else {
                                format!("{v:.4}")
                            }
                        };
                        let (right_txt, right_col, right_weight) =
                            if let Some((_, val)) = hovered_sample {
                                (fmt_val(val), text_fg, DWRITE_FONT_WEIGHT_SEMI_BOLD)
                            } else if let Some((min, max)) = range {
                                (
                                    format!("{} - {}", fmt_val(min), fmt_val(max)),
                                    muted_fg,
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                )
                            } else {
                                (String::new(), muted_fg, DWRITE_FONT_WEIGHT_NORMAL)
                            };
                        let label_right = if !right_txt.is_empty() {
                            let range_w =
                                d2d.measure_text_width(&right_txt, sf(10.5), right_weight, true);
                            let range_l = (pad_f + content_wf - range_w - sf(2.0))
                                .max(pad_f + content_wf * 0.42);
                            d2d.draw_text(
                                &right_txt,
                                d2d_rect(range_l, yf, pad_f + content_wf, yf + sf(16.0)),
                                sf(10.5),
                                right_weight,
                                TextAlign::Right,
                                right_col,
                                true,
                            );
                            (range_l - sf(8.0)).max(pad_f + sf(24.0))
                        } else {
                            pad_f + content_wf
                        };
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f, yf, label_right, yf + sf(16.0)),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        // Subtle baseline and mid-level hairline for orientation.
                        let mid_y = plot_top + plot_h * 0.5;
                        d2d.draw_line(
                            pad_f,
                            mid_y,
                            pad_f + content_wf,
                            mid_y,
                            d2d_rgba(if is_dark { (255, 255, 255) } else { (0, 0, 0) }, 0.06),
                            1.0,
                        );
                        d2d.draw_line(pad_f, plot_bot, pad_f + content_wf, plot_bot, sep_col, 1.0);
                        if let Some((min, max)) = range {
                            let y_for = |value: f32| -> f32 {
                                let normalized = if max - min <= f32::EPSILON {
                                    0.5
                                } else {
                                    ((value - min) / (max - min)).clamp(0.0, 1.0)
                                };
                                plot_bot - sf(4.0) - normalized * (plot_h - sf(8.0))
                            };
                            let line_col = d2d_rgba(*accent, 0.96);
                            let stroke_w = sf(1.8).max(1.4);
                            if valid_pts.len() == 1 {
                                let (idx, val) = valid_pts[0];
                                d2d.fill_circle(x_for(idx), y_for(val), sf(2.6).max(2.0), line_col);
                            } else {
                                // Subtle translucent area fill under the line curve (gallery style).
                                let area_pts: Vec<(f32, f32)> = valid_pts
                                    .iter()
                                    .map(|&(idx, val)| (x_for(idx), y_for(val)))
                                    .collect();
                                unsafe {
                                    let _ = fill_area_under_curve(
                                        d2d,
                                        &area_pts,
                                        plot_top,
                                        plot_bot,
                                        *accent,
                                        if is_dark { 0.22 } else { 0.16 },
                                    );
                                }
                                for pair in valid_pts.windows(2) {
                                    let (i0, v0) = pair[0];
                                    let (i1, v1) = pair[1];
                                    d2d.draw_line(
                                        x_for(i0),
                                        y_for(v0),
                                        x_for(i1),
                                        y_for(v1),
                                        line_col,
                                        stroke_w,
                                    );
                                }
                                if hovered_sample.is_none()
                                    && let Some(&(last_idx, last_val)) = valid_pts.last()
                                {
                                    d2d.fill_circle(
                                        x_for(last_idx),
                                        y_for(last_val),
                                        sf(2.6).max(2.2),
                                        line_col,
                                    );
                                }
                            }
                            if let Some((h_idx, h_val)) = hovered_sample {
                                let hx = x_for(h_idx);
                                let hy = y_for(h_val);
                                d2d.draw_line(
                                    hx,
                                    plot_top,
                                    hx,
                                    plot_bot,
                                    d2d_rgba(
                                        if is_dark { (255, 255, 255) } else { (0, 0, 0) },
                                        0.22,
                                    ),
                                    1.0,
                                );
                                d2d.fill_circle(hx, hy, sf(4.5).max(3.6), surface_c);
                                d2d.fill_circle(hx, hy, sf(3.0).max(2.4), line_col);
                            }
                        } else {
                            // Smart empty chart well when no samples have arrived yet.
                            d2d.fill_rrect_bordered(
                                pad_f,
                                plot_top,
                                pad_f + content_wf,
                                plot_bot,
                                sf(8.0),
                                card_bg,
                                subtle_border,
                                1.0,
                            );
                        }
                        y += s(80.0);
                    }
                    FlyoutBlock::CandlestickChart { label, candles } => {
                        let range = if candles.is_empty() {
                            None
                        } else {
                            let min = candles
                                .iter()
                                .map(|(_, _, low, _)| *low)
                                .fold(f32::INFINITY, f32::min);
                            let max = candles
                                .iter()
                                .map(|(_, high, _, _)| *high)
                                .fold(f32::NEG_INFINITY, f32::max);
                            (min.is_finite() && max.is_finite()).then_some((min, max))
                        };
                        let label_right = if let Some((min, max)) = range {
                            let range_txt = format!("{min:.2} - {max:.2}");
                            let range_w = d2d.measure_text_width(
                                &range_txt,
                                sf(10.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                true,
                            );
                            let range_l = (pad_f + content_wf - range_w - sf(2.0))
                                .max(pad_f + content_wf * 0.42);
                            d2d.draw_text(
                                &range_txt,
                                d2d_rect(range_l, yf, pad_f + content_wf, yf + sf(16.0)),
                                sf(10.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Right,
                                muted_fg,
                                true,
                            );
                            (range_l - sf(8.0)).max(pad_f + sf(24.0))
                        } else {
                            pad_f + content_wf
                        };
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f, yf, label_right, yf + sf(16.0)),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        let plot_top = yf + sf(18.0);
                        let plot_h = sf(42.0);
                        let plot_bot = plot_top + plot_h;
                        d2d.draw_line(pad_f, plot_bot, pad_f + content_wf, plot_bot, sep_col, 1.0);
                        if let Some((min, max)) = range {
                            {
                                let span = (max - min).max(f32::EPSILON);
                                let y_at = |value: f32| {
                                    plot_bot - ((value - min) / span).clamp(0.0, 1.0) * plot_h
                                };
                                let slot = content_wf / candles.len() as f32;
                                let body_w = (slot * 0.58).clamp(sf(2.0), sf(8.0));
                                for (index, (open, high, low, close)) in candles.iter().enumerate()
                                {
                                    let rising = close >= open;
                                    let color = if rising { pal.success } else { pal.danger };
                                    let brush = d2d_rgba(color, 1.0);
                                    let center = pad_f + (index as f32 + 0.5) * slot;
                                    d2d.draw_line(
                                        center,
                                        y_at(*high),
                                        center,
                                        y_at(*low),
                                        brush,
                                        sf(1.0),
                                    );
                                    let body_top = y_at((*open).max(*close));
                                    let body_bottom = y_at((*open).min(*close));
                                    let body_bottom = body_bottom.max(body_top + sf(1.5));
                                    d2d.fill_rrect(
                                        center - body_w * 0.5,
                                        body_top,
                                        center + body_w * 0.5,
                                        body_bottom,
                                        body_w * 0.22,
                                        brush,
                                    );
                                }
                            }
                        }
                        y += s(80.0);
                    }
                    FlyoutBlock::Image {
                        glyph,
                        path,
                        pixels,
                        size_dips,
                        centered,
                    } => {
                        let sz = s(image_size_dips(*size_dips));
                        let szf = sz as f32;
                        let left = if *centered {
                            (pad + (content_w - sz).max(0) / 2) as f32
                        } else {
                            pad_f
                        };
                        let dst = d2d_rect(left, yf, left + szf, yf + szf);
                        d2d.fill_rrect_bordered(
                            left,
                            yf,
                            left + szf,
                            yf + szf,
                            card_r,
                            card_bg,
                            subtle_border,
                            1.0,
                        );
                        if let Some(decoded) = pixels.as_deref() {
                            let (w, h, bgra) = decoded;
                            // SMTC artwork is decoded premultiplied; do not premultiply
                            // twice. Letterbox non-square thumbnails instead of stretching.
                            let dst = if *w > 0 && *h > 0 {
                                let (wf, hf) = (*w as f32, *h as f32);
                                let scale = (szf / wf).min(szf / hf);
                                let (dw, dh) = (wf * scale, hf * scale);
                                let cx = left + (szf - dw) * 0.5;
                                let cy = yf + (szf - dh) * 0.5;
                                d2d_rect(cx, cy, cx + dw, cy + dh)
                            } else {
                                dst
                            };
                            d2d.draw_premultiplied_bgra_bitmap(*w, *h, bgra, dst);
                        } else if let Some(path) = path.as_deref().filter(|p| !p.is_empty()) {
                            d2d.draw_cover_image(path, dst);
                        } else {
                            let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E9AA}');
                            d2d.draw_glyph(ch, dst, szf * 0.56, text_fg);
                        }
                        y += sz + s(8.0);
                    }
                    FlyoutBlock::ClipboardPreview(icon) => {
                        let h = block_h as f32;
                        let w = (h * icon.width as f32 / icon.height.max(1) as f32).min(content_wf);
                        let left = pad_f + (content_wf - w) * 0.5;
                        icon_bitmaps.draw_revision_icon(
                            d2d,
                            icon.width,
                            icon.height,
                            &icon.bgra,
                            d2d_rect(left, yf, left + w, yf + h),
                        );
                        y += block_h;
                    }
                    FlyoutBlock::ImageStrip(items) => {
                        if !items.is_empty() {
                            let strip_h = image_strip_height_px(items.len(), dpi);
                            let tile_hf = sf(IMAGE_STRIP_TILE_H_DIPS);
                            unsafe {
                                d2d.target().PushAxisAlignedClip(
                                    &d2d_rect(pad_f, yf, pad_f + content_wf, yf + strip_h as f32),
                                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                );
                            }
                            for (index, item) in items.iter().enumerate() {
                                let (raw_tile, _) = image_strip_tile_rects(index, pad, y, dpi);
                                let tile_left = raw_tile.left - strip_scroll_x;
                                let tile_right = raw_tile.right - strip_scroll_x;
                                if tile_right <= pad || tile_left >= pad + content_w {
                                    continue;
                                }
                                let tl = tile_left as f32;
                                let tr = tile_right as f32;
                                let tb = yf + tile_hf;
                                let tile_hot =
                                    hovered_id == Some(item.id) || focused_id == Some(item.id);
                                d2d.fill_rrect_bordered(
                                    tl,
                                    yf,
                                    tr,
                                    tb,
                                    card_r,
                                    if tile_hot { hover_bg } else { card_bg },
                                    if tile_hot { accent } else { subtle_border },
                                    1.0,
                                );
                                let inset = sf(1.0);
                                let inner_l = tl + inset;
                                let inner_t = yf + inset;
                                let inner_w = (tr - tl - inset * 2.0).max(1.0);
                                let inner_h = (tb - yf - inset * 2.0).max(1.0);
                                if let Some(thumb) = &item.thumbnail
                                    && thumb.width > 0
                                    && thumb.height > 0
                                {
                                    let (wf_t, hf_t) = (thumb.width as f32, thumb.height as f32);
                                    let scale = (inner_w / wf_t).max(inner_h / hf_t);
                                    let (dw, dh) = (wf_t * scale, hf_t * scale);
                                    let cx = inner_l + (inner_w - dw) * 0.5;
                                    let cy = inner_t + (inner_h - dh) * 0.5;
                                    let clip_rect = d2d_rect(
                                        inner_l,
                                        inner_t,
                                        inner_l + inner_w,
                                        inner_t + inner_h,
                                    );
                                    unsafe {
                                        d2d.target().PushAxisAlignedClip(
                                            &clip_rect,
                                            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                        );
                                    }
                                    icon_bitmaps.draw_revision_icon(
                                        d2d,
                                        thumb.width,
                                        thumb.height,
                                        &thumb.bgra,
                                        d2d_rect(cx, cy, cx + dw, cy + dh),
                                    );
                                    unsafe {
                                        d2d.target().PopAxisAlignedClip();
                                    }
                                } else {
                                    d2d.draw_glyph(
                                        '\u{E91B}',
                                        d2d_rect(
                                            inner_l,
                                            inner_t,
                                            inner_l + inner_w,
                                            inner_t + inner_h,
                                        ),
                                        sf(24.0),
                                        muted_fg,
                                    );
                                }
                            }
                            if max_strip_sx > 0 && strip_content_w_px > 0 {
                                let track_w = content_wf;
                                let thumb_w = (track_w * track_w / strip_content_w_px as f32)
                                    .clamp(sf(24.0).min(track_w), track_w);
                                let ratio = strip_scroll_x as f32 / max_strip_sx as f32;
                                let thumb_l = pad_f + (track_w - thumb_w) * ratio;
                                let sb_h = sf(3.0).max(2.0);
                                let sb_top = yf + tile_hf + sf(3.0);
                                d2d.fill_rrect(
                                    thumb_l,
                                    sb_top,
                                    thumb_l + thumb_w,
                                    sb_top + sb_h,
                                    sb_h * 0.5,
                                    scroll_col,
                                );
                            }
                            unsafe {
                                d2d.target().PopAxisAlignedClip();
                            }
                            y += strip_h;
                        }
                    }
                    FlyoutBlock::IconBar { buttons, columns } => {
                        if !buttons.is_empty() {
                            let cols = i32::from((*columns).clamp(1, 4));
                            let gap = s(6.0);
                            let bw = icon_bar_item_width(content_w, *columns, gap);
                            let bwf = bw as f32;
                            let bh = s(56.0);
                            let bhf = bh as f32;
                            for (i, (id, label, glyph, active)) in buttons.iter().enumerate() {
                                let col = (i as i32) % cols;
                                let row = (i as i32) / cols;
                                let left = (pad + col * (bw + gap)) as f32;
                                let top = (y + row * (bh + gap)) as f32;
                                let hot = hovered_id == Some(*id) || focused_id == Some(*id);
                                let (fill, bd, icon_fg) = if *active {
                                    (sel_fill, sel_stroke, sel_fg)
                                } else if hot {
                                    (hover_bg, border_col, text_fg)
                                } else {
                                    (card_bg, subtle_border, muted_fg)
                                };
                                d2d.fill_rrect_bordered(
                                    left,
                                    top,
                                    left + bwf,
                                    top + bhf,
                                    pill_r,
                                    fill,
                                    bd,
                                    1.0,
                                );
                                let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E713}');
                                d2d.draw_glyph(
                                    ch,
                                    d2d_rect(left, top + sf(5.0), left + bwf, top + sf(33.0)),
                                    sf(16.0),
                                    icon_fg,
                                );
                                d2d.draw_text(
                                    label,
                                    d2d_rect(
                                        left + sf(4.0),
                                        top + sf(33.0),
                                        left + bwf - sf(4.0),
                                        top + bhf - sf(4.0),
                                    ),
                                    sf(11.0),
                                    DWRITE_FONT_WEIGHT_MEDIUM,
                                    TextAlign::Center,
                                    if hot || *active { text_fg } else { muted_fg },
                                    false,
                                );
                            }
                            let rows = buttons.len().div_ceil(cols as usize) as i32;
                            y += rows * bh + (rows - 1).max(0) * gap + s(6.0);
                        }
                    }
                    FlyoutBlock::EditableTitle {
                        edit_id,
                        title,
                        glyph_color,
                        ..
                    } => {
                        let h = sf(36.0);
                        let button = sf(32.0);
                        let right = pad_f + content_wf;
                        let button_left = right - button;
                        d2d.draw_text(
                            title,
                            d2d_rect(pad_f, yf, button_left - sf(8.0), yf + h),
                            sf(14.5),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        let hot = hovered_id == Some(*edit_id) || focused_id == Some(*edit_id);
                        d2d.fill_rrect_bordered(
                            button_left,
                            yf + sf(1.0),
                            right,
                            yf + sf(33.0),
                            sf(8.0),
                            if hot {
                                hover_bg
                            } else {
                                d2d_rgba((0, 0, 0), 0.0)
                            },
                            if hot {
                                border_col
                            } else {
                                d2d_rgba((0, 0, 0), 0.0)
                            },
                            1.0,
                        );
                        if let Some(ch) = char::from_u32(0xE70F) {
                            d2d.draw_glyph(
                                ch,
                                d2d_rect(button_left, yf + sf(1.0), right, yf + sf(33.0)),
                                sf(15.0),
                                d2d_rgba(*glyph_color, 1.0),
                            );
                        }
                        y += block_h;
                    }
                    FlyoutBlock::PanelHeader {
                        glyph,
                        glyph_color,
                        title,
                        subtitle,
                        action_id,
                        action_glyph,
                        action_active,
                    } => {
                        let h = block_h;
                        let row_h = sf(if action_id.is_some() {
                            34.0
                        } else if subtitle.is_some() {
                            42.0
                        } else {
                            23.0
                        });
                        let icon_rgb = system_ink.unwrap_or(*glyph_color);
                        let icon_sz = sf(20.0);
                        if let Some(ch) = char::from_u32(u32::from(*glyph)) {
                            d2d.draw_glyph(
                                ch,
                                d2d_rect(pad_f, yf, pad_f + icon_sz, yf + row_h),
                                sf(20.0),
                                d2d_rgba(icon_rgb, 1.0),
                            );
                        }
                        let right_reserve = if action_id.is_some() { sf(40.0) } else { 0.0 };
                        let text_l = pad_f + icon_sz + sf(10.0);
                        let text_r = (pad_f + content_wf - right_reserve).max(text_l + sf(24.0));
                        if let Some(sub) = subtitle {
                            d2d.draw_text(
                                title,
                                d2d_rect(text_l, yf, text_r, yf + sf(22.0)),
                                sf(15.82),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            d2d.draw_text(
                                sub,
                                d2d_rect(text_l, yf + sf(22.0), text_r, yf + row_h),
                                sf(11.5),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                        } else {
                            d2d.draw_text(
                                title,
                                d2d_rect(text_l, yf, text_r, yf + row_h),
                                sf(15.82),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                        }
                        if let (Some(aid), Some(ag)) = (action_id, action_glyph) {
                            let btn_sz = sf(34.0);
                            let bl = pad_f + content_wf - btn_sz;
                            let bt = yf + (row_h - btn_sz) * 0.5;
                            let hov = hovered_id == Some(*aid) || focused_id == Some(*aid);
                            let fill = if hov {
                                hover_bg
                            } else if *action_active {
                                d2d_rgba(if is_dark { (255, 255, 255) } else { (0, 0, 0) }, 0.06)
                            } else {
                                d2d_rgba((0, 0, 0), 0.0)
                            };
                            d2d.fill_rrect_bordered(
                                bl,
                                bt,
                                bl + btn_sz,
                                bt + btn_sz,
                                sf(8.0),
                                fill,
                                subtle_border,
                                1.0,
                            );
                            if let Some(ch) = char::from_u32(u32::from(*ag)) {
                                d2d.draw_glyph(
                                    ch,
                                    d2d_rect(bl, bt, bl + btn_sz, bt + btn_sz),
                                    sf(15.0),
                                    if hov || *action_active {
                                        text_fg
                                    } else {
                                        muted_fg
                                    },
                                );
                            }
                        }
                        y += h;
                    }
                    FlyoutBlock::MetricTabs(tabs) => {
                        if !tabs.is_empty() {
                            let cols = (tabs.len() as i32).clamp(1, 4);
                            let gap = s(6.0);
                            let card_h = s(66.0);
                            let card_hf = card_h as f32;
                            let col_w = ((content_w - gap * (cols - 1)) / cols).max(s(24.0));
                            let col_wf = col_w as f32;
                            for (i, tab) in tabs.iter().enumerate() {
                                let left = (pad + (i as i32) * (col_w + gap)) as f32;
                                let hov = hovered_id == Some(tab.id) || focused_id == Some(tab.id);
                                let accent_rgb = system_ink.unwrap_or(tab.accent);
                                if tab.selected || hov {
                                    let fill = if tab.selected {
                                        if is_dark {
                                            d2d_rgba((255, 255, 255), 0.031)
                                        } else {
                                            card_bg
                                        }
                                    } else {
                                        hover_bg
                                    };
                                    d2d.fill_rrect_bordered(
                                        left,
                                        yf,
                                        left + col_wf,
                                        yf + card_hf,
                                        sf(8.0),
                                        fill,
                                        subtle_border,
                                        1.0,
                                    );
                                }
                                if tab.selected {
                                    let bar_h = sf(2.0).max(2.0);
                                    d2d.fill_rrect(
                                        left + sf(2.0),
                                        yf + card_hf - bar_h,
                                        left + col_wf - sf(2.0),
                                        yf + card_hf,
                                        sf(1.0),
                                        interaction_accent,
                                    );
                                }
                                d2d.draw_text(
                                    &tab.label,
                                    d2d_rect(
                                        left + sf(10.0),
                                        yf + sf(9.0),
                                        left + col_wf - sf(8.0),
                                        yf + sf(27.0),
                                    ),
                                    sf(12.6),
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    TextAlign::Start,
                                    muted_fg,
                                    false,
                                );
                                d2d.draw_text(
                                    &tab.value,
                                    d2d_rect(
                                        left + sf(10.0),
                                        yf + sf(27.0),
                                        left + col_wf - sf(8.0),
                                        yf + card_hf - sf(6.0),
                                    ),
                                    sf(20.3),
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    TextAlign::Start,
                                    d2d_rgba(accent_rgb, 1.0),
                                    true,
                                );
                            }
                        }
                        y += block_h;
                    }
                    FlyoutBlock::InteractiveAreaPlot {
                        samples,
                        sample_step_secs,
                        accent: plot_accent,
                        axis_left,
                        axis_mid,
                        axis_right,
                        latest_label,
                        ago_fmt,
                        avg_label,
                        avg_value,
                        peak_label,
                        peak_value,
                        detail,
                        paused,
                    } => {
                        let accent_rgb = system_ink.unwrap_or(*plot_accent);
                        let plot_top = yf;
                        let plot_h = sf(104.0);
                        let plot_bot = plot_top + plot_h;
                        let grid_col = d2d_rgba(
                            if is_dark { (255, 255, 255) } else { (0, 0, 0) },
                            if is_dark { 0.08 } else { 0.09 },
                        );
                        for step in 1..=4 {
                            let gy = plot_top + plot_h * (step as f32 / 4.0);
                            d2d.draw_line(pad_f, gy, pad_f + content_wf, gy, grid_col, 1.0);
                        }
                        let curve_top = plot_top;
                        draw_area_curve(
                            d2d,
                            samples,
                            (pad_f, curve_top, pad_f + content_wf, plot_bot),
                            accent_rgb,
                            0.32,
                            0.02,
                            sf(2.0).max(1.5),
                        );
                        let count = samples.len();
                        let x_for = |idx: usize| -> f32 {
                            if count <= 1 {
                                pad_f + content_wf
                            } else {
                                pad_f + idx as f32 / (count - 1) as f32 * content_wf
                            }
                        };
                        let y_for = |val: f32| -> f32 {
                            plot_bot - val.clamp(0.0, 1.0) * (plot_bot - curve_top)
                        };
                        let hovered_idx = hover_pt.and_then(|(hx, hy)| {
                            let in_plot = count > 0
                                && hx >= pad_f
                                && hx <= pad_f + content_wf
                                && hy >= plot_top - sf(4.0)
                                && hy <= plot_bot + sf(4.0);
                            if !in_plot {
                                return None;
                            }
                            let frac = ((hx - pad_f) / content_wf.max(1.0)).clamp(0.0, 1.0);
                            Some(((frac * (count - 1) as f32).round() as usize).min(count - 1))
                        });
                        if let Some(idx) = hovered_idx {
                            let px = x_for(idx);
                            let py = y_for(samples[idx]);
                            draw_dashed_vline(d2d, px, plot_top, plot_bot, accent_rgb, 0.65);
                            d2d.fill_circle(px, py, sf(3.2).max(2.5), d2d_rgba(accent_rgb, 1.0));
                            let pct = (samples[idx].clamp(0.0, 1.0) * 100.0).round() as u32;
                            let pct_text = crate::chip_spec::format_percent(pct);
                            let tip = if idx + 1 == count {
                                format!("{latest_label} · {pct_text}")
                            } else {
                                let secs = (count - 1 - idx) as u32 * (*sample_step_secs).max(1);
                                let age = ago_fmt.replace("{0}", &secs.to_string());
                                format!("{age} · {pct_text}")
                            };
                            let _ = draw_tooltip_pill(
                                d2d,
                                &tip,
                                px,
                                plot_top + sf(2.0),
                                pad_f,
                                pad_f + content_wf,
                                is_dark,
                                dpi,
                                subtle_border,
                            );
                        } else if count > 0 {
                            let last = count - 1;
                            d2d.fill_circle(
                                x_for(last),
                                y_for(samples[last]),
                                sf(3.2).max(2.5),
                                d2d_rgba(accent_rgb, 1.0),
                            );
                        }
                        let axis_t = plot_bot + sf(8.0);
                        let axis_b = axis_t + sf(17.0);
                        d2d.draw_text(
                            axis_left,
                            d2d_rect(pad_f, axis_t, pad_f + content_wf * 0.4, axis_b),
                            sf(11.76),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            muted_fg,
                            true,
                        );
                        d2d.draw_text(
                            axis_mid,
                            d2d_rect(
                                pad_f + content_wf * 0.3,
                                axis_t,
                                pad_f + content_wf * 0.7,
                                axis_b,
                            ),
                            sf(11.76),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Center,
                            muted_fg,
                            true,
                        );
                        d2d.draw_text(
                            if *paused || hovered_idx.is_some() {
                                latest_label
                            } else {
                                axis_right
                            },
                            d2d_rect(pad_f + content_wf * 0.6, axis_t, pad_f + content_wf, axis_b),
                            sf(11.76),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Right,
                            muted_fg,
                            false,
                        );
                        let info_t = axis_b + sf(8.0);
                        let info_b = info_t + sf(20.0);
                        let accent_col = d2d_rgba(accent_rgb, 1.0);
                        let mut cx = pad_f;
                        let avg_lbl_w = d2d.measure_text_width(
                            avg_label,
                            sf(12.88),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            false,
                        );
                        d2d.draw_text(
                            avg_label,
                            d2d_rect(cx, info_t, cx + avg_lbl_w + sf(4.0), info_b),
                            sf(12.88),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        cx += avg_lbl_w + sf(5.0);
                        let avg_val_w = d2d.measure_text_width(
                            avg_value,
                            sf(12.88),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            true,
                        );
                        d2d.draw_text(
                            avg_value,
                            d2d_rect(cx, info_t, cx + avg_val_w + sf(4.0), info_b),
                            sf(12.88),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            accent_col,
                            true,
                        );
                        let detail_w = if detail.is_empty() {
                            0.0
                        } else {
                            d2d.measure_text_width(
                                detail,
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                true,
                            ) + sf(6.0)
                        };
                        let peak_lbl_w = d2d.measure_text_width(
                            peak_label,
                            sf(12.88),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            false,
                        );
                        let peak_val_w = d2d.measure_text_width(
                            peak_value,
                            sf(12.88),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            true,
                        );
                        let peak_total_w = peak_lbl_w + sf(5.0) + peak_val_w;
                        let avail_mid_l = cx + avg_val_w + sf(12.88);
                        let avail_mid_r = pad_f + content_wf - detail_w;
                        let peak_x =
                            ((avail_mid_l + avail_mid_r - peak_total_w) * 0.5).max(avail_mid_l);
                        if peak_x + peak_total_w <= avail_mid_r + sf(4.0) {
                            d2d.draw_text(
                                peak_label,
                                d2d_rect(peak_x, info_t, peak_x + peak_lbl_w + sf(4.0), info_b),
                                sf(12.88),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            d2d.draw_text(
                                peak_value,
                                d2d_rect(
                                    peak_x + peak_lbl_w + sf(5.0),
                                    info_t,
                                    avail_mid_r,
                                    info_b,
                                ),
                                sf(12.88),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                accent_col,
                                true,
                            );
                        }
                        if !detail.is_empty() {
                            d2d.draw_text(
                                detail,
                                d2d_rect(
                                    pad_f + content_wf - detail_w,
                                    info_t,
                                    pad_f + content_wf,
                                    info_b,
                                ),
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Right,
                                muted_fg,
                                true,
                            );
                        }
                        y += block_h;
                    }
                    FlyoutBlock::TrafficSplit { left, right } => {
                        let gap = sf(18.0);
                        let col_w = ((content_wf - gap) * 0.5).max(sf(60.0));
                        for (idx, col) in [left, right].iter().enumerate() {
                            let cx = pad_f + (idx as f32) * (col_w + gap);
                            let accent_rgb = system_ink.unwrap_or(col.accent);
                            d2d.draw_text(
                                &col.label,
                                d2d_rect(cx, yf, cx + col_w, yf + sf(18.0)),
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                            d2d.draw_text(
                                &col.speed,
                                d2d_rect(cx, yf + sf(24.0), cx + col_w, yf + sf(49.0)),
                                sf(17.08),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                d2d_rgba(accent_rgb, 1.0),
                                true,
                            );
                            let peak = col
                                .samples
                                .iter()
                                .copied()
                                .filter(|v| v.is_finite() && *v >= 0.0)
                                .fold(0.0_f32, f32::max);
                            let scale = if peak > 0.0 { peak } else { 1.0 };
                            let norm: Vec<f32> = if col.samples.is_empty() {
                                vec![0.05, 0.05]
                            } else {
                                col.samples
                                    .iter()
                                    .map(|v| {
                                        if peak > 0.0 && v.is_finite() {
                                            (0.06 + (*v / scale).clamp(0.0, 1.0) * 0.86)
                                                .clamp(0.0, 1.0)
                                        } else {
                                            0.06
                                        }
                                    })
                                    .collect()
                            };
                            let plot_t = yf + sf(55.0);
                            let plot_b = yf + sf(105.0);
                            let dot_pad = col_w * 3.0 / 340.0;
                            draw_area_curve(
                                d2d,
                                &norm,
                                (cx + dot_pad, plot_t + sf(2.0), cx + col_w - dot_pad, plot_b),
                                accent_rgb,
                                0.22,
                                0.0,
                                sf(1.1).max(1.0),
                            );
                            if let Some(&last_v) = norm.last() {
                                let dot_y =
                                    plot_b - last_v.clamp(0.0, 1.0) * (plot_b - (plot_t + sf(2.0)));
                                d2d.fill_circle(
                                    cx + col_w - dot_pad,
                                    dot_y,
                                    sf(1.6).max(1.0),
                                    d2d_rgba(accent_rgb, 1.0),
                                );
                            }
                            d2d.draw_text(
                                &col.total,
                                d2d_rect(cx, yf + sf(111.0), cx + col_w, yf + sf(129.0)),
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                true,
                            );
                        }
                        y += block_h;
                    }
                    FlyoutBlock::DriveCapacity {
                        id: _,
                        letter,
                        media_type,
                        free_text,
                        used_ratio,
                        reclaimable_ratio,
                        used_tone,
                        reclaimable_tone,
                        used_total_text,
                        reclaimable_text,
                    } => {
                        let used_rgb = system_ink.unwrap_or(*used_tone);
                        let reclaim_rgb = system_ink.unwrap_or(*reclaimable_tone);
                        let media_h = if media_type.is_some() { sf(18.0) } else { 0.0 };
                        let row1_b = yf + sf(26.0);
                        let glyph_w = sf(18.0);
                        d2d.draw_glyph(
                            '\u{EDA2}',
                            d2d_rect(pad_f, yf, pad_f + glyph_w, row1_b),
                            sf(18.0),
                            text_fg,
                        );
                        let letter_l = pad_f + glyph_w + sf(10.0);
                        let letter_w = d2d.measure_text_width(
                            letter,
                            sf(18.2),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            false,
                        );
                        d2d.draw_text(
                            letter,
                            d2d_rect(letter_l, yf, letter_l + letter_w + sf(4.0), row1_b),
                            sf(18.2),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        let free_w = d2d.measure_text_width(
                            free_text,
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            true,
                        ) + sf(6.0);
                        let free_l = (pad_f + content_wf - free_w).max(letter_l + letter_w);
                        if let Some(media) = media_type {
                            d2d.draw_text(
                                media,
                                d2d_rect(pad_f, row1_b, free_l, row1_b + media_h),
                                sf(12.32),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                false,
                            );
                        }
                        d2d.draw_text(
                            free_text,
                            d2d_rect(free_l, yf, pad_f + content_wf, row1_b + media_h),
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Right,
                            text_fg,
                            true,
                        );
                        let bar_track = if is_dark {
                            d2d_rgba((255, 255, 255), 0.09)
                        } else {
                            track_col
                        };
                        draw_segmented_bar(
                            d2d,
                            (
                                pad_f,
                                row1_b + media_h + sf(7.0),
                                pad_f + content_wf,
                                row1_b + media_h + sf(17.0),
                            ),
                            sf(5.0),
                            *used_ratio,
                            *reclaimable_ratio,
                            used_rgb,
                            reclaim_rgb,
                            bar_track,
                        );
                        let row3_t = row1_b + media_h + sf(24.0);
                        let row3_b = row1_b + media_h + sf(42.0);
                        let rec_w = reclaimable_text.as_deref().map_or(0.0, |txt| {
                            d2d.measure_text_width(txt, sf(12.32), DWRITE_FONT_WEIGHT_NORMAL, true)
                                + sf(8.0)
                        });
                        d2d.draw_text(
                            used_total_text,
                            d2d_rect(
                                pad_f,
                                row3_t,
                                (pad_f + content_wf - rec_w).max(pad_f + sf(40.0)),
                                row3_b,
                            ),
                            sf(12.32),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            muted_fg,
                            true,
                        );
                        if let Some(rec) = reclaimable_text {
                            d2d.draw_text(
                                rec,
                                d2d_rect(
                                    pad_f + content_wf - rec_w,
                                    row3_t,
                                    pad_f + content_wf,
                                    row3_b,
                                ),
                                sf(12.32),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Right,
                                d2d_rgba(reclaim_rgb, 1.0),
                                true,
                            );
                        }
                        y += block_h;
                    }
                    FlyoutBlock::CleanupCheckbox {
                        id,
                        label,
                        size_text,
                        checked,
                        accent: check_accent,
                    } => {
                        let row_h = sf(38.0);
                        let hov = hovered_id == Some(*id) || focused_id == Some(*id);
                        let accent_rgb = system_ink.unwrap_or(*check_accent);
                        if hov {
                            d2d.fill_rrect(
                                pad_f - sf(4.0),
                                yf,
                                pad_f + content_wf + sf(4.0),
                                yf + row_h,
                                sf(6.0),
                                hover_bg,
                            );
                        }
                        let box_sz = sf(17.0);
                        let bx = pad_f + sf(1.0);
                        let by = yf + (row_h - box_sz) * 0.5;
                        if *checked {
                            d2d.fill_rrect(
                                bx,
                                by,
                                bx + box_sz,
                                by + box_sz,
                                sf(4.0),
                                d2d_rgba(accent_rgb, 1.0),
                            );
                            d2d.draw_glyph(
                                '\u{E73E}',
                                d2d_rect(bx, by, bx + box_sz, by + box_sz),
                                sf(11.0),
                                d2d_rgba((0x12, 0x1a, 0x18), 1.0),
                            );
                        } else {
                            d2d.fill_rrect_bordered(
                                bx,
                                by,
                                bx + box_sz,
                                by + box_sz,
                                sf(4.0),
                                d2d_rgba((0, 0, 0), if is_dark { 0.25 } else { 0.04 }),
                                subtle_border,
                                1.2,
                            );
                        }
                        let size_w = d2d.measure_text_width(
                            size_text,
                            sf(12.6),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            true,
                        ) + sf(8.0);
                        let text_l = bx + box_sz + sf(10.0);
                        let text_r = (pad_f + content_wf - size_w).max(text_l + sf(24.0));
                        d2d.draw_text(
                            label,
                            d2d_rect(text_l, yf, text_r, yf + row_h),
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        d2d.draw_text(
                            size_text,
                            d2d_rect(text_r, yf, pad_f + content_wf, yf + row_h),
                            sf(12.6),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Right,
                            muted_fg,
                            true,
                        );
                        y += block_h;
                    }
                    FlyoutBlock::DriveSelectorRow {
                        label,
                        selector_id,
                        drive_label,
                        multiple,
                    } => {
                        let row_h = sf(34.0);
                        let pill_w = sf(64.0).min(content_wf * 0.45);
                        let pill_h = sf(34.0);
                        let pill_l = pad_f + content_wf - pill_w;
                        let pill_t = yf + sf(2.0);
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f, yf, pill_l - sf(8.0), yf + row_h),
                            sf(13.5),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        let hov = *multiple
                            && (hovered_id == Some(*selector_id)
                                || focused_id == Some(*selector_id));
                        let well_fill = if hov {
                            hover_bg
                        } else if is_dark {
                            d2d_rgba((0x19, 0x1c, 0x21), 1.0)
                        } else {
                            card_bg
                        };
                        d2d.fill_rrect_bordered(
                            pill_l,
                            pill_t,
                            pill_l + pill_w,
                            pill_t + pill_h,
                            sf(8.0),
                            well_fill,
                            subtle_border,
                            1.0,
                        );
                        if *multiple {
                            d2d.draw_text(
                                drive_label,
                                d2d_rect(
                                    pill_l + sf(9.0),
                                    pill_t,
                                    pill_l + pill_w - sf(20.0),
                                    pill_t + pill_h,
                                ),
                                sf(12.5),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            d2d.draw_glyph(
                                '\u{E70D}',
                                d2d_rect(
                                    pill_l + pill_w - sf(20.0),
                                    pill_t,
                                    pill_l + pill_w - sf(4.0),
                                    pill_t + pill_h,
                                ),
                                sf(10.0),
                                muted_fg,
                            );
                        } else {
                            d2d.draw_text(
                                drive_label,
                                d2d_rect(pill_l, pill_t, pill_l + pill_w, pill_t + pill_h),
                                sf(12.5),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Center,
                                text_fg,
                                false,
                            );
                        }
                        y += block_h;
                    }
                    FlyoutBlock::SectionHeading(text) => {
                        let rows = wrapped_text_rows_for(text, dpi, content_w, 13.5, 0.0).max(1);
                        let h = if rows == 1 {
                            s(24.0)
                        } else {
                            rows * s(18.0) + s(6.0)
                        };
                        d2d.draw_wrapped_text(
                            text,
                            d2d_rect(pad_f, yf + sf(1.0), pad_f + content_wf, yf + h as f32),
                            sf(13.5),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                        );
                        y += h;
                    }
                    FlyoutBlock::Separator => {
                        let sy = yf + sf(7.0);
                        d2d.draw_line(
                            pad_f,
                            sy,
                            pad_f + content_wf,
                            sy,
                            if is_team_b {
                                team_b_ctx.line_col
                            } else {
                                sep_col
                            },
                            1.0,
                        );
                        y += s(14.0);
                    }
                    FlyoutBlock::Spacer(height) => y += s(*height),
                    FlyoutBlock::Note(text) => {
                        let h = note_height_px(text, dpi, content_w);
                        d2d.draw_wrapped_text(
                            text,
                            d2d_rect(pad_f, yf + sf(2.0), pad_f + content_wf, yf + h as f32),
                            sf(if is_gallery_panel(spec) { 12.6 } else { 11.5 }),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            muted_fg,
                        );
                        y += h;
                    }
                    FlyoutBlock::Paragraph(text) => {
                        let paragraph_h = paragraph_height_px(text, dpi, content_w);
                        d2d.draw_wrapped_text(
                            text,
                            d2d_rect(pad_f, yf, pad_f + content_wf, yf + paragraph_h as f32),
                            sf(11.5),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            muted_fg,
                        );
                        y += paragraph_h;
                    }
                    FlyoutBlock::BlankRows(rows) => y += s(30.0) * *rows as i32,
                    FlyoutBlock::StateBanner {
                        kind,
                        title,
                        detail,
                        action_id,
                        action_label,
                    } => {
                        let total_h = state_banner_height_px(detail.is_some(), dpi);
                        let box_h = total_h - s(6.0);
                        let box_hf = box_h as f32;
                        let (glyph, tint) = match kind {
                            FlyoutStateKind::Loading => ('\u{E895}', pal.accent),
                            FlyoutStateKind::Empty => ('\u{E946}', pal.text_secondary),
                            FlyoutStateKind::Stale => ('\u{E7BA}', pal.warning),
                            FlyoutStateKind::Error => ('\u{EA39}', pal.danger),
                            FlyoutStateKind::Unconfigured => ('\u{E713}', pal.widget_accent),
                        };
                        let tint_rgb = system_ink.unwrap_or(tint);
                        let fill = if matches!(kind, FlyoutStateKind::Empty) {
                            card_bg
                        } else {
                            d2d_rgba(tint_rgb, if is_dark { 0.12 } else { 0.09 })
                        };
                        let stroke = if matches!(kind, FlyoutStateKind::Empty) {
                            subtle_border
                        } else {
                            d2d_rgba(tint_rgb, if is_dark { 0.34 } else { 0.28 })
                        };
                        d2d.fill_rrect_bordered(
                            pad_f,
                            yf,
                            pad_f + content_wf,
                            yf + box_hf,
                            pill_r,
                            fill,
                            stroke,
                            1.0,
                        );
                        let icon_l = pad_f + sf(10.0);
                        let icon_w = sf(18.0);
                        d2d.draw_glyph(
                            glyph,
                            d2d_rect(icon_l, yf, icon_l + icon_w, yf + box_hf),
                            sf(14.0),
                            d2d_rgba(tint_rgb, 1.0),
                        );
                        let has_action = action_id.is_some()
                            && action_label.as_deref().is_some_and(|l| !l.is_empty());
                        let text_l = icon_l + icon_w + sf(8.0);
                        let text_r = if has_action {
                            let rc = state_banner_action_rect(pad, content_w, y, box_h, dpi);
                            let act_id = action_id.unwrap_or(0);
                            let act_hot = hovered_id == Some(act_id) || focused_id == Some(act_id);
                            d2d.fill_rrect_bordered(
                                rc.left as f32,
                                rc.top as f32,
                                rc.right as f32,
                                rc.bottom as f32,
                                sf(6.0),
                                if act_hot { hover_bg } else { card_bg },
                                subtle_border,
                                1.0,
                            );
                            if let Some(lbl) = action_label.as_deref() {
                                d2d.draw_text(
                                    lbl,
                                    d2d_rect(
                                        rc.left as f32 + sf(4.0),
                                        rc.top as f32,
                                        rc.right as f32 - sf(4.0),
                                        rc.bottom as f32,
                                    ),
                                    sf(11.0),
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    TextAlign::Center,
                                    text_fg,
                                    false,
                                );
                            }
                            (rc.left as f32 - sf(8.0)).max(text_l + sf(24.0))
                        } else {
                            pad_f + content_wf - sf(10.0)
                        };
                        if let Some(sub) = detail {
                            d2d.draw_text(
                                title,
                                d2d_rect(text_l, yf + sf(7.0), text_r, yf + sf(25.0)),
                                sf(12.0),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                text_fg,
                                true,
                            );
                            d2d.draw_text(
                                sub,
                                d2d_rect(text_l, yf + sf(25.0), text_r, yf + box_hf - sf(6.0)),
                                sf(10.5),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                                true,
                            );
                        } else {
                            d2d.draw_text(
                                title,
                                d2d_rect(text_l, yf, text_r, yf + box_hf),
                                sf(12.0),
                                DWRITE_FONT_WEIGHT_MEDIUM,
                                TextAlign::Start,
                                text_fg,
                                true,
                            );
                        }
                        if matches!(kind, FlyoutStateKind::Loading) && detail.is_none() {
                            // Subtle static loading bar cue along the bottom edge.
                            let bar_y = yf + box_hf - sf(4.0);
                            let bar_w = ((text_r - text_l) * 0.42).max(sf(32.0));
                            d2d.fill_rrect(
                                text_l,
                                bar_y,
                                text_l + bar_w,
                                bar_y + sf(2.0),
                                sf(1.0),
                                d2d_rgba(tint_rgb, 0.45),
                            );
                        }
                        y += total_h;
                    }
                    FlyoutBlock::HourlyStrip(items) => {
                        let total_h = hourly_strip_height_px(items, dpi);
                        if total_h > 0 {
                            let box_hf = (total_h - s(6.0)) as f32;
                            d2d.fill_rrect_bordered(
                                pad_f,
                                yf,
                                pad_f + content_wf,
                                yf + box_hf,
                                card_r,
                                card_bg,
                                subtle_border,
                                1.0,
                            );
                            let shown: Vec<&HourlyForecastItem> = items.iter().take(6).collect();
                            let count = shown.len().max(1);
                            let has_precip = shown
                                .iter()
                                .any(|item| item.precip_pct.is_some_and(|pct| pct > 0));
                            let col_w = (content_wf - sf(8.0)) / count as f32;
                            for (idx, item) in shown.iter().enumerate() {
                                let cl = pad_f + sf(4.0) + idx as f32 * col_w;
                                let cr = cl + col_w;
                                d2d.draw_text(
                                    &item.label,
                                    d2d_rect(cl, yf + sf(7.0), cr, yf + sf(22.0)),
                                    sf(10.0),
                                    DWRITE_FONT_WEIGHT_MEDIUM,
                                    TextAlign::Center,
                                    muted_fg,
                                    true,
                                );
                                let ch =
                                    char::from_u32(u32::from(item.glyph)).unwrap_or('\u{E753}');
                                let glyph_rgb = system_ink.unwrap_or(item.glyph_color);
                                d2d.draw_glyph(
                                    ch,
                                    d2d_rect(cl, yf + sf(23.0), cr, yf + sf(45.0)),
                                    sf(16.0),
                                    d2d_rgba(glyph_rgb, 1.0),
                                );
                                d2d.draw_text(
                                    &item.temp,
                                    d2d_rect(cl, yf + sf(46.0), cr, yf + sf(65.0)),
                                    sf(12.5),
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    TextAlign::Center,
                                    text_fg,
                                    true,
                                );
                                if has_precip && let Some(pct) = item.precip_pct.filter(|&p| p > 0)
                                {
                                    d2d.draw_text(
                                        &format!("{pct}%"),
                                        d2d_rect(cl, yf + sf(66.0), cr, yf + box_hf - sf(4.0)),
                                        sf(9.5),
                                        DWRITE_FONT_WEIGHT_MEDIUM,
                                        TextAlign::Center,
                                        // Precipitation is a data readout, not
                                        // an interaction accent.
                                        d2d_rgba(pal.widget_blue, 1.0),
                                        true,
                                    );
                                }
                            }
                            y += total_h;
                        }
                    }
                    FlyoutBlock::GalleryHeader {
                        glyph,
                        glyph_color,
                        title,
                        right_caption,
                    } => {
                        let h = s(32.0);
                        let row_h = sf(28.0);
                        let icon_w = sf(22.0);
                        let icon_rgb = system_ink.unwrap_or(*glyph_color);
                        let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E706}');
                        d2d.draw_glyph(
                            ch,
                            d2d_rect(pad_f, yf, pad_f + icon_w, yf + row_h),
                            sf(19.0),
                            d2d_rgba(icon_rgb, 1.0),
                        );
                        let cap_w = right_caption.as_deref().map_or(0.0, |cap| {
                            if cap.is_empty() {
                                0.0
                            } else {
                                (d2d.measure_text_width(
                                    cap,
                                    sf(12.5),
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    true,
                                ) + sf(8.0))
                                .min(content_wf * 0.45)
                            }
                        });
                        let title_l = pad_f + icon_w + sf(8.0);
                        let title_r = (pad_f + content_wf - cap_w).max(title_l + sf(40.0));
                        d2d.draw_text(
                            title,
                            d2d_rect(title_l, yf, title_r, yf + row_h),
                            sf(16.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        if let Some(cap) = right_caption.as_deref().filter(|s| !s.is_empty()) {
                            d2d.draw_text(
                                cap,
                                d2d_rect(title_r, yf, pad_f + content_wf, yf + row_h),
                                sf(12.5),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Right,
                                muted_fg,
                                true,
                            );
                        }
                        y += h;
                    }
                    FlyoutBlock::WeatherSummary {
                        location,
                        caption,
                        glyph,
                        glyph_color,
                        temp,
                        condition,
                        feels_like,
                        columns,
                    } => {
                        let weather_sub = if is_dark {
                            d2d_rgba((0xd0, 0xdc, 0xe8), 1.0)
                        } else {
                            d2d_rgba((0x4a, 0x5c, 0x70), 1.0)
                        };
                        let weather_fg = if is_dark {
                            d2d_rgba((0xf6, 0xf7, 0xfa), 1.0)
                        } else {
                            text_fg
                        };
                        let pin_color = if is_dark {
                            d2d_rgba((0xa6, 0xcb, 0xff), 1.0)
                        } else {
                            d2d_rgba(*glyph_color, 1.0)
                        };
                        let hairline = if is_dark {
                            d2d_rgba((0xff, 0xff, 0xff), 0.14)
                        } else {
                            d2d_rgba((0x0f, 0x17, 0x2a), 0.12)
                        };

                        // 20 DIP total horizontal inset (16 DIP flyout pad + 4 DIP inner inset).
                        let inset = sf(4.0);
                        let wl = pad_f + inset;
                        let wr = pad_f + content_wf - inset;
                        let ww = (wr - wl).max(sf(100.0));

                        // Band 1: Location pin + city title on left, muted caption on right.
                        let hdr_y = yf + sf(4.0);
                        let hdr_h = sf(26.0);
                        let pin_w = sf(20.0);
                        d2d.draw_glyph(
                            '\u{E81D}',
                            d2d_rect(wl, hdr_y, wl + pin_w, hdr_y + hdr_h),
                            sf(19.0),
                            pin_color,
                        );
                        let cap_w = if caption.is_empty() {
                            0.0
                        } else {
                            (d2d.measure_text_width(
                                caption,
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                false,
                            ) + sf(8.0))
                            .min(ww * 0.44)
                        };
                        let title_l = wl + pin_w + sf(10.0);
                        let title_r = (wr - cap_w).max(title_l + sf(40.0));
                        d2d.draw_text(
                            location,
                            d2d_rect(title_l, hdr_y, title_r, hdr_y + hdr_h),
                            sf(15.8),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            weather_fg,
                            false,
                        );
                        if !caption.is_empty() {
                            d2d.draw_text(
                                caption,
                                d2d_rect(title_r, hdr_y, wr, hdr_y + hdr_h),
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Right,
                                weather_sub,
                                false,
                            );
                        }

                        // Band 2: Large condition glyph + 50px regular temp + condition/feels-like stack.
                        let cond_y = hdr_y + hdr_h + sf(14.0);
                        let cond_h = sf(62.0);
                        let icon_w = sf(48.0);
                        let cond_ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E753}');
                        d2d.draw_glyph(
                            cond_ch,
                            d2d_rect(wl, cond_y, wl + icon_w, cond_y + cond_h),
                            sf(46.0),
                            if is_dark {
                                weather_fg
                            } else {
                                d2d_rgba(*glyph_color, 1.0)
                            },
                        );
                        let temp_l = wl + icon_w + sf(14.0);
                        let temp_w = (d2d.measure_text_width(
                            temp,
                            sf(50.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            true,
                        ) + sf(4.0))
                        .min(ww * 0.44);
                        d2d.draw_text(
                            temp,
                            d2d_rect(temp_l, cond_y, temp_l + temp_w, cond_y + cond_h),
                            sf(50.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            weather_fg,
                            true,
                        );
                        let stack_l = temp_l + temp_w + sf(14.0);
                        let stack_r = wr.max(stack_l + sf(24.0));
                        if let Some(feels) = feels_like.as_deref().filter(|s| !s.is_empty()) {
                            d2d.draw_text(
                                condition,
                                d2d_rect(stack_l, cond_y + sf(11.0), stack_r, cond_y + sf(31.0)),
                                sf(14.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                weather_fg,
                                false,
                            );
                            d2d.draw_text(
                                feels,
                                d2d_rect(stack_l, cond_y + sf(32.0), stack_r, cond_y + sf(51.0)),
                                sf(12.6),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                weather_sub,
                                true,
                            );
                        } else {
                            d2d.draw_text(
                                condition,
                                d2d_rect(stack_l, cond_y, stack_r, cond_y + cond_h),
                                sf(14.0),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                weather_fg,
                                false,
                            );
                        }

                        // Band 3: 3 unboxed equal columns between top and bottom hairlines.
                        let band_y = cond_y + cond_h + sf(14.0);
                        let band_h = sf(62.0);
                        d2d.draw_line(wl, band_y, wr, band_y, hairline, 1.0);
                        let col_count = columns.len().max(1);
                        let col_gap = sf(8.0);
                        let col_w = (ww - col_gap * (col_count as f32 - 1.0)) / col_count as f32;
                        for (idx, (lbl, val)) in columns.iter().enumerate() {
                            let cl = wl + idx as f32 * (col_w + col_gap);
                            d2d.draw_text(
                                lbl,
                                d2d_rect(cl, band_y + sf(11.0), cl + col_w, band_y + sf(29.0)),
                                sf(12.2),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                weather_sub,
                                false,
                            );
                            d2d.draw_text(
                                val,
                                d2d_rect(cl, band_y + sf(30.0), cl + col_w, band_y + sf(52.0)),
                                sf(13.2),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                weather_fg,
                                true,
                            );
                        }
                        d2d.draw_line(wl, band_y + band_h, wr, band_y + band_h, hairline, 1.0);
                        y += s(187.0);
                    }
                    FlyoutBlock::WeatherForecastRow {
                        glyph,
                        glyph_color,
                        day,
                        temp_range,
                    } => {
                        let h = s(46.0);
                        let hf = h as f32;
                        let inset = sf(4.0);
                        let wl = pad_f + inset;
                        let wr = pad_f + content_wf - inset;
                        let ww = (wr - wl).max(sf(100.0));
                        let weather_fg = if is_dark {
                            d2d_rgba((0xf6, 0xf7, 0xfa), 1.0)
                        } else {
                            text_fg
                        };
                        let icon_col = if is_dark {
                            d2d_rgba((0xd7, 0xea, 0xff), 1.0)
                        } else {
                            d2d_rgba(*glyph_color, 1.0)
                        };
                        let icon_w = sf(22.0);
                        let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E753}');
                        d2d.draw_glyph(
                            ch,
                            d2d_rect(wl, yf, wl + icon_w, yf + hf),
                            sf(22.0),
                            icon_col,
                        );
                        let val_w = (d2d.measure_text_width(
                            temp_range,
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            true,
                        ) + sf(8.0))
                        .min(ww * 0.48);
                        let day_l = wl + icon_w + sf(10.0);
                        let day_r = (wr - val_w).max(day_l + sf(32.0));
                        d2d.draw_text(
                            day,
                            d2d_rect(day_l, yf, day_r, yf + hf),
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            weather_fg,
                            false,
                        );
                        d2d.draw_text(
                            temp_range,
                            d2d_rect(day_r, yf, wr, yf + hf),
                            sf(14.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Right,
                            weather_fg,
                            true,
                        );
                        y += h;
                    }
                    FlyoutBlock::DailyRangeRow {
                        day,
                        glyph,
                        glyph_color,
                        low,
                        high,
                        range_start,
                        range_end,
                    } => {
                        let h = s(32.0);
                        let hf = h as f32;
                        let day_w = sf(74.0).min(content_wf * 0.30);
                        let icon_l = pad_f + day_w;
                        let icon_w = sf(24.0);
                        let low_l = icon_l + icon_w + sf(4.0);
                        let temp_w = sf(34.0);
                        let high_r = pad_f + content_wf;
                        let high_l = high_r - temp_w;
                        let track_l = low_l + temp_w + sf(8.0);
                        let track_r = (high_l - sf(8.0)).max(track_l + sf(24.0));
                        d2d.draw_text(
                            day,
                            d2d_rect(pad_f, yf, icon_l - sf(4.0), yf + hf),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        let ch = char::from_u32(u32::from(*glyph)).unwrap_or('\u{E753}');
                        d2d.draw_glyph(
                            ch,
                            d2d_rect(icon_l, yf, icon_l + icon_w, yf + hf),
                            sf(15.0),
                            d2d_rgba(system_ink.unwrap_or(*glyph_color), 1.0),
                        );
                        d2d.draw_text(
                            low,
                            d2d_rect(low_l, yf, low_l + temp_w, yf + hf),
                            sf(11.5),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Right,
                            muted_fg,
                            true,
                        );
                        let bar_h = sf(5.0).max(4.0);
                        let bar_r = bar_h * 0.5;
                        let bar_top = yf + (hf - bar_h) * 0.5;
                        d2d.fill_rrect(
                            track_l,
                            bar_top,
                            track_r,
                            bar_top + bar_h,
                            bar_r,
                            track_col,
                        );
                        let start = range_start.clamp(0.0, 1.0);
                        let end = range_end.clamp(start, 1.0);
                        let track_w = track_r - track_l;
                        let seg_l = track_l + track_w * start;
                        let seg_r = (track_l + track_w * end).max(seg_l + bar_h).min(track_r);
                        let warm_bar = d2d_rgba(
                            if is_dark {
                                (0xf5, 0xb8, 0x62)
                            } else {
                                (0xd9, 0x77, 0x06)
                            },
                            0.92,
                        );
                        d2d.fill_rrect(seg_l, bar_top, seg_r, bar_top + bar_h, bar_r, warm_bar);
                        d2d.draw_text(
                            high,
                            d2d_rect(high_l, yf, high_r, yf + hf),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Right,
                            text_fg,
                            true,
                        );
                        y += h;
                    }
                    FlyoutBlock::BarChart {
                        label,
                        bars,
                        accent: bar_accent,
                        unit_suffix,
                    } => {
                        let has_label = !label.is_empty();
                        let total_h = bar_chart_height_px(has_label, dpi);
                        let plot_top = if has_label {
                            d2d.draw_text(
                                label,
                                d2d_rect(pad_f, yf, pad_f + content_wf, yf + sf(16.0)),
                                sf(12.0),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Start,
                                text_fg,
                                false,
                            );
                            yf + sf(18.0)
                        } else {
                            yf
                        };
                        let plot_h = sf(88.0);
                        let plot_bot = plot_top + plot_h;
                        if bars.is_empty() {
                            d2d.fill_rrect_bordered(
                                pad_f,
                                plot_top,
                                pad_f + content_wf,
                                plot_bot,
                                sf(8.0),
                                card_bg,
                                subtle_border,
                                1.0,
                            );
                        } else {
                            // Subtle 33% / 66% / baseline horizontal guides.
                            let guide_col =
                                d2d_rgba(if is_dark { (255, 255, 255) } else { (0, 0, 0) }, 0.08);
                            d2d.draw_line(
                                pad_f,
                                plot_top + plot_h / 3.0,
                                pad_f + content_wf,
                                plot_top + plot_h / 3.0,
                                guide_col,
                                1.0,
                            );
                            d2d.draw_line(
                                pad_f,
                                plot_top + plot_h * 2.0 / 3.0,
                                pad_f + content_wf,
                                plot_top + plot_h * 2.0 / 3.0,
                                guide_col,
                                1.0,
                            );
                            d2d.draw_line(
                                pad_f,
                                plot_bot,
                                pad_f + content_wf,
                                plot_bot,
                                sep_col,
                                1.0,
                            );
                            let count = bars.len();
                            let gap = if count > 20 { sf(2.0) } else { sf(4.0) };
                            let bar_w = ((content_wf - gap * (count.saturating_sub(1)) as f32)
                                / count as f32)
                                .max(sf(2.0));
                            let max_val = bars
                                .iter()
                                .map(|b| b.value)
                                .filter(|v| v.is_finite() && *v > 0.0)
                                .fold(0.0_f32, f32::max)
                                .max(1.0);
                            let hovered_bar = hover_pt.and_then(|(hx, hy)| {
                                if hy < plot_top
                                    || hy > plot_bot
                                    || hx < pad_f
                                    || hx > pad_f + content_wf
                                {
                                    return None;
                                }
                                let step = (bar_w + gap).max(1.0);
                                let idx = ((hx - pad_f) / step).floor() as usize;
                                (idx < count).then_some(idx)
                            });
                            let rest_col = d2d_rgba(*bar_accent, if is_dark { 0.48 } else { 0.55 });
                            let hot_col = d2d_rgba(*bar_accent, 1.0);
                            for (i, bar) in bars.iter().enumerate() {
                                let bx = pad_f + i as f32 * (bar_w + gap);
                                let ratio = if bar.value.is_finite() && bar.value > 0.0 {
                                    (bar.value / max_val).clamp(0.0, 1.0)
                                } else {
                                    0.0
                                };
                                let bh = (ratio * (plot_h - sf(4.0))).max(sf(4.0));
                                let col = if hovered_bar == Some(i) {
                                    hot_col
                                } else {
                                    rest_col
                                };
                                d2d.fill_rrect(
                                    bx,
                                    plot_bot - bh,
                                    bx + bar_w,
                                    plot_bot,
                                    sf(3.0).min(bar_w * 0.5),
                                    col,
                                );
                            }
                            let axis_top = plot_bot + sf(4.0);
                            let axis_bot = axis_top + sf(16.0);
                            if let Some(idx) = hovered_bar {
                                let pt = &bars[idx];
                                let val_text = if unit_suffix.is_empty() {
                                    pt.display_value.clone()
                                } else {
                                    format!("{} {}", pt.display_value, unit_suffix)
                                };
                                d2d.draw_text(
                                    &pt.label,
                                    d2d_rect(pad_f, axis_top, pad_f + content_wf * 0.5, axis_bot),
                                    sf(10.5),
                                    DWRITE_FONT_WEIGHT_MEDIUM,
                                    TextAlign::Start,
                                    muted_fg,
                                    true,
                                );
                                d2d.draw_text(
                                    &val_text,
                                    d2d_rect(
                                        pad_f + content_wf * 0.45,
                                        axis_top,
                                        pad_f + content_wf,
                                        axis_bot,
                                    ),
                                    sf(10.5),
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    TextAlign::Right,
                                    hot_col,
                                    true,
                                );
                            } else if let (Some(first), Some(last)) = (bars.first(), bars.last()) {
                                d2d.draw_text(
                                    &first.label,
                                    d2d_rect(pad_f, axis_top, pad_f + content_wf * 0.5, axis_bot),
                                    sf(10.0),
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    TextAlign::Start,
                                    muted_fg,
                                    true,
                                );
                                if bars.len() > 1 {
                                    d2d.draw_text(
                                        &last.label,
                                        d2d_rect(
                                            pad_f + content_wf * 0.5,
                                            axis_top,
                                            pad_f + content_wf,
                                            axis_bot,
                                        ),
                                        sf(10.0),
                                        DWRITE_FONT_WEIGHT_NORMAL,
                                        TextAlign::Right,
                                        muted_fg,
                                        true,
                                    );
                                }
                            }
                        }
                        y += total_h;
                    }
                    FlyoutBlock::ShareBarRow {
                        label,
                        value,
                        share,
                        accent: share_accent,
                    } => {
                        let h = s(30.0);
                        let hf = h as f32;
                        let clamped = share.clamp(0.0, 1.0);
                        if clamped > 0.0 {
                            d2d.fill_rrect(
                                pad_f,
                                yf,
                                pad_f + (content_wf * clamped).max(sf(6.0)),
                                yf + hf,
                                sf(6.0),
                                d2d_rgba(*share_accent, if is_dark { 0.14 } else { 0.12 }),
                            );
                        }
                        let val_w = d2d.measure_text_width(
                            value,
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            true,
                        );
                        let val_l =
                            (pad_f + content_wf - val_w - sf(10.0)).max(pad_f + content_wf * 0.45);
                        d2d.draw_text(
                            label,
                            d2d_rect(pad_f + sf(8.0), yf, val_l - sf(6.0), yf + hf),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            text_fg,
                            true,
                        );
                        d2d.draw_text(
                            value,
                            d2d_rect(val_l, yf, pad_f + content_wf - sf(8.0), yf + hf),
                            sf(12.0),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Right,
                            text_fg,
                            true,
                        );
                        y += h + s(4.0);
                    }
                    FlyoutBlock::Callout {
                        accent: callout_accent,
                        title,
                        body,
                    } => {
                        let total_h = callout_height_px(body, dpi, content_w);
                        let bar_w = sf(2.5).max(2.0);
                        let inner_h = (total_h - s(6.0)).max(s(20.0)) as f32;
                        d2d.fill_rrect(
                            pad_f,
                            yf + sf(2.0),
                            pad_f + bar_w,
                            yf + inner_h - sf(2.0),
                            bar_w * 0.5,
                            d2d_rgba(system_ink.unwrap_or(*callout_accent), 0.95),
                        );
                        let text_l = pad_f + sf(12.0);
                        d2d.draw_text(
                            title,
                            d2d_rect(text_l, yf, pad_f + content_wf, yf + sf(18.0)),
                            sf(12.5),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            d2d_rgba(system_ink.unwrap_or(*callout_accent), 1.0),
                            true,
                        );
                        if !body.is_empty() {
                            d2d.draw_wrapped_text(
                                body,
                                d2d_rect(text_l, yf + sf(20.0), pad_f + content_wf, yf + inner_h),
                                sf(11.5),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                            );
                        }
                        y += total_h;
                    }
                    FlyoutBlock::DisclosureRow {
                        id,
                        title,
                        meta,
                        subtitle,
                        body,
                        expanded,
                        avatar_initials,
                        avatar_rgb,
                    } => {
                        let header_h = disclosure_row_header_height_px(dpi);
                        let total_h =
                            disclosure_row_height_px(body.as_deref(), *expanded, dpi, content_w);
                        let hovered = hovered_id == Some(*id) || focused_id == Some(*id);
                        let box_hf = (total_h - s(4.0)) as f32;
                        if hovered || *expanded {
                            d2d.fill_rrect_bordered(
                                pad_f,
                                yf,
                                pad_f + content_wf,
                                yf + box_hf,
                                pill_r,
                                if hovered { hover_bg } else { card_bg },
                                subtle_border,
                                1.0,
                            );
                        }
                        let mut text_l = pad_f + sf(8.0);
                        if let Some(initials) = avatar_initials.as_deref() {
                            let r = sf(13.0);
                            let cx = pad_f + sf(8.0) + r;
                            let cy = yf + header_h as f32 * 0.5;
                            let rgb = avatar_rgb.unwrap_or(pal.widget_accent);
                            d2d.fill_circle(
                                cx,
                                cy,
                                r,
                                d2d_rgba(rgb, if is_dark { 0.88 } else { 0.92 }),
                            );
                            d2d.draw_text(
                                initials,
                                d2d_rect(cx - r, cy - r, cx + r, cy + r),
                                sf(10.0),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Center,
                                d2d_rgba((255, 255, 255), 1.0),
                                false,
                            );
                            text_l = cx + r + sf(10.0);
                        }
                        let chev_l = pad_f + content_wf - sf(22.0);
                        let meta_l = if let Some(meta_txt) = meta.as_deref() {
                            let mw = d2d.measure_text_width(
                                meta_txt,
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                true,
                            );
                            let ml = (chev_l - mw - sf(6.0)).max(text_l + sf(40.0));
                            d2d.draw_text(
                                meta_txt,
                                d2d_rect(ml, yf + sf(5.0), chev_l - sf(4.0), yf + sf(23.0)),
                                sf(11.0),
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                TextAlign::Right,
                                accent,
                                true,
                            );
                            ml - sf(6.0)
                        } else {
                            chev_l - sf(4.0)
                        };
                        d2d.draw_text(
                            title,
                            d2d_rect(
                                text_l,
                                yf + sf(5.0),
                                meta_l.max(text_l + sf(20.0)),
                                yf + sf(23.0),
                            ),
                            sf(12.5),
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Start,
                            text_fg,
                            false,
                        );
                        d2d.draw_text(
                            subtitle,
                            d2d_rect(text_l, yf + sf(23.0), chev_l - sf(4.0), yf + sf(41.0)),
                            sf(11.0),
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Start,
                            muted_fg,
                            true,
                        );
                        d2d.draw_glyph(
                            if *expanded { '\u{E70E}' } else { '\u{E70D}' },
                            d2d_rect(
                                chev_l,
                                yf,
                                pad_f + content_wf - sf(4.0),
                                yf + header_h as f32,
                            ),
                            sf(10.5),
                            muted_fg,
                        );
                        if *expanded
                            && let Some(body_txt) = body.as_deref().filter(|t| !t.trim().is_empty())
                        {
                            let body_top = yf + header_h as f32;
                            d2d.draw_line(
                                pad_f + sf(8.0),
                                body_top,
                                pad_f + content_wf - sf(8.0),
                                body_top,
                                sep_col,
                                1.0,
                            );
                            d2d.draw_wrapped_text(
                                body_txt,
                                d2d_rect(
                                    pad_f + sf(8.0),
                                    body_top + sf(4.0),
                                    pad_f + content_wf - sf(8.0),
                                    yf + box_hf - sf(4.0),
                                ),
                                sf(11.5),
                                DWRITE_FONT_WEIGHT_NORMAL,
                                TextAlign::Start,
                                muted_fg,
                            );
                        }
                        y += total_h;
                    }
                    FlyoutBlock::ScreenTimePanel(panel) => {
                        y += super::screen_time::paint_screen_time_panel(
                            d2d,
                            icon_bitmaps,
                            panel,
                            screen_time_anim,
                            y,
                            pad,
                            content_w,
                            dpi,
                            is_dark,
                            &pal,
                        );
                    }
                    FlyoutBlock::PowerModePanel(panel) => {
                        let fallback_anim;
                        let anim = if let Some(anim) = power_mode_anim {
                            anim
                        } else {
                            fallback_anim = PowerModeAnimState::settled(panel);
                            &fallback_anim
                        };
                        y += paint_power_mode_panel(
                            d2d, panel, anim, pad, content_w, y, dpi, is_dark, &pal, system_ink,
                            hovered_id, focused_id,
                        );
                    }
                    FlyoutBlock::WirelessBatteryPanel(panel) => {
                        y += super::wireless_battery::paint_wireless_battery_panel(
                            d2d,
                            panel,
                            wireless_battery_anim,
                            hovered_id,
                            focused_id,
                            y,
                            pad,
                            content_w,
                            dpi,
                            is_dark,
                            &pal,
                        );
                        if matches!(panel.view, WirelessFlyoutView::Grid)
                            && panel.devices.len() > 6
                            && scroll_y < max_s
                        {
                            super::wireless_battery::paint_wireless_scroll_fade(
                                d2d,
                                clip_bottom,
                                w,
                                dpi,
                                &pal,
                            );
                        }
                    }
                    other => {
                        let _ = super::team_b::paint_team_b_block(d2d, &team_b_ctx, &mut y, other);
                    }
                }
            }
            if in_text_list {
                // SAFETY: balances the text-list clip above.
                unsafe {
                    d2d.target().PopAxisAlignedClip();
                }
            }
            // Where a dragged row would land (list groups only; grids show
            // the drop cell's own hover fill instead).
            if let Some(drag) = row_drag
                && !group_is_grid(targets, drag.group)
                && let Some(to) = drag.to
                && let Some(line_y) =
                    reorder_line_y(&group_rows(targets, drag.group), drag.from, to, s(4.0))
            {
                let ly = (line_y - scroll_y) as f32;
                d2d.draw_line(
                    pad_f + sf(4.0),
                    ly,
                    pad_f + content_wf - sf(4.0),
                    ly,
                    accent,
                    sf(2.0),
                );
            }
            if let Some(index) = keyboard_index
                && let Some(t) = targets.get(index)
                && !t.in_header()
            {
                let scroll_y = if t.rect.top < content_top_px + fixed {
                    0
                } else {
                    scroll_y
                };
                let hx = if t.in_image_strip() {
                    strip_scroll_x
                } else {
                    0
                };
                d2d.stroke_rrect(
                    (t.rect.left - hx) as f32 + sf(1.0),
                    (t.rect.top - scroll_y) as f32 + sf(1.0),
                    (t.rect.right - hx) as f32 - sf(1.0),
                    (t.rect.bottom - scroll_y) as f32 - sf(1.0),
                    pill_r,
                    accent,
                    1.5,
                );
            }
            unsafe {
                d2d.target().PopAxisAlignedClip();
            }
            if let Some(t) = keyboard_index
                .and_then(|index| targets.get(index))
                .filter(|t| t.in_header())
            {
                d2d.stroke_rrect(
                    t.rect.left as f32 + sf(1.0),
                    t.rect.top as f32 + sf(1.0),
                    t.rect.right as f32 - sf(1.0),
                    t.rect.bottom as f32 - sf(1.0),
                    pill_r,
                    accent,
                    1.5,
                );
            }
            if let Some(FlyoutBlock::TrayIconGrid(cells)) = spec.blocks.first()
                && let Some(active) = grid_active_id
                && let Some(index) = cells.iter().position(|cell| cell.id == active)
            {
                let rect = tray_grid_metrics_px(cells.len(), content_w, dpi).cell_rect(
                    index,
                    pad,
                    content_top_px - scroll_y,
                );
                if let Some(top) = tray_tooltip_top(
                    (rect.top as f32, rect.bottom as f32),
                    (
                        content_top_px as f32,
                        (content_top_px + viewport_h_px) as f32,
                    ),
                    hf_win,
                    dpi,
                ) {
                    let edge = sf(4.0);
                    let label =
                        tooltip_fit.fit(&cells[index].name, wf - 2.0 * edge - sf(16.0), |text| {
                            d2d.measure_text_width(text, sf(11.0), DWRITE_FONT_WEIGHT_MEDIUM, true)
                        });
                    draw_tooltip_pill(
                        d2d,
                        label,
                        (rect.left + rect.right) as f32 * 0.5,
                        top,
                        edge,
                        wf - edge,
                        is_dark,
                        dpi,
                        border_col,
                    );
                }
            }

            // Thin anti-aliased scrollbar thumb when content overflows.
            if max_s > 0 && content_h_px > 0 {
                let track_h = (viewport_h_px - fixed) as f32;
                // A work-area-capped viewport can be shorter than the 24 DIP minimum
                // thumb; `clamp` panics when min > max.
                let thumb_h = (track_h * track_h / (content_h_px - fixed) as f32)
                    .clamp(sf(24.0).min(track_h), track_h);
                let ratio = scroll_y as f32 / max_s as f32;
                let thumb_top = (content_top_px + fixed) as f32 + (track_h - thumb_h) * ratio;
                let sb_w = sf(4.0).max(3.0);
                let base_sb_left = if fixed > 0 {
                    pad_f + content_wf - sf(6.0)
                } else {
                    wf - sf(7.5)
                };
                let sb_left = crate::direction::inline_offset(
                    crate::direction::direction(),
                    wf,
                    sb_w,
                    base_sb_left,
                );
                d2d.fill_rrect(
                    sb_left,
                    thumb_top,
                    sb_left + sb_w,
                    thumb_top + thumb_h,
                    sb_w * 0.5,
                    scroll_col,
                );
            }

            // Non-glass / glass-fallback popups: one crisp border on whole pixels,
            // radius matching Win11 `DWMWCP_ROUND` (DWM's own border is disabled).
            if (is_team_b || is_gallery_panel(spec)) && (!use_spatial_glass || self.hwnd.is_null())
            {
                let rim = if is_dark {
                    d2d_rgba((0xff, 0xff, 0xff), 0.122)
                } else {
                    d2d_rgba((0x00, 0x00, 0x00), 0.12)
                };
                d2d.stroke_rrect(0.5, 0.5, wf - 0.5, h as f32 - 0.5, sf(14.0), rim, 1.0);
            } else if !use_spatial_glass {
                d2d.stroke_rrect(
                    0.0,
                    0.0,
                    wf,
                    h as f32,
                    sf(14.0),
                    d2d_rgba(border.rgb, 1.0),
                    (border.width_dips * dpi).round(),
                );
            }
        };
        draw(d2d, w, h);
    }
}

/// Renders `spec` headlessly onto an offscreen 32-bit BGRA DIB surface at `dpi`
/// using the exact same Direct2D/DirectWrite painter as live flyout windows.
/// Returns `(width_px, height_px, premultiplied_bgra)` for screenshot tests.
#[must_use]
pub fn render_flyout_spec_offscreen(
    spec: &FlyoutSpec,
    is_dark: bool,
    dpi: f32,
) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Foundation::RECT as WinRect;
    use windows::Win32::Graphics::Gdi::HDC as WinHdc;

    let safe_dpi = if dpi.is_finite() && dpi > 0.0 {
        dpi.max(0.5)
    } else {
        1.0
    };
    let s = |v: f32| (v * safe_dpi).round() as i32;
    let width_px = resolve_flyout_width_px(spec.width_dips, 1200, safe_dpi);
    let pad = s(
        if is_gallery_panel(spec) || is_screen_time_panel(spec) || is_wireless_battery_panel(spec) {
            flyout_pad_dips(spec)
        } else {
            FLYOUT_PAD_DIPS
        },
    );
    let (content_top_px, content_h_px, targets) = layout_flyout(spec, width_px, safe_dpi);
    let full = content_top_px + content_h_px + pad;
    let height_px = if is_wireless_battery_panel(spec) {
        panel_height_px(spec, full, safe_dpi)
    } else {
        full
    }
    .clamp(s(64.0), s(760.0));
    let viewport_h_px = (height_px - content_top_px - pad).max(1);
    let (strip_viewport, strip_content_w_px) =
        image_strip_bounds(spec, width_px, safe_dpi).map_or((None, 0), |(vp, w)| (Some(vp), w));
    let process_bounds = process_table_bounds(spec, width_px, safe_dpi);

    let mut border = BorderStyle::from_widget_settings(
        is_dark,
        &opentaskbar_core::settings::DockSettings::default(),
    );
    border.glass_mode = false;
    border.glass_config.enabled = false;
    let mut state = FlyoutState {
        hwnd: std::ptr::null_mut(),
        tag: String::new(),
        dpi: safe_dpi,
        is_dark,
        spec: spec.clone(),
        anchor_x_px: 0,
        anchor_y_px: 0,
        edge: FlyoutEdge::Bottom,
        use_anchor_position: false,
        screen: RECT {
            left: 0,
            top: 0,
            right: width_px,
            bottom: height_px,
        },
        width_px,
        height_px,
        x_px: 0,
        target_y_px: 0,
        slide_px: 0,
        anim_start: Instant::now(),
        opacity: 1.0,
        close_from: 1.0,
        closing: false,
        animating: false,
        height_anim: None,
        suppress_blur: false,
        stays_open: false,
        base_stays_open: false,
        hook: None,
        shadow_rings: 0,
        wheel_slider: None,
        wheel_any_slider_step: None,
        on_secondary: None,
        on_live: None,
        live_update: None,
        tick_enabled: false,
        live_tick_ms: None,
        last_battery_sample: Instant::now(),
        border,
        spatial_glass: None,
        dcomp_fg: None,
        buffer: None,
        icon_bitmaps: D2dIconBitmapCache::default(),
        accessible: accessible::AccessibleItems::default(),
        tray_ui: crate::flyout::model::TrayGridUi::default(),
        content_top_px,
        viewport_h_px,
        content_h_px,
        scroll_y: 0,
        strip_viewport,
        strip_content_w_px,
        strip_scroll_x: 0,
        process_bounds,
        process_scroll_y: 0,
        calendar_scroll: calendar::CalendarScroll::default(),
        scroll_target_y: 0.0,
        scroll_pos_y: 0.0,
        process_scroll_target_y: 0.0,
        process_scroll_pos_y: 0.0,
        strip_scroll_target_x: 0.0,
        strip_scroll_pos_x: 0.0,
        scroll_anim: false,
        scroll_frame: Instant::now(),
        targets,
        tray_click: TrayClickState::default(),
        hovered_id: None,
        pressed_id: None,
        hover_pt: None,
        hover_t: HashMap::new(),
        hover_anim: false,
        hover_frame: Instant::now(),
        screen_time_anim: spec.blocks.iter().find_map(|block| match block {
            FlyoutBlock::ScreenTimePanel(panel) => Some(Box::new(ScreenTimeMotion::settled(panel))),
            _ => None,
        }),
        screen_time_frame: Instant::now(),
        power_mode_anim: power_mode_panel(spec).map(PowerModeAnimState::settled),
        wireless_battery_anim: spec.blocks.iter().find_map(|block| match block {
            FlyoutBlock::WirelessBatteryPanel(panel) => {
                Some(Box::new(WirelessBatteryMotion::settled(panel)))
            }
            _ => None,
        }),
        wireless_battery_frame: Instant::now(),
        row_drag: None,
        dragging_slider: None,
        last_slider_dispatch: None,
        editing: None,
        pending_surrogate: None,
        keyboard_index: None,
        keyboard_navigation: false,
        tracking: false,
        touch: crate::touch::TouchRecognizer::default(),
        hover_anchor: None,
        hover_left_since: None,
        prev_buttons_mask: 0,
        selected: None,
        recorded_close: false,
        done: AtomicBool::new(false),
    };

    // SAFETY: `screen_hdc` may be null for a screen-compatible memory DC on this thread.
    let buffer = unsafe { DibBuffer::new(std::ptr::null_mut(), width_px, height_px) }?;
    let mut d2d = DcD2d::create()?;
    let target = d2d.target().clone();
    let rc = WinRect {
        left: 0,
        top: 0,
        right: width_px,
        bottom: height_px,
    };
    // SAFETY: `buffer.dc()` is a live 32-bit DIB DC owned for the duration of this paint.
    unsafe {
        target.BindDC(WinHdc(buffer.dc() as _), &rc).ok()?;
        target.BeginDraw();
        state.paint_surface(&mut d2d, width_px, height_px, false);
        target.EndDraw(None, None).ok()?;
        let pixels = std::slice::from_raw_parts(buffer.bits().cast::<u8>(), buffer.byte_len());
        Some((width_px as u32, height_px as u32, pixels.to_vec()))
    }
}

/// Renders `spec` offscreen into a 32-bit BGRA buffer `(width, height, bgra)`
/// without creating a Win32 window, for headless visual inspection and tests.
#[must_use]
pub fn render_flyout_spec_bgra(
    spec: &FlyoutSpec,
    is_dark: bool,
    dpi: f32,
) -> Option<(u32, u32, Vec<u8>)> {
    render_spec_to_bgra(spec, is_dark, dpi, None, None)
}

/// Like [`render_flyout_spec_bgra`], but paints the popup with an explicit
/// [`BorderStyle`] so previews render exactly the configured widget surface
/// (border colour/thickness, glass tint) instead of stock defaults.
pub fn render_flyout_spec_with_border_bgra(
    spec: &FlyoutSpec,
    is_dark: bool,
    dpi: f32,
    border: BorderStyle,
) -> Option<(u32, u32, Vec<u8>)> {
    render_spec_to_bgra(spec, is_dark, dpi, None, Some(border))
}

/// Subtle translucent precipitation cues inside the Weather flyout header band.
/// `phase` stays `0.0` under reduced motion or offscreen rendering.
fn paint_weather_header_cues(
    d2d: &DcD2d,
    width: f32,
    dpi: f32,
    kind: opentaskbar_widgets::telemetry::WeatherKind,
    is_dark: bool,
    phase: f32,
) {
    use opentaskbar_widgets::telemetry::WeatherKind;
    let sf = |v: f32| v * dpi;
    let band_h = sf(96.0);
    let pad = sf(14.0);
    let usable_w = (width - pad * 2.0).max(sf(60.0));
    match kind {
        WeatherKind::Rain | WeatherKind::Storm => {
            let tint = if is_dark {
                (190, 224, 255)
            } else {
                (40, 100, 170)
            };
            for i in 0..9 {
                let frac_x = (i as f32 + 0.45) / 9.0;
                let seed = ((i * 37) % 100) as f32 / 100.0;
                let y = ((seed + phase) % 1.0) * band_h;
                let x = pad + frac_x * usable_w;
                let len = sf(11.0 + (i % 3) as f32 * 3.0);
                let alpha = (if is_dark { 0.18 } else { 0.14 }) + (i % 3) as f32 * 0.03;
                d2d.draw_line(
                    x,
                    y,
                    x - sf(3.2),
                    y + len,
                    d2d_rgba(tint, alpha),
                    sf(1.1).max(1.0),
                );
            }
        }
        WeatherKind::Snow => {
            let tint = if is_dark {
                (235, 246, 255)
            } else {
                (90, 130, 175)
            };
            for i in 0..10 {
                let frac_x = (i as f32 + 0.4) / 10.0;
                let seed = ((i * 53) % 100) as f32 / 100.0;
                let t = (seed + phase) % 1.0;
                let y = t * band_h;
                let drift = (t * std::f32::consts::TAU + i as f32).sin() * sf(4.0);
                let x = pad + frac_x * usable_w + drift;
                let r = sf(1.6 + (i % 3) as f32 * 0.45);
                let alpha = (if is_dark { 0.24 } else { 0.18 }) + (i % 3) as f32 * 0.03;
                d2d.fill_circle(x, y, r, d2d_rgba(tint, alpha));
            }
        }
        WeatherKind::Clear | WeatherKind::Cloudy => {}
    }
}

/// Fills a soft vertical gradient area beneath a polyline curve (`HistoryChart`).
unsafe fn fill_area_under_curve(
    d2d: &DcD2d,
    pts: &[(f32, f32)],
    plot_top: f32,
    plot_bot: f32,
    accent: Rgb,
    top_alpha: f32,
) -> windows::core::Result<()> {
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_GRADIENT_STOP,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    };
    use windows_numerics::Vector2;

    if pts.len() < 2 {
        return Ok(());
    }
    unsafe {
        let geom = d2d.factory().CreatePathGeometry()?;
        let sink = geom.Open()?;
        sink.BeginFigure(
            Vector2 {
                X: pts[0].0,
                Y: pts[0].1,
            },
            D2D1_FIGURE_BEGIN_FILLED,
        );
        for &(x, y) in &pts[1..] {
            sink.AddLine(Vector2 { X: x, Y: y });
        }
        sink.AddLine(Vector2 {
            X: pts[pts.len() - 1].0,
            Y: plot_bot,
        });
        sink.AddLine(Vector2 {
            X: pts[0].0,
            Y: plot_bot,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: d2d_rgba(accent, top_alpha),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: d2d_rgba(accent, 0.0),
            },
        ];
        let collection = d2d.target().CreateGradientStopCollection(
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let brush = d2d.target().CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 {
                    X: 0.0,
                    Y: plot_top,
                },
                endPoint: Vector2 {
                    X: 0.0,
                    Y: plot_bot,
                },
            },
            None,
            &collection,
        )?;
        d2d.target().FillGeometry(&geom, &brush, None);
        Ok(())
    }
}

/// Renders a `FlyoutSpec` offscreen via the exact live Direct2D flyout painter
/// without creating a Win32 window. Returns `(width_px, height_px, bgra_pixels)`
/// in straight BGRA32 format (opaque alpha = 255) suitable for PNG export or
/// visual regression tests.
pub fn render_spec_to_bgra(
    spec: &FlyoutSpec,
    is_dark: bool,
    dpi: f32,
    hover_pt: Option<(f32, f32)>,
    border_override: Option<BorderStyle>,
) -> Option<(u32, u32, Vec<u8>)> {
    render_offscreen_state(offscreen_state(
        spec,
        is_dark,
        dpi,
        hover_pt,
        border_override,
    ))
}

pub(crate) fn offscreen_state(
    spec: &FlyoutSpec,
    is_dark: bool,
    dpi: f32,
    hover_pt: Option<(f32, f32)>,
    border_override: Option<BorderStyle>,
) -> FlyoutState<'static> {
    let safe_dpi = if dpi.is_finite() && dpi > 0.0 {
        dpi.max(0.5)
    } else {
        1.0
    };
    let s = |v: f32| (v * safe_dpi).round() as i32;
    let width_px = resolve_flyout_width_px(spec.width_dips, 1920, safe_dpi);
    let pad = s(
        if is_gallery_panel(spec) || is_screen_time_panel(spec) || is_wireless_battery_panel(spec) {
            flyout_pad_dips(spec)
        } else {
            FLYOUT_PAD_DIPS
        },
    );
    let (content_top_px, content_h_px, targets) = layout_flyout(spec, width_px, safe_dpi);
    let full = content_top_px + content_h_px + pad;
    let height_px = if clipboard_text_height(spec, safe_dpi) > 0 || is_wireless_battery_panel(spec)
    {
        panel_height_px(spec, full, safe_dpi)
    } else {
        full
    }
    .clamp(1, 1600);
    let (strip_viewport, strip_content_w_px) = image_strip_bounds(spec, width_px, safe_dpi)
        .map_or((None, 0), |(rect, width)| (Some(rect), width));
    let viewport_h_px = (height_px - content_top_px - pad).max(1);
    // The grid tooltip depends on the hovered icon, so resolve it like a live move.
    let hovered_id = hover_pt
        .filter(|_| {
            tray_grid_cells(spec).is_some()
                || is_screen_time_panel(spec)
                || has_power_mode_panel(spec)
                || is_wireless_battery_panel(spec)
        })
        .and_then(|(x, y)| {
            let point = (x as i32, y as i32);
            resolve_hit_target(&targets, None, content_top_px, viewport_h_px, 0, 0, point)
        })
        .map(|target| target.id);
    let mut border = border_override.unwrap_or_else(|| {
        BorderStyle::from_widget_settings(
            is_dark,
            &opentaskbar_core::settings::DockSettings::default(),
        )
    });
    if border_override.is_none() {
        border.glass_mode = false;
        border.glass_config.enabled = false;
        border.rgb = opentaskbar_design::active_palette(is_dark).border_rgb;
    }
    let now = Instant::now();
    let screen_time_anim = spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::ScreenTimePanel(panel) => {
            let mut anim = ScreenTimeMotion::settled(panel);
            if hovered_id.is_some() {
                anim.set_interaction(hovered_id, None, false);
            }
            Some(Box::new(anim))
        }
        _ => None,
    });
    let wireless_battery_anim = spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::WirelessBatteryPanel(panel) => {
            let mut anim = WirelessBatteryMotion::settled(panel);
            if hovered_id.is_some() {
                anim.set_interaction(hovered_id, None, None, false);
            }
            if let Some(pt) = hover_pt
                && let Some(idx) = wireless_battery_chart_index_at(spec, width_px, safe_dpi, 0, pt)
            {
                anim.set_chart_hover_idx(Some(idx));
            }
            Some(Box::new(anim))
        }
        _ => None,
    });
    FlyoutState {
        hwnd: std::ptr::null_mut(),
        tag: String::new(),
        dpi: safe_dpi,
        is_dark,
        spec: spec.clone(),
        anchor_x_px: 0,
        anchor_y_px: 0,
        edge: FlyoutEdge::Bottom,
        use_anchor_position: true,
        screen: RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        },
        width_px,
        height_px,
        x_px: 0,
        target_y_px: 0,
        slide_px: 0,
        anim_start: now,
        opacity: 1.0,
        close_from: 1.0,
        closing: false,
        animating: false,
        height_anim: None,
        suppress_blur: false,
        stays_open: false,
        base_stays_open: false,
        hook: None,
        shadow_rings: 0,
        wheel_slider: None,
        wheel_any_slider_step: None,
        on_secondary: None,
        on_live: None,
        live_update: None,
        tick_enabled: false,
        live_tick_ms: None,
        last_battery_sample: now,
        border,
        spatial_glass: None,
        dcomp_fg: None,
        buffer: None,
        icon_bitmaps: D2dIconBitmapCache::default(),
        accessible: accessible::AccessibleItems::default(),
        tray_ui: crate::flyout::model::TrayGridUi::default(),
        content_top_px,
        viewport_h_px,
        content_h_px,
        scroll_y: 0,
        strip_viewport,
        strip_content_w_px,
        strip_scroll_x: 0,
        process_bounds: process_table_bounds(spec, width_px, safe_dpi),
        process_scroll_y: 0,
        calendar_scroll: calendar::CalendarScroll::default(),
        scroll_target_y: 0.0,
        scroll_pos_y: 0.0,
        process_scroll_target_y: 0.0,
        process_scroll_pos_y: 0.0,
        strip_scroll_target_x: 0.0,
        strip_scroll_pos_x: 0.0,
        scroll_anim: false,
        scroll_frame: now,
        targets,
        tray_click: TrayClickState::default(),
        hovered_id,
        pressed_id: None,
        hover_pt,
        hover_t: HashMap::new(),
        hover_anim: false,
        hover_frame: now,
        screen_time_anim,
        screen_time_frame: now,
        power_mode_anim: power_mode_panel(spec).map(PowerModeAnimState::settled),
        wireless_battery_anim,
        wireless_battery_frame: now,
        row_drag: None,
        dragging_slider: None,
        last_slider_dispatch: None,
        editing: None,
        pending_surrogate: None,
        keyboard_index: None,
        keyboard_navigation: false,
        tracking: false,
        touch: crate::touch::TouchRecognizer::default(),
        hover_anchor: None,
        hover_left_since: None,
        prev_buttons_mask: 0,
        selected: None,
        recorded_close: false,
        done: AtomicBool::new(false),
    }
}

fn render_offscreen_state(mut state: FlyoutState<'_>) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Foundation::RECT as WinRect;
    use windows::Win32::Graphics::Gdi::HDC as WinHdc;
    let (width_px, height_px) = (state.width_px, state.height_px);
    // SAFETY: passing null screen DC creates a memory DC compatible with the primary display.
    let buffer = unsafe { DibBuffer::new(std::ptr::null_mut(), width_px, height_px)? };
    let mut d2d = DcD2d::create()?;
    let win_rc = WinRect {
        left: 0,
        top: 0,
        right: width_px,
        bottom: height_px,
    };
    // SAFETY: `buffer.dc()` is a live memory DC backed by a 32-bit top-down DIB of
    // `width_px x height_px`, and `EndDraw` always closes `BeginDraw`.
    unsafe {
        d2d.target()
            .BindDC(WinHdc(buffer.dc() as _), &win_rc)
            .ok()?;
        d2d.target().BeginDraw();
        state.paint_surface(&mut d2d, width_px, height_px, false);
        d2d.target().EndDraw(None, None).ok()?;
    }
    // SAFETY: `buffer.bits()` points to `buffer.byte_len()` valid initialized BGRA bytes.
    let raw = unsafe { std::slice::from_raw_parts(buffer.bits().cast::<u8>(), buffer.byte_len()) };
    let mut bgra = raw.to_vec();
    for px in bgra.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    drop(state);
    drop(d2d);
    Some((width_px as u32, height_px as u32, bgra))
}

/// Renders a `FlyoutSpec` offscreen and writes it as a PNG file to `path`.
pub fn render_spec_to_png_file(
    spec: &FlyoutSpec,
    is_dark: bool,
    dpi: f32,
    hover_pt: Option<(f32, f32)>,
    path: &std::path::Path,
) -> std::io::Result<()> {
    let (w, h, bgra) = render_spec_to_bgra(spec, is_dark, dpi, hover_pt, None)
        .ok_or_else(|| std::io::Error::other("Direct2D offscreen render failed"))?;
    let mut rgba = Vec::with_capacity(bgra.len());
    for px in bgra.as_chunks::<4>().0 {
        rgba.push(px[2]);
        rgba.push(px[1]);
        rgba.push(px[0]);
        rgba.push(px[3]);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let img = image::RgbaImage::from_raw(w, h, rgba)
        .ok_or_else(|| std::io::Error::other("Invalid offscreen image dimensions"))?;
    img.save_with_format(path, image::ImageFormat::Png)
        .map_err(std::io::Error::other)
}

unsafe fn paint_gallery_panel_gradient(
    d2d: &DcD2d,
    width: f32,
    height: f32,
    scene: SurfaceAtmosphere,
    dark: bool,
) -> windows::core::Result<()> {
    use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
    use windows::Win32::Graphics::Direct2D::*;
    use windows_numerics::Vector2;
    let target = d2d.target();
    let (start_rgb, end_rgb, stop_pos, end_x_ratio) = match (scene, dark) {
        (SurfaceAtmosphere::Storage(_), true) => {
            ((0x1e, 0x32, 0x33), (0x1d, 0x23, 0x29), 0.55, 0.42)
        }
        (SurfaceAtmosphere::Storage(_), false) => {
            ((0xe5, 0xf5, 0xf1), (0xf6, 0xf8, 0xfc), 0.55, 0.42)
        }
        (SurfaceAtmosphere::QuickNetworkWifi, true) => {
            ((0x20, 0x38, 0x47), (0x1d, 0x24, 0x2c), 0.55_f32, 0.42_f32)
        }
        (SurfaceAtmosphere::QuickNetworkWifi, false) => {
            ((0xe8, 0xf3, 0xf7), (0xf6, 0xf8, 0xfc), 0.55_f32, 0.42_f32)
        }
        (SurfaceAtmosphere::QuickNetworkBluetooth, true) => {
            ((0x24, 0x2c, 0x45), (0x1d, 0x21, 0x2a), 0.55_f32, 0.42_f32)
        }
        (SurfaceAtmosphere::QuickNetworkBluetooth, false) => {
            ((0xea, 0xed, 0xf8), (0xf6, 0xf8, 0xfc), 0.55_f32, 0.42_f32)
        }
        (SurfaceAtmosphere::Audio(_), true) => {
            ((0x2b, 0x29, 0x37), (0x1e, 0x21, 0x27), 0.40_f32, 0.18_f32)
        }
        (SurfaceAtmosphere::Audio(_), false) => {
            ((0xf1, 0xee, 0xf7), (0xf6, 0xf8, 0xfc), 0.40_f32, 0.18_f32)
        }
        _ => return Ok(()),
    };
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: d2d_rgba(start_rgb, 1.0),
        },
        D2D1_GRADIENT_STOP {
            position: stop_pos,
            color: d2d_rgba(end_rgb, 1.0),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: d2d_rgba(end_rgb, 1.0),
        },
    ];
    // SAFETY: `target` is live for the current BeginDraw/EndDraw pass.
    unsafe {
        let collection =
            target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let brush = target.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2::default(),
                endPoint: Vector2 {
                    X: width * end_x_ratio,
                    Y: height,
                },
            },
            None,
            &collection,
        )?;
        target.FillRectangle(&d2d_rect(0.0, 0.0, width, height), &brush);
    }
    Ok(())
}

fn builtin_motif_progress(spec: &FlyoutSpec) -> f32 {
    if !matches!(
        spec.atmosphere,
        Some(SurfaceAtmosphere::Countdown(_) | SurfaceAtmosphere::DayProgress(_))
    ) {
        return 0.0;
    }
    spec.blocks
        .iter()
        .find_map(|block| match block {
            FlyoutBlock::ProgressBar { ratio, .. } => Some(ratio.clamp(0.0, 1.0)),
            _ => None,
        })
        .unwrap_or(0.0)
}

/// Full-surface diagonal gradient matching the owner's `#weather` specification:
/// `linear-gradient(162deg, #476581 0%, #2c4257 38%, #1d2a39 78%)` in dark mode,
/// and a soft continuous sky-blue equivalent in light mode.
unsafe fn paint_weather_surface_gradient(
    d2d: &DcD2d,
    width: f32,
    height: f32,
    radius: f32,
    dark: bool,
) -> windows::core::Result<()> {
    use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
    use windows::Win32::Graphics::Direct2D::*;
    use windows_numerics::Vector2;
    let target = d2d.target();
    let stops = if dark {
        [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: d2d_rgba((0x47, 0x65, 0x81), 1.0),
            },
            D2D1_GRADIENT_STOP {
                position: 0.38,
                color: d2d_rgba((0x2c, 0x42, 0x57), 1.0),
            },
            D2D1_GRADIENT_STOP {
                position: 0.78,
                color: d2d_rgba((0x1d, 0x2a, 0x39), 1.0),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: d2d_rgba((0x1d, 0x2a, 0x39), 1.0),
            },
        ]
    } else {
        [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: d2d_rgba((0xd9, 0xe8, 0xf7), 1.0),
            },
            D2D1_GRADIENT_STOP {
                position: 0.38,
                color: d2d_rgba((0xe8, 0xf1, 0xfa), 1.0),
            },
            D2D1_GRADIENT_STOP {
                position: 0.78,
                color: d2d_rgba((0xf3, 0xf7, 0xfc), 1.0),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: d2d_rgba((0xf3, 0xf7, 0xfc), 1.0),
            },
        ]
    };
    unsafe {
        let collection =
            target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let brush = target.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 {
                    X: width * 0.30,
                    Y: 0.0,
                },
                endPoint: Vector2 {
                    X: width * 0.70,
                    Y: height,
                },
            },
            None,
            &collection,
        )?;
        let rrect = D2D1_ROUNDED_RECT {
            rect: d2d_rect(0.0, 0.0, width, height),
            radiusX: radius,
            radiusY: radius,
        };
        target.FillRoundedRectangle(&rrect, &brush);
    }
    Ok(())
}

unsafe fn paint_atmosphere_header(
    d2d: &DcD2d,
    width: f32,
    dpi: f32,
    scene: SurfaceAtmosphere,
    sky: opentaskbar_widgets::media_ambient::AmbientPalette,
    dark: bool,
    progress: f32,
) -> windows::core::Result<()> {
    use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
    use windows::Win32::Graphics::Direct2D::*;
    use windows_numerics::{Matrix3x2, Vector2};
    let target = d2d.target();
    let height = scene.header_band_dips() * dpi;
    let bounds = d2d_rect(0.0, 0.0, width, height);
    // SAFETY: the render target stays bound for the entire paint callback. All fallible
    // layer setup completes before PushLayer and the original transform is restored.
    unsafe {
        let gradient = |stops: &[D2D1_GRADIENT_STOP],
                        x,
                        y|
         -> windows::core::Result<ID2D1LinearGradientBrush> {
            let collection = target.CreateGradientStopCollection(
                stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            target.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2::default(),
                    endPoint: Vector2 { X: x, Y: y },
                },
                None,
                &collection,
            )
        };
        let stops = [0.0, 0.52, 1.0]
            .into_iter()
            .zip(sky.colors)
            .map(|(position, rgb)| D2D1_GRADIENT_STOP {
                position,
                color: d2d_rgba(rgb, 1.0),
            })
            .collect::<Vec<_>>();
        let wash = gradient(&stops, width, height)?;
        let fade = gradient(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: d2d_rgba((255, 255, 255), 1.0),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: d2d_rgba((255, 255, 255), 0.0),
                },
            ],
            0.0,
            height,
        )?;
        let layer = target.CreateLayer(None)?;
        let mut params = D2D1_LAYER_PARAMETERS {
            contentBounds: bounds,
            opacity: SurfaceAtmosphere::header_wash_alpha(dark),
            maskTransform: Matrix3x2::identity(),
            opacityBrush: std::mem::ManuallyDrop::new(Some(fade.into())),
            ..Default::default()
        };
        target.PushLayer(&params, &layer);
        target.FillRectangle(&bounds, &wash);
        target.PopLayer();
        std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
        // Only Prayer and LiveStream keep a decorative header motif;
        // Clock and Weather draw theirs beside the hero readout.
        if let SurfaceAtmosphere::DayProgress(phase) = scene {
            crate::atmosphere_motif::draw_sky_horizon_motif(
                d2d.factory(),
                target,
                width,
                height,
                dpi,
                phase,
                sky,
                dark,
                progress,
            )?;
        } else if matches!(
            scene,
            SurfaceAtmosphere::Prayer(_) | SurfaceAtmosphere::LiveStream { .. }
        ) {
            draw_header_motif_with_progress(
                d2d,
                (width - 48.0 * dpi, 48.0 * dpi),
                2.0 * dpi,
                scene,
                sky,
                dark,
                progress,
            )?;
        }
        Ok(())
    }
}

fn draw_header_motif(
    d2d: &DcD2d,
    pos: (f32, f32),
    scale: f32,
    scene: SurfaceAtmosphere,
    sky: opentaskbar_widgets::media_ambient::AmbientPalette,
    dark: bool,
) -> windows::core::Result<()> {
    draw_header_motif_with_progress(d2d, pos, scale, scene, sky, dark, 0.0)
}

fn draw_header_motif_with_progress(
    d2d: &DcD2d,
    (x, y): (f32, f32),
    scale: f32,
    scene: SurfaceAtmosphere,
    sky: opentaskbar_widgets::media_ambient::AmbientPalette,
    dark: bool,
    progress: f32,
) -> windows::core::Result<()> {
    let target = d2d.target();
    // SAFETY: the bound render target outlives its temporary transform, restored even on failure.
    unsafe {
        crate::atmosphere_motif::draw_atmosphere_motif_scaled(
            d2d.factory(),
            target,
            x,
            y,
            scale,
            false,
            scene,
            sky,
            dark,
            0.26,
            progress,
        )
    }
}
