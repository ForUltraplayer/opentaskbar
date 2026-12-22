use super::*;

#[test]
fn all_assets_embedded() {
    assert_eq!(bundled_fonts().len(), 4);
    assert!(bundled_fonts().iter().all(|bytes| bytes.len() > 100_000));
    assert_eq!(FLAG_LOCALES.len(), 25);
    assert!(
        FLAG_LOCALES
            .iter()
            .all(|locale| flag_bytes(locale).is_some())
    );
    // 5 fonts + 27 locale flags + 249 country flags + 26 theme files/licenses.
    assert_eq!(all_paths().len(), 5 + 27 + 249 + 26);
}

#[test]
fn asset_source_lists_and_loads_every_path() {
    let paths = all_paths();
    for path in paths {
        assert!(embedded_asset_bytes(path).is_some(), "missing {path}");
    }
    assert_eq!(embedded_asset_paths("themes").len(), 26);
    assert_eq!(embedded_asset_paths("flags").len(), 27 + 249);
    assert!(embedded_asset_bytes("flags/xx-XX.png").is_none());
    // The per-country flag completeness check against
    // `opentaskbar_platform::country_city::COUNTRIES` lives in
    // `opentaskbar-app` (platform coupling must not leak into this crate).
}
