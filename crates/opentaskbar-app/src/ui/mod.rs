//! Reusable UI surfaces: GPUI design system, Settings window, shared DockFlyout, and popup menu.
//! The native popup layer (flyout host, menu, prompt, hotkey capture, text
//! input, modal-loop host primitives) now lives in `opentaskbar-ui`; this
//! module re-exports it alongside the app-local GPUI settings surface so
//! existing `crate::ui::*` paths keep resolving.
// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]

pub mod flyout;
pub use opentaskbar_settings as settings;
pub use opentaskbar_settings::components;

pub use opentaskbar_ui::host::register_popup_class;
pub use opentaskbar_ui::{hotkey_capture, menu, prompt, settings_search};

/// Widget rows for the settings search catalog, built from the app widget
/// registry (the `opentaskbar-ui` catalog builder itself stays registry-free).
pub(crate) fn search_widget_refs() -> Vec<settings_search::SearchWidgetRef> {
    crate::widgets::catalog_widgets()
        .map(|widget| settings_search::SearchWidgetRef {
            id: widget.id.to_string(),
            name: crate::widgets::widget_name(widget.id.as_ref()),
            category: widget.category.to_string(),
            category_label: crate::ui::settings::category_label(widget.category.as_ref()),
        })
        .collect()
}
