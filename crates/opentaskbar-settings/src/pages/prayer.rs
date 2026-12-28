// Best-effort async city refresh; dropped entity updates are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use crate::*;
use opentaskbar_widgets::telemetry::{PRAYER_METHODS, auto_prayer_method, prayer_method_key};

/// Resolves a first-open `(ISO alpha-2 country code, city)` suggestion from `settings.weather_city`.
///
/// Trims `weather_city`, splits on its last comma into `(city, country_hint)` and matches an
/// ISO alpha-2 code or country name against the offline country catalogue. For a bare city,
/// consults `country_city::find_cached_country_for_city`. Returns `None` for empty cities,
/// unknown country hints or unresolved bare cities (never falls back to a default country).
pub fn suggest_prayer_location_from_weather(weather_city: &str) -> Option<(String, String)> {
    let trimmed = weather_city.trim();
    if trimmed.is_empty() {
        return None;
    }
    let countries = country_city::countries();
    let find_code = |hint: &str| -> Option<String> {
        let h = hint.trim();
        if h.is_empty() {
            return None;
        }
        countries
            .iter()
            .find(|(code, name)| code.eq_ignore_ascii_case(h) || name.eq_ignore_ascii_case(h))
            .map(|(code, _)| code.clone())
    };
    if let Some((city_raw, country_raw)) = trimmed.rsplit_once(',') {
        let city = city_raw.trim();
        let code = find_code(country_raw)?;
        if city.is_empty() {
            return None;
        }
        return Some((code, city.to_owned()));
    }
    let country_name = country_city::find_cached_country_for_city(trimmed)?;
    let code = find_code(country_name)?;
    Some((code, trimmed.to_owned()))
}

/// Effective `(ISO alpha-2 code, display name)` for the Prayer picker: matches
/// the saved code or country name, or falls back to the locked transient UI
/// default (or first country displayed by `searchable_dropdown`) so the city
/// list loads without forcing a country change or flipping mid-session.
pub(crate) fn effective_prayer_country(
    saved_country: &str,
    default_code: Option<&str>,
    countries: &[(String, String)],
) -> Option<(String, String)> {
    let trimmed = saved_country.trim();
    if !trimmed.is_empty() {
        return countries
            .iter()
            .find(|(code, name)| {
                code.eq_ignore_ascii_case(trimmed) || name.eq_ignore_ascii_case(trimmed)
            })
            .cloned();
    }
    if let Some(fallback) = default_code.map(str::trim).filter(|code| !code.is_empty())
        && let Some(found) = countries
            .iter()
            .find(|(code, name)| {
                code.eq_ignore_ascii_case(fallback) || name.eq_ignore_ascii_case(fallback)
            })
            .cloned()
    {
        return Some(found);
    }
    countries.first().cloned()
}

impl SettingsView {
    /// Ensures the active (or displayed default) Prayer country's cities are
    /// loaded from the API whenever the local offline/disk cache is incomplete.
    pub(crate) fn ensure_prayer_cities_loaded(&mut self, cx: &mut Context<Self>) {
        let countries = country_city::countries();
        let Some((code, name)) = effective_prayer_country(
            &self.settings.prayer_country,
            self.prayer_default_country.as_deref(),
            &countries,
        ) else {
            return;
        };
        if self.settings.prayer_country.trim().is_empty() {
            if self.prayer_default_country.is_none() {
                self.prayer_default_country = Some(code.clone());
            }
        } else {
            self.prayer_default_country = None;
        }
        if !self.isolated_preview
            && (country_city::cities(&name).is_empty() || !country_city::has_full_city_list(&name))
        {
            self.refresh_prayer_cities(code, name, cx);
        }
    }

    /// Refreshes the Prayer city list off the UI thread, discarding delayed responses
    /// if the selected country or reload generation changed in the meantime.
    pub(crate) fn refresh_prayer_cities(
        &mut self,
        country_code: String,
        country_name: String,
        cx: &mut Context<Self>,
    ) {
        if country_name.is_empty() {
            return;
        }
        self.prayer_reload_generation = self.prayer_reload_generation.wrapping_add(1);
        let generation = self.prayer_reload_generation;
        cx.spawn(async move |this, cx| {
            let fetched = cx
                .background_executor()
                .spawn(async move { country_city::fetch_cities(&country_name) })
                .await;
            let _ = this.update(cx, |view, cx| {
                let current_code = effective_prayer_country(
                    &view.settings.prayer_country,
                    view.prayer_default_country.as_deref(),
                    &country_city::countries(),
                )
                .map(|(code, _)| code);
                if !fetched.is_empty()
                    && view.prayer_reload_generation == generation
                    && current_code.is_some_and(|code| code.eq_ignore_ascii_case(&country_code))
                {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn render_prayer_picker(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let countries = country_city::countries();
        let saved_country = self.settings.prayer_country.trim();
        let effective_country = effective_prayer_country(
            saved_country,
            self.prayer_default_country.as_deref(),
            &countries,
        );
        let effective_code = effective_country
            .as_ref()
            .map(|(code, _)| code.clone())
            .unwrap_or_default();
        let country_name = effective_country
            .as_ref()
            .map(|(_, name)| name.clone())
            .unwrap_or_default();

        let country_opts: Vec<DropdownOption> = countries
            .iter()
            .map(|(code, name)| {
                let entity = cx.entity().downgrade();
                let code_val = code.clone();
                let name_val = name.clone();
                let selected = if saved_country.is_empty() {
                    !effective_code.is_empty() && effective_code.eq_ignore_ascii_case(&code_val)
                } else {
                    saved_country.eq_ignore_ascii_case(&code_val)
                        || saved_country.eq_ignore_ascii_case(&name_val)
                };
                DropdownOption {
                    label: SharedString::from(name.clone()),
                    flag_path: country_flag_path(name).or_else(|| country_flag_path(code)),
                    glyph: None,
                    selected,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            this.prayer_country_picker.clear();
                            this.prayer_city_picker.clear();
                            this.prayer_default_country = None;
                            if !this
                                .settings
                                .prayer_country
                                .trim()
                                .eq_ignore_ascii_case(&code_val)
                            {
                                // Country change clears dependent city selection atomically.
                                this.settings.prayer_country.clone_from(&code_val);
                                this.settings.prayer_city.clear();
                                this.auto_save(cx);
                            }
                            this.refresh_prayer_cities(code_val.clone(), name_val.clone(), cx);
                            cx.notify();
                        });
                    }),
                }
            })
            .collect();

        let mut cities = if country_name.is_empty() {
            Vec::new()
        } else {
            country_city::cities(&country_name)
        };
        let saved_city = self.settings.prayer_city.trim();
        if !saved_city.is_empty() && !cities.iter().any(|c| c.eq_ignore_ascii_case(saved_city)) {
            cities.push(saved_city.to_owned());
        }
        // Allow typed custom cities when remote lookup is unavailable or omits a town.
        let typed_city = self.prayer_city_picker.query.trim();
        if !country_name.is_empty()
            && !typed_city.is_empty()
            && !cities.iter().any(|c| c.eq_ignore_ascii_case(typed_city))
        {
            cities.push(typed_city.to_owned());
        }

        let city_opts: Vec<DropdownOption> = cities
            .into_iter()
            .map(|city| {
                let entity = cx.entity().downgrade();
                let selected = !saved_city.is_empty() && city.eq_ignore_ascii_case(saved_city);
                let city_val = city.clone();
                let code_fallback = effective_code.clone();
                DropdownOption {
                    label: SharedString::from(city),
                    flag_path: None,
                    glyph: None,
                    selected,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            this.prayer_city_picker.clear();
                            if this.settings.prayer_country.trim().is_empty()
                                && !code_fallback.is_empty()
                            {
                                this.settings.prayer_country.clone_from(&code_fallback);
                                this.prayer_default_country = None;
                            }
                            this.settings.prayer_city.clone_from(&city_val);
                            this.auto_save(cx);
                            cx.notify();
                        });
                    }),
                }
            })
            .collect();

        let auto_label = if self.settings.prayer_country.trim().is_empty() {
            loc::t(loc::Key::PrayerMethodAuto).to_owned()
        } else if let Some(key) =
            prayer_method_key(auto_prayer_method(&self.settings.prayer_country))
        {
            format!("{} · {}", loc::t(loc::Key::PrayerMethodAuto), loc::t(key))
        } else {
            loc::t(loc::Key::PrayerMethodAuto).to_owned()
        };
        let mut methods = vec![(auto_label, None)];
        methods.extend(
            PRAYER_METHODS
                .iter()
                .map(|(id, key)| (loc::t(key).to_owned(), Some(*id))),
        );
        let method = self.enum_dropdown(
            "prayer-method",
            t,
            methods,
            self.settings.prayer_method,
            |view, m, cx| {
                view.settings.prayer_method = m;
                view.auto_save(cx);
            },
            cx,
        );

        let mut rows = Vec::new();
        // First-open suggestion from Weather city: displayed only while unconfigured and
        // persisted strictly upon explicit user confirmation.
        if self.settings.prayer_country.trim().is_empty()
            && self.settings.prayer_city.trim().is_empty()
            && let Some((s_code, s_city)) =
                suggest_prayer_location_from_weather(&self.settings.weather_city)
        {
            let s_country_name = countries
                .iter()
                .find(|(code, _)| code.eq_ignore_ascii_case(&s_code))
                .map_or_else(|| s_code.clone(), |(_, name)| name.clone());
            let suggestion_text = format!("{s_city}, {s_country_name}");
            let code_for_apply = s_code;
            let city_for_apply = s_city;
            let name_for_fetch = s_country_name;
            rows.push(
                self.setting_row(
                    None,
                    t,
                    Some("\u{E81D}"),
                    loc::t(loc::Key::PrayerChooseCity),
                    Some(suggestion_text.into()),
                    button(
                        "btn-prayer-apply-suggestion",
                        t,
                        loc::t(loc::Key::Apply),
                        ButtonVariant::Primary,
                        cx.listener(move |this, _, _, cx| {
                            this.settings.prayer_country.clone_from(&code_for_apply);
                            this.settings.prayer_city.clone_from(&city_for_apply);
                            this.prayer_default_country = None;
                            this.auto_save(cx);
                            this.refresh_prayer_cities(
                                code_for_apply.clone(),
                                name_for_fetch.clone(),
                                cx,
                            );
                        }),
                    ),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }

        rows.push(self.setting_row(
            Some("PrayerCountryLabel"),
            t,
            Some("\u{E774}"),
            loc::t(loc::Key::PrayerCountryLabel),
            None,
            self.make_searchable_dropdown(
                "prayer-country",
                t,
                &self.prayer_country_picker_focus,
                &country_opts,
                cx,
            ),
            SettingRowLayout::Inline,
        ));
        rows.push(self.setting_row(
            Some("PrayerCityLabel"),
            t,
            Some("\u{E707}"),
            loc::t(loc::Key::PrayerCityLabel),
            None,
            self.make_searchable_dropdown(
                "prayer-city",
                t,
                &self.prayer_city_picker_focus,
                &city_opts,
                cx,
            ),
            SettingRowLayout::Inline,
        ));
        rows.push(self.setting_row(
            Some("PrayerMethodLabel"),
            t,
            Some("\u{E823}"),
            loc::t(loc::Key::PrayerMethodLabel),
            None,
            method,
            SettingRowLayout::Inline,
        ));
        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E916}"),
                loc::t(loc::Key::PrayerCountdownHours),
                None,
                self.bool_switch(
                    "prayer-countdown-hours",
                    t,
                    BoolSwitchBinding::Extra {
                        key: widgets::telemetry::PRAYER_COUNTDOWN_HOURS_SETTING.into(),
                        default: false,
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );
        let reminder = self.bool_switch(
            "prayer-reminders",
            t,
            BoolSwitchBinding::Field {
                checked: self.settings.prayer_reminder_enabled,
                field: |s| &mut s.prayer_reminder_enabled,
            },
            cx,
        );
        rows.push(self.setting_row(
            Some("PrayerReminders"),
            t,
            Some("\u{EA8F}"),
            loc::t(loc::Key::PrayerReminders),
            None,
            reminder,
            SettingRowLayout::Inline,
        ));

        if self.settings.prayer_reminder_enabled {
            let options = [
                ("PrayerReminderAtTime", 0),
                ("PrayerReminderLead5", 5),
                ("PrayerReminderLead10", 10),
                ("PrayerReminderLead15", 15),
            ]
            .map(|(key, v)| (loc::t(key), v))
            .to_vec();
            let lead = self.enum_dropdown(
                "prayer-lead",
                t,
                options,
                self.settings.prayer_reminder_lead_minutes,
                |view, v, cx| {
                    view.settings.prayer_reminder_lead_minutes = v;
                    view.auto_save(cx);
                },
                cx,
            );
            rows.push(self.setting_row(
                Some("PrayerReminderAtTime"),
                t,
                Some("\u{E916}"),
                loc::t(loc::Key::PrayerReminderAtTime),
                None,
                lead,
                SettingRowLayout::Inline,
            ));
        }

        // Additional prayer locations: country + city inputs and an add button
        // (at most 4 locations in total; the method stays global).
        {
            const COUNTRY_KEY: &str = "prayer-extra-country";
            const CITY_KEY: &str = "prayer-extra-city";
            let extras = self.settings.prayer_extra_locations();
            let can_add = extras.len() + 1 < opentaskbar_core::settings::MAX_PRAYER_LOCATIONS;
            let controls = div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(self.render_widget_text_field(
                    COUNTRY_KEY,
                    loc::t(loc::Key::PrayerCountryLabel).to_owned(),
                    false,
                    t,
                    window,
                    cx,
                ))
                .child(self.render_widget_text_field(
                    CITY_KEY,
                    loc::t(loc::Key::PrayerCityLabel).to_owned(),
                    false,
                    t,
                    window,
                    cx,
                ))
                .child(button_with_state(
                    "btn-prayer-add-location",
                    t,
                    loc::t(loc::Key::Apply),
                    ButtonVariant::Secondary,
                    can_add,
                    cx.listener(move |this, _, _, cx| {
                        let country = this
                            .text_field_ref(ActiveTextField::WidgetInput(COUNTRY_KEY))
                            .0
                            .trim()
                            .to_owned();
                        let city = this
                            .text_field_ref(ActiveTextField::WidgetInput(CITY_KEY))
                            .0
                            .trim()
                            .to_owned();
                        if !(country.len() == 2 && country.chars().all(|c| c.is_ascii_alphabetic()))
                            || city.is_empty()
                            || city.len() > 80
                        {
                            return;
                        }
                        let mut locations = this.settings.prayer_extra_locations();
                        let before = locations.len();
                        locations.push((country, city));
                        this.settings.set_prayer_extra_locations(&locations);
                        if this.settings.prayer_extra_locations().len() > before {
                            this.widget_input_buffers.remove(COUNTRY_KEY);
                            this.widget_input_selections.remove(COUNTRY_KEY);
                            this.widget_input_buffers.remove(CITY_KEY);
                            this.widget_input_selections.remove(CITY_KEY);
                            this.auto_save(cx);
                            cx.notify();
                        }
                    }),
                ));
            rows.push(self.setting_row(
                None,
                t,
                Some("\u{E710}"),
                loc::t(loc::Key::PrayerExtraLocations),
                None,
                controls,
                SettingRowLayout::Inline,
            ));
            for (idx, (country, city)) in extras.iter().enumerate() {
                let location_val = (country.clone(), city.clone());
                rows.push(self.setting_row(
                    None,
                    t,
                    Some("\u{E823}"),
                    format!("{country} · {city}"),
                    None,
                    button(
                        SharedString::from(format!("btn-prayer-remove-location-{idx}")),
                        t,
                        loc::t(loc::Key::WidgetRemove),
                        ButtonVariant::Secondary,
                        cx.listener(move |this, _, _, cx| {
                            let mut locations = this.settings.prayer_extra_locations();
                            locations.retain(|loc| loc != &location_val);
                            this.settings.set_prayer_extra_locations(&locations);
                            this.auto_save(cx);
                        }),
                    ),
                    SettingRowLayout::Inline,
                ));
            }
        }

        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_city_handoff_resolves_iso_country_and_cached_bare_city() {
        assert_eq!(
            suggest_prayer_location_from_weather("Ankara, TR"),
            Some(("TR".to_owned(), "Ankara".to_owned()))
        );
        assert_eq!(
            suggest_prayer_location_from_weather("  Istanbul, Turkey  "),
            Some(("TR".to_owned(), "Istanbul".to_owned()))
        );
        assert_eq!(
            suggest_prayer_location_from_weather("Istanbul"),
            Some(("TR".to_owned(), "Istanbul".to_owned()))
        );
        // Unknown hint, empty city or unresolved bare city stay empty (no default-country fallback).
        assert_eq!(suggest_prayer_location_from_weather(""), None);
        assert_eq!(suggest_prayer_location_from_weather("   "), None);
        assert_eq!(suggest_prayer_location_from_weather(", TR"), None);
        assert_eq!(
            suggest_prayer_location_from_weather("Atlantis, NowhereLand"),
            None
        );
        assert_eq!(
            suggest_prayer_location_from_weather("UnresolvedBareTownXYZ"),
            None
        );
    }

    #[test]
    fn effective_prayer_country_falls_back_to_displayed_default_when_unconfigured() {
        let offline = vec![
            ("TR".to_owned(), "Turkey".to_owned()),
            ("DE".to_owned(), "Germany".to_owned()),
        ];
        let fetched = vec![
            ("AF".to_owned(), "Afghanistan".to_owned()),
            ("DE".to_owned(), "Germany".to_owned()),
            ("TR".to_owned(), "Turkey".to_owned()),
        ];
        assert_eq!(
            effective_prayer_country("", None, &offline),
            Some(("TR".to_owned(), "Turkey".to_owned()))
        );
        // Once the UI locks the initial default ("TR"), re-ordering by API fetch must
        // keep Turkey selected instead of flipping mid-session to Afghanistan.
        assert_eq!(
            effective_prayer_country("", Some("TR"), &fetched),
            Some(("TR".to_owned(), "Turkey".to_owned()))
        );
        assert_eq!(
            effective_prayer_country(" de ", Some("TR"), &fetched),
            Some(("DE".to_owned(), "Germany".to_owned()))
        );
        assert_eq!(
            effective_prayer_country("Germany", Some("TR"), &fetched),
            Some(("DE".to_owned(), "Germany".to_owned()))
        );
        assert_eq!(effective_prayer_country("ZZ", Some("TR"), &fetched), None);
    }
}
