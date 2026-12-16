use opentaskbar_ui::flyout::FlyoutIcon;

/// Exercise real executable artwork in requested dumps without recording process names or paths.
pub fn review_icons(count: usize) -> impl Iterator<Item = FlyoutIcon> {
    let mut icons = Vec::new();
    for process in opentaskbar_widgets::telemetry::sample_processes() {
        let Some(path) = process.exe_path else {
            continue;
        };
        let Some(raw) = opentaskbar_platform::icon_cache::extract_process_icon_cached(&path) else {
            continue;
        };
        if icons
            .iter()
            .any(|icon: &FlyoutIcon| icon.bgra.as_slice() == raw.pixels.as_ref())
        {
            continue;
        }
        icons.push(FlyoutIcon {
            width: raw.width,
            height: raw.height,
            bgra: raw.pixels.to_vec(),
        });
        if icons.len() == count {
            break;
        }
    }
    icons.into_iter()
}
