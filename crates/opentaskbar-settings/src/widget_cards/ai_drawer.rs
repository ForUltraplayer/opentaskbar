// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or)]
use crate::components::SETTING_ICON_GLYPH;
use crate::*;

const AI_ROBOT_VIEWBOX: f32 = 16.0;
const CIRCLE_KAPPA: f32 = 0.552_284_8;
#[cfg(not(test))]
const AI_STATE_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);

fn ai_account_robot_tooltip(state: widgets::telemetry::AiAccountRobotState) -> String {
    match state {
        widgets::telemetry::AiAccountRobotState::Awake => {
            loc::t(loc::Key::AiUsageAccountStateFresh).to_owned()
        }
        widgets::telemetry::AiAccountRobotState::Sleeping => {
            loc::t(loc::Key::AiUsageAccountStateDisconnected).to_owned()
        }
        widgets::telemetry::AiAccountRobotState::Thinking => {
            loc::t(loc::Key::AiUsageAccountStateStale).to_owned()
        }
    }
}

struct RobotCanvas {
    tx: f32,
    ty: f32,
    scale: f32,
    color: u32,
}

impl RobotCanvas {
    fn map(&self, x: f32, y: f32) -> gpui::Point<gpui::Pixels> {
        gpui::point(px(self.tx + x * self.scale), px(self.ty + y * self.scale))
    }

    fn circle(&self, window: &mut Window, cx: f32, cy: f32, r: f32, stroke_px: Option<f32>) {
        let k = r * CIRCLE_KAPPA;
        let mut pb = match stroke_px {
            Some(width) => gpui::PathBuilder::stroke(px(width)),
            None => gpui::PathBuilder::fill(),
        };
        pb.move_to(self.map(cx, cy - r));
        pb.cubic_bezier_to(
            self.map(cx + r, cy),
            self.map(cx + k, cy - r),
            self.map(cx + r, cy - k),
        );
        pb.cubic_bezier_to(
            self.map(cx, cy + r),
            self.map(cx + r, cy + k),
            self.map(cx + k, cy + r),
        );
        pb.cubic_bezier_to(
            self.map(cx - r, cy),
            self.map(cx - k, cy + r),
            self.map(cx - r, cy + k),
        );
        pb.cubic_bezier_to(
            self.map(cx, cy - r),
            self.map(cx - r, cy - k),
            self.map(cx - k, cy - r),
        );
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, rgba(self.color));
        }
    }

    fn rounded_rect(&self, window: &mut Window, rect: [f32; 4], r: f32, stroke_px: f32) {
        let [x, y, w, h] = rect;
        let k = r * CIRCLE_KAPPA;
        let x2 = x + w;
        let y2 = y + h;
        let mut pb = gpui::PathBuilder::stroke(px(stroke_px));
        pb.move_to(self.map(x + r, y));
        pb.line_to(self.map(x2 - r, y));
        pb.cubic_bezier_to(
            self.map(x2, y + r),
            self.map(x2 - r + k, y),
            self.map(x2, y + r - k),
        );
        pb.line_to(self.map(x2, y2 - r));
        pb.cubic_bezier_to(
            self.map(x2 - r, y2),
            self.map(x2, y2 - r + k),
            self.map(x2 - r + k, y2),
        );
        pb.line_to(self.map(x + r, y2));
        pb.cubic_bezier_to(
            self.map(x, y2 - r),
            self.map(x + r - k, y2),
            self.map(x, y2 - r + k),
        );
        pb.line_to(self.map(x, y + r));
        pb.cubic_bezier_to(
            self.map(x + r, y),
            self.map(x, y + r - k),
            self.map(x + r - k, y),
        );
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, rgba(self.color));
        }
    }

    fn torso(
        &self,
        window: &mut Window,
        left: f32,
        right: f32,
        top_y: f32,
        bottom_y: f32,
        stroke_px: f32,
    ) {
        let dx = (right - left) * 0.12;
        let ctrl_y = top_y + (bottom_y - top_y) / 0.75;
        let mut pb = gpui::PathBuilder::stroke(px(stroke_px));
        pb.move_to(self.map(left, top_y));
        pb.line_to(self.map(right, top_y));
        pb.cubic_bezier_to(
            self.map(left, top_y),
            self.map(right - dx, ctrl_y),
            self.map(left + dx, ctrl_y),
        );
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, rgba(self.color));
        }
    }

    fn polyline(&self, window: &mut Window, points: &[(f32, f32)], stroke_px: f32) {
        let Some((&(first_x, first_y), rest)) = points.split_first() else {
            return;
        };
        let mut pb = gpui::PathBuilder::stroke(px(stroke_px));
        pb.move_to(self.map(first_x, first_y));
        for &(x, y) in rest {
            pb.line_to(self.map(x, y));
        }
        if let Ok(path) = pb.build() {
            window.paint_path(path, rgba(self.color));
        }
    }

    fn closed_eye(
        &self,
        window: &mut Window,
        left_x: f32,
        right_x: f32,
        y: f32,
        drop_y: f32,
        stroke_px: f32,
    ) {
        let mid_x = (left_x + right_x) * 0.5;
        let mut pb = gpui::PathBuilder::stroke(px(stroke_px));
        pb.move_to(self.map(left_x, y));
        pb.curve_to(self.map(right_x, y), self.map(mid_x, drop_y));
        if let Ok(path) = pb.build() {
            window.paint_path(path, rgba(self.color));
        }
    }
}

/// Crisp vector robot icon reflecting an AI provider's connection and freshness state.
///
/// Drawn directly with GPUI vector paths on a 16×16 logical grid to match the stroke
/// weight and proportions of the row icons at every DPI scale.
pub(crate) fn ai_account_robot_icon(
    state: widgets::telemetry::AiAccountRobotState,
    color: u32,
    size_px: f32,
) -> AnyElement {
    gpui::canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let ox = f32::from(bounds.origin.x);
            let oy = f32::from(bounds.origin.y);
            let box_w = f32::from(bounds.size.width);
            let box_h = f32::from(bounds.size.height);
            if box_w <= 0.0 || box_h <= 0.0 {
                return;
            }
            let scale = (box_w / AI_ROBOT_VIEWBOX).min(box_h / AI_ROBOT_VIEWBOX);
            let canvas = RobotCanvas {
                tx: ox + (box_w - AI_ROBOT_VIEWBOX * scale) * 0.5,
                ty: oy + (box_h - AI_ROBOT_VIEWBOX * scale) * 0.5,
                scale,
                color,
            };
            let stroke = (1.15 * scale).max(1.0);
            let accent_stroke = (1.0 * scale).max(0.95);

            match state {
                widgets::telemetry::AiAccountRobotState::Awake => {
                    canvas.circle(window, 8.0, 2.0, 0.9, None);
                    canvas.polyline(window, &[(8.0, 2.9), (8.0, 4.7)], stroke);
                    canvas.rounded_rect(window, [2.4, 4.7, 11.2, 6.1], 2.1, stroke);
                    canvas.circle(window, 5.8, 7.75, 0.95, None);
                    canvas.circle(window, 10.2, 7.75, 0.95, None);
                    canvas.torso(window, 4.2, 11.8, 12.2, 14.8, stroke);
                }
                widgets::telemetry::AiAccountRobotState::Sleeping => {
                    canvas.circle(window, 6.2, 3.3, 0.85, None);
                    canvas.polyline(window, &[(6.2, 4.15), (6.2, 5.7)], stroke);
                    canvas.rounded_rect(window, [1.2, 5.7, 10.0, 5.8], 2.0, stroke);
                    canvas.closed_eye(window, 3.2, 5.2, 8.3, 9.7, accent_stroke);
                    canvas.closed_eye(window, 7.2, 9.2, 8.3, 9.7, accent_stroke);
                    canvas.torso(window, 2.9, 9.5, 12.8, 15.0, stroke);
                    // Small sleeping "z" marks above the robot's head.
                    canvas.polyline(
                        window,
                        &[(10.0, 3.2), (11.7, 3.2), (10.0, 4.8), (11.7, 4.8)],
                        accent_stroke,
                    );
                    canvas.polyline(
                        window,
                        &[(12.6, 0.9), (15.0, 0.9), (12.6, 3.2), (15.0, 3.2)],
                        accent_stroke,
                    );
                }
                widgets::telemetry::AiAccountRobotState::Thinking => {
                    canvas.circle(window, 6.2, 3.3, 0.85, None);
                    canvas.polyline(window, &[(6.2, 4.15), (6.2, 5.7)], stroke);
                    canvas.rounded_rect(window, [1.2, 5.7, 10.0, 5.8], 2.0, stroke);
                    // Eyes looking up-right toward the thought bubble.
                    canvas.circle(window, 4.8, 7.6, 0.88, None);
                    canvas.circle(window, 8.4, 7.6, 0.88, None);
                    canvas.torso(window, 2.9, 9.5, 12.8, 15.0, stroke);
                    // Ascending thought dots and bubble.
                    canvas.circle(window, 10.4, 4.5, 0.58, None);
                    canvas.circle(window, 11.8, 3.4, 0.78, None);
                    canvas.circle(window, 13.8, 2.0, 1.45, Some((1.05 * scale).max(0.95)));
                }
            }
        },
    )
    .size(px(size_px))
    .flex_shrink_0()
    .into_any_element()
}

fn ai_auth_probe_or_probe(
    cache: &HashMap<&'static str, widgets::telemetry::AiAuthProbe>,
    provider: &str,
    probe: impl FnOnce(&str) -> widgets::telemetry::AiAuthProbe,
) -> widgets::telemetry::AiAuthProbe {
    cache
        .get(provider)
        .cloned()
        .unwrap_or_else(|| probe(provider))
}

impl SettingsView {
    fn ai_provider_status_label(probe: &widgets::telemetry::AiAuthProbe) -> String {
        if probe.env_override {
            if probe.env_var_hint.is_empty() {
                loc::t(loc::Key::AiUsageEnvActive).to_owned()
            } else {
                loc::t(
                    loc::Key::AiUsageEnvActiveWithVariable
                        .args(&[loc::t(loc::Key::AiUsageEnvActive), probe.env_var_hint]),
                )
            }
        } else if probe.has_token {
            let source_tag = match probe.source {
                AiAuthSource::Dpapi => "DPAPI",
                AiAuthSource::CliFile => "CLI",
                AiAuthSource::GhKeyring => "gh",
                AiAuthSource::CursorPkce => "PKCE",
                AiAuthSource::Env => "ENV",
                AiAuthSource::None => "",
            };
            if source_tag.is_empty() {
                loc::t(loc::Key::AiUsageAccountConnected).to_owned()
            } else {
                loc::t(
                    loc::Key::AiUsageStatusWithSource
                        .args(&[loc::t(loc::Key::AiUsageAccountConnected), source_tag]),
                )
            }
        } else {
            loc::t(loc::Key::AiUsageAccountSignInRequired).to_owned()
        }
    }

    /// Advisory local key-shape warning. It never includes the entered key and does not
    /// authenticate anything; the connection test is the real provider check.
    fn ai_key_format_warning(check: &widgets::telemetry::AiApiKeyCheck) -> Option<String> {
        match check.shape {
            widgets::telemetry::AiApiKeyShape::UnexpectedPrefix => Some(loc::t(
                loc::Key::AiUsageKeyFormatUnexpectedPrefix
                    .arg(check.expected_prefix.unwrap_or("—")),
            )),
            widgets::telemetry::AiApiKeyShape::UnexpectedFormat => {
                Some(loc::t(loc::Key::AiUsageKeyFormatUnexpectedFormat).to_owned())
            }
            widgets::telemetry::AiApiKeyShape::InvalidCharacters => {
                Some(loc::t(loc::Key::AiUsageKeyFormatInvalidCharacters).to_owned())
            }
            widgets::telemetry::AiApiKeyShape::Empty
            | widgets::telemetry::AiApiKeyShape::Recognized
            | widgets::telemetry::AiApiKeyShape::Unverified => None,
        }
    }

    /// Invalidates every built-in provider's cached display identity.
    pub(crate) fn invalidate_ai_identity_cache(&mut self) {
        self.ai_identity_cache.clear();
        self.invalidate_ai_auth_probe_cache();
        self.refresh_ai_refresh_records();
        self.ai_identity_dirty
            .extend(widgets::telemetry::AI_PROVIDERS.iter().map(|meta| meta.id));
    }

    pub(crate) fn invalidate_ai_auth_probe_cache(&mut self) {
        self.ai_auth_probe_cache.clear();
    }

    pub(crate) fn refresh_ai_refresh_records(&mut self) {
        self.ai_refresh_records = widgets::telemetry::ai_provider_refresh_records();
    }

    fn refresh_ai_auth_probe_cache(&mut self) {
        for meta in widgets::telemetry::AI_PROVIDERS {
            self.ai_auth_probe_cache
                .entry(meta.id)
                .or_insert_with(|| widgets::telemetry::ai_auth_probe(meta.id));
        }
    }

    pub(super) fn cached_ai_auth_probe(&self, provider: &str) -> widgets::telemetry::AiAuthProbe {
        ai_auth_probe_or_probe(&self.ai_auth_probe_cache, provider, |id| {
            widgets::telemetry::ai_auth_probe(id)
        })
    }

    /// Resolves the live robot icon state for `provider_id` from the cached credential
    /// probe, in-flight test flag, and cross-process refresh timestamp cache.
    pub(crate) fn ai_provider_robot_state(
        &self,
        provider_id: &str,
        probe: &widgets::telemetry::AiAuthProbe,
    ) -> widgets::telemetry::AiAccountRobotState {
        widgets::telemetry::ai_provider_robot_state_from_records(
            provider_id,
            probe,
            self.ai_testing.contains(provider_id),
            &self.ai_refresh_records,
            widgets::telemetry::unix_now_ms(),
        )
    }

    /// Invalidates one built-in provider. Unknown ids are ignored so the cache stays
    /// bounded to the provider catalog and can never hold another provider's identity.
    pub(crate) fn invalidate_ai_identity(&mut self, provider: &str) {
        let Some(meta) = widgets::telemetry::ai_provider_meta(provider) else {
            return;
        };
        let provider = meta.id;
        self.ai_identity_cache.remove(provider);
        self.ai_auth_probe_cache.remove(provider);
        self.refresh_ai_refresh_records();
        self.ai_identity_dirty.insert(provider);
    }

    /// Loads dirty display identities once per UI event, not once per render. Only
    /// session-backed sources are read; API-key/env sources cache an empty identity.
    pub(crate) fn refresh_ai_identity_cache(&mut self) {
        if self.ai_identity_dirty.is_empty() {
            return;
        }
        let dirty = std::mem::take(&mut self.ai_identity_dirty);
        for meta in widgets::telemetry::AI_PROVIDERS {
            if !dirty.contains(meta.id) {
                continue;
            }
            let probe = self.cached_ai_auth_probe(meta.id);
            let identity = if matches!(
                probe.source,
                AiAuthSource::CliFile | AiAuthSource::GhKeyring | AiAuthSource::CursorPkce
            ) {
                widgets::telemetry::ai_account_identity(meta.id)
            } else {
                widgets::telemetry::AiAccountIdentity::default()
            };
            self.ai_identity_cache.insert(meta.id, identity);
        }
        self.ai_identity_cache
            .retain(|id, _| widgets::telemetry::ai_provider_meta(id).is_some());
    }

    #[cfg(not(test))]
    fn ensure_ai_state_poll_task(&mut self, cx: &mut Context<Self>) {
        if self.ai_state_poll_task.is_some() {
            return;
        }
        self.ai_state_poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AI_STATE_POLL_INTERVAL).await;
                let selected = this
                    .read_with(cx, |view, _| {
                        (view.page == SettingsPage::AiAccounts)
                            .then_some(view.selected_account_provider)
                    })
                    .ok()
                    .flatten();
                let Some(selected) = selected else {
                    break;
                };
                let is_ai = widgets::telemetry::ai_provider_meta(selected).is_some();
                let (next_probe, next_records) = cx
                    .background_executor()
                    .spawn(async move {
                        let probe = is_ai.then(|| widgets::telemetry::ai_auth_probe(selected));
                        let records = widgets::telemetry::ai_provider_refresh_records();
                        (probe, records)
                    })
                    .await;
                let updated = this.update(cx, |view, cx| {
                    if view.page != SettingsPage::AiAccounts {
                        return;
                    }
                    let now_ms = widgets::telemetry::unix_now_ms();
                    let prev_state = is_ai.then(|| {
                        let probe = view.cached_ai_auth_probe(selected);
                        view.ai_provider_robot_state(selected, &probe)
                    });
                    let mut changed = view.ai_refresh_records != next_records;
                    view.ai_refresh_records = next_records;
                    if let Some(probe) = next_probe {
                        if view.ai_auth_probe_cache.get(selected) != Some(&probe) {
                            view.ai_auth_probe_cache.insert(selected, probe.clone());
                            view.ai_identity_dirty.insert(selected);
                            changed = true;
                        }
                        let next_state = widgets::telemetry::ai_provider_robot_state_from_records(
                            selected,
                            &probe,
                            view.ai_testing.contains(selected),
                            &view.ai_refresh_records,
                            now_ms,
                        );
                        if prev_state != Some(next_state) {
                            changed = true;
                        }
                    }
                    if changed {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    #[cfg(test)]
    fn ensure_ai_state_poll_task(&mut self, _cx: &mut Context<Self>) {}

    /// Refreshes the cache only when entering the AI Accounts page; normal renders read
    /// the cached display values without touching provider session files.
    pub(crate) fn sync_ai_identity_cache_for_page(&mut self, cx: &mut Context<Self>) {
        if self.page == SettingsPage::AiAccounts {
            if !self.ai_identity_page_visible {
                self.ai_identity_page_visible = true;
                self.invalidate_ai_identity_cache();
            }
            self.refresh_ai_auth_probe_cache();
            self.refresh_ai_identity_cache();
            self.ensure_ai_state_poll_task(cx);
        } else {
            self.ai_identity_page_visible = false;
            self.ai_state_poll_task = None;
            self.refresh_ai_auth_probe_cache();
        }
    }

    /// Account, sign-in (Cursor PKCE / CLI), DPAPI API key, and connection-test rows
    /// rendered on the dedicated `SettingsPage::AiAccounts` page.
    pub(crate) fn render_ai_provider_account_rows(
        &self,
        wid: &'static str,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let meta = widgets::telemetry::ai_provider_meta(wid);
        let probe = self.cached_ai_auth_probe(wid);
        let is_testing = self.ai_testing.contains(wid);

        // Only a CLI/OAuth session can carry trustworthy local account identity. Env and
        // DPAPI API-key sources deliberately show no identity. The display value comes from
        // the per-provider cache filled on page entry or an explicit account action.
        let identity = if matches!(
            probe.source,
            AiAuthSource::CliFile | AiAuthSource::GhKeyring | AiAuthSource::CursorPkce
        ) {
            self.ai_identity_cache.get(wid).cloned().unwrap_or_default()
        } else {
            widgets::telemetry::AiAccountIdentity::default()
        };
        let email_revealed = self.ai_revealed_emails.contains(wid);
        let has_identity_email = identity.email.is_some();
        let identity_text = {
            let mut parts = Vec::new();
            if let Some(email) = identity.email.as_deref() {
                parts.push(if email_revealed {
                    email.to_owned()
                } else {
                    widgets::telemetry::mask_email(email)
                });
            } else if let Some(account) = identity.account.as_deref() {
                parts.push(account.to_owned());
            }
            if let Some(plan) = identity.plan.as_deref().filter(|plan| !plan.is_empty()) {
                parts.push(plan.to_owned());
            }
            parts.join(" · ")
        };

        let status_label = Self::ai_provider_status_label(&probe);

        let mut status_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0));
        if probe.has_token || probe.env_override {
            status_controls = status_controls.child(badge(t, status_label, true));
        }
        if has_identity_email {
            status_controls = status_controls.child(button(
                SharedString::from(format!("ai-reveal-email-{wid}")),
                t,
                loc::t(if email_revealed {
                    "AiUsageAccountHideEmail"
                } else {
                    "AiUsageAccountShowEmail"
                }),
                ButtonVariant::Secondary,
                cx.listener(move |this, _, _, cx| {
                    if !this.ai_revealed_emails.remove(wid) {
                        this.ai_revealed_emails.insert(wid);
                    }
                    cx.notify();
                }),
            ));
        }
        status_controls = status_controls.child(button_with_state(
            SharedString::from(format!("ai-test-{wid}")),
            t,
            loc::t(loc::Key::AiUsageTestConnection),
            ButtonVariant::Secondary,
            !is_testing,
            cx.listener(move |this, _, _, cx| {
                if this.ai_testing.contains(wid) {
                    return;
                }
                this.ai_testing.insert(wid);
                this.ai_test_status.remove(wid);
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { widgets::telemetry::test_ai_connection(wid) })
                        .await;
                    let _ = this.update(cx, |view, cx| {
                        view.ai_testing.remove(wid);
                        view.ai_test_status.insert(wid, result);
                        view.ai_auth_probe_cache.remove(wid);
                        view.refresh_ai_refresh_records();
                        cx.notify();
                    });
                })
                .detach();
            }),
        ));
        if let Some(meta) = meta {
            let dashboard_url = meta.dashboard_url.to_owned();
            status_controls = status_controls.child(button(
                SharedString::from(format!("ai-dash-{wid}")),
                t,
                loc::t(loc::Key::AiUsageOpenDashboard),
                ButtonVariant::Secondary,
                move |_, _, _| {
                    pins::launch(dashboard_url.clone());
                },
            ));
        }
        let is_first_provider = widgets::telemetry::AI_PROVIDERS
            .first()
            .is_some_and(|first| first.id == wid);
        let account_row_id = is_first_provider.then_some("SettingDescAiUsageAccount");
        let robot_state = self.ai_provider_robot_state(wid, &probe);
        let robot_icon = ai_account_robot_icon(robot_state, t.accent, SETTING_ICON_GLYPH);
        let robot_tooltip = Some((
            SharedString::from(format!("ai-account-robot-{wid}")),
            ai_account_robot_tooltip(robot_state),
        ));
        let account_row = if identity_text.is_empty() {
            self.setting_row_with_icon(
                account_row_id,
                t,
                robot_icon,
                robot_tooltip,
                loc::t(loc::Key::AiUsageAccountLabel),
                None,
                status_controls,
                SettingRowLayout::Inline,
            )
        } else {
            self.setting_row_with_icon(
                account_row_id,
                t,
                robot_icon,
                robot_tooltip,
                loc::t(loc::Key::AiUsageAccountLabel),
                Some(identity_text.into()),
                status_controls,
                SettingRowLayout::Inline,
            )
        };
        rows.push(account_row);

        if let Some((ok, msg)) = self.ai_test_status.get(wid) {
            rows.push(
                div()
                    .w_full()
                    .px(px(14.0))
                    .py(px(6.0))
                    .child(
                        div()
                            .w_full()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .bg(rgba(if *ok {
                                t.accent_soft
                            } else {
                                t.destructive_soft
                            }))
                            .text_size(px(fonts::scaled_role_size(
                                opentaskbar_design::tokens::TypeRole::StatusText,
                            )))
                            .text_color(rgba(if *ok { t.accent } else { t.destructive }))
                            .child(msg.clone()),
                    )
                    .into_any_element(),
            );
        }

        if wid == "aiusage_cursor" {
            let signed_in = cursor_auth::has_session();
            let cursor_button = button(
                "btn-drawer-cursor-auth",
                t,
                if signed_in {
                    loc::t(loc::Key::AiUsageCursorSignOut)
                } else {
                    loc::t(loc::Key::AiUsageCursorSignIn)
                },
                if signed_in {
                    ButtonVariant::DangerSubtle
                } else {
                    ButtonVariant::Primary
                },
                cx.listener(move |this, _, _, cx| {
                    if cursor_auth::has_session() {
                        let _ = cursor_auth::sign_out();
                        widgets::telemetry::clear_ai_provider_refresh(wid);
                        loc::t(loc::Key::AiCursorNotSignedIn).clone_into(&mut this.ai_status);
                        this.ai_test_status.remove(wid);
                        this.ai_revealed_emails.remove(wid);
                        this.invalidate_ai_identity(wid);
                        this.auto_save(cx);
                        return;
                    }
                    let start = cursor_auth::sign_in_start();
                    pins::launch(start.login_url);
                    loc::t(loc::Key::AiUsageCursorWaiting).clone_into(&mut this.ai_status);
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        let ok = cx
                            .background_executor()
                            .spawn(async { cursor_auth::sign_in_finish() })
                            .await;
                        let _ = this.update(cx, |view, cx| {
                            if ok && cursor_auth::has_session() {
                                widgets::telemetry::clear_ai_provider_refresh(wid);
                                loc::t(loc::Key::AiCursorSignedIn).clone_into(&mut view.ai_status);
                                view.ai_test_status.remove(wid);
                                view.ai_revealed_emails.remove(wid);
                                view.invalidate_ai_identity(wid);
                                view.auto_save(cx);
                            } else {
                                loc::t(loc::Key::AiUsageCursorSignInTimedOut)
                                    .clone_into(&mut view.ai_status);
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }),
            );
            let show_transient_status = self.ai_status == loc::t(loc::Key::AiUsageCursorWaiting)
                || self.ai_status == loc::t(loc::Key::AiUsageCursorSignInTimedOut);
            let cursor_row = if show_transient_status {
                self.setting_row(
                    Some("SettingDescAiUsageCursorAccount"),
                    t,
                    Some("\u{E77B}"),
                    loc::t(loc::Key::AiUsageCursorAccountLabel),
                    Some(self.ai_status.clone().into()),
                    cursor_button,
                    SettingRowLayout::Inline,
                )
            } else {
                self.setting_row(
                    Some("SettingDescAiUsageCursorAccount"),
                    t,
                    Some("\u{E77B}"),
                    loc::t(loc::Key::AiUsageCursorAccountLabel),
                    None,
                    cursor_button,
                    SettingRowLayout::Inline,
                )
            };
            rows.push(cursor_row);
        } else if matches!(
            wid,
            "aiusage_claude" | "aiusage_codex" | "aiusage_copilot" | "aiusage_opencode"
        ) {
            let cli_control: AnyElement = if probe.cli_installed {
                button(
                    SharedString::from(format!("ai-cli-signin-{wid}")),
                    t,
                    loc::t(loc::Key::AiUsageCliSignInLabel),
                    ButtonVariant::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        let launched = launch_ai_cli_sign_in(wid);
                        this.ai_test_status.insert(
                            wid,
                            (
                                launched,
                                if launched {
                                    loc::t(loc::Key::AiCliSignInLaunched).to_owned()
                                } else {
                                    loc::t(loc::Key::AiUsageCliMissing).to_owned()
                                },
                            ),
                        );
                        if launched {
                            this.invalidate_ai_identity(wid);
                        }
                        cx.notify();
                    }),
                )
                .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(6.0))
                    .child(badge(t, loc::t(loc::Key::AiUsageCliMissing), false))
                    .when_some(meta, |row, m| {
                        row.child(
                            div()
                                .px(px(7.0))
                                .py(px(3.0))
                                .rounded(px(5.0))
                                .bg(rgba(t.surface_muted))
                                .text_size(px(fonts::scaled_role_size(
                                    opentaskbar_design::tokens::TypeRole::Metadata,
                                )))
                                .text_color(rgba(t.text_secondary))
                                .child(m.signin_hint),
                        )
                    })
                    .into_any_element()
            };
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E756}"),
                    loc::t(loc::Key::AiUsageCliSignInLabel),
                    None,
                    cli_control,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }

        if let Some(secret_key) = widgets::telemetry::ai_secret_key_for_provider(wid) {
            let has_dpapi = widgets::telemetry::has_dpapi_secret(secret_key);
            let raw_buf = self
                .widget_input_buffers
                .get(wid)
                .map(String::as_str)
                .unwrap_or("");
            let has_input = !raw_buf.trim().is_empty();
            let format_warning = if has_input && !probe.env_override {
                Self::ai_key_format_warning(&widgets::telemetry::ai_api_key_check(wid, raw_buf))
            } else {
                None
            };

            let placeholder = if has_dpapi {
                loc::t(loc::Key::AiUsageApiKeySaved).to_owned()
            } else if !probe.env_var_hint.is_empty() {
                probe.env_var_hint.to_owned()
            } else {
                loc::t(loc::Key::AiUsageApiKeyLabel).to_owned()
            };
            let secret_input = self.render_widget_text_field(wid, placeholder, true, t, window, cx);
            let key_controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .child(secret_input)
                .child(button_with_state(
                    SharedString::from(format!("ai-key-save-{wid}")),
                    t,
                    loc::t(loc::Key::AiUsageApiKeySave),
                    ButtonVariant::Primary,
                    has_input && !is_testing,
                    cx.listener(move |this, _, _, cx| {
                        let trimmed = this
                            .widget_input_buffers
                            .get(wid)
                            .map(|s| s.trim().to_owned())
                            .unwrap_or_default();
                        if trimmed.is_empty() {
                            return;
                        }
                        if widgets::telemetry::save_dpapi_secret(secret_key, &trimmed) {
                            this.widget_input_buffers.remove(wid);
                            this.widget_input_selections.remove(wid);
                            this.ai_testing.insert(wid);
                            this.ai_test_status.remove(wid);
                            this.invalidate_ai_identity(wid);
                            notify_docks_reload();
                            cx.notify();
                            cx.spawn(async move |this, cx| {
                                let result = cx
                                    .background_executor()
                                    .spawn(
                                        async move { widgets::telemetry::test_ai_connection(wid) },
                                    )
                                    .await;
                                let _ = this.update(cx, |view, cx| {
                                    view.ai_testing.remove(wid);
                                    view.ai_test_status.insert(wid, result);
                                    view.ai_auth_probe_cache.remove(wid);
                                    view.refresh_ai_refresh_records();
                                    notify_docks_reload();
                                    cx.notify();
                                });
                            })
                            .detach();
                        } else {
                            this.ai_test_status.insert(
                                wid,
                                (false, loc::t(loc::Key::ErrorAiUsageApiKey).to_owned()),
                            );
                            cx.notify();
                        }
                    }),
                ))
                .child(button_with_state(
                    SharedString::from(format!("ai-key-clear-{wid}")),
                    t,
                    loc::t(loc::Key::AiUsageApiKeyClear),
                    ButtonVariant::DangerSubtle,
                    has_dpapi || !raw_buf.is_empty(),
                    cx.listener(move |this, _, _, cx| {
                        widgets::telemetry::clear_dpapi_secret(secret_key);
                        this.widget_input_buffers.remove(wid);
                        this.widget_input_selections.remove(wid);
                        this.ai_test_status.remove(wid);
                        this.invalidate_ai_identity(wid);
                        notify_docks_reload();
                        cx.notify();
                    }),
                ));

            let api_key_row_id = is_first_provider.then_some("AiUsageApiKeyPlaceholder");
            let api_key_row = if let Some(warning) = format_warning {
                self.setting_row(
                    api_key_row_id,
                    t,
                    Some("\u{E8D7}"),
                    loc::t(loc::Key::AiUsageApiKeyLabel).to_owned(),
                    Some(warning.into()),
                    key_controls,
                    SettingRowLayout::Inline,
                )
            } else if probe.env_override && !probe.env_var_hint.is_empty() {
                self.setting_row(
                    api_key_row_id,
                    t,
                    Some("\u{E8D7}"),
                    loc::t(loc::Key::AiUsageApiKeyLabel).to_owned(),
                    Some(
                        loc::t(
                            loc::Key::AiUsageEnvActiveWithVariable
                                .args(&[loc::t(loc::Key::AiUsageEnvActive), probe.env_var_hint]),
                        )
                        .into(),
                    ),
                    key_controls,
                    SettingRowLayout::Inline,
                )
            } else {
                self.setting_row(
                    api_key_row_id,
                    t,
                    Some("\u{E8D7}"),
                    loc::t(loc::Key::AiUsageApiKeyLabel).to_owned(),
                    None,
                    key_controls,
                    SettingRowLayout::Inline,
                )
            };
            rows.push(api_key_row);
        }

        rows
    }

    /// Shared account status + AI Accounts shortcut row used by AI widget drawers.
    pub(crate) fn render_ai_account_status_row(
        &self,
        wid: &'static str,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let probe = self.cached_ai_auth_probe(wid);
        let status_label = Self::ai_provider_status_label(&probe);

        let mut drawer_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0));
        if probe.has_token || probe.env_override {
            drawer_controls = drawer_controls.child(badge(t, status_label, true));
        }
        drawer_controls = drawer_controls.child(button(
            SharedString::from(format!("ai-open-accounts-{wid}")),
            t,
            loc::t(loc::Key::AiAccountsHeading),
            ButtonVariant::Secondary,
            cx.listener(move |this, _, _, cx| {
                this.open_account_provider(wid, cx);
            }),
        ));
        let drawer_robot_state = self.ai_provider_robot_state(wid, &probe);
        self.setting_row_with_icon(
            None,
            t,
            ai_account_robot_icon(drawer_robot_state, t.accent, SETTING_ICON_GLYPH),
            Some((
                SharedString::from(format!("ai-drawer-account-robot-{wid}")),
                ai_account_robot_tooltip(drawer_robot_state),
            )),
            loc::t(loc::Key::AiUsageAccountLabel),
            None,
            drawer_controls,
            SettingRowLayout::Inline,
        )
        .into_any_element()
    }

    /// Widget drawer for AI usage cards: keeps account/API key management on the
    /// dedicated `SettingsPage::AiAccounts` page and shows only a status shortcut
    /// plus the per-widget ring display preference.
    pub(crate) fn render_ai_provider_drawer(
        &self,
        wid: &'static str,
        t: &UiTheme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if wid == "aiusage_opencode" {
            return self.render_opencode_drawer(t, cx);
        }
        use opentaskbar_core::settings::{AiChipAppearance, AiWidgetFamily};
        let mut rows: Vec<AnyElement> = vec![self.render_ai_account_status_row(wid, t, cx)];
        if let Some(family) = AiWidgetFamily::for_widget(wid) {
            rows.push(self.ai_appearance_picker(wid, family, t, cx));
            let style = self.settings.ai_widget_style(wid);
            // Original always shows its reset text and Reset Timer is built around it.
            if AiWidgetFamily::reports_reset(wid)
                && !matches!(
                    style.appearance,
                    AiChipAppearance::Original | AiChipAppearance::Reset
                )
            {
                let toggle = self.bool_switch(
                    format!("sw-ai-show-reset-{wid}"),
                    t,
                    BoolSwitchBinding::Custom {
                        checked: style.show_reset,
                        on_toggle: std::rc::Rc::new(move |this, _, cx| {
                            let mut style = this.settings.ai_widget_style(wid);
                            style.show_reset = !style.show_reset;
                            this.settings.set_ai_widget_style(wid, style);
                            this.auto_save(cx);
                        }),
                    },
                    cx,
                );
                rows.push(
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E72C}"),
                        loc::t("OpenCodeShowReset"),
                        Some(loc::t("OpenCodeShowResetDesc").into()),
                        toggle,
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                );
            }
        }

        let current_ring = widgets::resolved_ai_usage_ring(&self.settings, wid);
        let ring_dropdown = self.enum_dropdown(
            format!("ai-ring-{wid}"),
            t,
            vec![
                (loc::t(loc::Key::AiUsageRingHighest), AiUsageRing::Highest),
                (loc::t(loc::Key::AiUsageRingSession), AiUsageRing::Session),
                (loc::t(loc::Key::AiUsageRingWeekly), AiUsageRing::Weekly),
            ],
            current_ring,
            move |this, value, cx| {
                // Per-widget drawer writes only this provider's entry in the
                // `AiUsageRingOverrides` map, which stays authoritative for the
                // provider when present. The global typed `ai_usage_ring` is
                // never written here — the global UI owns that field — so a
                // per-provider pick cannot silently move every provider.
                // Picking the global value again clears the override, returning
                // the provider to the global; the dropdown above already shows
                // the effective value (`resolved_ai_usage_ring`).
                let mut overrides = widgets::setting_value(&this.settings, "AiUsageRingOverrides")
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default();
                overrides.retain(|k, _| !dynamic_island::same_widget_id(k, wid));
                if value != this.settings.ai_usage_ring {
                    let ring_str = match value {
                        AiUsageRing::Highest | AiUsageRing::Unknown => "Highest",
                        AiUsageRing::Session => "Session",
                        AiUsageRing::Weekly => "Weekly",
                    };
                    overrides.insert(
                        widgets::canonical_widget_id(wid).to_owned(),
                        serde_json::Value::String(ring_str.to_owned()),
                    );
                }
                if overrides.is_empty() {
                    this.settings.extra.remove("AiUsageRingOverrides");
                } else {
                    widgets::set_setting(
                        &mut this.settings,
                        "AiUsageRingOverrides",
                        serde_json::Value::Object(overrides),
                    );
                }
                this.auto_save(cx);
            },
            cx,
        );
        rows.push(if wid == "aiusage_claude" {
            self.setting_row(
                Some("AiUsageRingLabel"),
                t,
                Some("\u{E99A}"),
                loc::t(loc::Key::AiUsageRingLabel),
                None,
                ring_dropdown,
                SettingRowLayout::Inline,
            )
        } else {
            self.setting_row(
                None,
                t,
                Some("\u{E99A}"),
                loc::t(loc::Key::AiUsageRingLabel),
                Some(loc::t(loc::Key::SettingDescAiUsageRing).into()),
                ring_dropdown,
                SettingRowLayout::Inline,
            )
            .into_any_element()
        });
        if widgets::telemetry::AI_SESSION_PROVIDERS.contains(&wid) {
            let claude = wid == "aiusage_claude";
            use widgets::telemetry::AiPercentMode;
            let percent_key = widgets::telemetry::provider_setting_key(
                widgets::telemetry::AI_SHOW_PERCENT_SETTING,
                wid,
            );
            let percent_dropdown = self.enum_dropdown(
                format!("ai-percent-{wid}"),
                t,
                vec![
                    (loc::t(loc::Key::WidgetDetailOff), AiPercentMode::Off),
                    (
                        loc::t(loc::Key::AiUsagePercentRemaining),
                        AiPercentMode::Remaining,
                    ),
                    (loc::t(loc::Key::AiUsagePercentUsed), AiPercentMode::Used),
                ],
                AiPercentMode::for_provider(&self.settings, wid),
                move |this, mode: AiPercentMode, cx| {
                    widgets::set_setting(
                        &mut this.settings,
                        &percent_key,
                        serde_json::Value::String(mode.setting_value().to_owned()),
                    );
                    this.auto_save(cx);
                },
                cx,
            );
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E9D9}"),
                    loc::t(loc::Key::AiUsageShowPercent),
                    Some(loc::t(loc::Key::SettingDescAiUsageShowPercent).into()),
                    percent_dropdown,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
            let toggles = [
                (
                    if claude {
                        "sw-ai-reset-notify-claude"
                    } else {
                        "sw-ai-reset-notify-codex"
                    },
                    "\u{EA8F}",
                    widgets::telemetry::AI_RESET_NOTIFY_SETTING,
                    "AiUsageResetNotify",
                    "SettingDescAiUsageResetNotify",
                ),
                (
                    if claude {
                        "sw-ai-reset-blink-claude"
                    } else {
                        "sw-ai-reset-blink-codex"
                    },
                    "\u{E7E7}",
                    widgets::telemetry::AI_RESET_BLINK_SETTING,
                    "AiUsageResetBlink",
                    "SettingDescAiUsageResetBlink",
                ),
            ];
            for (id, glyph, key, label, desc) in toggles {
                let checked = if key == widgets::telemetry::AI_RESET_NOTIFY_SETTING {
                    widgets::telemetry::ai_reset_notify_enabled(&self.settings, wid)
                } else {
                    widgets::telemetry::ai_reset_blink_enabled(&self.settings, wid)
                };
                let key = widgets::telemetry::provider_setting_key(key, wid);
                rows.push(
                    self.setting_row(
                        None,
                        t,
                        Some(glyph),
                        loc::t(label),
                        Some(loc::t(desc).into()),
                        self.bool_switch(
                            id,
                            t,
                            BoolSwitchBinding::ExtraChecked { key, checked },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                );
            }
        }
        if wid == "aiusage_claude" {
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E8A7}"),
                    loc::t(loc::Key::AiUsageOpenClaude),
                    Some(loc::t(loc::Key::SettingDescAiUsageOpenClaude).into()),
                    self.bool_switch(
                        "sw-ai-open-claude",
                        t,
                        BoolSwitchBinding::Extra {
                            key: widgets::telemetry::AI_CLAUDE_OPEN_APP_SETTING.into(),
                            default: false,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_ai_auth_probe_does_not_repeat_credential_discovery() {
        let expected = widgets::telemetry::AiAuthProbe {
            source: AiAuthSource::CliFile,
            cli_installed: true,
            has_token: true,
            env_override: false,
            secret_key: "",
            env_var_hint: "",
        };
        let cache = HashMap::from([("aiusage_codex", expected.clone())]);
        let mut discovery_called = false;

        let actual = ai_auth_probe_or_probe(&cache, "aiusage_codex", |_| {
            discovery_called = true;
            expected.clone()
        });

        assert_eq!(actual, expected);
        assert!(!discovery_called);
    }

    #[test]
    fn uncached_ai_auth_probe_uses_one_explicit_discovery_call() {
        let cache = HashMap::new();
        let expected = widgets::telemetry::AiAuthProbe {
            source: AiAuthSource::None,
            cli_installed: false,
            has_token: false,
            env_override: false,
            secret_key: "",
            env_var_hint: "",
        };
        let mut discovery_count = 0;

        let actual = ai_auth_probe_or_probe(&cache, "aiusage_codex", |_| {
            discovery_count += 1;
            expected.clone()
        });

        assert_eq!(actual, expected);
        assert_eq!(discovery_count, 1);
    }

    #[test]
    fn ai_account_robot_tooltips_are_distinct_and_localized() {
        let awake = ai_account_robot_tooltip(widgets::telemetry::AiAccountRobotState::Awake);
        let sleeping = ai_account_robot_tooltip(widgets::telemetry::AiAccountRobotState::Sleeping);
        let thinking = ai_account_robot_tooltip(widgets::telemetry::AiAccountRobotState::Thinking);

        assert_ne!(awake.len(), 0);
        assert_ne!(sleeping.len(), 0);
        assert_ne!(thinking.len(), 0);
        assert_ne!(awake, "AiUsageAccountStateFresh");
        assert_ne!(sleeping, "AiUsageAccountStateDisconnected");
        assert_ne!(thinking, "AiUsageAccountStateStale");
        assert_ne!(awake, sleeping);
        assert_ne!(awake, thinking);
        assert_ne!(sleeping, thinking);
    }

    #[test]
    fn ai_account_robot_state_maps_provider_probe_and_refresh_age() {
        let now = 1_700_000_000_000i64;
        let stale_ms =
            i64::try_from(widgets::telemetry::AI_ACCOUNT_STALE_THRESHOLD.as_millis()).unwrap_or(0);
        let provider = widgets::telemetry::AI_PROVIDERS[0].id;
        let connected = widgets::telemetry::AiAuthProbe {
            source: AiAuthSource::CliFile,
            cli_installed: true,
            has_token: true,
            env_override: false,
            secret_key: "",
            env_var_hint: "",
        };
        let disconnected = widgets::telemetry::AiAuthProbe {
            source: AiAuthSource::None,
            cli_installed: false,
            has_token: false,
            env_override: false,
            secret_key: "",
            env_var_hint: "",
        };
        let fresh_records = HashMap::from([(
            provider.to_owned(),
            widgets::telemetry::AiProviderRefreshRecord {
                refreshed_at_unix_ms: now - (stale_ms - 1),
                source: "cli".to_owned(),
            },
        )]);
        let stale_records = HashMap::from([(
            provider.to_owned(),
            widgets::telemetry::AiProviderRefreshRecord {
                refreshed_at_unix_ms: now - stale_ms,
                source: "cli".to_owned(),
            },
        )]);

        assert_eq!(
            widgets::telemetry::ai_provider_robot_state_from_records(
                provider,
                &connected,
                false,
                &fresh_records,
                now,
            ),
            widgets::telemetry::AiAccountRobotState::Awake
        );
        assert_eq!(
            widgets::telemetry::ai_provider_robot_state_from_records(
                provider,
                &disconnected,
                false,
                &fresh_records,
                now,
            ),
            widgets::telemetry::AiAccountRobotState::Sleeping
        );
        assert_eq!(
            widgets::telemetry::ai_provider_robot_state_from_records(
                provider,
                &connected,
                false,
                &stale_records,
                now,
            ),
            widgets::telemetry::AiAccountRobotState::Thinking
        );
    }
}
