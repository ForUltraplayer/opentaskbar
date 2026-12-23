#![allow(clippy::redundant_closure_for_method_calls)]
use super::*;

#[test]
fn renderer_weights_and_numeric_features_follow_the_role() {
    for role in [
        TypeRole::Body,
        TypeRole::Control,
        TypeRole::RowTitle,
        TypeRole::ControlNumeric,
    ] {
        assert_eq!(dwrite_role_weight(role).0, i32::from(role.spec().weight));
        #[cfg(feature = "gpui")]
        {
            assert_eq!(gpui_role_weight(role).0, f32::from(role.spec().weight));
            let features = gpui_role_features(role);
            assert_eq!(
                features
                    .tag_value_list()
                    .iter()
                    .any(|(tag, value)| tag == "tnum" && *value == 1),
                role.tabular_figures()
            );
        }
    }
}

#[test]
fn native_face_is_non_empty_and_list_has_fallbacks() {
    assert_eq!(native_ui_face(), INTER_FAMILY);
    assert_ne!(system_menu_face(), "");
    let list = ui_family_list();
    assert!(list.starts_with(INTER_FAMILY), "{list}");
    assert!(list.contains(','), "{list}");
    for expected in [
        "Segoe UI",
        "Nirmala UI",
        "Yu Gothic UI",
        "Microsoft YaHei UI",
        "Microsoft JhengHei UI",
        "Malgun Gothic",
    ] {
        assert!(list.contains(expected), "{list} missing {expected}");
    }
    assert_eq!(ui_locale().len(), 5);
}

#[test]
fn all_four_inter_weights_are_registered() {
    assert_eq!(INTER_WEIGHTS, [400, 500, 600, 700]);
    for weight in INTER_WEIGHTS {
        assert!(inter_font_file(weight).is_some());
        assert_eq!(inter_family_for_weight(weight), INTER_FAMILY);
    }
    assert_eq!(
        bundled_fonts(),
        bundled_font_files().map(|(_, bytes)| bytes)
    );
    assert!(inter_font_file(800).is_none());
}

#[test]
fn font_size_is_clamped_and_scales() {
    let _font_lock = lock_font_size();
    set_font_size(18.0);
    assert!((font_size() - 18.0).abs() < 0.01);
    assert!((scaled_size(13.0) - 18.0).abs() < 0.01);
    set_font_size(13.0);
}

#[test]
fn scaled_role_size_and_line_height_follow_the_user_font_scale() {
    let _font_lock = lock_font_size();
    set_font_size(13.0);
    assert_eq!(scaled_role_size(TypeRole::PageTitle), 24.0);
    assert_eq!(scaled_role_line_height(TypeRole::PageTitle), 32.0);

    set_font_size(19.5);
    assert_eq!(scaled_role_size(TypeRole::PageTitle), 36.0);
    assert_eq!(scaled_role_line_height(TypeRole::PageTitle), 48.0);
    set_font_size(13.0);
}

#[test]
fn control_min_height_grows_with_font_scale_without_shrinking_below_base() {
    let _font_lock = lock_font_size();
    for size in [9.0_f32, 13.0, 18.0, 24.0] {
        set_font_size(size);
        let h = control_min_height(28.0, 11.5, 4.0);
        assert!(h >= 28.0, "size={size} h={h}");
        assert!(
            h >= scaled_size(11.5) + 8.0,
            "size={size} h={h} scaled={}",
            scaled_size(11.5)
        );
    }
    set_font_size(13.0);
}

#[test]
fn installed_fonts_contains_system_face() {
    assert!(
        installed_fonts()
            .iter()
            .any(|f| f.eq_ignore_ascii_case(system_menu_face()))
    );
}

#[test]
fn family_membership_agrees_with_the_full_installed_list() {
    let list = installed_fonts();
    for family in list.iter().take(8) {
        assert!(
            font_family_installed(family),
            "membership probe missed {family:?}"
        );
        let canonical = installed_family(family).expect("canonical name for an installed family");
        assert!(canonical.eq_ignore_ascii_case(family));
    }
    assert!(!font_family_installed("OpenTaskbar Missing Family"));
    assert_eq!(installed_family("OpenTaskbar Missing Family"), None);
}

#[test]
fn dwrite_ui_family_for_weight_resolves_installed_legacy_inter_families() {
    let regular = dwrite_ui_family_for_weight(400);
    assert_eq!(regular, dwrite_ui_family());
    for (weight, legacy) in [(500, "Inter Medium"), (600, "Inter SemiBold")] {
        let resolved = dwrite_ui_family_for_weight(weight);
        assert!(
            installed_fonts()
                .iter()
                .any(|f| f.eq_ignore_ascii_case(&resolved)),
            "weight {weight} resolved to uninstalled family {resolved:?}"
        );
        if installed_fonts()
            .iter()
            .any(|f| f.eq_ignore_ascii_case(legacy))
            && dwrite_ui_family().eq_ignore_ascii_case(INTER_FAMILY)
        {
            assert!(
                resolved.eq_ignore_ascii_case(legacy),
                "weight {weight} must use legacy family {legacy:?}, got {resolved:?}"
            );
        }
    }
}

#[test]
fn dwrite_ui_family_is_single_installed_family_without_commas() {
    let family = dwrite_ui_family();
    assert_ne!(family, "");
    assert!(
        !family.contains(','),
        "DirectWrite family must be a single name, got {family:?}"
    );
    assert!(
        installed_fonts()
            .iter()
            .any(|f| f.eq_ignore_ascii_case(&family)),
        "resolved DirectWrite family {family:?} must exist in installed fonts"
    );
}

#[cfg(windows)]
#[test]
fn font_registry_releases_only_recorded_paths_once() {
    let registry = FontRegistry::new();
    let released = registry.take();
    assert!(
        released.is_empty(),
        "nothing was recorded yet: {released:?}"
    );
    registry.record(std::path::PathBuf::from("Inter-Regular.ttf"));
    registry.record(std::path::PathBuf::from("Inter-Bold.ttf"));
    assert_eq!(
        registry.take(),
        vec![
            std::path::PathBuf::from("Inter-Regular.ttf"),
            std::path::PathBuf::from("Inter-Bold.ttf"),
        ]
    );
    // A repeated release must not remove a reference someone else owns.
    let released = registry.take();
    assert!(released.is_empty(), "second release: {released:?}");
}
