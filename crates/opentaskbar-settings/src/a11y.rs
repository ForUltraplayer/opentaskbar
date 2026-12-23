//! Accessibility glue for Settings controls.
//!
//! Settings rows render their title next to a control that is built before the
//! row exists, so the control cannot be handed its accessible name directly.
//! [`NameScope`] solves this like an HTML `<label>` wrapping its control: the row
//! publishes its title while its control subtree requests layout, and
//! [`Labelled`] controls build themselves at that moment and adopt the title as
//! their UI Automation name.
//!
//! Both elements are layout transparent: they return the child's layout node,
//! paint only the child and carry explicit element ids so they never consume the
//! frame's generated-id counter. Nothing here runs outside the normal draw pass,
//! so an idle window with no automation client pays only for the nodes that the
//! PlainUI controls already register.

use std::cell::RefCell;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, FocusHandle, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, SharedString, Window,
};

/// PlainUI registers the supplied element's global ID as its automation path.
/// Pin that ID so retained UI Automation clients can act across redraws.
pub(crate) struct IdentifiedAccessibleElement {
    id: SharedString,
    element: plainui::accessibility::AccessibleElement,
}

impl IdentifiedAccessibleElement {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        element: plainui::accessibility::AccessibleElement,
    ) -> Self {
        Self {
            id: id.into(),
            element,
        }
    }
}

impl Element for IdentifiedAccessibleElement {
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone().into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        self.element.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .prepaint(id, inspector, bounds, layout, window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut LayoutId,
        prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
    }
}

thread_local! {
    static NAME_SCOPE: RefCell<Vec<SharedString>> = const { RefCell::new(Vec::new()) };
}

/// The accessible name published by the innermost enclosing [`NameScope`] that
/// is currently requesting layout, if any.
pub(crate) fn scoped_name() -> Option<SharedString> {
    NAME_SCOPE.with(|stack| stack.borrow().last().cloned())
}

/// Publishes `name` to [`Labelled`] controls inside `child`.
pub(crate) struct NameScope {
    name: SharedString,
    child: AnyElement,
}

/// Wraps a row control so labelled controls inside it are named after the row.
pub(crate) fn name_scope(name: SharedString, child: impl IntoElement) -> NameScope {
    NameScope {
        name,
        child: child.into_any_element(),
    }
}

impl Element for NameScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(SharedString::new_static("a11y-name-scope")))
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        NAME_SCOPE.with(|stack| stack.borrow_mut().push(self.name.clone()));
        let layout = self.child.request_layout(window, cx);
        NAME_SCOPE.with(|stack| {
            stack.borrow_mut().pop();
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        _prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

type BuildNamed = Box<dyn FnOnce(Option<SharedString>, &mut Window, &mut App) -> AnyElement>;
type BuildFocused =
    Box<dyn FnOnce(Option<SharedString>, FocusHandle, &mut Window, &mut App) -> AnyElement>;

enum Build {
    Named(BuildNamed),
    Focused(BuildFocused),
}

/// A control built lazily while it requests layout, so it can read the name of
/// its enclosing [`NameScope`] and, for [`focus_tracked`], a focus handle that
/// persists across frames.
pub(crate) struct Labelled {
    id: ElementId,
    build: Option<Build>,
}

/// Builds the control with the enclosing row's name (if any).
pub(crate) fn labelled(
    control_id: ElementId,
    build: impl FnOnce(Option<SharedString>, &mut Window, &mut App) -> AnyElement + 'static,
) -> Labelled {
    Labelled {
        id: wrapper_id(control_id),
        build: Some(Build::Named(Box::new(build))),
    }
}

/// Builds the control with the enclosing row's name (if any) and a focus handle
/// kept in this element's state. Controls whose own focus handle is internal
/// pass this handle instead, so the accessibility node can report keyboard
/// focus. The handle is a plain tab stop at index 0, exactly what an internal
/// `focusable()` handle is.
pub(crate) fn focus_tracked(
    control_id: ElementId,
    build: impl FnOnce(Option<SharedString>, FocusHandle, &mut Window, &mut App) -> AnyElement + 'static,
) -> Labelled {
    Labelled {
        id: wrapper_id(control_id),
        build: Some(Build::Focused(Box::new(build))),
    }
}

fn wrapper_id(control_id: ElementId) -> ElementId {
    ElementId::NamedChild(Arc::new(control_id), SharedString::new_static("a11y"))
}

impl Element for Labelled {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let name = scoped_name();
        let mut child = match (self.build.take(), id) {
            (Some(Build::Named(build)), _) => build(name, window, cx),
            (Some(Build::Focused(build)), Some(id)) => {
                let focus = window.with_element_state(id, |state: Option<FocusHandle>, _| {
                    let handle = state.unwrap_or_else(|| cx.focus_handle().tab_stop(true));
                    (handle.clone(), handle)
                });
                build(name, focus, window, cx)
            }
            (Some(Build::Focused(build)), None) => {
                build(name, cx.focus_handle().tab_stop(true), window, cx)
            }
            (None, _) => gpui::Empty.into_any_element(),
        };
        let layout = child.request_layout(window, cx);
        (layout, child)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        child: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        child: &mut AnyElement,
        _prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

/// Exposes a pointer-only element (a painted caption or clear button) as a
/// named UI Automation button whose Invoke runs `invoke`.
pub(crate) fn invoke_button(
    id: &'static str,
    element: impl IntoElement,
    name: impl Into<SharedString>,
    invoke: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    use plainui::accessibility::{AccessibilityInfo, AccessibleElement, SemanticRole};
    use plainui::semantic_actions::{ActionError, SemanticAction};
    let mut info = AccessibilityInfo::for_role(SemanticRole::Button);
    info.name = Some(name.into());
    let accessible = AccessibleElement::new(element.into_any_element(), info, None)
        .semantic_action(move |action, _, window, cx| {
            if action != SemanticAction::Invoke {
                return Err(ActionError::Unsupported);
            }
            invoke(window, cx);
            Ok(())
        });
    IdentifiedAccessibleElement::new(id, accessible).into_any_element()
}

impl crate::SettingsView {
    /// Applies a text edit to `field` exactly as typing does: the shared
    /// replace path plus, for the search field, opening or closing the search
    /// overlay when the query becomes non-empty or empty.
    pub(crate) fn apply_text_edit(
        &mut self,
        field: crate::ActiveTextField,
        range: std::ops::Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        use crate::ActiveTextField;
        use opentaskbar_ui::settings_search::SettingsPage;
        let was_non_empty = field == ActiveTextField::Search && !self.search_text.is_empty();
        // replace_text_field_range clears the marked range (commit/cancel).
        self.replace_text_field_range(field, range, text);
        if field == ActiveTextField::Search {
            if !self.search_text.is_empty()
                && !self.search_transition.active
                && !matches!(self.page, SettingsPage::Widgets | SettingsPage::Themes)
            {
                self.activate_search(window, cx);
                return;
            }
            if was_non_empty && self.search_text.is_empty() && self.search_transition.active {
                self.dismiss_search(window, cx);
                return;
            }
        }
        cx.notify();
    }

    /// Exposes a custom single-line text field as an edit control named `name`
    /// whose value is the field's text (bullets for secrets) and whose
    /// Value.SetValue replaces the whole text through [`Self::apply_text_edit`].
    pub(crate) fn accessible_text_field(
        &self,
        element: impl IntoElement,
        field: crate::ActiveTextField,
        name: impl Into<SharedString>,
        focus: FocusHandle,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        use plainui::accessibility::{AccessibilityInfo, AccessibleElement, SemanticRole};
        use plainui::semantic_actions::{ActionError, SemanticAction};
        let (text, _) = self.text_field_ref(field);
        let value: SharedString = if field.is_secret() {
            opentaskbar_core::text::mask_secret_graphemes(text, '\u{2022}').into()
        } else {
            SharedString::from(text.to_owned())
        };
        let mut info = AccessibilityInfo::for_role(SemanticRole::TextInput);
        info.name = Some(name.into());
        info.value_text = Some(value.clone());
        info.text_value = Some(value);
        let entity = cx.entity().downgrade();
        let element = AccessibleElement::new(element.into_any_element(), info, Some(focus))
            .semantic_action(move |action, _, window, app| {
                let SemanticAction::SetText(text) = action else {
                    return Err(ActionError::Unsupported);
                };
                entity
                    .update(app, |this, cx| {
                        let len = this.text_field_ref(field).0.encode_utf16().count();
                        this.apply_text_edit(field, 0..len, &text, window, cx);
                    })
                    .map_err(|_| ActionError::NotRegistered)
            });
        if field == crate::ActiveTextField::Search {
            IdentifiedAccessibleElement::new("settings-search-accessibility", element)
                .into_any_element()
        } else {
            element.into_any_element()
        }
    }
}

impl crate::SettingsView {
    /// The search field's clear button: leaves an active search overlay, or
    /// empties the query and keeps typing focus in the field.
    pub(crate) fn clear_search_from_button(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.search_transition.active {
            self.dismiss_search(window, cx);
        } else {
            self.clear_search();
            self.highlight_row = None;
            self.scroll_anchor = None;
            self.search_focus.focus(window, cx);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext, px};
    use opentaskbar_core::i18n as loc;
    use opentaskbar_core::settings::DockSettings;
    use plainui::accessibility::{
        AccessibilityNode, AriaCurrent, SemanticRole, accessibility_tree,
    };
    use plainui::semantic_actions::{SemanticAction, dispatch_to_path};

    use crate::SettingsView;

    fn open(cx: &mut TestAppContext) -> (Entity<SettingsView>, &mut VisualTestContext) {
        let (view, cx) = cx.add_window_view(|window, cx| {
            SettingsView::new_with_recovery(
                DockSettings::default(),
                None,
                gpui::size(px(1180.0), px(860.0)),
                window,
                cx,
            )
        });
        cx.run_until_parked();
        (view, cx)
    }

    fn redraw(cx: &mut VisualTestContext) {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    fn tree(cx: &mut VisualTestContext) -> Vec<AccessibilityNode> {
        cx.update(|window, _| accessibility_tree(window.window_handle().window_id()))
    }

    fn named(nodes: &[AccessibilityNode], role: SemanticRole, name: &str) -> AccessibilityNode {
        nodes
            .iter()
            .find(|node| node.info.role == role && node.info.name.as_deref() == Some(name))
            .cloned()
            .unwrap_or_else(|| panic!("no {role:?} node named {name:?}"))
    }

    fn dispatch(cx: &mut VisualTestContext, node: &AccessibilityNode, action: SemanticAction) {
        let path = node.path.clone();
        cx.update(|window, app| dispatch_to_path(window, app, &path, action))
            .expect("semantic action dispatch");
        redraw(cx);
    }

    fn by_path(nodes: &[AccessibilityNode], node: &AccessibilityNode) -> AccessibilityNode {
        nodes
            .iter()
            .find(|candidate| candidate.path == node.path)
            .cloned()
            .expect("node is still registered")
    }

    #[gpui::test]
    fn settings_controls_expose_roles_names_and_values(cx: &mut TestAppContext) {
        let _window_guard = crate::window_chrome::settings_view_test_guard();
        let (_view, cx) = open(cx);
        let nodes = tree(cx);

        let switches: Vec<_> = nodes
            .iter()
            .filter(|node| node.info.role == SemanticRole::Switch)
            .collect();
        assert!(switches.len() > 3, "Dock page renders its switches");
        for switch in &switches {
            assert!(
                switch
                    .info
                    .name
                    .as_ref()
                    .is_some_and(|name| !name.is_empty()),
                "every switch is named after its row: {:?}",
                switch.path
            );
            assert!(switch.focusable, "switches are keyboard focusable");
            assert!(switch.info.checked.is_some(), "switches report a state");
        }
        named(
            &nodes,
            SemanticRole::Switch,
            loc::t(loc::Key::PreviewsEnabled),
        );

        let combo = named(&nodes, SemanticRole::ComboBox, loc::t(loc::Key::DockSize));
        assert_eq!(combo.info.expanded, Some(false));
        assert!(combo.focusable);
        assert!(
            combo
                .info
                .value_text
                .as_ref()
                .is_some_and(|value| !value.is_empty()),
            "a dropdown reports its selection as its value"
        );

        let sliders: Vec<_> = nodes
            .iter()
            .filter(|node| node.info.role == SemanticRole::Slider)
            .collect();
        assert!(!sliders.is_empty(), "Dock page renders sliders or steppers");
        for slider in &sliders {
            assert!(
                slider.info.name.is_some(),
                "slider named: {:?}",
                slider.path
            );
            assert!(slider.info.value_text.is_some(), "slider value text");
            assert!(slider.info.value_now.is_some() && slider.info.value_max.is_some());
        }

        let search = named(
            &nodes,
            SemanticRole::TextInput,
            loc::t(loc::Key::SettingsSearchPlaceholder),
        );
        assert!(search.focusable);
        assert_eq!(search.info.value_text.as_deref(), Some(""));

        named(&nodes, SemanticRole::Button, loc::t(loc::Key::Minimize));
        named(&nodes, SemanticRole::Button, loc::t(loc::Key::Close));

        let current: Vec<_> = nodes
            .iter()
            .filter(|node| node.info.current == Some(AriaCurrent::Page))
            .collect();
        assert_eq!(current.len(), 1, "exactly the active page is current");
        assert_eq!(
            current[0].info.name.as_deref(),
            Some(
                opentaskbar_ui::settings_search::SettingsPage::Dock
                    .title()
                    .as_str()
            )
        );

        crate::window_chrome::reset_window_change_signal();
    }

    #[gpui::test]
    fn caption_buttons_keep_identity_when_search_opens(cx: &mut TestAppContext) {
        let _window_guard = crate::window_chrome::settings_view_test_guard();
        let (_view, cx) = open(cx);
        let nodes = tree(cx);
        let minimize = named(&nodes, SemanticRole::Button, loc::t(loc::Key::Minimize));
        let close = named(&nodes, SemanticRole::Button, loc::t(loc::Key::Close));
        let search = named(
            &nodes,
            SemanticRole::TextInput,
            loc::t(loc::Key::SettingsSearchPlaceholder),
        );

        dispatch(cx, &search, SemanticAction::SetText("scale".into()));
        let nodes = tree(cx);
        assert_eq!(by_path(&nodes, &minimize).info.name, minimize.info.name);
        assert_eq!(by_path(&nodes, &close).info.name, close.info.name);
        for button in [&minimize, &close] {
            let result = cx.update(|window, app| {
                dispatch_to_path(
                    window,
                    app,
                    &button.path,
                    SemanticAction::SetText("x".into()),
                )
            });
            assert_eq!(
                result,
                Err(plainui::semantic_actions::ActionError::Unsupported)
            );
        }
        crate::window_chrome::reset_window_change_signal();
    }

    #[gpui::test]
    fn semantic_actions_drive_settings_controls(cx: &mut TestAppContext) {
        let _window_guard = crate::window_chrome::settings_view_test_guard();
        let (view, cx) = open(cx);

        // Toggle pattern on a row switch flips the setting and its node.
        let nodes = tree(cx);
        let switch = named(
            &nodes,
            SemanticRole::Switch,
            loc::t(loc::Key::PreviewsEnabled),
        );
        let before = cx.update(|_, app| view.read(app).settings.previews_enabled);
        assert_eq!(switch.info.checked, Some(before));
        dispatch(cx, &switch, SemanticAction::Toggle);
        assert_eq!(
            cx.update(|_, app| view.read(app).settings.previews_enabled),
            !before
        );
        assert_eq!(by_path(&tree(cx), &switch).info.checked, Some(!before));

        // Expand opens the dropdown; its options are named list items.
        let combo = named(
            &tree(cx),
            SemanticRole::ComboBox,
            loc::t(loc::Key::DockSize),
        );
        dispatch(cx, &combo, SemanticAction::Expand);
        assert!(cx.update(|_, app| view.read(app).open_dropdown.is_some()));
        let nodes = tree(cx);
        assert_eq!(by_path(&nodes, &combo).info.expanded, Some(true));
        let options: Vec<_> = nodes
            .iter()
            .filter(|node| node.info.role == SemanticRole::ListItem)
            .collect();
        assert!(options.len() > 1, "open dropdown lists its options");
        assert!(
            options
                .iter()
                .all(|node| node.info.name.as_ref().is_some_and(|name| !name.is_empty())),
            "dropdown options are named"
        );
        dispatch(cx, &combo, SemanticAction::Collapse);
        assert!(cx.update(|_, app| view.read(app).open_dropdown.is_none()));

        // Focus moves keyboard focus and the node reports it; SetValue types.
        let search = named(
            &tree(cx),
            SemanticRole::TextInput,
            loc::t(loc::Key::SettingsSearchPlaceholder),
        );
        dispatch(cx, &search, SemanticAction::Focus);
        assert!(cx.update(|window, app| view.read(app).search_focus.is_focused(window)));
        // An automation client may retain the search field across focus changes.
        let search_name = loc::t(loc::Key::SettingsSearchPlaceholder);
        let focused = tree(cx)
            .into_iter()
            .find(|node| {
                node.info.role == SemanticRole::TextInput
                    && node.info.name.as_deref() == Some(search_name)
                    && node.focused
            })
            .expect("the focused search field reports keyboard focus");
        assert_eq!(focused.path, search.path, "search identity survives focus");
        dispatch(cx, &search, SemanticAction::SetText("scale".into()));
        assert_eq!(
            cx.update(|_, app| view.read(app).search_text.clone()),
            "scale"
        );

        crate::window_chrome::reset_window_change_signal();
    }

    #[gpui::test]
    fn gallery_search_accepts_actions_after_layout_changes(cx: &mut TestAppContext) {
        use opentaskbar_ui::settings_search::SettingsPage;

        let _window_guard = crate::window_chrome::settings_view_test_guard();
        let (view, cx) = open(cx);
        for (page, label) in [
            (SettingsPage::Widgets, loc::t(loc::Key::WidgetGallerySearch)),
            (
                SettingsPage::Themes,
                loc::t(loc::Key::SettingsSearchPlaceholder),
            ),
        ] {
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    view.page = page;
                    cx.notify();
                });
            });
            redraw(cx);
            let search = named(&tree(cx), SemanticRole::TextInput, label);
            dispatch(cx, &search, SemanticAction::Focus);
            let focused = tree(cx)
                .into_iter()
                .find(|node| node.info.role == SemanticRole::TextInput && node.focused)
                .expect("focused gallery search");
            // A gallery can move the field into the floating search layer.
            redraw(cx);
            let current = tree(cx)
                .into_iter()
                .find(|node| node.info.role == SemanticRole::TextInput && node.focused)
                .expect("focused gallery search after redraw");
            assert_eq!(
                current.path, focused.path,
                "identity is stable in the active layer"
            );
            dispatch(cx, &current, SemanticAction::SetText("scale".into()));
            assert_eq!(
                cx.update(|_, app| view.read(app).search_text.clone()),
                "scale"
            );
        }
        crate::window_chrome::reset_window_change_signal();
    }

    #[gpui::test]
    fn media_appearance_is_a_keyboard_operable_radio_group(cx: &mut TestAppContext) {
        use opentaskbar_core::settings::MediaChipStyle;

        let _window_guard = crate::window_chrome::settings_view_test_guard();
        let (view, cx) = open(cx);
        cx.update(|_, app| {
            view.update(app, |this, cx| {
                this.page = crate::SettingsPage::Widgets;
                this.open_widget_editor(crate::WidgetEditor::Widget("media".to_owned()), cx);
            });
        });
        redraw(cx);
        let style = |cx: &mut VisualTestContext| {
            cx.update(|_, app| view.read(app).settings.media_chip_style())
        };
        let radio = |cx: &mut VisualTestContext, style: MediaChipStyle| {
            named(
                &tree(cx),
                SemanticRole::RadioButton,
                loc::t(style.title_locale_key()),
            )
        };

        let nodes = tree(cx);
        named(&nodes, SemanticRole::RadioGroup, loc::t("MediaAppearance"));
        for choice in MediaChipStyle::ALL {
            let node = radio(cx, choice);
            assert!(node.focusable, "{choice:?}");
            assert!(node.info.description.is_some(), "{choice:?}");
            assert_eq!(
                node.info.checked,
                Some(choice == MediaChipStyle::Original),
                "{choice:?}"
            );
        }
        assert_eq!(style(cx), MediaChipStyle::Original);

        let ring = radio(cx, MediaChipStyle::CoverRing);
        dispatch(cx, &ring, SemanticAction::Select);
        assert_eq!(style(cx), MediaChipStyle::CoverRing);
        // The registry keeps nodes of the previous frame for a while, so look for the live
        // card: only the current frame can have it both checked and focused.
        let checked_and_focused = |cx: &mut VisualTestContext, style: MediaChipStyle| {
            let title = loc::t(style.title_locale_key());
            tree(cx).iter().any(|node| {
                node.info.role == SemanticRole::RadioButton
                    && node.info.name.as_deref() == Some(title)
                    && node.info.checked == Some(true)
                    && node.focused
            })
        };
        assert!(
            checked_and_focused(cx, MediaChipStyle::CoverRing),
            "selection moves keyboard focus with it"
        );

        for (key, expected) in [
            ("home", MediaChipStyle::Original),
            ("down", MediaChipStyle::CoverControls),
            ("right", MediaChipStyle::CompactControls),
            ("left", MediaChipStyle::CoverControls),
            ("up", MediaChipStyle::Original),
            ("end", MediaChipStyle::AmbientCapsule),
        ] {
            cx.simulate_keystrokes(key);
            redraw(cx);
            assert_eq!(style(cx), expected, "{key}");
            assert!(checked_and_focused(cx, expected), "{key}");
        }

        crate::window_chrome::reset_window_change_signal();
    }
}
