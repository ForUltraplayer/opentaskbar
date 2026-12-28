#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or, clippy::struct_excessive_bools)]
use crate::dock::sync::TrayValidationState;
use crate::dock::vsync::VsyncRegistration;
use crate::dock::*;
use opentaskbar_core::settings::{
    ActiveIndicatorStyle, DockCornerStyle, DockShellStyle, GlassRimStyle, IconContainerStyle,
};
use std::cell::RefCell;
use std::rc::Rc;

/// Critically damped spring (`omega = 24.0, zeta = 1.0`, ~220 ms settle) so the
/// Keep Awake chip shrinks and grows smoothly without overshooting or clipping text.
pub(crate) const SPRING_AWAKE_WIDTH: opentaskbar_ui::motion::ScalarSpringParams =
    opentaskbar_ui::motion::ScalarSpringParams {
        omega: 24.0,
        zeta: 1.0,
        min_bound: 16.0,
        max_bound: 600.0,
        pos_eps: 0.2,
        vel_eps: 1.0,
    };

/// Critically damped progress spring (`0.0..=1.0`) matching [`SPRING_AWAKE_WIDTH`]
/// so icon colour and content crossfade stay locked to the chip width animation.
pub(crate) const SPRING_AWAKE_CONTENT: opentaskbar_ui::motion::ScalarSpringParams =
    opentaskbar_ui::motion::ScalarSpringParams {
        omega: 24.0,
        zeta: 1.0,
        min_bound: 0.0,
        max_bound: 1.0,
        pos_eps: 0.005,
        vel_eps: 0.02,
    };

/// Crisp, subtly under-damped spring (`zeta = 0.72`, ~260 ms settle) for the Power Mode
/// dock pill gauge needle so external mode changes feel fluid and mechanical.
pub(crate) const SPRING_POWER_NEEDLE: opentaskbar_ui::motion::ScalarSpringParams =
    opentaskbar_ui::motion::ScalarSpringParams {
        omega: 22.0,
        zeta: 0.72,
        min_bound: 0.0,
        max_bound: 1.0,
        pos_eps: 0.002,
        vel_eps: 0.015,
    };

/// Smooth spring-needle + label crossfade + width reflow for the Power Mode dock pill.
///
/// Runs strictly while visible during ~260 ms state changes; dropped on settle so resting
/// frames pay zero CPU/GPU cost.
#[derive(Clone, Debug)]
pub(crate) struct PowerModeChipAnim {
    pub(crate) from: opentaskbar_ui::chip_spec::PowerModeVisualState,
    pub(crate) to: opentaskbar_ui::chip_spec::PowerModeVisualState,
    pub(crate) target_width: f32,
    pub(crate) width_vel: f32,
    pub(crate) needle_ratio: f32,
    pub(crate) needle_vel: f32,
    pub(crate) content_t: f32,
    pub(crate) content_vel: f32,
}

impl PowerModeChipAnim {
    pub(crate) fn begin(
        from: opentaskbar_ui::chip_spec::PowerModeVisualState,
        to: opentaskbar_ui::chip_spec::PowerModeVisualState,
        current_width: f32,
        target_width: f32,
        animate: bool,
    ) -> Option<Self> {
        if !animate || !current_width.is_finite() || !target_width.is_finite() {
            return None;
        }
        if from == to && (target_width - current_width).abs() <= 0.5 {
            return None;
        }
        let content_t = if from == to { 1.0 } else { 0.0 };
        Some(Self {
            needle_ratio: from.mode.gauge_ratio(),
            needle_vel: if from.mode == to.mode && from.label != to.label {
                if to.mode.gauge_ratio() > 0.5 {
                    -4.0
                } else {
                    4.0
                }
            } else {
                0.0
            },
            from,
            to,
            target_width,
            width_vel: 0.0,
            content_t,
            content_vel: 0.0,
        })
    }

    pub(crate) fn retarget(
        &mut self,
        to: opentaskbar_ui::chip_spec::PowerModeVisualState,
        target_width: f32,
    ) {
        if target_width.is_finite() {
            self.target_width = target_width;
        }
        if to != self.to {
            self.from = self.to.clone();
            self.to = to;
            self.content_t = 0.0;
            self.content_vel = 0.0;
        }
    }

    pub(crate) fn step(&mut self, width_dips: &mut f32, dt: f32) -> bool {
        let width_moving = opentaskbar_ui::motion::step_scalar_spring(
            width_dips,
            &mut self.width_vel,
            self.target_width,
            dt,
            SPRING_AWAKE_WIDTH,
        );
        let needle_moving = opentaskbar_ui::motion::step_scalar_spring(
            &mut self.needle_ratio,
            &mut self.needle_vel,
            self.to.mode.gauge_ratio(),
            dt,
            SPRING_POWER_NEEDLE,
        );
        let content_moving = opentaskbar_ui::motion::step_scalar_spring(
            &mut self.content_t,
            &mut self.content_vel,
            1.0,
            dt,
            SPRING_AWAKE_CONTENT,
        );
        width_moving || needle_moving || content_moving
    }

    pub(crate) fn window_reserve(&self, current_width: f32) -> f32 {
        (self.target_width - current_width).max(0.0)
    }

    pub(crate) fn transition(&self) -> opentaskbar_ui::chip_spec::PowerModeChipTransition {
        opentaskbar_ui::chip_spec::PowerModeChipTransition {
            from_label: self.from.label.clone(),
            to_label: self.to.label.clone(),
            needle_ratio: self.needle_ratio.clamp(0.0, 1.0),
            progress: self.content_t.clamp(0.0, 1.0),
            from_available: self.from.available,
            available: self.to.available,
        }
    }
}

/// Smooth width + content crossfade for the Keep Awake dock chip.
///
/// Active only during the ~220 ms state change; dropped on settle so resting
/// frames pay zero CPU/GPU cost.
#[derive(Clone, Debug)]
pub(crate) struct AwakeChipTransition {
    pub(crate) from: opentaskbar_ui::chip_spec::AwakeVisualState,
    pub(crate) to: opentaskbar_ui::chip_spec::AwakeVisualState,
    pub(crate) target_width: f32,
    pub(crate) width_vel: f32,
    pub(crate) content_t: f32,
    pub(crate) content_vel: f32,
}

impl AwakeChipTransition {
    /// Starts a transition from `from` → `to` toward `target_width`.
    /// Returns `None` under reduced motion or when neither width nor content changed.
    pub(crate) fn begin(
        from: opentaskbar_ui::chip_spec::AwakeVisualState,
        to: opentaskbar_ui::chip_spec::AwakeVisualState,
        current_width: f32,
        target_width: f32,
        animate: bool,
    ) -> Option<Self> {
        if !animate || !current_width.is_finite() || !target_width.is_finite() {
            return None;
        }
        if from == to && (target_width - current_width).abs() <= 0.5 {
            return None;
        }
        let content_t = if from == to { 1.0 } else { 0.0 };
        Some(Self {
            from,
            to,
            target_width,
            width_vel: 0.0,
            content_t,
            content_vel: 0.0,
        })
    }

    /// Retargets an in-flight transition without snapping velocity.
    pub(crate) fn retarget(
        &mut self,
        to: opentaskbar_ui::chip_spec::AwakeVisualState,
        target_width: f32,
    ) {
        if target_width.is_finite() {
            self.target_width = target_width;
        }
        if to == self.from {
            std::mem::swap(&mut self.from, &mut self.to);
            self.content_t = (1.0 - self.content_t).clamp(0.0, 1.0);
            self.content_vel = -self.content_vel;
        } else if to != self.to {
            self.from = self.to.clone();
            self.to = to;
            self.content_t = 0.0;
            self.content_vel = 0.0;
        }
    }

    /// Advances displayed width and content progress by `dt`; returns `true` while moving.
    pub(crate) fn step(&mut self, width_dips: &mut f32, dt: f32) -> bool {
        let width_moving = opentaskbar_ui::motion::step_scalar_spring(
            width_dips,
            &mut self.width_vel,
            self.target_width,
            dt,
            SPRING_AWAKE_WIDTH,
        );
        let content_moving = opentaskbar_ui::motion::step_scalar_spring(
            &mut self.content_t,
            &mut self.content_vel,
            1.0,
            dt,
            SPRING_AWAKE_CONTENT,
        );
        width_moving || content_moving
    }

    /// Extra HWND width reserve needed so a growing chip never triggers per-frame `SetWindowPos`.
    pub(crate) fn window_reserve(&self, current_width: f32) -> f32 {
        (self.target_width - current_width).max(0.0)
    }

    /// Crossfade descriptor consumed by the Direct2D chip painter.
    pub(crate) fn crossfade(&self) -> opentaskbar_ui::chip_spec::AwakeChipCrossfade {
        opentaskbar_ui::chip_spec::AwakeChipCrossfade {
            from: self.from.clone(),
            to: self.to.clone(),
            progress: self.content_t.clamp(0.0, 1.0),
        }
    }
}

/// Compact snapshot of the Wireless & Bluetooth Batteries chip state used to
/// detect level changes, appearance changes, and plug-in transitions without
/// polling or permanent background repaints.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WirelessChipSnapshot {
    /// `None` on a chip whose parts the user arranged; it has no appearance to fade in.
    pub(crate) appearance: Option<opentaskbar_core::settings::WirelessBatteryAppearance>,
    pub(crate) count: usize,
    pub(crate) ratios: [f32; 6],
    pub(crate) charging: [bool; 6],
}

impl WirelessChipSnapshot {
    /// `None` when nothing on the chip can move, as on an arranged one without its bars.
    pub(crate) fn from_spec(spec: &opentaskbar_ui::chip_spec::WidgetChipSpec) -> Option<Self> {
        use opentaskbar_ui::chip_look::{ChipLookData, MAX_COMPOSED_METRICS};
        use opentaskbar_ui::chip_spec::WidgetChipSpec;

        let WidgetChipSpec::Bluetooth {
            appearance,
            tier,
            devices,
        } = spec.unstyled()
        else {
            return None;
        };
        let (appearance, shown) = match spec.body() {
            WidgetChipSpec::Bluetooth { .. } => {
                let (shown, _, _) = opentaskbar_ui::chip_spec::bluetooth_visible_selection(
                    *appearance,
                    *tier,
                    devices,
                );
                (Some(appearance.resolved()), shown)
            }
            WidgetChipSpec::Styled {
                data: ChipLookData::Composed(chip),
                ..
            } if chip.parts.contains(&settings::ChipPart::Graph) => {
                let mut shown = opentaskbar_ui::chip_spec::bluetooth_priority_order(devices);
                shown.truncate(MAX_COMPOSED_METRICS);
                (None, shown)
            }
            _ => return None,
        };
        let mut ratios = [0.0_f32; 6];
        let mut charging = [false; 6];
        for (slot, &dev_idx) in shown.iter().take(6).enumerate() {
            let dev = &devices[dev_idx];
            ratios[slot] =
                if dev.state == opentaskbar_ui::chip_spec::WirelessChipState::Disconnected {
                    0.0
                } else {
                    (dev.percent.min(100) as f32) / 100.0
                };
            charging[slot] = dev.state == opentaskbar_ui::chip_spec::WirelessChipState::Charging;
        }
        Some(Self {
            appearance,
            count: shown.len().min(6),
            ratios,
            charging,
        })
    }
}

/// Bounded spring + single-pass charging sheen transition for the Wireless &
/// Bluetooth Batteries dock chip. Automatically settles and drops to `None` so
/// the taskbar never repaints permanently while charging or idle.
#[derive(Clone, Debug)]
pub(crate) struct WirelessChipTransition {
    pub(crate) ratios: [f32; 6],
    pub(crate) ratio_vels: [f32; 6],
    pub(crate) target_ratios: [f32; 6],
    pub(crate) switch_alpha: f32,
    pub(crate) switch_vel: f32,
    /// Remaining single-pass charging sheen timer (`0.0..=1.8s`), or `None` when settled.
    pub(crate) sheen_elapsed: Option<f32>,
}

const WIRELESS_CHARGE_SHEEN_SECS: f32 = 1.6;
const SPRING_WIRELESS_FILL: opentaskbar_ui::motion::ScalarSpringParams =
    opentaskbar_ui::motion::MotionPreset::Fluid.spring(0.0, 1.0, 0.002, 0.008);
const SPRING_WIRELESS_SWITCH: opentaskbar_ui::motion::ScalarSpringParams =
    opentaskbar_ui::motion::MotionPreset::Snappy.spring(0.0, 1.0, 0.004, 0.015);

impl WirelessChipTransition {
    pub(crate) fn begin(
        prev: &WirelessChipSnapshot,
        next: &WirelessChipSnapshot,
        trigger_sheen: bool,
        animate: bool,
    ) -> Option<Self> {
        if !animate {
            return None;
        }
        let appearance_changed = prev.appearance != next.appearance;
        let fades_in = appearance_changed && next.appearance.is_some();
        let plugged_in = (0..next.count).any(|i| next.charging[i] && !prev.charging[i]);
        let ratios_changed = !appearance_changed
            && prev.count == next.count
            && (0..next.count).any(|i| (prev.ratios[i] - next.ratios[i]).abs() > 0.005);
        let any_charging = (0..next.count).any(|i| next.charging[i]);
        let run_sheen = any_charging && (plugged_in || trigger_sheen);
        if !fades_in && !ratios_changed && !run_sheen {
            return None;
        }
        let start_ratios = if appearance_changed || prev.count != next.count {
            next.ratios
        } else {
            prev.ratios
        };
        Some(Self {
            ratios: start_ratios,
            ratio_vels: [0.0; 6],
            target_ratios: next.ratios,
            switch_alpha: if fades_in { 0.0 } else { 1.0 },
            switch_vel: 0.0,
            sheen_elapsed: run_sheen.then_some(0.0),
        })
    }

    pub(crate) fn retarget(
        &mut self,
        prev: &WirelessChipSnapshot,
        next: &WirelessChipSnapshot,
        trigger_sheen: bool,
    ) {
        if prev.appearance != next.appearance && next.appearance.is_some() {
            self.switch_alpha = 0.0;
            self.switch_vel = 0.0;
        }
        self.target_ratios = next.ratios;
        let plugged_in = (0..next.count).any(|i| next.charging[i] && !prev.charging[i]);
        let any_charging = (0..next.count).any(|i| next.charging[i]);
        if any_charging && (plugged_in || trigger_sheen) {
            self.sheen_elapsed = Some(0.0);
        } else if !any_charging {
            self.sheen_elapsed = None;
        }
    }

    /// Advances springs and bounded charging sheen by `dt`; returns `true` while active.
    pub(crate) fn step(&mut self, dt: f32) -> bool {
        let mut active = false;
        for i in 0..6 {
            active |= opentaskbar_ui::motion::step_scalar_spring(
                &mut self.ratios[i],
                &mut self.ratio_vels[i],
                self.target_ratios[i],
                dt,
                SPRING_WIRELESS_FILL,
            );
        }
        if self.switch_alpha < 0.999 || self.switch_vel.abs() > 0.015 {
            active |= opentaskbar_ui::motion::step_scalar_spring(
                &mut self.switch_alpha,
                &mut self.switch_vel,
                1.0,
                dt,
                SPRING_WIRELESS_SWITCH,
            );
        }
        if let Some(elapsed) = self.sheen_elapsed.as_mut() {
            *elapsed += dt.clamp(0.0, 0.05);
            if *elapsed >= WIRELESS_CHARGE_SHEEN_SECS {
                self.sheen_elapsed = None;
            } else {
                active = true;
            }
        }
        active
    }

    pub(crate) fn paint_state(&self) -> opentaskbar_ui::chip_spec::WirelessChipMotionState {
        opentaskbar_ui::chip_spec::WirelessChipMotionState {
            ratios: self.ratios,
            switch_alpha: self.switch_alpha.clamp(0.0, 1.0),
            charge_sheen: self
                .sheen_elapsed
                .map(|e| (e / WIRELESS_CHARGE_SHEEN_SECS).clamp(0.0, 1.0)),
        }
    }
}

/// Bounded eased step for the analog clock's second hand.
///
/// Advances in 6 discrete 30 ms steps driven by `WakeSource::ClockHand`, so
/// each wall-clock second settles in ~180 ms with zero continuous timer or
/// dock relayout.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ClockHandMotion {
    last_second: Option<u8>,
    step: u8,
}

impl ClockHandMotion {
    pub(crate) const STEPS: u8 = 6;
    pub(crate) const STEP_INTERVAL: Duration = Duration::from_millis(30);

    /// True when `observe` needs the caller's live motion-policy check: only
    /// when a second is present and either a step is in flight or the second
    /// differs from the last observed one.
    pub(crate) fn needs_motion_check(self, second: Option<u8>) -> bool {
        second.is_some_and(|s| self.active() || self.last_second != Some(s % 60))
    }

    /// Records the latest second shown by the clock chip. Returns `true` only
    /// when a new eased glide started (consecutive second with `animate`).
    pub(crate) fn observe(&mut self, second: Option<u8>, animate: bool) -> bool {
        let Some(second) = second.map(|s| s % 60) else {
            self.last_second = None;
            self.step = 0;
            return false;
        };
        if self.last_second == Some(second) {
            if !animate {
                self.finish();
            }
            return false;
        }
        let consecutive = self
            .last_second
            .is_some_and(|prev| (prev + 1) % 60 == second);
        self.last_second = Some(second);
        if animate && consecutive {
            self.step = 1;
            true
        } else {
            self.step = 0;
            false
        }
    }

    /// Advances to the next easing step; returns `true` while more steps remain.
    pub(crate) fn advance(&mut self) -> bool {
        if !self.active() {
            return false;
        }
        self.step += 1;
        if self.step >= Self::STEPS {
            self.step = 0;
            false
        } else {
            true
        }
    }

    pub(crate) fn finish(&mut self) {
        self.step = 0;
    }

    pub(crate) fn active(self) -> bool {
        self.step > 0 && self.step < Self::STEPS
    }

    pub(crate) fn step(self) -> u8 {
        self.step
    }

    /// Trailing angular lag in degrees (`6 * (1 - step/STEPS)^3`), or `0.0` once finished.
    pub(crate) fn lag_degrees(self) -> f32 {
        if !self.active() {
            return 0.0;
        }
        let remaining = 1.0 - f32::from(self.step) / f32::from(Self::STEPS);
        6.0 * remaining * remaining * remaining
    }
}

pub struct WidgetVisual {
    pub(crate) order_token: String,
    pub(crate) id: String,
    pub(crate) slide_x: f32,
    pub(crate) slide_vel_x: f32,
    pub(crate) width_dips: f32,
    /// Part of `width_dips` that expanded details take after the chip itself.
    pub(crate) tail_dips: f32,
    pub(crate) awake_state: Option<opentaskbar_ui::chip_spec::AwakeVisualState>,
    pub(crate) awake_anim: Option<AwakeChipTransition>,
    pub(crate) power_mode_state: Option<opentaskbar_ui::chip_spec::PowerModeVisualState>,
    pub(crate) power_mode_anim: Option<PowerModeChipAnim>,
    pub(crate) wireless_state: Option<WirelessChipSnapshot>,
    pub(crate) wireless_anim: Option<WirelessChipTransition>,
    pub(crate) clock_hand: ClockHandMotion,
    pub(crate) bg: VisualNode,
    pub(crate) media_ambient: Option<Box<MediaAmbientVisuals>>,
    pub(crate) live_ambient: Option<Box<DockLiveAmbient>>,
    pub(crate) node: VisualNode,
    /// Persistent chip surface reused in place whenever pixel dimensions match.
    pub(crate) surface: Option<dcomp::OwnedSurface>,
    pub(crate) last_key: String,
    pub(crate) glass_hover: Option<GlassChipHover>,
    /// The chip content runs a compositor opacity pulse (AI quota reset alert);
    /// static opacity updates leave `node` alone until it stops.
    pub(crate) pulsing: bool,
    /// Rotating group this chip takes turns in.
    pub(crate) rotation_group: Option<usize>,
}

impl WidgetVisual {
    pub(crate) fn set_chip_opacity(&self, opacity: f32) {
        if !self.pulsing {
            self.node.set_opacity(opacity);
        }
    }
}

/// A live chip follows its foreground during scrolling, dragging and layout changes.
/// Keep the mesh in local coordinates, independent of the Media session's dock layer.
pub(crate) struct DockLiveAmbient {
    pub(crate) anchor: VisualNode,
    pub(crate) mesh: MediaAmbientVisuals,
}

impl DockLiveAmbient {
    pub(crate) fn new(dcomp: &DcompEngine, foreground: &VisualNode) -> Option<Box<Self>> {
        let anchor = dcomp.create_node().ok()?;
        // SAFETY: both visuals and the shared transform belong to the same UI-thread device.
        unsafe {
            anchor.visual.SetTransform(&foreground.transform).ok()?;
        }
        let mesh = MediaAmbientVisuals::new(dcomp)?;
        anchor.add_child(&mesh.clip_node);
        Some(Box::new(Self { anchor, mesh }))
    }
}

/// Compositor-driven 3-layer mesh gradient visuals shared by Media and live cards.
/// Clipped strictly to the chip's rounded card bounds; supports 600 ms palette crossfades
/// without accumulating COM visuals or redrawing per frame.
pub(crate) struct MediaAmbientVisuals {
    pub(crate) clip_node: VisualNode,
    pub(crate) clip: windows::Win32::Graphics::DirectComposition::IDCompositionRectangleClip,
    pub(crate) prev_group: VisualNode,
    pub(crate) prev_blobs: [VisualNode; 3],
    pub(crate) curr_group: VisualNode,
    pub(crate) curr_blobs: [VisualNode; 3],
    pub(crate) curr_surfaces: [Option<IDCompositionSurface>; 3],
    pub(crate) bound_palette: Option<crate::widgets::media_ambient::AmbientPalette>,
    pub(crate) bound_mode: crate::widgets::media_ambient::AmbientRenderMode,
    pub(crate) bound_size_px: (u32, u32),
}

impl MediaAmbientVisuals {
    pub(crate) fn new(dcomp: &DcompEngine) -> Option<Self> {
        let clip_node = dcomp.create_node().ok()?;
        let clip = dcomp.create_rect_clip().ok()?;
        clip_node.set_clip(&clip);
        clip_node.hide();

        let prev_group = dcomp.create_node().ok()?;
        let curr_group = dcomp.create_node().ok()?;
        prev_group.set_opacity(0.0);
        curr_group.set_opacity(0.0);

        let prev_blobs = [
            dcomp.create_node().ok()?,
            dcomp.create_node().ok()?,
            dcomp.create_node().ok()?,
        ];
        let curr_blobs = [
            dcomp.create_node().ok()?,
            dcomp.create_node().ok()?,
            dcomp.create_node().ok()?,
        ];
        for blob in &prev_blobs {
            prev_group.add_child(blob);
        }
        for blob in &curr_blobs {
            curr_group.add_child(blob);
        }
        clip_node.add_child(&prev_group);
        clip_node.add_child(&curr_group);

        Some(Self {
            clip_node,
            clip,
            prev_group,
            prev_blobs,
            curr_group,
            curr_blobs,
            curr_surfaces: [None, None, None],
            bound_palette: None,
            bound_mode: crate::widgets::media_ambient::AmbientRenderMode::Disabled,
            bound_size_px: (0, 0),
        })
    }

    pub(crate) fn release_surfaces(&mut self) {
        for i in 0..3 {
            self.curr_blobs[i].set_content(None);
            self.prev_blobs[i].set_content(None);
            self.curr_surfaces[i] = None;
        }
        self.bound_palette = None;
        self.bound_size_px = (0, 0);
    }

    pub(crate) fn hide_and_pause(&mut self) {
        self.clip_node.hide();
        self.prev_group.set_opacity(0.0);
        self.curr_group.set_opacity(0.0);
        for blob in self.curr_blobs.iter().chain(self.prev_blobs.iter()) {
            // Clear cached matrix so compositor-driven element animations are always replaced
            // by a static matrix even if the blob previously sat at the same origin.
            blob.state.matrix.set(None);
            blob.set_transform(1.0, 1.0, 0.0, 0.0);
        }
        self.release_surfaces();
        self.bound_mode = crate::widgets::media_ambient::AmbientRenderMode::Disabled;
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sync_and_position(
        &mut self,
        dcomp: &DcompEngine,
        palette: Option<crate::widgets::media_ambient::AmbientPalette>,
        mode: crate::widgets::media_ambient::AmbientRenderMode,
        x_px: f32,
        y_px: f32,
        w_px: f32,
        h_px: f32,
        radius_px: f32,
    ) {
        self.sync_and_position_with_radii(
            dcomp, palette, mode, x_px, y_px, w_px, h_px, radius_px, radius_px,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sync_and_position_with_radii(
        &mut self,
        dcomp: &DcompEngine,
        palette: Option<crate::widgets::media_ambient::AmbientPalette>,
        mode: crate::widgets::media_ambient::AmbientRenderMode,
        x_px: f32,
        y_px: f32,
        w_px: f32,
        h_px: f32,
        top_radius_px: f32,
        bottom_radius_px: f32,
    ) {
        use crate::widgets::media_ambient::{
            AMBIENT_BLOB_EDGE_PX, AMBIENT_CROSSFADE_SECS, AmbientRenderMode,
        };

        let Some(palette) = palette.filter(|_| mode.is_active()) else {
            self.hide_and_pause();
            return;
        };

        let size_px = (w_px.round().max(1.0) as u32, h_px.round().max(1.0) as u32);
        DcompEngine::update_rounded_clip_rect(
            &self.clip,
            0.0,
            0.0,
            w_px.max(1.0),
            h_px.max(1.0),
            top_radius_px,
            bottom_radius_px,
        );
        self.clip_node.set_transform(1.0, 1.0, x_px, y_px);

        let palette_changed = self.bound_palette != Some(palette);
        let size_changed = self.bound_size_px != size_px;
        let mode_changed = self.bound_mode != mode;

        if palette_changed {
            let had_prev = self.bound_palette.is_some() && self.bound_mode.is_active();
            let prev_alpha = self.bound_mode.opacity();
            // Move current surfaces to previous layer for a 600 ms crossfade without allocating
            // extra visual nodes.
            for i in 0..3 {
                if let Some(old_surf) = self.curr_surfaces[i].take() {
                    self.prev_blobs[i].set_content(Some(&old_surf));
                }
                if let Ok(new_surf) = dcomp.create_ambient_blob_surface(palette.colors[i]) {
                    self.curr_blobs[i].set_content(Some(&new_surf));
                    self.curr_surfaces[i] = Some(new_surf);
                }
            }
            if had_prev && mode.is_animated() {
                dcomp.animate_node_opacity(
                    &self.prev_group,
                    prev_alpha,
                    0.0,
                    AMBIENT_CROSSFADE_SECS,
                );
                dcomp.animate_node_opacity(
                    &self.curr_group,
                    0.0,
                    mode.opacity(),
                    AMBIENT_CROSSFADE_SECS,
                );
            } else {
                self.prev_group.set_opacity(0.0);
                self.curr_group.set_opacity(mode.opacity());
            }
            self.bound_palette = Some(palette);
        } else if mode_changed {
            self.prev_group.set_opacity(0.0);
            for prev_blob in &self.prev_blobs {
                prev_blob.set_content(None);
            }
            self.curr_group.set_opacity(mode.opacity());
        }

        if palette_changed || size_changed || mode_changed {
            let edge = AMBIENT_BLOB_EDGE_PX as f32;
            let blob_w = (w_px * 0.92).max(h_px * 1.45);
            let blob_h = (h_px * 2.15).max(blob_w * 0.62);
            let sx = blob_w / edge;
            let sy = blob_h / edge;
            let period = match mode {
                AmbientRenderMode::Animated { cycle_secs, .. } => Some(cycle_secs),
                AmbientRenderMode::Static { .. } | AmbientRenderMode::Disabled => None,
            };
            const LAYERS: [(f32, f32, f32, f32, f32, f32); 3] = [
                (0.24, 0.34, 0.22, 0.20, 0.0, 66.0),
                (0.76, 0.64, 0.20, 0.22, 120.0, 210.0),
                (0.50, 0.48, 0.24, 0.18, 240.0, 312.0),
            ];
            for (i, &(bx, by, ax, ay, px_deg, py_deg)) in LAYERS.iter().enumerate() {
                let base_x = w_px * bx - blob_w * 0.5;
                let base_y = h_px * by - blob_h * 0.5;
                let amp_x = w_px * ax;
                let amp_y = h_px * ay;
                dcomp.apply_ambient_blob_motion(
                    &self.curr_blobs[i],
                    base_x,
                    base_y,
                    amp_x,
                    amp_y,
                    sx,
                    sy,
                    period,
                    px_deg,
                    py_deg,
                );
                if palette_changed {
                    self.prev_blobs[i].set_transform(sx, sy, base_x, base_y);
                }
            }
            self.bound_size_px = size_px;
            self.bound_mode = mode;
        }
    }
}

pub(crate) struct GlassChipHover {
    pub(crate) size_px: (u32, u32),
    pub(crate) radius_px: f32,
    pub(crate) from: f32,
    pub(crate) target: f32,
    pub(crate) started: Instant,
}

/// One folder stack drawn as its own native folder icon.
pub struct StackVisual {
    pub(crate) order_token: String,
    pub(crate) path: String,
    pub(crate) slide_x: f32,
    pub(crate) slide_vel_x: f32,
    pub(crate) label: String,
    /// Hover/press backdrop (inside the pill clip).
    pub(crate) bg: VisualNode,
    /// Folder icon (in the headroom-capable scroll container so magnification
    /// can lift it above the pill).
    pub(crate) icon: VisualNode,
    /// Glyph artwork child of `icon`; `icon` itself is a transform-only group.
    pub(crate) glyph: VisualNode,
    /// Silhouette-halo child of `icon`, behind `glyph` (empty unless the
    /// loaded icon is a single-colour glyph fighting the pill tone).
    pub(crate) backdrop: VisualNode,
    pub(crate) bound_source: String,
    pub(crate) bound_has_icon: bool,
    pub(crate) bound_surface_gen: u64,
    pub(crate) scale: f32,
    pub(crate) scale_velocity: f32,
    pub(crate) press_scale: f32,
    pub(crate) press_vel: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeEdge {
    Left,
    Right,
    /// Side docks resize vertically by dragging their top/bottom edge.
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug)]
pub struct ScrollMetrics {
    pub(crate) vp_left: f32,
    pub(crate) vp_right: f32,
    pub(crate) max_scroll: f32,
    pub(crate) offset: f32,
    pub(crate) shell_start_x: f32,
    pub(crate) apps_start_x: f32,
    pub(crate) right_anchor_x: f32,
    /// Extra shift of the widgets and trailing group past the apps
    /// (`DockContentAlignment::Split`); `0` for every other alignment.
    pub(crate) widgets_shift: f32,
    pub(crate) can_scroll_left: bool,
    pub(crate) can_scroll_right: bool,
}

/// Computes full-pill horizontal scroll viewport & non-overlapping shell/apps/widgets layout.
/// `vp_left..vp_right` sits flush inside the dock pill (`pill_left + 1 .. pill_left + pill_w - 1`),
/// with `CONTENT_EDGE_PAD_DIPS` inner padding on both ends. Content width comes from the same
/// [`content_strip_width`] helper as pill auto-sizing (#185).
#[cfg(test)]
pub fn compute_scroll_metrics(
    vp_left: f32,
    vp_right: f32,
    apps_w: f32,
    right_w: f32,
    shell_w: f32,
    scroll_offset: f32,
    alignment: DockContentAlignment,
) -> ScrollMetrics {
    compute_scroll_metrics_with_edge_pad(
        (vp_left, vp_right),
        apps_w,
        right_w,
        shell_w,
        scroll_offset,
        alignment,
        CONTENT_EDGE_PAD_DIPS,
    )
}

pub(crate) fn compute_scroll_metrics_with_edge_pad(
    (vp_left, vp_right): (f32, f32),
    apps_w: f32,
    right_w: f32,
    shell_w: f32,
    scroll_offset: f32,
    alignment: DockContentAlignment,
    edge_pad: f32,
) -> ScrollMetrics {
    let vp_w = (vp_right - vp_left).max(1.0);
    let content_w =
        layout::content_strip_width_with_edge_pad(shell_w, apps_w, right_w, 0.0, edge_pad);
    let max_scroll = (content_w - vp_w).max(0.0);
    let offset = scroll_offset.clamp(0.0, max_scroll);
    // The strip is one contiguous run: `[shell][apps][widgets] | [trail]`.
    // `content_alignment` positions that *whole* run inside a pill wider than
    // its content (fixed/percent width, or a dragged custom width). Shifting
    // only the trailing anchor split the slack into a bogus gap between the
    // last widget and the trail divider plus a second gap right of the Recycle
    // Bin. A content-fitted pill has no slack, so Start stays at the inner
    // edge there; a scrolling strip always starts at the edge. `Split`
    // instead puts the slack between the apps and the widgets group.
    let (strip_shift, widgets_shift) = if max_scroll > 0.5 {
        (0.0, 0.0)
    } else {
        content_alignment_offset(vp_w, content_w, alignment)
    };
    let shell_start_x = vp_left + edge_pad - offset + strip_shift;
    let apps_start_x = shell_start_x + shell_w;
    let right_anchor_x = if max_scroll > 0.5 {
        vp_left + content_w - edge_pad - offset
    } else {
        (vp_left + content_w - edge_pad + strip_shift + widgets_shift).min(vp_right - edge_pad)
    };
    ScrollMetrics {
        vp_left,
        vp_right,
        max_scroll,
        offset,
        shell_start_x,
        apps_start_x,
        right_anchor_x,
        widgets_shift,
        can_scroll_left: max_scroll > 0.5 && offset > 1.0,
        can_scroll_right: max_scroll > 0.5 && offset < max_scroll - 1.0,
    }
}

/// Pill width that exactly holds a content strip plus both viewport insets
/// (P0-4). Shared by window sizing, live pill geometry and the tests.
pub fn pill_width_for_content(content_strip_w: f32) -> f32 {
    (content_strip_w + VIEWPORT_INSET_DIPS * 2.0).max(160.0)
}

/// Scroll viewport inside a pill: flush with its rounded edges, 1 DIP inset.
pub fn pill_viewport(pill_left: f32, pill_w: f32) -> (f32, f32) {
    let vp_left = pill_left + VIEWPORT_INSET_DIPS;
    let vp_right = (pill_left + pill_w - VIEWPORT_INSET_DIPS).max(vp_left + 1.0);
    (vp_left, vp_right)
}

pub fn scroll_min_pill_width_with(profile: layout::SizeProfile) -> f32 {
    (profile.cell * 2.5 + 36.0).max(160.0)
}

/// DIPs to exclude from the content clip on the left/right edge while the
/// matching scroll chevron is visible (the chevron band is `SCROLL_EDGE_W_DIPS`).
pub fn scroll_chevron_insets(can_scroll_left: bool, can_scroll_right: bool) -> (f32, f32) {
    let band = |shown: bool| if shown { SCROLL_EDGE_W_DIPS } else { 0.0 };
    (band(can_scroll_left), band(can_scroll_right))
}

/// Zeroes the corner radii on a clip edge that was inset for a scroll chevron.
pub fn square_inset_clip_corners(clip: &IDCompositionRectangleClip, left: bool, right: bool) {
    unsafe {
        if left {
            let _ = clip.SetTopLeftRadiusX2(0.0);
            let _ = clip.SetTopLeftRadiusY2(0.0);
            let _ = clip.SetBottomLeftRadiusX2(0.0);
            let _ = clip.SetBottomLeftRadiusY2(0.0);
        }
        if right {
            let _ = clip.SetTopRightRadiusX2(0.0);
            let _ = clip.SetTopRightRadiusY2(0.0);
            let _ = clip.SetBottomRightRadiusX2(0.0);
            let _ = clip.SetBottomRightRadiusY2(0.0);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ResizeDragState {
    pub(crate) edge: ResizeEdge,
    pub(crate) start_screen_x: i32,
    pub(crate) start_screen_y: i32,
    pub(crate) start_width_dips: f32,
}

/// System-wide appearance the dock surfaces are painted for. High contrast can switch on,
/// off or to another theme without changing the light/dark mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SystemAppearance {
    pub(crate) is_dark: bool,
    /// High contrast text/background pair.
    pub(crate) system_colors: Option<(design::Rgb, design::Rgb)>,
    /// Whether the system hands out the live backdrop: the transparency effects switch
    /// is on and energy saver, which suspends those effects, is off.
    pub(crate) transparency: bool,
}

impl SystemAppearance {
    pub(crate) fn read(theme: AppTheme) -> Self {
        Self {
            is_dark: resolve_is_dark(theme),
            system_colors: crate::platform::win32::forced_window_colors(),
            transparency: live_backdrop_available(),
        }
    }
}

pub(crate) use crate::design::windows_palette::live_backdrop_available;

pub fn resolve_is_dark(theme: AppTheme) -> bool {
    match theme {
        AppTheme::Dark => true,
        AppTheme::Light => false,
        AppTheme::System | AppTheme::Unknown => crate::design::windows_palette::system_is_dark(),
    }
}

pub use opentaskbar_ui::chip_spec::ShellButton;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BounceKind {
    Launch,
    Restore,
}

/// Item a middle-button press landed on, hit-tested from the press
/// coordinates so the release can demand the same target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MiddlePressTarget {
    TrayPin(usize),
    Widget(String),
    App(usize),
}

/// Icon identity of one member of a collapsed app group, in group order.
/// The dock mosaic draws the first four members; the flyout lists them all.
#[derive(Clone, Debug, Default)]
pub(crate) struct GroupMemberIcon {
    pub(crate) launch_path: String,
    pub(crate) aumid: Option<String>,
    pub(crate) icon_source: String,
    pub(crate) icon_candidates: Vec<String>,
    pub(crate) rep_hwnd: Option<isize>,
    pub(crate) label: String,
}

#[derive(Clone)]
pub struct DockSlot {
    pub(crate) key: String,
    pub(crate) pinned: bool,
    pub(crate) label: String,
    pub(crate) launch_path: String,
    pub(crate) aumid: Option<String>,
    pub(crate) icon_source: String,
    pub(crate) icon_candidates: Vec<String>,
    pub(crate) rep_hwnd: Option<isize>,
    pub(crate) windows: Vec<PreviewItem>,
    pub(crate) is_foreground: bool,
    pub(crate) scale: f32,
    pub(crate) scale_velocity: f32,
    pub(crate) slide_x: f32,
    pub(crate) slide_vel_x: f32,
    pub(crate) press_scale: f32,
    pub(crate) press_vel: f32,
    pub(crate) bounce_started: Option<Instant>,
    pub(crate) bounce_kind: BounceKind,
    pub(crate) open_started: Option<Instant>,
    pub(crate) close_started: Option<Instant>,
    /// Lengths of this slot's arrival and departure animations.
    pub(crate) open_duration: Duration,
    pub(crate) close_duration: Duration,
    pub(crate) indicator_presence: f32,
    pub(crate) indicator_presence_vel: f32,
    pub(crate) indicator_active: f32,
    pub(crate) indicator_active_vel: f32,
    /// 4.5s attention pulse animation triggered by `HSHELL_FLASH`.
    pub(crate) attention_started: Option<Instant>,
    /// Static amber attention highlight retained after pulse finishes until focused or closed.
    pub(crate) attention_active: bool,
    /// Off phase of the app's own flash: with animations off the highlight
    /// follows it (`HSHELL_FLASH` lights it, the `HSHELL_REDRAW` between two
    /// flashes dims it), so it blinks in step with Windows instead of hopping.
    pub(crate) attention_dimmed: bool,
    /// `EVENT_SYSTEM_ALERT` count merged with window-title unread counts.
    pub(crate) alert_badge: u32,
    /// Notification badge count painted on the icon (`UNREAD_DOT_BADGE` = compact red dot).
    pub(crate) badge: u32,
    /// When `Some(gidx)`, this slot represents `settings.app_groups[gidx]`
    /// as an adaptive mosaic of its first four members (see
    /// `group_mosaic_cells`); empty for ordinary slots.
    pub(crate) group_index: Option<usize>,
    pub(crate) group_members: Vec<GroupMemberIcon>,
    /// Stable id of the app group this slot was collapsed from (`""` when the
    /// slot is not a group slot). Set together with `group_index` by
    /// `collapse_app_groups`; unlike the index it survives group reordering.
    pub(crate) group_id: String,
    pub(crate) secondary_icon_source: Option<String>,
    /// Precomputed [`slots::slot_icon_key`] for this poll. Slots are rebuilt
    /// every poll and these fields never mutate afterwards, so the key cannot go
    /// stale; computing it here removes a `format!` per slot per frame in draw.
    pub(crate) icon_key: Option<String>,
}

impl DockSlot {
    pub(crate) fn hwnds(&self) -> Vec<usize> {
        self.windows.iter().map(|w| w.hwnd).collect()
    }

    /// Whether the amber attention highlight is drawn right now.
    pub(crate) fn attention_lit(&self) -> bool {
        self.attention_active && !self.attention_dimmed
    }

    pub(crate) fn is_exiting(&self) -> bool {
        !self.pinned && self.close_started.is_some()
    }

    pub(crate) fn exit_finished(&self, now: Instant) -> bool {
        self.is_exiting() && close_progress(self.close_started, self.close_duration, now) >= 1.0
    }

    pub(crate) fn layout_fraction(&self, now: Instant) -> f32 {
        if self.is_exiting() {
            // The cell collapses on `Fluid`, starting with the `Gentle` shrink.
            1.0 - close_layout_progress(self.close_started, self.close_duration, now)
        } else if self.open_started.is_some() {
            cubic_ease_out(open_progress(self.open_started, self.open_duration, now))
        } else {
            1.0
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DragState {
    pub(crate) idx: usize,
    pub(crate) shift_at_press: bool,
    pub(crate) start_x: f32,
    pub(crate) start_cross: f32,
    pub(crate) current_x: f32,
    pub(crate) grab_offset_x: f32,
    pub(crate) active: bool,
    /// True while the global popup owns the visible app ghost outside the
    /// source Dock HWND. The source composition ghost is hidden in that state
    /// to keep exactly one visible app ghost during cross-monitor drags.
    pub(crate) ghost_external: bool,
    /// Pinned slot whose center 40% merge zone the pointer is currently inside.
    pub(crate) merge_candidate: Option<usize>,
    /// Confirmed merge target after holding inside the center 40% zone for ~220ms.
    pub(crate) merge_target: Option<usize>,
}

/// One order transaction for all movable content. Pointer targets are measured
/// once, before magnification or landing animations can change their geometry.
pub(crate) struct ContentOrderDrag {
    pub(crate) source: layout::ContentItem,
    pub(crate) pointer_x: f32,
    pub(crate) scroll_offset: f32,
    pub(crate) cells: Vec<layout::ContentCell>,
    pub(crate) visible: Vec<String>,
    pub(crate) spans: Vec<(f32, f32)>,
    pub(crate) from: usize,
    pub(crate) target: usize,
    pub(crate) preview: Option<Vec<String>>,
    /// Follow and lift springs of the dragged item, shared by every drag kind.
    pub(crate) physics: DragPhysics,
    /// Reused `(item, center)` buffer of the FLIP pass on each swap.
    pub(crate) centers: Vec<(layout::ContentItem, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidgetDragState {
    pub(crate) origin_x: f32,
    /// Cross-axis press coordinate: a widget dragged off a Dock toward another
    /// surface (or another edge) moves mostly across the Dock's axis.
    pub(crate) origin_cross: f32,
    pub(crate) current_x: f32,
    pub(crate) grab_offset_x: f32,
    pub(crate) active: bool,
    pub(crate) from_index: usize,
}

/// Press on the background-apps group (pinned tray icons + tray button),
/// armed until the pointer travels past the drag threshold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrayDragState {
    pub(crate) origin_x: f32,
    pub(crate) current_x: f32,
    pub(crate) grab_offset_x: f32,
    pub(crate) active: bool,
}

/// Pointer-owned seek on the Media chip's timeline row, mapped in dock client coordinates so
/// the drag keeps tracking the pointer when it leaves the chip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaScrubState {
    pub(crate) chip_main_start: f32,
    pub(crate) fit: f32,
    pub(crate) bar: crate::widgets::MediaSeekBar,
}

impl MediaScrubState {
    pub(crate) fn ratio_at(self, main: f32) -> f32 {
        self.bar.ratio_at((main - self.chip_main_start) / self.fit)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StackDragState {
    pub(crate) origin_x: f32,
    pub(crate) current_x: f32,
    pub(crate) grab_offset_x: f32,
    pub(crate) active: bool,
    pub(crate) from_index: usize,
}

/// One extra mosaic cell (members 3 and 4) of a group slot: a transform
/// group holding a silhouette-halo child behind its glyph, mirroring the
/// primary/secondary icon structure.
#[derive(Clone, Default)]
pub(crate) struct MosaicCellVisual {
    pub(crate) icon: Option<VisualNode>,
    pub(crate) glyph: Option<VisualNode>,
    pub(crate) backdrop: Option<VisualNode>,
    pub(crate) bound_source: String,
    pub(crate) bound_has_icon: bool,
    pub(crate) bound_surface_gen: u64,
}

pub struct SlotVisuals {
    pub bg: Option<VisualNode>,
    pub(crate) active_tile: Option<VisualNode>,
    pub(crate) attention_tile: Option<VisualNode>,
    pub(crate) secondary_icon: Option<VisualNode>,
    /// Glyph artwork child of `secondary_icon`; the parent is a group.
    pub(crate) secondary_glyph: Option<VisualNode>,
    /// Silhouette-halo child of `secondary_icon`, behind its glyph.
    pub(crate) secondary_backdrop: Option<VisualNode>,
    /// Mosaic cells for group members 3 and 4 (index 0 = 3rd member).
    pub(crate) mosaic_cells: Vec<MosaicCellVisual>,
    pub(crate) icon: VisualNode,
    /// Glyph artwork child of `icon`; the parent is a transform-only group
    /// so glyph and halo share every transform/opacity update.
    pub(crate) icon_glyph: VisualNode,
    /// Silhouette-halo child of `icon`, behind `icon_glyph`.
    pub(crate) icon_backdrop: VisualNode,
    pub(crate) dot: VisualNode,
    pub(crate) dot_clip: Option<IDCompositionRectangleClip>,
    pub(crate) badge: Option<VisualNode>,
    pub(crate) badge_count: u32,
    pub(crate) group_overflow_badge: Option<VisualNode>,
    pub(crate) group_overflow_badge_count: usize,
    /// App overlay icon bound to `badge`: `(OverlayIcon::id, surface px)`.
    pub(crate) badge_overlay: Option<(u64, u32)>,
    pub(crate) bound_source: String,
    pub(crate) bound_has_icon: bool,
    pub(crate) bound_surface_gen: u64,
    pub(crate) bound_secondary_source: String,
    pub(crate) bound_secondary_has_icon: bool,
    pub(crate) bound_secondary_surface_gen: u64,
    pub(crate) bound_dot_state: u8,
    pub(crate) fading: bool,
}

pub struct TrayPinVisual {
    pub(crate) bg: VisualNode,
    pub(crate) icon: VisualNode,
    /// Glyph artwork child of `icon`; the parent is a group.
    pub(crate) glyph: VisualNode,
    /// Silhouette-halo child of `icon`, behind `glyph`.
    pub(crate) backdrop: VisualNode,
    pub(crate) source: String,
    /// `tray::live_pin_surface_key` for `source`, refreshed only when the pin
    /// changes: the per-frame lookup must not format a key every frame.
    pub(crate) live_key: String,
    pub(crate) has_icon: bool,
    pub(crate) bound_surface_gen: u64,
    pub(crate) label: String,
    pub(crate) hover_scale: f32,
    pub(crate) hover_vel: f32,
    pub(crate) press_scale: f32,
    pub(crate) press_vel: f32,
}

pub struct TooltipCache {
    pub(crate) text: String,
    pub(crate) width_dips: f32,
    pub(crate) height_dips: f32,
}

#[derive(Clone)]
pub struct LoadedIconSurface {
    pub(crate) surface: IDCompositionSurface,
    /// Actual physical pixel edge of `surface` used to scale DirectComposition transforms.
    pub(crate) surface_px: u32,
    /// Target physical pixel bucket requested when loading this entry (prevents
    /// re-fetch loops when a smaller fallback surface is substituted).
    pub(crate) requested_px: u32,
    pub(crate) generation: u64,
    /// When > 0, a lower-priority cached fallback candidate is displayed while
    /// higher-priority candidates `candidates[..upgrade_prefix_len]` still qualify
    /// for background extraction/upgrade.
    pub(crate) upgrade_prefix_len: usize,
    /// Source pixels, kept only so the glyph halo can be rebuilt when the
    /// pill tone flips; the glyph tone itself is decided once, here at load.
    pub(crate) raw: Option<RawIcon>,
    /// Single-colour glyph classification of `raw`, computed once at load.
    pub(crate) tone: opentaskbar_platform::icon_cache::GlyphTone,
    /// Halo currently built for `tone` against the dock's pill tone.
    pub(crate) backdrop_halo: Option<dcomp::GlyphHalo>,
    /// Silhouette-halo surface behind the glyph (separate layer, same size).
    pub(crate) backdrop: Option<IDCompositionSurface>,
    /// Appearance currently shown by `surface` (or settled when styling failed).
    pub(crate) look: opentaskbar_platform::icon_style::IconLook,
}

#[derive(Debug, PartialEq, Eq)]
pub enum IconCacheProbe<T> {
    PrimaryHit(T),
    FallbackHit {
        surface: T,
        upgrade_prefix_len: usize,
    },
    Miss,
}

pub fn probe_cached_icon_candidates<T>(
    candidates: &[String],
    mut lookup: impl FnMut(&str) -> Option<T>,
) -> IconCacheProbe<T> {
    for (idx, cand) in candidates.iter().enumerate() {
        if let Some(surface) = lookup(cand) {
            return if idx == 0 {
                IconCacheProbe::PrimaryHit(surface)
            } else {
                IconCacheProbe::FallbackHit {
                    surface,
                    upgrade_prefix_len: idx,
                }
            };
        }
    }
    IconCacheProbe::Miss
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconRetryState {
    pub(crate) attempts: u8,
    pub(crate) next_retry: Instant,
    pub(crate) signature: Vec<String>,
}

pub fn icon_retry_backoff(attempts: u8) -> Duration {
    let idx = usize::from(attempts.saturating_sub(1)).min(ICON_RETRY_BACKOFF_MS.len() - 1);
    Duration::from_millis(ICON_RETRY_BACKOFF_MS[idx])
}

impl IconRetryState {
    /// Whether the failure still belongs to an icon with these sources. Failures cover all
    /// candidates or the leading ones that were still open.
    pub(crate) fn applies_to(&self, candidates: &[String], source: &str) -> bool {
        if candidates.is_empty() {
            self.signature.iter().all(|spec| spec == source)
        } else {
            candidates.starts_with(&self.signature)
        }
    }

    pub(crate) fn should_attempt(
        existing: Option<&Self>,
        signature: &[String],
        now: Instant,
    ) -> bool {
        let Some(state) = existing else {
            return true;
        };
        if state.signature != signature {
            return true;
        }
        state.attempts <= ICON_RETRY_MAX_ATTEMPTS && now >= state.next_retry
    }

    /// Whether an icon that ran out of retries and still shows nothing gets another try.
    pub(crate) fn blank_retry_due(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.next_retry) >= ICON_BLANK_RETRY_INTERVAL
    }

    pub(crate) fn record_failure(
        existing: Option<&Self>,
        signature: Vec<String>,
        now: Instant,
    ) -> Self {
        let prev_attempts = existing
            .filter(|state| state.signature == signature)
            .map_or(0, |state| state.attempts);
        let attempts = prev_attempts.saturating_add(1);
        Self {
            attempts,
            next_retry: now + icon_retry_backoff(attempts),
            signature,
        }
    }
}

pub struct IconLoadRequest {
    pub(crate) key: String,
    pub(crate) candidates: Vec<String>,
    pub(crate) rep_hwnd: Option<isize>,
    pub(crate) size_px: u32,
    pub(crate) look: opentaskbar_platform::icon_style::IconLook,
}

pub struct IconLoadResult {
    pub(crate) key: String,
    pub(crate) signature: Vec<String>,
    pub(crate) requested_px: u32,
    /// The icon and the rank of the candidate that supplied it.
    pub(crate) icon: Option<(usize, RawIcon)>,
}

pub type IconResultQueue = Arc<Mutex<Vec<IconLoadResult>>>;
pub type FolderSnapshotQueue = Arc<Mutex<Vec<FolderSnapshotResult>>>;
pub type DipRect = (f32, f32, f32, f32);

pub(crate) struct KeyboardFocusSurface {
    pub(crate) width_px: u32,
    pub(crate) height_px: u32,
    pub(crate) margin_px: u32,
    pub(crate) stroke_px: u32,
    pub(crate) radius_px: u32,
    pub(crate) color: crate::design::Rgb,
    pub(crate) surface: IDCompositionSurface,
}

#[derive(Default)]
pub(crate) struct HoverScratch {
    pub(crate) apps: Vec<f32>,
    pub(crate) stacks: Vec<f32>,
    pub(crate) cells: Vec<layout::PlacedCell>,
}

#[derive(Default)]
pub(crate) struct FrameScratch {
    pub(crate) hover: HoverScratch,
    pub(crate) widths: Vec<f32>,
    pub(crate) merge_spans: Vec<(f32, f32)>,
    pub(crate) app_centers: Vec<f32>,
    pub(crate) stack_rects: Vec<DipRect>,
    pub(crate) widget_rects: Vec<(usize, DipRect)>,
    pub(crate) placed_cells: Vec<layout::PlacedCell>,
}

impl FrameScratch {
    pub(crate) fn reset(&mut self, slots: usize, start: f32, stacks: usize) {
        self.app_centers.clear();
        self.app_centers.resize(slots, start);
        self.stack_rects.clear();
        self.stack_rects.resize(stacks, DipRect::default());
        self.widget_rects.clear();
    }
}

/// Dock invalidation generations, one per class of change.
///
/// The classes stay separate instead of sharing one revision:
///
/// - **property** - matrix / opacity / clip / content of an existing visual.
///   [`VisualNode`](crate::dock::dcomp::VisualNode) deduplicates these against
///   its own last-applied state and `DcompEngine::dirty` drives the single
///   commit, so property changes need no generation and never bump layout.
/// - **paint** - static surface content (colours, materials, text). Owned by
///   the paint keys: `DockWidgetVisual::last_key` and
///   `DockState::theme_painted_generation`.
/// - **layout** - anything that feeds `FrameGeometry`: pill geometry, cell
///   widths, icon scales or slides, scroll offset. Consumed by [`HitTestKey`].
/// - **structure** - topology changes (add / remove / reorder). Implies a
///   layout change, is consumed by [`HitTestKey`] and the tree sync, and
///   clears the paint keys because the visuals are recreated.
#[derive(Default)]
pub(crate) struct Invalidation {
    layout: std::cell::Cell<u64>,
    structure: std::cell::Cell<u64>,
}

impl Invalidation {
    pub(crate) fn layout(&self) -> u64 {
        self.layout.get()
    }

    pub(crate) fn structure(&self) -> u64 {
        self.structure.get()
    }

    /// A geometry, text-metric or layout input changed.
    pub(crate) fn invalidate_layout(&self) {
        crate::dock::dcomp::counters::record(crate::dock::dcomp::counters::Counter::LayoutRevision);
        self.layout.set(self.layout.get().wrapping_add(1));
    }

    /// Visual-tree topology changed; geometry changed with it.
    pub(crate) fn invalidate_structure(&self) {
        crate::dock::dcomp::counters::record(
            crate::dock::dcomp::counters::Counter::StructureRevision,
        );
        self.structure.set(self.structure.get().wrapping_add(1));
        self.invalidate_layout();
    }
}

/// Identity of the layout state a cached hit-test frame was computed from.
/// Only the layout and structure generations participate: property and paint
/// changes cannot move a hit-test cell. The counts and scroll values catch
/// structural changes that arrive without a redraw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HitTestKey {
    pub(crate) layout: u64,
    pub(crate) structure: u64,
    pub(crate) slots: usize,
    pub(crate) stacks: usize,
    pub(crate) widgets: usize,
    pub(crate) scroll_offset: u32,
    pub(crate) scroll_target: u32,
}

/// Reusable working set for read-only hit tests. Kept apart from
/// [`DockState::frame_scratch`], which the VSync draw path takes by value.
#[derive(Default)]
pub(crate) struct HitTestCache {
    pub(crate) scratch: FrameScratch,
    pub(crate) frame: Option<crate::dock::sync::FrameGeometry>,
    pub(crate) key: Option<HitTestKey>,
    /// Folder-stack placement for `hit_stack`, kept apart from the cached
    /// frame's cells so the two never overwrite each other.
    pub(crate) stack_cells: Vec<layout::PlacedCell>,
    pub(crate) stack_rects: Vec<DipRect>,
}

thread_local! {
    /// Session suspension shared by every dock on this UI thread. A rebuild
    /// creates a fresh [`DockState`]; without this it would forget that the
    /// session is locked and keep drawing (and spending GPU recovery budget).
    static SESSION_SUSPENSION: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((false, false)) };
}

/// `(session_locked, display_off)` last reported to any dock on this thread.
pub(crate) fn session_suspension() -> (bool, bool) {
    SESSION_SUSPENSION.with(std::cell::Cell::get)
}

pub(crate) fn set_session_suspension(session_locked: bool, display_off: bool) {
    SESSION_SUSPENSION.with(|state| state.set((session_locked, display_off)));
}

/// Run/park flag shared by the shared VSync producer and the dock's UI thread.
///
/// `active` is the same run flag the producer used to guard with a
/// `(Mutex<bool>, Condvar)`; an atomic keeps the per-frame check and the UI
/// thread's update lock-free. The shared producer parks on its own condvar,
/// which the dock wakes through its `VsyncRegistration`.
pub(crate) struct AnimSignal {
    active: AtomicBool,
}

impl AnimSignal {
    pub(crate) fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Sets the run/park flag. The producer is woken through its registration.
    pub(crate) fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Release);
    }
}

pub struct DockState {
    pub(crate) content_order_cache: RefCell<layout::ContentOrderCache>,
    pub(crate) tray_order_cache: RefCell<Option<(Vec<String>, bool)>>,
    pub(crate) frame_scratch: FrameScratch,
    /// Slot-width buffer reused by read-only live geometry helpers, so pointer
    /// hit tests and cell placement do not allocate a fresh `Vec` per event.
    pub(crate) width_scratch: RefCell<Vec<f32>>,
    /// Reusable scratch and last frame for read-only hit tests.
    pub(crate) hit_test: RefCell<HitTestCache>,
    /// Bounded child BUTTON windows exposing the visible dock content and
    /// shell surfaces to MSAA/UIA; synced from the shared frame placement.
    pub(crate) accessible: RefCell<DockAccessibleElements>,
    /// Layout and topology generations; a cached hit-test frame is only reused
    /// while both are unchanged (see [`Invalidation`]).
    pub(crate) invalidation: Invalidation,
    /// Reusable fisheye-target scratch for the settled-motion query, so
    /// `has_dock_motion` never allocates.
    pub(crate) hover_scratch: RefCell<HoverScratch>,
    pub(crate) hwnd: usize,
    pub(crate) monitor: MonitorInfo,
    pub(crate) all_monitors: Vec<MonitorInfo>,
    pub(crate) dpi: f32,
    pub(crate) is_dark: bool,
    /// High contrast pair the current surfaces were painted in.
    pub(crate) system_colors: Option<(design::Rgb, design::Rgb)>,
    /// Transparency effects switch the current surfaces were painted for.
    pub(crate) system_transparency: bool,
    pub(crate) reload_msg: u32,
    pub(crate) settings: DockSettings,
    /// The on-disk snapshot `settings` was loaded from or last written as. Dock writes
    /// merge their edits onto the file's current state against this baseline, so edits
    /// another window persisted in the meantime are not overwritten.
    pub(crate) settings_baseline: DockSettings,
    /// Set when the settings file was rejected at load time. The dock then runs on
    /// defaults for the session and refuses to write them over the recoverable file.
    pub(crate) settings_unreadable: Option<opentaskbar_core::settings::UnreadableSettings>,
    /// Stamp of the settings file as this dock last wrote it. A reload that finds
    /// the same stamp applies `settings_baseline` instead of reading the bytes back.
    pub(crate) saved_settings_stamp: Option<(u64, Option<std::time::SystemTime>)>,
    /// Sanitized once per settings snapshot; animation frames only read this copy.
    pub(crate) icon_animations: opentaskbar_core::settings::IconAnimationSettings,
    pub(super) genie: Option<super::genie::Transition>,
    /// Reusable per-dock Genie overlay (swap chain + DComp visual) to avoid
    /// allocating/destroying a full-screen surface on every click. Released
    /// after an idle period, on suspension and when Genie is disabled.
    pub(super) genie_overlay: Option<super::genie::PooledOverlay>,
    /// Cached effective geometry/density for this monitor.
    pub(crate) effective: EffectiveMetrics,
    pub(crate) pins: Vec<PinnedApp>,
    pub(crate) slots: Vec<DockSlot>,
    /// Window snapshot from the last async `sync_slots` call, reused by auto-hide overlap checks.
    pub(crate) running_windows: Vec<RunningWindow>,
    /// Stable, unfiltered inventory. Each dock projects its own monitor scope from it.
    /// Copy-on-write: docks share one list until a dock prunes or graces a window.
    pub(crate) window_inventory: WindowSnapshot,
    /// Raw previous enumeration pass, used to ignore one-pass window flaps.
    pub(crate) window_snapshot_previous: WindowSnapshot,
    /// Worker replies to `enumerate_windows_async`; the UI thread only drains them.
    pub(crate) window_snapshot_rx: Option<mpsc::Receiver<WindowSnapshot>>,
    pub(crate) window_snapshot_in_flight: bool,
    /// A creation event arrived while an enumeration was already in flight.
    pub(crate) window_snapshot_dirty: bool,
    pub(crate) last_window_snapshot: Option<Instant>,
    /// Creation → short follow-up scan chain (drives `TIMER_WINDOW_CREATION`).
    pub(crate) window_creation_follow_up: layout::WindowCreationFollowUp,
    /// When the latest creation signal arrived; used only for latency telemetry.
    pub(crate) window_creation_signaled_at: Option<Instant>,
    /// Mouse-driven chip rebuilds collapse into one per frame budget.
    pub(crate) last_widget_refresh: Option<Instant>,
    /// Secondary docks either mirror the main strip or reserve a light shelf.
    pub(crate) is_secondary: bool,
    pub(crate) clipboard_history_listener_registered: bool,
    /// Foreground WinEvent hook feeding Screen Time (primary dock only; `None` when off).
    pub(crate) screen_time_hook: Option<opentaskbar_platform::screen_time::ForegroundHookGuard>,
    pub(crate) light_strip: bool,
    pub(crate) appbar_registered: bool,
    /// Reason/tag passed to `appbar::register` so shutdown removes the same
    /// AppBar instance (light shelf vs #178 mirror dock).
    pub(crate) appbar_reason: &'static str,
    pub(crate) appbar_recovery_pending: bool,
    pub(crate) appbar_recovery_attempts: u8,
    pub(crate) taskbar_start_retries: u8,
    /// Last per-monitor AppBar `(edge, rect)` committed for this dock so
    /// unrelated settings reloads do not spam redundant `SHAppBarMessage` calls.
    /// Last successfully submitted request, used to avoid repeating a reservation
    /// when Explorer adjusts the assigned rectangle. The assigned rect is logged separately.
    pub(crate) last_monitor_appbar: Option<(u32, RECT)>,
    pub(crate) dcomp: DcompEngine,
    pub(crate) spatial_glass: Option<design::spatial_glass::SpatialGlassHost>,
    pub(crate) pill: PillNodes,
    pub pill_tray: Option<PillNodes>,
    pub(crate) icon_bubble: Option<OwnedSurface>,
    pub(crate) active_tile: Option<OwnedSurface>,
    /// Amber tile behind an icon whose app asks for attention (any indicator style).
    pub(crate) attention_tile: Option<OwnedSurface>,
    pub(crate) shell_bgs: [VisualNode; ShellButton::ALL.len()],
    pub(crate) shell_icons: [VisualNode; ShellButton::ALL.len()],
    /// Long-lived glyph surfaces behind `shell_icons`, repainted in place on a
    /// theme change instead of being reallocated per frame.
    pub(crate) shell_icon_surfs: [OwnedSurface; ShellButton::ALL.len()],
    /// Actual device-pixel edge of the bound shell glyph surfaces (Start,
    /// Search, Task View, Notification Center, and tray chevron), including bubble scaling when active.
    pub(crate) shell_glyph_surf_px: u32,
    pub(crate) shell_bg_hover: OwnedSurface,
    pub(crate) shell_bg_press: OwnedSurface,
    pub(crate) divider: VisualNode,
    /// Surface shared by `divider` and `widget_divider`, repainted in place.
    pub(crate) divider_surf: OwnedSurface,
    pub(crate) scroll_container: VisualNode,
    pub(crate) scroll_clip: IDCompositionRectangleClip,
    pub(crate) keyboard_focus_scroll_node: VisualNode,
    /// Children attached to the dock root, the pill strip and the scroll
    /// strip, kept in z-order so a rebuild applies only the structural delta.
    pub(crate) root_children: AttachedChildren,
    pub(crate) pill_scroll_children: AttachedChildren,
    pub(crate) scroll_children: AttachedChildren,
    /// Rounded capsule clip matching the dock pill inner geometry for widgets and pill-bound
    /// controls so overflowing cards never poke past the pill's rounded corners.
    pub(crate) pill_scroll_container: VisualNode,
    pub(crate) pill_scroll_clip: IDCompositionRectangleClip,
    pub(crate) keyboard_focus_pill_node: VisualNode,
    pub(crate) keyboard_focus_surface: Option<KeyboardFocusSurface>,
    pub(crate) scroll_prev_node: VisualNode,
    pub(crate) scroll_next_node: VisualNode,
    pub(crate) scroll_prev_surf: OwnedSurface,
    pub(crate) scroll_prev_hover_surf: OwnedSurface,
    pub(crate) scroll_next_surf: OwnedSurface,
    pub(crate) scroll_next_hover_surf: OwnedSurface,
    pub(crate) widget_divider: VisualNode,
    pub(crate) tray_bg: VisualNode,
    pub(crate) tray_node: VisualNode,
    /// Surface behind `tray_node`, repainted in place on a theme change.
    pub(crate) tray_surf: OwnedSurface,
    pub(crate) tray_pin_visuals: Vec<TrayPinVisual>,
    /// Backdrop shown only when the shell style puts icons in bubbles.
    pub(crate) bin_bg: VisualNode,
    pub(crate) bin_node: VisualNode,
    /// Start of the Recycle Bin's click effect.
    pub(crate) bin_bounce_started: Option<Instant>,
    /// The last frame drew the Recycle Bin translucent.
    pub(crate) bin_fading: bool,
    pub(crate) bin_empty_surf: Option<IDCompositionSurface>,
    pub(crate) bin_full_surf: Option<IDCompositionSurface>,
    /// Inputs of the current Recycle Bin surfaces; icon extraction and paint
    /// are skipped while this matches.
    pub(crate) bin_paint_key: Option<(u32, u32, bool)>,
    pub(crate) bin_empty_surf_px: f32,
    pub(crate) bin_full_surf_px: f32,
    pub(crate) bin_is_full: bool,
    pub(crate) widget_visuals: Vec<WidgetVisual>,
    /// One temporary surface key shared by sequential chip repaints.
    pub(crate) widget_key_scratch: String,
    /// Visibility rules, rotating groups and hover expansion of the widget chips.
    pub(crate) personal: super::personalize::PersonalState,
    /// One native folder icon per `settings.stack_folders` entry (none on a light strip).
    pub(crate) stack_visuals: Vec<StackVisual>,
    /// Shared in-memory folder snapshot cache (zero synchronous `read_dir` on hover/click).
    pub(crate) folder_snapshots: FolderSnapshotCache,
    pub(crate) pending_folder_snapshots: FolderSnapshotQueue,
    /// `imageres.dll,-3` folder icon used until a stack's own icon resolves.
    pub(crate) folder_fallback_surf: Option<IDCompositionSurface>,
    /// Inputs of `folder_fallback_surf`; re-extracted only when they change.
    pub(crate) folder_fallback_key: Option<(u32, u32)>,
    pub(crate) hovered_stack: Option<usize>,
    pub(crate) pressed_stack: Option<usize>,
    /// Pointer x while over the folder stacks (in-place magnification only).
    pub(crate) stack_hover_x: Option<f32>,
    /// Declared before `widget_runtime` so the islands (which hold a
    /// `dynamic_island::SharedRuntime` into it) are destroyed first on drop.
    pub(crate) dynamic_island: Option<dynamic_island::DynamicIslandManager>,
    /// The single widget runtime shared with every Dynamic Island. Boxed so its
    /// address stays stable while `DockState` moves.
    pub(crate) widget_runtime: Box<WidgetRuntime>,
    /// Active multi-instance descriptor cache. It is owned by this dock, so
    /// instance IDs survive a refresh without a process-global lock or leak.
    pub(crate) widget_instance_cache: RefCell<widgets::registry::WidgetInstanceCache>,
    pub(crate) overflow_runtime_settings: Option<(Vec<String>, DockSettings)>,
    pub(crate) overflow_last_check: Option<Instant>,
    /// Main dock only: Core Audio push notifications for the default output volume.
    pub(crate) volume_watcher: Option<crate::platform::volume_watch::VolumeWatcher>,
    pub(crate) power_mode_watcher: Option<crate::platform::power_mode::PowerModeWatcher>,
    /// ShrinkPriority compaction factor per widget while the dock overflows.
    pub(crate) widget_shrink: HashMap<String, f32>,
    /// Current ambient-mode dim level (`1.0` = full opacity).
    pub(crate) ambient_opacity: f32,
    /// OLED care inputs sampled on the 2 s widget tick.
    pub(crate) oled_low_battery: bool,
    pub(crate) oled_night_light: bool,
    /// Start of the burn-in shift cycle and the last applied shift.
    pub(crate) burn_in_epoch: Instant,
    pub(crate) burn_in_applied: (i32, i32),
    /// Resolved pill corner radius (user override > theme-pack `DockRadius` > profile),
    /// shared by the pill surfaces, the glass host and the scroll clip.
    pub(crate) pill_radius_dips: f32,
    pub(crate) show_desktop_corner: Option<ShowDesktopCorner>,
    /// The dock's first DirectComposition frame has been committed. Auxiliary
    /// windows are created only after this so they cannot delay it.
    pub(crate) startup_frame_painted: bool,
    /// Corner creation was already tried after the first frame; a failed
    /// `CreateWindowEx` must not be retried on every frame.
    pub(crate) startup_corner_attempted: bool,
    /// Windows hidden by the last Show Desktop action on this dock. HWND/PID
    /// pairs plus a class identity are retained so a recycled handle cannot be
    /// restored accidentally.
    pub(crate) show_desktop_hidden: Vec<super::genie::HiddenWindow>,
    /// Remaining windows in the current Show Desktop Genie batch.
    pub(crate) show_desktop_pending: Vec<super::genie::HiddenWindow>,
    /// Window currently owned by the Show Desktop Genie batch, if any.
    pub(crate) show_desktop_current: Option<super::genie::HiddenWindow>,
    /// Window that was foreground before the operation; restored last.
    pub(crate) show_desktop_foreground: Option<(usize, u32)>,
    /// Whether the pending batch restores windows instead of minimizing them.
    pub(crate) show_desktop_restoring: bool,
    /// Monitor identity that owns the current Show Desktop restore set.
    pub(crate) show_desktop_restore_monitor_key: String,
    /// Whether the current restore set spans all monitors.
    pub(crate) show_desktop_restore_all_monitors: bool,
    /// Monitor and scope waiting for a fresh worker snapshot before minimization.
    pub(crate) show_desktop_snapshot_pending: Option<super::genie::ShowDesktopRequest>,
    /// A snapshot was already in flight when Show Desktop was clicked, so one
    /// follow-up worker pass is required before using the result.
    pub(crate) show_desktop_snapshot_force_refresh: bool,
    pub(crate) dot_active: OwnedSurface,
    pub(crate) dot_attention: OwnedSurface,
    pub(crate) badge_dot_surf: OwnedSurface,
    pub(crate) icon_surfaces: HashMap<String, LoadedIconSurface>,
    /// Bumped whenever the icon caches' key sets change, so a prune may be
    /// skipped only while the entire cache state is unchanged.
    pub(crate) icon_cache_epoch: u64,
    /// Revision of the inputs `prune_icon_surfaces` last ran with.
    pub(crate) last_icon_prune: Option<u64>,
    pub(crate) next_icon_surface_gen: u64,
    pub(crate) icon_retries: HashMap<String, IconRetryState>,
    pub(crate) fallback_surfaces: HashMap<String, (u64, IDCompositionSurface)>,
    pub(crate) in_flight_icons: HashSet<String>,
    pub(crate) pending_icons: IconResultQueue,
    pub(crate) icon_styles: crate::dock::sync::icon_styles::IconStyleSync,
    pub(crate) slot_visuals: Vec<SlotVisuals>,
    pub(crate) drag_ghost: VisualNode,
    pub(crate) drag_ghost_source: Option<(String, u64)>,
    pub(crate) tooltip_node: VisualNode,
    pub(crate) tooltip_cache: Option<TooltipCache>,
    pub(crate) preview: Option<Rc<RefCell<PreviewPopup>>>,
    pub(crate) preview_pending_idx: Option<usize>,
    pub(crate) drag_hover: Option<super::drag_hover::Target>,
    pub(crate) hover_mouse_x: Option<f32>,
    pub(crate) hovered_idx: Option<usize>,
    pub(crate) hovered_shell: Option<ShellButton>,
    pub(crate) hovered_tray: bool,
    pub(crate) hovered_tray_pin: Option<usize>,
    pub(crate) active_tray_pins: Vec<String>,
    pub(crate) fallback_tray_pins: Vec<String>,
    pub(crate) tray_refresh_rx: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    /// What the last tray validation saw; decides when the next one is due.
    pub(crate) tray_validation: TrayValidationState,
    /// A pinned tray icon on display lost its owner window.
    pub(crate) tray_pin_owner_gone: bool,
    pub(crate) tray_live_labels: HashMap<String, String>,
    pub(crate) hovered_bin: bool,
    pub(crate) hovered_widget: Option<String>,
    pub(crate) hovered_widget_sub: Option<u8>,
    /// Widget whose 350 ms hover-intent timer is currently armed.
    pub(crate) hover_intent_armed_for: Option<String>,
    /// Hover intent fired; the rich flyout is opened on the next message-loop step.
    pub(crate) hover_flyout_pending: Option<String>,
    /// A flyout owns the UI thread; hover must not arm/open a second one.
    pub(crate) hover_flyout_open: bool,
    /// Widget whose pointer capture must be released on `WM_LBUTTONUP`.
    pub(crate) hover_capture_id: Option<String>,
    pub(crate) hovered_scroll: Option<bool>,
    pub(crate) hovered_resize: Option<ResizeEdge>,
    pub(crate) pressed_idx: Option<usize>,
    pub(crate) pressed_shell: Option<ShellButton>,
    /// Start-menu state sampled on pointer down (cached, no UI-thread EnumWindows).
    /// The open/close decision is made from this snapshot alone on pointer up.
    pub(crate) pressed_shell_start_was_open: bool,
    /// Search flyout state sampled on pointer down so a second click dismisses
    /// Search instead of reopening it after Windows light-dismisses on focus loss.
    pub(crate) pressed_shell_search_was_open: bool,
    /// Last real application foreground before Start opened. A Start window that
    /// is foreground at press time is never stored as a restore target.
    pub(crate) start_restore_hwnd: usize,
    /// Foreground application captured before any flyout takes focus; restored
    /// when the flyout is dismissed (`DockFlyout` focus lifecycle).
    pub(crate) flyout_focus_return: usize,
    /// Debounce stamp for the Start toggle (open + immediate close race).
    pub(crate) start_toggle_last: Option<Instant>,
    pub(crate) pressed_tray: bool,
    pub(crate) pressed_tray_pin: Option<String>,
    pub(crate) pressed_middle_tray_pin: Option<String>,
    pub(crate) last_tray_click: Option<String>,
    pub(crate) tray_double_press: bool,
    pub(crate) pressed_bin: bool,
    pub(crate) pressed_widget: Option<String>,
    /// Per-provider watch of the 5-hour quota reset moment.
    pub(crate) ai_reset_watches: Vec<(&'static str, crate::widgets::telemetry::AiResetWatch)>,
    /// AI usage chips blinking after a quota reset until clicked.
    pub(crate) ai_reset_alerts: Vec<&'static str>,
    pub(crate) pressed_scroll: Option<bool>,
    pub(crate) drag: Option<DragState>,
    pub(super) edit: edit_mode::EditMode,
    pub(super) edit_root: VisualNode,
    pub(super) edit_under: VisualNode,
    pub(super) edit_shadow: VisualNode,
    pub(crate) widget_drag: Option<WidgetDragState>,
    pub(crate) tray_drag: Option<TrayDragState>,
    pub(crate) media_scrub: Option<MediaScrubState>,
    pub(crate) stack_drag: Option<StackDragState>,
    pub(crate) content_order_drag: Option<ContentOrderDrag>,
    pub(crate) incoming_widget_gap: Option<usize>,
    /// A dropped or cancelled item lowering into its cell.
    pub(crate) landing: Option<Landing>,
    /// An item drag moved since the last frame applied its pointer.
    pub(crate) drag_pointer_dirty: bool,
    pub(crate) resize_drag: Option<ResizeDragState>,
    /// Stable layout token of the current keyboard focus target.
    pub(crate) keyboard_focus: Option<String>,
    /// App hover state created by keyboard focus, cleared when focus leaves that app.
    pub(crate) keyboard_hovered_app: Option<usize>,
    /// Cached peak magnification scale for the current hover session.
    pub(crate) session_max_scale: f32,
    /// Resting scroll metrics frozen when a hover session starts, so the fisheye
    /// targets (rest centers) cannot drift while the strip magnifies. Cleared on
    /// mouse leave / layout changes and once the arch has fully decayed.
    pub(crate) hover_rest_sm: Option<ScrollMetrics>,
    /// Pairs `WH_MOUSE_LL`-routed wheel notches with their `WM_MOUSEWHEEL` twins.
    pub(crate) wheel_dedup: layout::WheelDedup,
    /// Last foreground window outside OpenTaskbar (Keyboard Layout widget target).
    pub(crate) keyboard_target_hwnd: usize,
    /// Fisheye scale/velocity of the shell glyphs (Start/Search/TaskView/NotificationCenter).
    /// They share the app-icon spring and gate but have their own spring state.
    pub(crate) shell_scales: [f32; ShellButton::ALL.len()],
    pub(crate) shell_velocities: [f32; ShellButton::ALL.len()],
    pub(crate) shell_press_scales: [f32; ShellButton::ALL.len()],
    pub(crate) shell_press_vels: [f32; ShellButton::ALL.len()],
    /// Trailing button (Tray / Recycle Bin) hover and tactile press springs.
    pub(crate) tray_hover_scale: f32,
    pub(crate) tray_hover_vel: f32,
    pub(crate) tray_press_scale: f32,
    pub(crate) tray_press_vel: f32,
    pub(crate) bin_hover_scale: f32,
    pub(crate) bin_hover_vel: f32,
    pub(crate) bin_press_scale: f32,
    pub(crate) bin_press_vel: f32,
    /// Last applied scroll-chevron inset state so `square_inset_clip_corners` marks dirty only on change.
    pub(crate) last_scroll_clip_inset: (bool, bool),
    /// Current close-watcher interval in ms (`None` = disarmed, `Some(50)` = fast
    /// transition/close-animation cadence, `Some(1000)` = steady-state 1 Hz fallback cadence).
    pub(crate) window_close_timer_ms: Option<u32>,
    /// Coalesced timer deadlines for the periodic UI wake sources.
    pub(crate) wakes: super::wake_scheduler::WakeScheduler,
    /// Threadpool-timer delivery used only while the USER timer cannot be armed.
    pub(crate) wake_fallback: Option<super::wake_scheduler::WakeFallback>,
    /// Deadline until which the close watcher stays at `WINDOW_CLOSE_FAST_MS`.
    pub(crate) window_close_fast_until: Option<Instant>,
    /// When each living tracked window was first seen hidden.
    pub(crate) window_hidden_since: HashMap<usize, Instant>,
    /// Group keys of recently pruned windows with their expiry.
    pub(crate) recently_closed_keys: Vec<(String, Instant)>,
    /// Digest of the inputs `slots` was last built from (see
    /// `slots::slot_build_signature`). `sync_slots` reuses the list while it
    /// matches and no slot animation is pending; `None` forces the first build.
    pub(crate) slot_build_signature: Option<u64>,
    /// Display power setting notification handle (`GUID_SESSION_DISPLAY_STATUS`).
    pub(crate) power_notify: HPOWERNOTIFY,
    /// True when `WTSRegisterSessionNotification` succeeded for this dock.
    pub(crate) session_notifications_registered: bool,
    /// True while the Windows session is locked (`WTS_SESSION_LOCK`).
    pub(crate) session_locked: bool,
    /// True while the monitor display is powered off (`GUID_SESSION_DISPLAY_STATUS == 0`).
    pub(crate) display_off: bool,
    /// True when `RegisterShellHookWindow` succeeded for this dock window.
    pub(crate) shell_hook_registered: bool,
    /// Window and time of the latest `HSHELL_FLASH`, to tell the redraw between two
    /// flashes apart from an ordinary title or icon redraw.
    pub(crate) attention_flashes: Vec<(usize, Instant)>,
    /// Smart auto-hide rescans only on a genuine shell/foreground change, never
    /// from a mouse event or the 200 ms revealed-guard tick. Even then the 1 s
    /// `last_overlap_scan` throttle applies.
    pub(crate) overlap_dirty: bool,
    pub(crate) last_overlap_scan: Option<Instant>,
    pub(crate) cached_overlap: bool,
    /// Cached result of the throttled fullscreen scan used to hide a secondary
    /// dock while a game owns **its own** monitor (#179). A fullscreen window on
    /// a different display must never hide this dock.
    pub(crate) last_fullscreen_scan: Option<Instant>,
    pub(crate) fullscreen_on_own_monitor: bool,
    /// Resize watch on the app holding this monitor fullscreen.
    pub(crate) fullscreen_watch: Option<crate::dock::autohide::FullscreenWatch>,
    /// Latest multi-monitor fullscreen scan. Used only to remove the HWND of an
    /// already hidden dock from cross-process hit testing; it never changes the
    /// visual auto-hide target, the corner or own-monitor reveal gating.
    pub(crate) cached_fullscreen_any_monitor: bool,
    /// Cached `flyout_reposition::is_anchored()` answer (>=2 s TTL). The 200 ms
    /// guard tick reads the cache instead of validating the Start process.
    pub(crate) cached_anchored: Option<(Instant, bool)>,
    pub(crate) last_anchor_pending: bool,
    pub(crate) last_start_menu_open: bool,
    /// Deduplicates 1000 Hz `WM_MOUSEMOVE` floods at identical coordinates.
    pub(crate) last_mouse_move: Option<(f32, f32)>,
    /// `WM_APP_SETTINGS_RELOAD` is posted once; the idle message performs the save + reload.
    pub(crate) settings_reload_pending: bool,
    /// A cross-process settings broadcast is queued behind `WM_APP_SETTINGS_RELOAD`;
    /// bursts of broadcasts (one per dock window, palette messages) coalesce into one reload.
    pub(crate) settings_broadcast_pending: bool,
    /// A live resize is in progress; `TIMER_SIZE_SETTLE` finishes it.
    pub(crate) size_settle_pending: bool,
    /// Mouse-over effects: the hovered icon's, plus any still playing out.
    pub(crate) hover_effects: Vec<HoverEffect>,
    /// Set while `TIMER_WIDGET_ANIM` is parked because the dock is hidden, covered
    /// by a fullscreen app or suspended; cleared when the dock is back on screen.
    pub(crate) widget_anim_parked: bool,
    /// Rate-limits animation wake-ups to one per VSync frame (>=8 ms).
    pub(crate) last_animation_request: Option<Instant>,
    /// Dynamic Island page/expanded state (headless policy, shared with the dock host).
    pub(crate) island: IslandState,
    pub(crate) last_dock_scroll_at: Option<Instant>,
    pub(crate) scroll_offset: f32,
    pub(crate) scroll_target: f32,
    pub(crate) split_capsule_scroll_limit: Option<f32>,
    pub(crate) scroll_pan: Option<(f32, f32, bool)>,
    /// Middle-click target hit-tested at `WM_MBUTTONDOWN`. The matching
    /// release must re-hit-test the same item; the hover snapshot alone
    /// never decides a middle click.
    pub(crate) pressed_middle: Option<MiddlePressTarget>,
    pub(crate) tracking_mouse: bool,
    /// Pure touch gesture state machine fed by this dock's `WM_TOUCH` contacts.
    /// One instance per dock; the UI thread owns it, so no locking.
    pub(crate) touch: crate::touch::TouchRecognizer,
    /// The pointer is over a part of the dock that takes input (`hit_test_dips`).
    pub(crate) pointer_over_content: bool,
    /// Window region applied by `sync_input_region`; `None` is the whole window.
    pub(crate) input_band: Option<(i32, i32, i32, i32)>,
    /// Auto-hide slide motion (`0.0` = fully shown, `1.0` = slid off edge):
    /// one shared spring channel, `Fluid` on the reveal and `Gentle` on the
    /// tuck, played either as a native compositor flight (see `hide_native`)
    /// or stepped once per frame.
    pub(crate) hide_motion: opentaskbar_ui::motion::MotionChannel,
    /// `true` while the compositor plays an auto-hide flight on the root
    /// visual; the UI thread only holds one settle timer for it.
    pub(crate) hide_native: bool,
    /// Displayed pill extent while a layout change reflows (`Fluid`).
    pub(crate) pill_reflow: PillReflow,
    /// Active indicator sliding to a sibling slot (`Snappy`).
    pub(crate) indicator_slide: IndicatorSlide,
    /// Badge transitions of the dock icons (`MicroAnimations`).
    pub(crate) badge_motion: badge_motion::BadgeMotion,
    /// Tooltip and wheel remainder of the per-app volume gesture.
    pub(crate) app_volume: app_volume::AppVolumeState,
    pub(crate) hide_opacity_applied: f32,
    pub(crate) target_hidden: bool,
    /// Smoothed motion of the glass hover light (pointer follow + intensity
    /// fade); applied to the spatial glass host, `None`-cheap without it.
    pub(crate) glass_light: crate::dock::dcomp::GlassHoverLight,
    /// Count of TIMER_WIDGETS ticks skipped while fully hidden (the heavy
    /// telemetry refresh runs only every Nth tick in that state).
    /// Last full widget refresh (or the moment the dock became fully hidden).
    pub(crate) hidden_refresh_at: Option<Instant>,
    /// `TIMER_WIDGETS` is currently armed with the hidden period.
    pub(crate) widgets_timer_slow: bool,
    /// Explicit visibility override set by external commands (`hide-dock` / `show-dock` /
    /// `toggle-dock`). `Some(true)` keeps the dock hidden until shown again or Win-key revealed.
    pub(crate) manual_hidden_override: Option<bool>,
    /// Cached Win32 state for the dock HWND and Show Desktop corner so
    /// `sync_window_input_and_visibility` only calls Win32 APIs on transitions.
    pub(crate) native_window: crate::dock::autohide::NativeWindowCache,
    /// Single Win-key grace deadline shared by the low-level hook, keyboard
    /// navigation and direct Win32 key paths (#164). Always armed through
    /// `arm_win_key_reveal` so the setting gate cannot be bypassed.
    pub(crate) win_key_reveal_until: Option<Instant>,
    pub(crate) dock_frame_due: bool,
    pub(crate) last_frame: Option<Instant>,
    /// Theme generation whose final snapshot this dock has painted. A theme
    /// transition bumps the generation; the dock rebuilds its theme surfaces
    /// once at progress 1.0 (or when it becomes visible again) and records it
    /// here. Per dock, because every dock owns its own surfaces while
    /// `ThemeManager` is process-global.
    pub(crate) theme_painted_generation: Option<u64>,
    /// Theme status sampled once at the start of the current VSync frame.
    /// Theme mutations only happen on this thread, so every query inside the
    /// frame can share the sample instead of re-locking the global manager;
    /// `None` outside a frame reads the manager directly.
    pub(crate) frame_theme_status: Option<design::theme::ThemeStatus>,
    pub(crate) last_window_rect: Option<(i32, i32, i32, i32)>,
    pub(crate) anim_signal: Arc<AnimSignal>,
    pub(crate) tick_pending: Arc<AtomicBool>,
    pub(crate) shutdown: Arc<AtomicBool>,
    pub(crate) target_fps: Arc<AtomicU32>,
    /// Membership in the process-wide VSync producer. Dropping it unregisters
    /// this dock and joins the producer when it was the last one.
    pub(crate) vsync_registration: Option<VsyncRegistration>,
}

impl DockState {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        hwnd: usize,
        monitor: MonitorInfo,
        all_monitors: Vec<MonitorInfo>,
        reload_msg: u32,
        settings: DockSettings,
        pins: Vec<PinnedApp>,
        initial_slots: Vec<DockSlot>,
        initial_running: Vec<RunningWindow>,
        initial_inventory: WindowSnapshot,
        initial_rect: (i32, i32, i32, i32),
        is_secondary: bool,
        light_strip: bool,
        // Resolved by the caller for the window rect: the same profile must drive
        // the initial surfaces, so it is not computed twice per monitor.
        effective: EffectiveMetrics,
    ) -> windows::core::Result<Self> {
        let dpi = monitor.dpi_scale;
        let settings_baseline = settings.clone();
        let icon_animations = settings.icon_animations.sanitized();
        // OLED care can force `TrueBlack`, which changes the pill, glass, scroll
        // scrim and every theme-dependent colour. Sample it before the first
        // surface so the constructor creates the final materials once instead
        // of letting the first rebuild replace what it just drew.
        let (oled_low_battery, oled_night_light) = super::visual::sample_oled_state(&settings);
        // The theme snapshot (pack, Windows accent, editor overrides) is synced
        // once at process startup (`lib.rs`) and again on every settings reload
        // before a rebuild; the first surface here reads that live snapshot.
        let appearance = SystemAppearance::read(settings.theme);
        let SystemAppearance {
            is_dark,
            system_colors,
            transparency: system_transparency,
        } = appearance;
        set_win_key_reveal_gate(&settings);
        sync_replace_volume_osd(&settings);
        let dcomp = DcompEngine::new(hwnd)?;
        // Graphics faults reported by any engine on this UI thread wake this
        // dock, which owns the bounded recovery decision.
        crate::dock::dcomp::recovery::register_window(hwnd);
        super::genie::update_renderer(&settings);
        let profile = effective.size_profile(&settings);
        let base = profile.cell;
        let pill_h = effective_pill_height_for(&settings, &effective);
        // The dock corner radius resolves through the same snapshot as a live
        // rebuild: explicit user style/radius first, theme-pack `DockRadius`
        // only for `Theme` without an explicit radius, then the size profile.
        let dock_background = if settings.dock_shell_style == DockShellStyle::Bare {
            SurfaceBackground::None
        } else {
            effective_dock_background(&settings, oled_low_battery, oled_night_light)
        };
        let materials = design::theme::ThemeManager::materials(design::theme::SurfaceKind::Dock);
        let snapshot = super::visual::DockRenderSnapshot::resolve(
            &settings,
            is_dark,
            pill_h,
            &materials,
            dock_background,
        );
        let radius = snapshot.radius;
        let (pill_rgb, hover_rgb, press_rgb, div_rgb, dot_act_rgb) = (
            snapshot.pill_rgb,
            snapshot.hover_rgba,
            snapshot.press_rgba,
            snapshot.div_rgba,
            snapshot.dot_act_rgba,
        );

        let glass_cfg = super::visual::glass_config(&settings, dock_background, appearance);
        let spatial_glass = if glass_cfg.enabled
            && settings.dock_shell_style != DockShellStyle::Bare
            && !crate::dock::dcomp::recovery::plain_surface()
            && !design::spatial_glass::is_glass_disabled()
        {
            design::spatial_glass::SpatialGlassHost::attach(hwnd, false, glass_cfg)
        } else {
            None
        };
        let glass_host_active = spatial_glass
            .as_ref()
            .is_some_and(design::spatial_glass::SpatialGlassHost::is_enabled);
        // One paint policy for the pill, shared with the live rebuild: no
        // second copy of the background/border alpha rules can drift here.
        let paint = snapshot.paint(&settings, glass_host_active, glass_cfg.optics.is_some());
        let true_black = paint.true_black;
        let bg_alpha = paint.bg_alpha;
        let bd_alpha = paint.bd_alpha;
        let user_bd = paint.user_bd;
        let pill_bg = paint.pill_bg;
        let split = settings.dock_shell_style == DockShellStyle::SplitIslands;
        let create_pill = || {
            dcomp.create_pill_nodes(
                radius * dpi,
                pill_h * dpi,
                (pill_bg.0, pill_bg.1, pill_bg.2, bg_alpha),
                (user_bd.0, user_bd.1, user_bd.2, bd_alpha),
                dpi,
                settings.dock_border_thickness.clamp(0.0, 8.0) as f32,
                true_black
                    || snapshot.effective_background == SurfaceBackground::Solid
                    || settings.glass_rim_style == GlassRimStyle::None
                    || glass_cfg.optics.is_some(),
            )
        };
        let pill = create_pill()?;
        let pill_tray = if split { Some(create_pill()?) } else { None };

        let bubble_px = (icon_container_size_dips_with(profile) * dpi).ceil() as u32;
        let bubble_radius = icon_bubble_radius(&settings, bubble_px, dpi);
        let icon_bubble = match settings.icon_container_style {
            IconContainerStyle::None => None,
            style => dcomp
                .create_icon_bubble_surface(
                    bubble_px,
                    bubble_radius,
                    snapshot.pill_rgb,
                    settings.icon_container_opacity as f32,
                    style == IconContainerStyle::FrostedBubble,
                )
                .ok()
                .map(|surface| OwnedSurface::new(surface, bubble_px, bubble_px)),
        };

        let shell_px = (base * dpi).ceil() as u32;
        let shell_accent = design::active_palette(is_dark).accent;
        let shell_bg_hover = OwnedSurface::new(
            dcomp.create_shell_pill_surface(
                shell_px,
                10.0 * layout::small_dock_factor(pill_h) * dpi,
                hover_rgb,
                is_dark,
                false,
                shell_accent,
            )?,
            shell_px,
            shell_px,
        );
        let shell_bg_press = OwnedSurface::new(
            dcomp.create_shell_pill_surface(
                shell_px,
                10.0 * layout::small_dock_factor(pill_h) * dpi,
                press_rgb,
                is_dark,
                true,
                shell_accent,
            )?,
            shell_px,
            shell_px,
        );
        let shell_bgs = [
            dcomp.create_node()?,
            dcomp.create_node()?,
            dcomp.create_node()?,
            dcomp.create_node()?,
        ];
        let glyph_px = shell_glyph_surface_px(base, pill_h, dpi, icon_bubble.is_some());
        let shell_icon = |glyph: ShellGlyph,
                          kind: ShellButton|
         -> windows::core::Result<(VisualNode, OwnedSurface)> {
            let node = dcomp.create_node()?;
            let surface = OwnedSurface::new(
                dcomp.create_tinted_shell_glyph_surface(
                    glyph,
                    glyph_px,
                    is_dark,
                    shell_button_color(&settings, kind),
                )?,
                glyph_px,
                glyph_px,
            );
            node.set_content(Some(&surface));
            Ok((node, surface))
        };
        let [
            (start_node, start_surf),
            (search_node, search_surf),
            (taskview_node, taskview_surf),
            (notifications_node, notifications_surf),
        ] = [
            shell_icon(ShellGlyph::Start, ShellButton::Start)?,
            shell_icon(ShellGlyph::Search, ShellButton::Search)?,
            shell_icon(ShellGlyph::TaskView, ShellButton::TaskView)?,
            shell_icon(
                ShellGlyph::NotificationCenter,
                ShellButton::NotificationCenter,
            )?,
        ];
        let shell_icons = [start_node, search_node, taskview_node, notifications_node];
        let shell_icon_surfs = [start_surf, search_surf, taskview_surf, notifications_surf];

        let div_w_px = (1.5 * dpi).ceil() as u32;
        let div_h_px = (layout::divider_height_dips(pill_h) * dpi).ceil() as u32;
        let divider_surf = OwnedSurface::new(
            dcomp.create_rounded_rect_surface(div_w_px, div_h_px, 0.75 * dpi, div_rgb)?,
            div_w_px,
            div_h_px,
        );
        let divider = dcomp.create_node()?;
        divider.set_content(Some(&divider_surf));
        let scroll_container = dcomp.create_node()?;
        let scroll_clip = dcomp.create_rect_clip()?;
        scroll_container.set_clip(&scroll_clip);
        let keyboard_focus_scroll_node = dcomp.create_node()?;
        keyboard_focus_scroll_node.hide();
        let pill_scroll_container = dcomp.create_node()?;
        let pill_scroll_clip = dcomp.create_rect_clip()?;
        pill_scroll_container.set_clip(&pill_scroll_clip);
        let edit_root = dcomp.create_node()?;
        let edit_under = dcomp.create_node()?;
        let edit_shadow = dcomp.create_node()?;
        let keyboard_focus_pill_node = dcomp.create_node()?;
        keyboard_focus_pill_node.hide();
        let se_w_px = (SCROLL_EDGE_W_DIPS * dpi).ceil() as u32;
        let se_h_px = (pill_h * dpi).ceil() as u32;
        let scroll_prev_surf = OwnedSurface::new(
            dcomp.create_scroll_edge_surface(
                true,
                se_w_px,
                se_h_px,
                radius * dpi,
                pill_rgb,
                settings.dock_shell_style != DockShellStyle::Bare
                    && dock_background != SurfaceBackground::None,
                is_dark,
                false,
                dpi,
            )?,
            se_w_px,
            se_h_px,
        );
        let scroll_prev_hover_surf = OwnedSurface::new(
            dcomp.create_scroll_edge_surface(
                true,
                se_w_px,
                se_h_px,
                radius * dpi,
                pill_rgb,
                settings.dock_shell_style != DockShellStyle::Bare
                    && dock_background != SurfaceBackground::None,
                is_dark,
                true,
                dpi,
            )?,
            se_w_px,
            se_h_px,
        );
        let scroll_next_surf = OwnedSurface::new(
            dcomp.create_scroll_edge_surface(
                false,
                se_w_px,
                se_h_px,
                radius * dpi,
                pill_rgb,
                settings.dock_shell_style != DockShellStyle::Bare
                    && dock_background != SurfaceBackground::None,
                is_dark,
                false,
                dpi,
            )?,
            se_w_px,
            se_h_px,
        );
        let scroll_next_hover_surf = OwnedSurface::new(
            dcomp.create_scroll_edge_surface(
                false,
                se_w_px,
                se_h_px,
                radius * dpi,
                pill_rgb,
                settings.dock_shell_style != DockShellStyle::Bare
                    && dock_background != SurfaceBackground::None,
                is_dark,
                true,
                dpi,
            )?,
            se_w_px,
            se_h_px,
        );
        let scroll_prev_node = dcomp.create_node()?;
        scroll_prev_node.set_content(Some(&scroll_prev_surf));
        scroll_prev_node.hide();
        let scroll_next_node = dcomp.create_node()?;
        scroll_next_node.set_content(Some(&scroll_next_surf));
        scroll_next_node.hide();
        let widget_divider = dcomp.create_node()?;
        widget_divider.set_content(Some(&divider_surf));

        let tray_bg = dcomp.create_node()?;
        tray_bg.hide();
        let tray_node = dcomp.create_node()?;
        let tray_surf = OwnedSurface::new(
            dcomp.create_shell_glyph_surface(ShellGlyph::TrayChevron, glyph_px, is_dark)?,
            glyph_px,
            glyph_px,
        );
        tray_node.set_content(Some(&tray_surf));

        let bin_bg = dcomp.create_node()?;
        bin_bg.hide();
        let bin_node = dcomp.create_node()?;
        // Empty and Full icons are extracted and sized independently because Windows's
        // native `imageres.dll` empty (-55) and full (-54) bitmaps have different
        // non-transparent alpha bounding boxes. Both surfaces (and their extraction)
        // are skipped while the Recycle Bin is not shown; enabling it recreates them
        // through the regular theme-surface rebuild.
        let bin_target_px = recycle_bin_surface_px(profile.icon, dpi);
        let bin_is_full = settings.show_recycle_bin && widgets::is_recycle_bin_non_empty();
        // Only the variant the Recycle Bin currently shows is built at startup;
        // the other one is created on the first state flip
        // (`sync_recycle_bin_state`), each one costs ~12 ms.
        let (bin_empty_surf, bin_empty_surf_px) = if !settings.show_recycle_bin || bin_is_full {
            (None, glyph_px as f32)
        } else {
            let (surf, px) =
                create_recycle_bin_surface(&dcomp, false, bin_target_px, glyph_px, is_dark)?;
            (Some(surf), px)
        };
        let (bin_full_surf, bin_full_surf_px) = if settings.show_recycle_bin && bin_is_full {
            let (surf, px) =
                create_recycle_bin_surface(&dcomp, true, bin_target_px, glyph_px, is_dark)?;
            (Some(surf), px)
        } else {
            (None, glyph_px as f32)
        };
        let bin_paint_key = settings
            .show_recycle_bin
            .then_some((bin_target_px, glyph_px, is_dark));
        if let Some(surf) = if bin_is_full {
            bin_full_surf.as_ref()
        } else {
            bin_empty_surf.as_ref()
        } {
            bin_node.set_content(Some(surf));
        }
        // The native folder fallback is extracted on first use
        // (`folder_fallback_surface`): no stack folder is visible yet.
        let folder_fallback_surf = None;
        let mut widget_runtime = Box::new(WidgetRuntime::with_shared_telemetry(&settings));
        widget_runtime.install_host_callbacks(
            std::sync::Arc::new(crate::dock::spawn_settings_for_widget),
            std::sync::Arc::new(|target, action| {
                crate::dock::post_genie_window_action(target, action)
            }),
            std::sync::Arc::new(crate::dock::notify_widget_data_ready),
        );
        // Widget telemetry is polled once, by `refresh_widgets` right before the
        // first frame is laid out; a dock without widgets leaves polling to the
        // main dock. Ticking here as well would run the poll path twice.
        let dynamic_island = if !is_secondary {
            // SAFETY: the runtime is boxed (stable address), owned by this `DockState`
            // next to the manager, which is declared (and therefore dropped) first; both
            // live on this UI thread.
            let shared = unsafe { dynamic_island::SharedRuntime::new(&mut widget_runtime) };
            let mgr = dynamic_island::DynamicIslandManager::new(shared);
            // The island is a separate window that the dock's first frame does
            // not need: `apply_deferred_startup` applies it once the dock has
            // committed and the message loop runs.
            sync_island_alert_forwarding(&settings);
            sync_radio_state_monitor(&settings);
            Some(mgr)
        } else {
            None
        };

        let (_, dot_max, dot_height, dot_radius) =
            indicator_dimensions(settings.active_indicator_style);
        let dot_h_px = (dot_height * dpi).ceil() as u32;
        let dot_w_px = (dot_max * dpi).ceil() as u32;
        let dot_active = OwnedSurface::new(
            dcomp.create_rounded_rect_surface(dot_w_px, dot_h_px, dot_radius * dpi, dot_act_rgb)?,
            dot_w_px,
            dot_h_px,
        );
        let dot_attention = OwnedSurface::new(
            dcomp.create_rounded_rect_surface(
                dot_w_px,
                dot_h_px,
                dot_radius * dpi,
                (ATTENTION_AMBER.0, ATTENTION_AMBER.1, ATTENTION_AMBER.2, 1.0),
            )?,
            dot_w_px,
            dot_h_px,
        );
        let badge_dot_px = (10.0 * dpi).ceil().max(6.0) as u32;
        let badge_dot_surf = OwnedSurface::new(
            dcomp.create_rounded_rect_surface(
                badge_dot_px,
                badge_dot_px,
                badge_dot_px as f32 * 0.5,
                (0xe8, 0x11, 0x23, 1.0),
            )?,
            badge_dot_px,
            badge_dot_px,
        );
        let active_tile = if settings.active_indicator_style == ActiveIndicatorStyle::Tile {
            dcomp
                .create_rounded_rect_surface(
                    bubble_px,
                    bubble_px,
                    bubble_radius,
                    (
                        snapshot.accent.0,
                        snapshot.accent.1,
                        snapshot.accent.2,
                        0.25,
                    ),
                )
                .ok()
                .map(|surface| OwnedSurface::new(surface, bubble_px, bubble_px))
        } else {
            None
        };
        let attention_tile = dcomp
            .create_rounded_rect_surface(
                bubble_px,
                bubble_px,
                bubble_radius,
                (
                    ATTENTION_AMBER.0,
                    ATTENTION_AMBER.1,
                    ATTENTION_AMBER.2,
                    ATTENTION_TILE_ALPHA,
                ),
            )
            .ok()
            .map(|surface| OwnedSurface::new(surface, bubble_px, bubble_px));

        let drag_ghost = dcomp.create_node()?;
        drag_ghost.hide();
        let tooltip_node = dcomp.create_node()?;
        tooltip_node.hide();

        let anim_signal = Arc::new(AnimSignal::new());
        let tick_pending = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));

        let initial_fps = Self::compute_target_fps(&settings, &monitor.device_name);
        crate::ui::flyout::set_motion_prefs(
            effective_animations_enabled(settings.animations_enabled, settings.focus_mode),
            initial_fps,
        );
        crate::ui::menu::set_transitions_enabled(micro_animations_effective(&settings));
        let target_fps = Arc::new(AtomicU32::new(initial_fps));
        let monitor_key = monitor.settings_id().to_owned();
        let restored_show_desktop = super::genie::take_show_desktop_restore_state(
            &monitor_key,
            settings.show_desktop_all_monitors,
            !is_secondary,
            true,
        );
        let show_desktop_hidden = restored_show_desktop
            .as_ref()
            .map_or_else(Vec::new, |state| state.windows.clone());
        let show_desktop_restore_monitor_key = restored_show_desktop
            .as_ref()
            .map_or_else(|| monitor_key.clone(), |state| state.monitor_key.clone());
        let show_desktop_restore_all_monitors = restored_show_desktop
            .as_ref()
            .is_some_and(|state| state.all_monitors);
        let show_desktop_foreground = restored_show_desktop
            .as_ref()
            .and_then(|state| state.foreground);
        if let Some(state) = restored_show_desktop.as_ref() {
            super::genie::preserve_show_desktop_restore_state(
                &state.monitor_key,
                state.all_monitors,
                &state.windows,
                state.foreground,
            );
        }
        // A display removed while its session was active must not strand its
        // minimized windows: release sessions whose monitor is no longer
        // connected. Runs after this dock re-owns its own session above.
        let current_monitor_ids: Vec<String> = all_monitors
            .iter()
            .flat_map(|monitor| {
                [
                    monitor.settings_id().to_owned(),
                    monitor.device_name.clone(),
                ]
            })
            .collect();
        super::genie::release_show_desktop_for_missing_monitors(&current_monitor_ids);
        let mut state = Self {
            hwnd,
            monitor,
            all_monitors,
            dpi,
            is_dark,
            system_colors,
            system_transparency,
            reload_msg,
            settings,
            settings_baseline,
            settings_unreadable: None,
            saved_settings_stamp: None,
            icon_animations,
            genie: None,
            genie_overlay: None,
            effective,
            pins,
            slots: initial_slots,
            running_windows: initial_running.clone(),
            window_inventory: initial_inventory.clone(),
            window_snapshot_previous: initial_inventory,
            window_snapshot_rx: None,
            window_snapshot_in_flight: false,
            window_snapshot_dirty: false,
            last_window_snapshot: None,
            window_creation_follow_up: layout::WindowCreationFollowUp::default(),
            window_creation_signaled_at: None,
            last_widget_refresh: None,
            is_secondary,
            clipboard_history_listener_registered: false,
            screen_time_hook: None,
            light_strip,
            appbar_registered: false,
            appbar_reason: "secondary-light-strip",
            appbar_recovery_pending: false,
            appbar_recovery_attempts: 0,
            taskbar_start_retries: 0,
            last_monitor_appbar: None,
            dcomp,
            spatial_glass,
            pill,
            pill_tray,
            icon_bubble,
            active_tile,
            attention_tile,
            shell_bgs,
            shell_icons,
            shell_icon_surfs,
            shell_glyph_surf_px: glyph_px,
            shell_bg_hover,
            shell_bg_press,
            divider,
            divider_surf,
            scroll_container,
            scroll_clip,
            keyboard_focus_scroll_node,
            root_children: AttachedChildren::default(),
            pill_scroll_children: AttachedChildren::default(),
            scroll_children: AttachedChildren::default(),
            pill_scroll_container,
            pill_scroll_clip,
            keyboard_focus_pill_node,
            keyboard_focus_surface: None,
            scroll_prev_node,
            scroll_next_node,
            scroll_prev_surf,
            scroll_prev_hover_surf,
            scroll_next_surf,
            scroll_next_hover_surf,
            widget_divider,
            tray_bg,
            tray_node,
            tray_surf,
            tray_pin_visuals: Vec::new(),
            bin_bg,
            bin_node,
            bin_bounce_started: None,
            bin_fading: false,
            bin_empty_surf,
            bin_full_surf,
            bin_paint_key,
            bin_empty_surf_px,
            bin_full_surf_px,
            bin_is_full,
            widget_visuals: Vec::new(),
            widget_key_scratch: String::new(),
            personal: super::personalize::PersonalState::default(),
            frame_scratch: FrameScratch::default(),
            width_scratch: RefCell::default(),
            hit_test: RefCell::default(),
            accessible: RefCell::default(),
            invalidation: Invalidation::default(),
            hover_scratch: RefCell::default(),
            content_order_cache: RefCell::default(),
            tray_order_cache: RefCell::default(),
            stack_visuals: Vec::new(),
            folder_snapshots: FolderSnapshotCache::default(),
            pending_folder_snapshots: Arc::new(Mutex::new(Vec::new())),
            folder_fallback_surf,
            folder_fallback_key: None,
            hovered_stack: None,
            pressed_stack: None,
            stack_hover_x: None,
            dynamic_island,
            widget_runtime,
            widget_instance_cache: RefCell::default(),
            overflow_runtime_settings: None,
            overflow_last_check: None,
            widget_shrink: HashMap::new(),
            ambient_opacity: 1.0,
            oled_low_battery,
            oled_night_light,
            burn_in_epoch: Instant::now(),
            burn_in_applied: (0, 0),
            pill_radius_dips: radius,
            show_desktop_corner: None,
            startup_frame_painted: false,
            startup_corner_attempted: false,
            show_desktop_hidden,
            show_desktop_pending: Vec::new(),
            show_desktop_current: None,
            show_desktop_foreground,
            show_desktop_restoring: false,
            show_desktop_restore_monitor_key,
            show_desktop_restore_all_monitors,
            show_desktop_snapshot_pending: None,
            show_desktop_snapshot_force_refresh: false,
            dot_active,
            dot_attention,
            badge_dot_surf,
            icon_surfaces: HashMap::new(),
            icon_cache_epoch: 0,
            last_icon_prune: None,
            next_icon_surface_gen: 1,
            icon_retries: HashMap::new(),
            fallback_surfaces: HashMap::new(),
            in_flight_icons: HashSet::new(),
            pending_icons: Arc::new(Mutex::new(Vec::new())),
            icon_styles: crate::dock::sync::icon_styles::IconStyleSync::default(),
            slot_visuals: Vec::new(),
            drag_ghost,
            drag_ghost_source: None,
            tooltip_node,
            tooltip_cache: None,
            preview: None,
            preview_pending_idx: None,
            drag_hover: None,
            hover_mouse_x: None,
            hovered_idx: None,
            hovered_shell: None,
            hovered_tray: false,
            hovered_tray_pin: None,
            active_tray_pins: Vec::new(),
            fallback_tray_pins: Vec::new(),
            tray_refresh_rx: None,
            tray_validation: TrayValidationState::default(),
            tray_pin_owner_gone: false,
            tray_live_labels: HashMap::new(),
            hovered_bin: false,
            hovered_widget: None,
            hovered_widget_sub: None,
            hover_intent_armed_for: None,
            hover_flyout_pending: None,
            hover_flyout_open: false,
            hover_capture_id: None,
            hovered_scroll: None,
            hovered_resize: None,
            pressed_idx: None,
            pressed_shell: None,
            pressed_shell_start_was_open: false,
            pressed_shell_search_was_open: false,
            start_restore_hwnd: 0,
            flyout_focus_return: 0,
            start_toggle_last: None,
            pressed_tray: false,
            pressed_tray_pin: None,
            pressed_middle_tray_pin: None,
            last_tray_click: None,
            tray_double_press: false,
            pressed_bin: false,
            pressed_widget: None,
            ai_reset_watches: Vec::new(),
            ai_reset_alerts: Vec::new(),
            pressed_scroll: None,
            drag: None,
            edit: edit_mode::EditMode::default(),
            edit_root,
            edit_under,
            edit_shadow,
            widget_drag: None,
            tray_drag: None,
            media_scrub: None,
            stack_drag: None,
            content_order_drag: None,
            incoming_widget_gap: None,
            landing: None,
            drag_pointer_dirty: false,
            resize_drag: None,
            keyboard_focus: None,
            keyboard_hovered_app: None,
            session_max_scale: layout::MAX_FISHEYE_SCALE,
            hover_rest_sm: None,
            wheel_dedup: layout::WheelDedup::default(),
            keyboard_target_hwnd: 0,
            shell_scales: [1.0; ShellButton::ALL.len()],
            shell_velocities: [0.0; ShellButton::ALL.len()],
            shell_press_scales: [1.0; ShellButton::ALL.len()],
            shell_press_vels: [0.0; ShellButton::ALL.len()],
            tray_hover_scale: 1.0,
            tray_hover_vel: 0.0,
            tray_press_scale: 1.0,
            tray_press_vel: 0.0,
            bin_hover_scale: 1.0,
            bin_hover_vel: 0.0,
            bin_press_scale: 1.0,
            bin_press_vel: 0.0,
            last_scroll_clip_inset: (false, false),
            window_close_timer_ms: None,
            wakes: super::wake_scheduler::WakeScheduler::default(),
            wake_fallback: None,
            window_close_fast_until: None,
            window_hidden_since: HashMap::new(),
            recently_closed_keys: Vec::new(),
            slot_build_signature: None,
            power_notify: 0,
            session_notifications_registered: false,
            volume_watcher: None,
            power_mode_watcher: None,
            session_locked: session_suspension().0,
            display_off: session_suspension().1,
            shell_hook_registered: false,
            attention_flashes: Vec::new(),
            overlap_dirty: true,
            last_overlap_scan: None,
            cached_overlap: false,
            last_fullscreen_scan: None,
            fullscreen_watch: None,
            fullscreen_on_own_monitor: false,
            cached_fullscreen_any_monitor: false,
            cached_anchored: None,
            last_anchor_pending: false,
            last_start_menu_open: false,
            last_mouse_move: None,
            settings_reload_pending: false,
            settings_broadcast_pending: false,
            size_settle_pending: false,
            hover_effects: Vec::new(),
            widget_anim_parked: false,
            last_animation_request: None,
            island: IslandState::new(Vec::new()),
            last_dock_scroll_at: None,
            scroll_offset: 0.0,
            scroll_target: 0.0,
            split_capsule_scroll_limit: None,
            scroll_pan: None,
            pressed_middle: None,
            tracking_mouse: false,
            touch: crate::touch::TouchRecognizer::default(),
            pointer_over_content: false,
            input_band: None,
            hide_motion: opentaskbar_ui::motion::MotionChannel::new(
                0.0,
                crate::dock::SPRING_HIDE_REVEAL,
            ),
            hide_native: false,
            pill_reflow: PillReflow::resting(),
            indicator_slide: IndicatorSlide::resting(),
            badge_motion: badge_motion::BadgeMotion::default(),
            app_volume: app_volume::AppVolumeState::default(),
            hide_opacity_applied: 1.0,
            target_hidden: false,
            glass_light: crate::dock::dcomp::GlassHoverLight::new(),
            hidden_refresh_at: None,
            widgets_timer_slow: false,
            manual_hidden_override: None,
            // Startup (`run.rs`) creates the HWND without `WS_EX_TRANSPARENT`
            // and reveals it after the first committed frame. The show-desktop
            // corner does not exist yet: it is created lazily once the dock has
            // painted, so its window/DComp work cannot delay the first frame.
            native_window: crate::dock::autohide::NativeWindowCache::new_visible(false),
            win_key_reveal_until: None,
            dock_frame_due: false,
            last_frame: None,
            theme_painted_generation: None,
            frame_theme_status: None,
            last_window_rect: Some(initial_rect),
            anim_signal,
            tick_pending,
            shutdown,
            target_fps,
            vsync_registration: None,
        };
        // Every theme-dependent surface above was created from the final
        // snapshot (OLED inputs sampled first), so startup only builds the
        // visual tree; the first frame must not repaint the same surfaces.
        state.refresh_icon_backdrops();
        state.sync_icon_styles();
        state.rebuild_visual_tree();
        // Startup painted the current snapshot: record it so the VSync loop
        // does not schedule a redundant final theme rebuild. A transition from
        // another dock's sync may still be running, in which case the frame
        // loop owns the final paint.
        let theme_generation = crate::design::theme::ThemeManager::generation();
        state.theme_painted_generation =
            (!crate::design::theme::ThemeManager::theme_transition_active())
                .then_some(theme_generation);
        state.refresh_widgets();
        state.sync_window_bounds();
        state.request_missing_icons();
        state.update_visuals();
        state.register_vsync_target();
        // The first frame is committed: auxiliary windows (show-desktop corner)
        // may now be created without delaying it.
        state.startup_frame_painted = true;
        state.sync_window_input_and_visibility();
        Ok(state)
    }

    /// Appearance the current surfaces were painted for.
    pub(crate) const fn applied_appearance(&self) -> SystemAppearance {
        SystemAppearance {
            is_dark: self.is_dark,
            system_colors: self.system_colors,
            transparency: self.system_transparency,
        }
    }

    /// Builds the optional windows that are not needed for the dock's first
    /// frame: the Dynamic Island window(s) and the hidden preview popup.
    /// Runs once from the posted `WM_APP_STARTUP_DEFERRED` message.
    pub(crate) fn apply_deferred_startup(&mut self) {
        if let Some(island) = self.dynamic_island.as_mut() {
            island.apply(&self.settings, &self.all_monitors, self.is_dark);
        }
        if self.preview.is_none() {
            let hwnd = self.hwnd;
            self.preview = PreviewPopup::new(hwnd, move || unsafe {
                let _ = PostMessageW(hwnd as HWND, WM_APP_PREVIEW_LEAVE, 0, 0);
            });
        }
        // Start background watchers only after the first dock frame is painted
        // so their threads and I/O never compete with initial startup.
        if !crate::runtime_mode::safe_mode() {
            static BACKGROUND_WATCHERS_STARTED: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !BACKGROUND_WATCHERS_STARTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
                crate::platform::taskbar_pin_monitor::start_watch();
                crate::platform::update::start_background_watcher();
            }
        }
    }

    /// Invalidates any cached hit-test frame. Call after changing state that
    /// can move the pill, its cells or the scroll viewport.
    pub(crate) fn invalidate_layout(&self) {
        self.invalidation.invalidate_layout();
    }

    /// Invalidates the hit-test frame and marks the visual-tree topology as
    /// changed (visuals added, removed or reordered).
    pub(crate) fn invalidate_structure(&self) {
        self.invalidation.invalidate_structure();
    }

    pub(crate) fn dock_icon_target_px(&self) -> u32 {
        let max_scale = if fisheye_enabled(&self.settings) {
            profile_max_scale_with_animations(&self.settings, &self.icon_animations)
        } else {
            1.0
        };
        dock_icon_surface_px(self.size_profile().icon, self.dpi, max_scale)
    }

    pub(crate) fn active_bin_surf_px(&self) -> f32 {
        if self.bin_is_full {
            self.bin_full_surf_px
        } else {
            self.bin_empty_surf_px
        }
        .max(1.0)
    }

    /// Creates the native folder fallback icon on first need (a folder stack is
    /// actually drawn). The raw `imageres.dll` icon is process-cached; only the
    /// DirectComposition surface is per dock.
    pub(crate) fn ensure_folder_fallback_surface(&mut self) {
        let folder_key = (self.dpi.to_bits(), self.size_profile().icon.to_bits());
        if self.folder_fallback_surf.is_some() && self.folder_fallback_key == Some(folder_key) {
            return;
        }
        // The fallback folder icon is pure artwork: it does not depend on the
        // theme, so a fade must not re-extract it from imageres.dll.
        if let Some(surf) = icon_cache::extract_default_folder_icon()
            .and_then(|raw| self.dcomp.create_app_icon_surface(&raw).ok())
        {
            self.folder_fallback_surf = Some(surf);
            self.folder_fallback_key = Some(folder_key);
        }
    }

    /// Re-queries the Windows Recycle Bin state and swaps the visual surface if it changed.
    pub(crate) fn sync_recycle_bin_state(&mut self) -> bool {
        let full = widgets::is_recycle_bin_non_empty();
        let has_surface = if full {
            self.bin_full_surf.is_some()
        } else {
            self.bin_empty_surf.is_some()
        };
        if recycle_bin_visual_is_current(self.bin_is_full, full, has_surface) {
            return false;
        }
        let Some((target_px, glyph_px, is_dark)) = self.bin_paint_key else {
            self.bin_is_full = full;
            return true;
        };
        // The variant that was hidden at startup is built on first use.
        let created = if full && self.bin_full_surf.is_none() {
            match create_recycle_bin_surface(&self.dcomp, true, target_px, glyph_px, is_dark) {
                Ok((surf, px)) => {
                    self.bin_full_surf_px = px;
                    Some(surf)
                }
                Err(_) => return false,
            }
        } else if !full && self.bin_empty_surf.is_none() {
            match create_recycle_bin_surface(&self.dcomp, false, target_px, glyph_px, is_dark) {
                Ok((surf, px)) => {
                    self.bin_empty_surf_px = px;
                    Some(surf)
                }
                Err(_) => return false,
            }
        } else {
            None
        };
        if let Some(surf) = created {
            if full {
                self.bin_full_surf = Some(surf);
            } else {
                self.bin_empty_surf = Some(surf);
            }
        }
        self.bin_is_full = full;
        if let Some(surface) = if full {
            self.bin_full_surf.as_ref()
        } else {
            self.bin_empty_surf.as_ref()
        } {
            self.bin_node.set_content(Some(surface));
        }
        true
    }

    /// The native folder fallback icon, extracted and cached on first use.
    pub(crate) fn folder_fallback_surface(&mut self) -> Option<IDCompositionSurface> {
        let folder_key = (self.dpi.to_bits(), self.size_profile().icon.to_bits());
        if self.folder_fallback_surf.is_none() || self.folder_fallback_key != Some(folder_key) {
            // The fallback folder icon is pure artwork: it does not depend on
            // the theme, so a fade must not re-extract it from imageres.dll.
            if let Some(surf) = icon_cache::extract_default_folder_icon()
                .and_then(|raw| self.dcomp.create_app_icon_surface(&raw).ok())
            {
                self.folder_fallback_surf = Some(surf);
                self.folder_fallback_key = Some(folder_key);
            }
        }
        self.folder_fallback_surf.clone()
    }
}

/// Discrete physical pixel buckets for dock app/stack icon surfaces.
/// Keeps disk/memory cache keys bounded while preventing blurry upscaling on
/// HiDPI, large, or magnified docks.
pub(crate) const DOCK_ICON_BUCKETS: &[u32] = &[64, 96, 128, 192, 256];

/// In-between edges for icons whose regular bucket would be more than twice the
/// resting size. The compositor samples two source pixels per axis, so such a
/// surface skips pixels at rest and thin strokes break up.
const DOCK_ICON_STEP_BUCKETS: &[u32] = &[80, 112, 160, 224];

/// Target physical pixel edge for dock slot and stack icon GPU surfaces.
///
/// Requests enough resolution for `icon_dips * dpi * max_scale` snapped to
/// [`DOCK_ICON_BUCKETS`], while capping near `2.0 * resting_px` so
/// DirectComposition's mipmap-less `LINEAR` downscale at rest stays crisp. A
/// bucket above that cap gives way to the smaller of
/// [`DOCK_ICON_STEP_BUCKETS`] that still covers the peak.
pub(crate) fn dock_icon_surface_px(icon_dips: f32, dpi: f32, max_scale: f32) -> u32 {
    let icon_dips = if icon_dips.is_finite() && icon_dips > 0.0 {
        icon_dips
    } else {
        1.0
    };
    let dpi = if dpi.is_finite() && dpi > 0.0 {
        dpi
    } else {
        1.0
    };
    let scale = if max_scale.is_finite() && max_scale > 1.0 {
        max_scale
    } else {
        1.0
    };
    let resting_px = icon_dips * dpi;
    let peak_px = (resting_px * scale).ceil() as u32;
    let max_no_alias = (resting_px * 2.0).floor().max(icon_cache::ICON_PX as f32) as u32;
    let desired = peak_px
        .min(max_no_alias)
        .clamp(icon_cache::ICON_PX, icon_cache::RECYCLE_BIN_ICON_PX);
    let covering = |buckets: &[u32]| buckets.iter().copied().find(|&bucket| bucket >= desired);
    let bucket = covering(DOCK_ICON_BUCKETS).unwrap_or(icon_cache::RECYCLE_BIN_ICON_PX);
    if bucket <= max_no_alias {
        return bucket;
    }
    covering(DOCK_ICON_STEP_BUCKETS).map_or(bucket, |step| step.min(bucket))
}

/// The unused icon surface may be absent until the bin changes state.
pub(crate) fn recycle_bin_visual_is_current(
    displayed_full: bool,
    queried_full: bool,
    has_queried_surface: bool,
) -> bool {
    displayed_full == queried_full && has_queried_surface
}

/// Target physical pixel edge for the Recycle Bin GPU surface.
/// DirectComposition's `LINEAR` interpolation has no mipmaps and aliases
/// sharply below 0.5x scale; pre-filtering the 256px Windows stock icon
/// near 1.5x its resting size keeps resting (~0.67x) and magnified (~1.0x)
/// rendering smooth without blurry upscaling.
pub(crate) fn recycle_bin_surface_px(icon_dips: f32, dpi: f32) -> u32 {
    // 0.5 floor matches the other DPI consumers; the clamp below already keeps
    // the surface at least one stock icon edge.
    let desired = (icon_dips.max(1.0) * dpi.max(0.5) * 1.5).ceil() as u32;
    desired.clamp(icon_cache::ICON_PX, icon_cache::RECYCLE_BIN_ICON_PX)
}

/// Builds a single Recycle Bin visual surface (empty or full) and returns its
/// physical pixel edge length so each state scales independently.
pub(crate) fn create_recycle_bin_surface(
    dcomp: &DcompEngine,
    full: bool,
    target_px: u32,
    glyph_px: u32,
    is_dark: bool,
) -> windows::core::Result<(IDCompositionSurface, f32)> {
    if let Some(raw) = icon_cache::extract_recycle_bin_icon(full) {
        let filtered = icon_cache::downscale_icon_for_surface(raw, target_px);
        // Pictorial artwork: pure surface, never a glyph halo.
        if let Ok(surf) = dcomp.create_app_icon_surface(&filtered) {
            return Ok((surf, filtered.width.max(1) as f32));
        }
    }
    let glyph = if full {
        ShellGlyph::RecycleBinFull
    } else {
        ShellGlyph::RecycleBinEmpty
    };
    let surf = dcomp.create_shell_glyph_surface(glyph, glyph_px, is_dark)?;
    Ok((surf, glyph_px.max(1) as f32))
}

pub(crate) const BUBBLE_GLYPH_SCALE: f32 = 0.82;

pub(crate) fn shell_glyph_size_dips(cell: f32, pill_h: f32) -> f32 {
    (cell * 0.68).max(layout::shell_glyph_floor_dips(pill_h))
}

/// Target physical device-pixel edge for resting shell glyph surfaces (Start,
/// Search, Task View, and the tray chevron). Bakes in [`BUBBLE_GLYPH_SCALE`]
/// when an icon container is active so resting visuals render at a 1:1 scale
/// without compositor resampling.
pub(crate) fn shell_glyph_surface_px(cell: f32, pill_h: f32, dpi: f32, in_bubble: bool) -> u32 {
    let dpi = if dpi.is_finite() && dpi > 0.0 {
        dpi
    } else {
        1.0
    };
    let dips =
        shell_glyph_size_dips(cell, pill_h) * if in_bubble { BUBBLE_GLYPH_SCALE } else { 1.0 };
    (dips * dpi).round().max(1.0) as u32
}

pub(crate) fn icon_container_size_dips_with(profile: layout::SizeProfile) -> f32 {
    (profile.icon + 8.0).min(profile.cell)
}

/// Corner radius of the icon-container bubble surface. Shared by the initial
/// setup and the live theme rebuild so both allocate the same texture.
pub(crate) fn icon_bubble_radius(settings: &DockSettings, bubble_px: u32, dpi: f32) -> f32 {
    match settings.dock_corner_style {
        DockCornerStyle::Capsule
            if settings.active_shell_preset.as_deref() == Some("os26_liquid_glass") =>
        {
            15.0 * dpi
        }
        DockCornerStyle::Capsule => bubble_px as f32 * 0.5,
        DockCornerStyle::Squircle => 15.0 * dpi,
        DockCornerStyle::Subtle => 7.0 * dpi,
        DockCornerStyle::Theme | DockCornerStyle::Unknown => 10.0 * dpi,
    }
}

pub(crate) fn indicator_dimensions(
    style: opentaskbar_core::settings::ActiveIndicatorStyle,
) -> (f32, f32, f32, f32) {
    use opentaskbar_core::settings::ActiveIndicatorStyle;
    match style {
        ActiveIndicatorStyle::Dot | ActiveIndicatorStyle::Unknown => (6.0, 16.0, 3.5, 1.75),
        ActiveIndicatorStyle::Bar => (12.0, 24.0, 3.8, 1.1),
        ActiveIndicatorStyle::Tile => (5.0, 10.0, 2.5, 1.25),
    }
}
