use crate::*;

impl SettingsView {
    pub(crate) fn apply_accent_swatch(
        &mut self,
        hex: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let mut map = self
            .settings
            .extra
            .get("ThemeTokens")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for key in ["AccentBrush", "WidgetAccent", "StrokeFocus"] {
            map.insert(key.to_owned(), json!(hex));
        }
        persist_theme_tokens(&mut self.settings, map);
        self.sync_settings_glass(window);
        self.auto_save(cx);
    }
}
