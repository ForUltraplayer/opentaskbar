// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::assigning_clones, clippy::map_unwrap_or)]
use crate::*;
use opentaskbar_core::settings::WeatherPlace;

pub(crate) fn weather_picker_selection(settings: &DockSettings) -> (String, Vec<String>, usize) {
    let city_label = settings.weather_city.trim();
    if city_label.is_empty() {
        return (String::new(), Vec::new(), usize::MAX);
    }
    let country = weather_country_for(city_label);
    let city = city_label
        .rsplit_once(", ")
        .map_or(city_label, |(city, _)| city);
    let mut cities = city_list(&country);
    let index = select_weather_city(&mut cities, city);
    (country, cities, index)
}

/// Effective country displayed by the Weather country dropdown when no country
/// has been picked yet: matches `searchable_dropdown`'s fallback to the first
/// option so the city list loads immediately without forcing a country change.
pub(crate) fn effective_weather_country(
    selected_country: &str,
    countries: &[(String, String)],
) -> String {
    let trimmed = selected_country.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    countries
        .first()
        .map(|(_, name)| name.clone())
        .unwrap_or_default()
}

/// Returns `true` when it is safe to adopt the country dropdown's displayed
/// default into `weather_country`: only when neither a country nor a bare
/// saved city is configured yet (so a bare unresolved city like `"London"` is
/// never rewritten into `"London, Turkey"`).
pub(crate) fn should_adopt_default_weather_country(
    selected_country: &str,
    saved_city: &str,
) -> bool {
    selected_country.trim().is_empty() && saved_city.trim().is_empty()
}

fn select_weather_city(cities: &mut Vec<String>, city: &str) -> usize {
    if let Some(index) = cities.iter().position(|c| c.eq_ignore_ascii_case(city)) {
        index
    } else {
        let index = cities.len();
        cities.push(city.to_owned());
        index
    }
}

impl SettingsView {
    pub(crate) fn sync_weather_picker(&mut self, cx: &mut Context<Self>) {
        (
            self.weather_country,
            self.weather_cities,
            self.weather_city_index,
        ) = weather_picker_selection(&self.settings);
        self.weather_reload_generation = self.weather_reload_generation.wrapping_add(1);
        self.reset_weather_location_detection();
        if matches!(
            self.open_dropdown.as_deref(),
            Some("weather-country" | "weather-city")
        ) {
            self.open_dropdown = None;
        }
        self.country_picker.clear();
        self.city_picker.clear();
        self.ensure_weather_cities_loaded(cx);
    }

    /// Ensures the city list for the active (or displayed default) weather country
    /// is populated from the offline/disk cache and refreshed from the API when needed.
    pub(crate) fn ensure_weather_cities_loaded(&mut self, cx: &mut Context<Self>) {
        if should_adopt_default_weather_country(&self.weather_country, &self.settings.weather_city)
        {
            let countries = country_city::countries();
            let effective = effective_weather_country(&self.weather_country, &countries);
            if !effective.is_empty() {
                self.weather_country = effective;
            }
        }
        if self.weather_country.trim().is_empty() {
            return;
        }
        if self.weather_cities.is_empty() {
            self.weather_cities = city_list(&self.weather_country);
        }
        if !self.isolated_preview
            && (self.weather_cities.len() <= 1
                || !country_city::has_full_city_list(&self.weather_country))
        {
            self.refresh_weather_cities(cx);
        }
    }

    /// Persists `"City, Country"` as soon as a picker selection changes.
    pub(crate) fn apply_weather_location(&mut self, cx: &mut Context<Self>) {
        let Some(city) = self.weather_cities.get(self.weather_city_index).cloned() else {
            return;
        };
        self.reset_weather_location_detection();
        let next = if self.weather_country.is_empty() {
            city
        } else {
            format!("{city}, {}", self.weather_country)
        };
        if next != self.settings.weather_city {
            // A district belongs to the city it was picked in; show the new
            // city's fetched districts when it already has a cached list.
            self.settings.weather_place = None;
            self.weather_place_results = self.cached_weather_districts();
        }
        self.settings.weather_city = next;
        self.auto_save(cx);
    }

    /// Searches districts and neighbourhoods for the place picker's query, a
    /// moment after the last keystroke, in the selected country.
    pub(crate) fn search_weather_places(&mut self, cx: &mut Context<Self>) {
        self.weather_place_search_generation = self.weather_place_search_generation.wrapping_add(1);
        let generation = self.weather_place_search_generation;
        let query = self.place_picker.query.trim().to_owned();
        if query.chars().count() < 3 {
            // Back to an empty query: show the fetched district list again
            // instead of dropping to just "Whole city".
            self.weather_place_results = self.cached_weather_districts();
            return;
        }
        let country_code = country_city::country_code_for(&self.weather_country);
        let city = self
            .weather_cities
            .get(self.weather_city_index)
            .cloned()
            .unwrap_or_default();
        let lang = loc::language()
            .split(['-', '_'])
            .next()
            .filter(|part| part.len() == 2)
            .unwrap_or("en")
            .to_ascii_lowercase();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let current = this.update(cx, |view, _| {
                view.weather_place_search_generation == generation
            });
            if !matches!(current, Ok(true)) {
                return;
            }
            let results = cx
                .background_executor()
                .spawn(async move {
                    opentaskbar_widgets::telemetry::search_places(
                        &query,
                        country_code.as_deref(),
                        &city,
                        &lang,
                    )
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.weather_place_search_generation == generation {
                    view.weather_place_results = results;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Cache key of a district list: ISO country code plus the picked city.
    fn weather_district_key(country_code: Option<&str>, city: &str) -> String {
        format!(
            "{}|{}",
            country_code.unwrap_or_default().to_ascii_lowercase(),
            city.trim().to_lowercase()
        )
    }

    /// Key of the district list for the currently picked country/city.
    fn current_weather_district_key(&self) -> Option<String> {
        let city = self.weather_cities.get(self.weather_city_index)?.trim();
        if city.is_empty() {
            return None;
        }
        Some(Self::weather_district_key(
            country_city::country_code_for(&self.weather_country).as_deref(),
            city,
        ))
    }

    /// The fetched districts for the currently picked city, if cached.
    fn cached_weather_districts(&self) -> Vec<opentaskbar_widgets::telemetry::PlaceSuggestion> {
        let Some(key) = self.current_weather_district_key() else {
            return Vec::new();
        };
        self.weather_district_cache
            .as_ref()
            .filter(|(cached_key, _)| cached_key == &key)
            .map(|(_, districts)| districts.clone())
            .unwrap_or_default()
    }

    /// Fetches the picked city's districts in the background so the district
    /// picker already has options before anything is typed. A typed search
    /// still replaces the list while the user is searching.
    pub(crate) fn ensure_weather_district_list(&mut self, cx: &mut Context<Self>) {
        let Some(city) = self.weather_cities.get(self.weather_city_index).cloned() else {
            return;
        };
        if city.trim().is_empty() {
            return;
        }
        let country_code = country_city::country_code_for(&self.weather_country);
        let key = Self::weather_district_key(country_code.as_deref(), &city);
        if self
            .weather_district_cache
            .as_ref()
            .is_some_and(|(cached_key, _)| cached_key == &key)
        {
            self.weather_place_results = self.cached_weather_districts();
            return;
        }
        if self.weather_district_fetch_key.as_deref() == Some(key.as_str()) {
            return;
        }
        self.weather_district_generation = self.weather_district_generation.wrapping_add(1);
        let generation = self.weather_district_generation;
        self.weather_district_fetch_key = Some(key.clone());
        cx.spawn(async move |this, cx| {
            let districts = cx
                .background_executor()
                .spawn(async move {
                    opentaskbar_widgets::telemetry::fetch_city_districts_cached(
                        &city,
                        country_code.as_deref(),
                    )
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.weather_district_generation != generation {
                    return;
                }
                view.weather_district_fetch_key = None;
                view.weather_district_cache = Some((key, districts.clone()));
                if view.place_picker.query.trim().chars().count() < 3 {
                    view.weather_place_results = districts;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_weather_place(&mut self, place: Option<WeatherPlace>, cx: &mut Context<Self>) {
        self.reset_weather_location_detection();
        self.settings.weather_place = place;
        self.auto_save(cx);
    }

    /// "Whole city" first, then the saved place (until a search lists it) and
    /// the latest search results.
    fn weather_place_options(&self, cx: &mut Context<Self>) -> Vec<DropdownOption> {
        let current = self.settings.weather_place.as_ref();
        // The picked city sits right above this picker, so its name is not
        // repeated after every district label.
        let city = self
            .weather_cities
            .get(self.weather_city_index)
            .cloned()
            .unwrap_or_default();
        let same = |place: &WeatherPlace, latitude: f64, longitude: f64| {
            (place.latitude - latitude).abs() < 1e-4 && (place.longitude - longitude).abs() < 1e-4
        };
        let mut entries: Vec<(String, bool, Option<WeatherPlace>)> = vec![(
            loc::t(loc::Key::WeatherPlaceWholeCity).to_owned(),
            current.is_none(),
            None,
        )];
        if let Some(place) = current
            && !self
                .weather_place_results
                .iter()
                .any(|result| same(place, result.latitude, result.longitude))
        {
            entries.push((place.name.clone(), true, Some(place.clone())));
        }
        for result in &self.weather_place_results {
            let selected =
                current.is_some_and(|place| same(place, result.latitude, result.longitude));
            entries.push((
                result.label_for_city(&city),
                selected,
                Some(result.to_place()),
            ));
        }
        entries
            .into_iter()
            .map(|(label, selected, place)| {
                let entity = cx.entity().downgrade();
                DropdownOption {
                    label: SharedString::from(label),
                    flag_path: None,
                    glyph: None,
                    selected,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let place = place.clone();
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            this.place_picker.clear();
                            this.select_weather_place(place, cx);
                            cx.notify();
                        });
                    }),
                }
            })
            .collect()
    }

    fn reset_weather_location_detection(&mut self) {
        self.weather_location_generation = self.weather_location_generation.wrapping_add(1);
        self.weather_location_detection = WeatherLocationDetection::Idle;
    }

    fn detect_weather_location(&mut self, cx: &mut Context<Self>) {
        if self.weather_location_detection == WeatherLocationDetection::Pending {
            return;
        }
        self.weather_location_detection = WeatherLocationDetection::Pending;
        let generation = self.weather_location_generation;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let detected = match country_city::geolocation_sample().await {
                Ok(sample) => {
                    let current =
                        this.update(cx, |view, _| view.weather_location_generation == generation);
                    if !matches!(current, Ok(true)) {
                        return;
                    }
                    cx.background_executor()
                        .spawn(async move { crate::resolve_detected_location(sample) })
                        .await
                }
                Err(error) => {
                    opentaskbar_core::log::info(format!(
                        "Weather location detection failed: {error:?}"
                    ));
                    None
                }
            };
            let _ = this.update(cx, |view, cx| {
                if view.weather_location_generation != generation {
                    return;
                }
                if let Some((country, city, place)) = detected {
                    view.settings.weather_city = format!("{city}, {country}");
                    view.sync_weather_picker(cx);
                    // The exact fix, not the geocoded city centre.
                    view.settings.weather_place = place;
                    view.weather_location_detection = WeatherLocationDetection::Applied;
                    view.auto_save(cx);
                } else {
                    view.weather_location_detection = WeatherLocationDetection::Failed;
                }
                cx.notify();
            });
        })
        .detach();
    }
}

opentaskbar_core::translation_bundle! {
    struct WeatherPickerStrings {
        country: loc::Key::WeatherCountry,
        country_desc: loc::Key::SettingDescWeatherCountry,
        city_province: loc::Key::WeatherCityProvince,
        city_desc: loc::Key::SettingDescWeatherCity,
        place: loc::Key::WeatherPlace,
        place_desc: loc::Key::SettingDescWeatherPlace,
        refresh_cities: loc::Key::WeatherRefreshCities,
        refresh_cities_desc: loc::Key::SettingDescWeatherRefreshCities,
        fetch_from_api: loc::Key::WeatherFetchFromApi,
        detect_location: loc::Key::WeatherDetectLocation,
        detect_location_desc: loc::Key::SettingDescWeatherDetectLocation,
        unit: loc::Key::WeatherUnit,
    }
}

impl SettingsView {
    /// Loads the full country list from `country_city::fetch_countries` off the UI thread.
    /// The complete offline ISO catalogue is shown immediately; the API list replaces it.
    pub(crate) fn refresh_weather_countries(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let countries = cx
                .background_executor()
                .spawn(async { country_city::fetch_countries() })
                .await;
            let _ = this.update(cx, |view, cx| {
                if !countries.is_empty() {
                    view.ensure_weather_cities_loaded(cx);
                    view.ensure_prayer_cities_loaded(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Refreshes the city list from `country_city::fetch_cities` off the UI thread.
    /// The offline catalogue is shown immediately; the live list replaces it on arrival.
    pub(crate) fn refresh_weather_cities(&mut self, cx: &mut Context<Self>) {
        let country = self.weather_country.clone();
        if country.is_empty() {
            return;
        }
        let generation = self.weather_reload_generation;
        cx.spawn(async move |this, cx| {
            let requested_country = country.clone();
            let fetched = cx
                .background_executor()
                .spawn(async move { country_city::fetch_cities(&requested_country) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if !fetched.is_empty()
                    && view.weather_country.eq_ignore_ascii_case(&country)
                    && view.weather_reload_generation == generation
                {
                    let selected = view.weather_cities.get(view.weather_city_index).cloned();
                    view.weather_cities = fetched;
                    view.weather_city_index = selected.as_deref().map_or(usize::MAX, |name| {
                        select_weather_city(&mut view.weather_cities, name)
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn render_weather_picker(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = loc::t(WeatherPickerStrings::BUNDLE);
        let countries = country_city::countries();
        let effective_country = effective_weather_country(&self.weather_country, &countries);
        let fallback_cities = if self.weather_cities.is_empty() && !effective_country.is_empty() {
            city_list(&effective_country)
        } else {
            Vec::new()
        };
        let using_fallback_cities = self.weather_cities.is_empty();
        let cities = if using_fallback_cities {
            &fallback_cities
        } else {
            &self.weather_cities
        };

        let country_opts: Vec<DropdownOption> = countries
            .into_iter()
            .map(|(code, name)| {
                let entity = cx.entity().downgrade();
                let flag_name = name.clone();
                let country_name = name.clone();
                DropdownOption {
                    label: SharedString::from(name),
                    flag_path: country_flag_path(&flag_name).or_else(|| country_flag_path(&code)),
                    glyph: None,
                    selected: self.weather_country.eq_ignore_ascii_case(&country_name),
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            this.weather_country = country_name.clone();
                            this.weather_cities = city_list(&this.weather_country);
                            this.weather_city_index = usize::MAX;
                            this.reset_weather_location_detection();
                            this.refresh_weather_cities(cx);
                            cx.notify();
                        });
                    }),
                }
            })
            .collect();

        let city_opts: Vec<DropdownOption> = cities
            .iter()
            .enumerate()
            .map(|(idx, c)| {
                let entity = cx.entity().downgrade();
                let city_name = c.clone();
                let country_fallback = effective_country.clone();
                let selected = !self.weather_cities.is_empty() && self.weather_city_index == idx;
                DropdownOption {
                    label: SharedString::from(c.clone()),
                    flag_path: None,
                    glyph: None,
                    selected,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            if using_fallback_cities
                                && this.weather_country.trim().is_empty()
                                && !country_fallback.is_empty()
                            {
                                this.weather_country = country_fallback.clone();
                            }
                            if this.weather_cities.is_empty() && !this.weather_country.is_empty() {
                                this.weather_cities = city_list(&this.weather_country);
                            }
                            this.weather_city_index =
                                select_weather_city(&mut this.weather_cities, &city_name);
                            this.apply_weather_location(cx);
                            cx.notify();
                        });
                    }),
                }
            })
            .collect();

        let place_opts = self.weather_place_options(cx);

        let unit_opts: Vec<DropdownOption> = [
            (TemperatureUnit::Celsius, "°C"),
            (TemperatureUnit::Fahrenheit, "°F"),
        ]
        .into_iter()
        .map(|(unit, lbl)| {
            let entity = cx.entity().downgrade();
            DropdownOption {
                label: SharedString::from(lbl),
                flag_path: None,
                glyph: None,
                selected: self.settings.weather_unit == unit,
                on_select: std::rc::Rc::new(move |_win, app| {
                    let _ = entity.update(app, |this, cx| {
                        this.open_dropdown = None;
                        this.settings.weather_unit = unit;
                        this.auto_save(cx);
                    });
                }),
            }
        })
        .collect();

        vec![
            self.setting_row(
                None,
                t,
                Some("\u{E774}"),
                s.country,
                Some(s.country_desc.into()),
                self.make_searchable_dropdown(
                    "weather-country",
                    t,
                    &self.country_picker_focus,
                    &country_opts,
                    cx,
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                None,
                t,
                Some("\u{E707}"),
                s.city_province,
                Some(s.city_desc.into()),
                self.make_searchable_dropdown(
                    "weather-city",
                    t,
                    &self.city_picker_focus,
                    &city_opts,
                    cx,
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                None,
                t,
                Some("\u{E819}"),
                s.place,
                Some(s.place_desc.into()),
                self.make_searchable_dropdown(
                    "weather-place",
                    t,
                    &self.place_picker_focus,
                    &place_opts,
                    cx,
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                None,
                t,
                Some("\u{E896}"),
                s.refresh_cities,
                Some(s.refresh_cities_desc.into()),
                button(
                    "btn-weather-fetch-cities",
                    t,
                    s.fetch_from_api,
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, _, cx| {
                        this.refresh_weather_countries(cx);
                        this.refresh_weather_cities(cx);
                    }),
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                None,
                t,
                Some("\u{E81D}"),
                s.detect_location,
                Some(s.detect_location_desc.into()),
                button_with_state(
                    "btn-weather-detect-location",
                    t,
                    if self.weather_location_detection == WeatherLocationDetection::Pending {
                        loc::t(loc::Key::QuickLoading)
                    } else {
                        s.detect_location
                    },
                    ButtonVariant::Secondary,
                    self.weather_location_detection != WeatherLocationDetection::Pending,
                    cx.listener(|this, _, _, cx| this.detect_weather_location(cx)),
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                Some("WeatherUnit"),
                t,
                Some("\u{E9CA}"),
                s.unit,
                None,
                self.make_dropdown("weather-unit", t, unit_opts, cx),
                SettingRowLayout::Inline,
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_selection_follows_imported_city_and_reset() {
        let mut settings = DockSettings {
            weather_city: "Hanoi, Vietnam".to_owned(),
            ..DockSettings::default()
        };
        let (country, cities, index) = weather_picker_selection(&settings);
        assert_eq!(country, "Vietnam");
        assert!(cities[index].eq_ignore_ascii_case("Hanoi"));

        settings.weather_city = "Small Town, Canada".to_owned();
        let (country, cities, index) = weather_picker_selection(&settings);
        assert_eq!(country, "Canada");
        assert_eq!(cities[index], "Small Town");

        let (country, cities, index) = weather_picker_selection(&DockSettings::default());
        assert_eq!(country, "");
        assert_eq!(cities, [] as [String; 0]);
        assert_eq!(index, usize::MAX);
    }

    #[test]
    fn effective_weather_country_uses_displayed_default_when_unselected() {
        let countries = vec![
            ("TR".to_owned(), "Turkey".to_owned()),
            ("DE".to_owned(), "Germany".to_owned()),
        ];
        assert_eq!(effective_weather_country("", &countries), "Turkey");
        assert_eq!(effective_weather_country("  ", &countries), "Turkey");
        assert_eq!(effective_weather_country("Germany", &countries), "Germany");
        assert_eq!(effective_weather_country("", &[]), "");
        // Fresh unconfigured settings adopt the displayed default country, while a
        // bare unresolved saved city (`"London"`) must never be paired with it.
        assert!(should_adopt_default_weather_country("", ""));
        assert!(should_adopt_default_weather_country("  ", "   "));
        assert!(!should_adopt_default_weather_country("", "London"));
        assert!(!should_adopt_default_weather_country("Germany", ""));
    }
}
