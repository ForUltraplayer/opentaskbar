use super::{PromptLayout, clamp_axis, confirm_answer, prompt_button_width, prompt_ok_foreground};

#[test]
fn clamp_axis_never_panics_on_narrow_or_short_work_areas() {
    // Normal: centred on the cursor, inside the 12 px margins.
    assert_eq!(clamp_axis(500, 340, 0, 1920, 12), 500);
    assert_eq!(clamp_axis(-50, 340, 0, 1920, 12), 12);
    assert_eq!(clamp_axis(1800, 340, 0, 1920, 12), 1920 - 340 - 12);
    // Work area narrower than the window + margins: previously `min > max` panicked.
    assert_eq!(clamp_axis(100, 340, 0, 300, 12), 12);
    assert_eq!(clamp_axis(-400, 500, 1000, 1200, 12), 1012);
    // Degenerate / empty work area.
    assert_eq!(clamp_axis(0, 156, 0, 0, 12), 12);
}

#[test]
fn turkish_save_button_is_never_clipped() {
    let dpi = 1.0;
    // Short labels keep the 88 DIP minimum.
    assert_eq!(prompt_button_width(40, dpi), 88);
    // "Değişiklikleri kaydet" measures ~130 px at 13 px Segoe UI → 130 + 28 padding.
    assert_eq!(prompt_button_width(130, dpi), 158);
    assert_eq!(prompt_button_width(130, 1.5), 130 + 42);

    let save_w = prompt_button_width(130, dpi);
    let cancel_w = prompt_button_width(30, dpi);
    let layout = PromptLayout::compute(dpi, 13, 120, save_w, cancel_w, 0);
    // Right-to-left, inside the client area, no overlap.
    assert_eq!(layout.save_x + layout.save_w, layout.client_w - layout.pad);
    assert!(layout.cancel_x + layout.cancel_w <= layout.save_x);
    assert!(layout.cancel_x >= layout.pad);
    // Label tall enough for ğ/ş/ç/İ and the edit/buttons stacked below it.
    assert!(layout.label_h >= 24);
    assert!(layout.edit_top >= layout.label_top + layout.label_h);
    assert!(layout.btn_y >= layout.edit_bottom);
    assert!(layout.btn_y + layout.btn_h < layout.client_h);
}

#[test]
fn prompt_widens_for_wide_buttons_and_respects_real_client_width() {
    let dpi = 1.25;
    let save_w = prompt_button_width(260, dpi);
    let cancel_w = prompt_button_width(120, dpi);
    let layout = PromptLayout::compute(dpi, 16, 0, save_w, cancel_w, 0);
    assert!(layout.client_w >= save_w + cancel_w + layout.pad * 2);
    assert!(layout.cancel_x >= layout.pad);

    let wider = PromptLayout::compute(dpi, 16, 0, save_w, cancel_w, layout.client_w + 40);
    assert_eq!(wider.client_w, layout.client_w + 40);
    assert_eq!(wider.save_x + wider.save_w, wider.client_w - wider.pad);
}

#[test]
fn confirm_only_accepts_explicit_yes() {
    assert!(confirm_answer(6)); // IDYES
    assert!(!confirm_answer(7)); // IDNO
    assert!(!confirm_answer(2)); // IDCANCEL (Escape)
    assert!(!confirm_answer(0)); // creation failure
}

#[test]
fn prompt_inherits_only_the_owner_topmost_flag() {
    use super::{WS_EX_DLGMODALFRAME, WS_EX_TOPMOST, prompt_ex_style};
    let top = WS_EX_DLGMODALFRAME | WS_EX_TOPMOST;
    assert_eq!(prompt_ex_style(None), top);
    assert_eq!(prompt_ex_style(Some(0)), WS_EX_DLGMODALFRAME);
    assert_eq!(prompt_ex_style(Some(0x100)), WS_EX_DLGMODALFRAME);
    assert_eq!(prompt_ex_style(Some(0x100 | WS_EX_TOPMOST)), top);
}

#[test]
fn ok_button_foreground_follows_the_active_accent_contrast() {
    use opentaskbar_design::tokens::Rgba;

    let pal = opentaskbar_design::Palette {
        accent: (0x38, 0xbd, 0xf8),
        ..opentaskbar_design::DARK
    };
    let fg = prompt_ok_foreground(&pal);
    let accent = Rgba::from_rgb(pal.accent.0, pal.accent.1, pal.accent.2);
    let foreground = Rgba::from_rgb(fg.0, fg.1, fg.2);
    assert!(accent.contrast_ratio(foreground) >= 4.5);
}
