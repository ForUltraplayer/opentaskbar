//! Pure view-model of the app-group editor dialog.
//!
//! The model owns every rule that does not need a window: the entry list
//! (installed apps plus "extra" tiles for specs the installed list does not
//! know), seed/member preselection, owner-group disabling, the folded filter,
//! natural sort, grid keyboard navigation, and submit validation. It is
//! GPUI-free and deterministic: identity matching is injected as a closure so
//! tests can stub it, and the only external helper is the core text folder.
//!
//! Prototype behaviour mirrored here: the "show selected only" filter clears
//! the search text, deselecting the last selected entry while that filter is
//! on turns it off, and selection order (existing members in stored order,
//! then newly selected entries in click order) is what submit returns.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use opentaskbar_core::settings::{AppGroupDraft, validate_draft};
use opentaskbar_core::text::fold_search_text;

/// Where an editor entry came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// A live installed app.
    Installed,
    /// A stored member or seed spec with no installed-app match.
    Extra,
}

/// One selectable tile of the editor grid.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Stable, unique key of the entry (used for focus and selection order).
    pub key: String,
    /// Label shown on the tile.
    pub display_name: String,
    /// `display_name` pre-folded for filter and sort.
    pub folded_name: String,
    /// Launch spec submitted for this entry unless a stored member spec
    /// overrides it.
    pub launch_spec: String,
    /// The group that already owns this app, when it belongs to another
    /// group: the tile is disabled and cannot be selected.
    pub owner_group_name: Option<String>,
    /// Whether the tile is currently selected.
    pub selected: bool,
    /// Whether the entry is an installed app or an extra tile.
    pub kind: EntryKind,
}

impl Entry {
    /// An installed-app entry; the folded name is derived here.
    pub fn installed(
        key: impl Into<String>,
        display_name: impl Into<String>,
        launch_spec: impl Into<String>,
    ) -> Self {
        let display_name = display_name.into();
        Self::new(
            key.into(),
            display_name,
            launch_spec.into(),
            EntryKind::Installed,
        )
    }

    /// An extra entry for a spec the installed list does not know, shown with
    /// the given label.
    pub fn extra(spec: &str, label: &str) -> Self {
        Self::new(
            format!("extra:{spec}"),
            label.to_owned(),
            spec.to_owned(),
            EntryKind::Extra,
        )
    }

    fn new(key: String, display_name: String, launch_spec: String, kind: EntryKind) -> Self {
        let folded_name = fold_search_text(&display_name);
        Self {
            key,
            display_name,
            folded_name,
            launch_spec,
            owner_group_name: None,
            selected: false,
            kind,
        }
    }

    /// Disabled tiles (owned by another group) are never selectable.
    pub fn selectable(&self) -> bool {
        self.owner_group_name.is_none()
    }
}

/// A group the editor must know about: its id, name, and member launch specs.
#[derive(Clone, Debug)]
pub struct GroupInfo {
    pub id: String,
    pub name: String,
    pub member_specs: Vec<String>,
}

/// Direction of one grid focus move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavMove {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

/// Footer summary of the current selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionSummary {
    /// Nothing selected.
    None,
    /// Exactly one app selected.
    One,
    /// `n > 1` apps selected.
    Many(usize),
}

/// The editor's view-model. Build with [`EditorModel::for_create`] or
/// [`EditorModel::for_edit`].
#[derive(Clone, Debug)]
pub struct EditorModel {
    /// All entries, sorted for display (natural folded order).
    entries: Vec<Entry>,
    /// Position of each entry key in `entries`.
    entry_positions: HashMap<String, usize>,
    /// Indices into installed-app entries in display order, after filter and sort.
    visible: Vec<usize>,
    /// `Some(id)` when editing that group.
    group_id: Option<String>,
    /// Current group-name input (untrimmed; validation trims).
    name: String,
    /// Current search input (untrimmed).
    query: String,
    /// Folded whitespace-separated tokens of `query`.
    query_tokens: Vec<String>,
    /// Whether only selected entries are shown.
    selected_only: bool,
    /// Whether the display order is reversed (Z-A).
    sort_descending: bool,
    /// Entry keys in selection order: stored members first, then click order.
    selection_order: Vec<String>,
    /// Entry key -> the original stored member/seed spec to submit instead of
    /// the entry's own spec (minimises churn on save).
    submit_specs: HashMap<String, String>,
    /// Focused entry key; survives filter changes while the entry stays visible.
    focused_key: Option<String>,
    /// Grid geometry for keyboard navigation.
    columns: usize,
    /// Rows one PageUp/PageDown moves.
    rows_per_page: usize,
}

impl EditorModel {
    /// Model for creating a group, with optional preselected seed specs
    /// (an app's context menu opens the editor this way).
    pub fn for_create(
        entries: Vec<Entry>,
        groups: &[GroupInfo],
        seed_specs: &[String],
        extra_label: impl Fn(&str) -> String,
        matches: impl Fn(&Entry, &str) -> bool,
    ) -> Self {
        Self::new(None, "", entries, groups, seed_specs, extra_label, matches)
    }

    /// Model for editing an existing group: members are preselected and stay
    /// selectable, and the edited group never disables its own members.
    pub fn for_edit(
        group_id: &str,
        group_name: &str,
        member_specs: &[String],
        entries: Vec<Entry>,
        groups: &[GroupInfo],
        extra_label: impl Fn(&str) -> String,
        matches: impl Fn(&Entry, &str) -> bool,
    ) -> Self {
        Self::new(
            Some(group_id.to_owned()),
            group_name,
            entries,
            groups,
            member_specs,
            extra_label,
            matches,
        )
    }

    /// Shared init: sort, preselect claimed specs (edit members / create
    /// seeds), then disable entries owned by another group.
    fn new(
        group_id: Option<String>,
        group_name: &str,
        mut entries: Vec<Entry>,
        groups: &[GroupInfo],
        claimed_specs: &[String],
        extra_label: impl Fn(&str) -> String,
        matches: impl Fn(&Entry, &str) -> bool,
    ) -> Self {
        sort_entries(&mut entries);
        let mut selection_order = Vec::new();
        let mut submit_specs = HashMap::new();
        let mut claimed: HashSet<String> = HashSet::new();
        let mut seen_specs: HashSet<&str> = HashSet::new();
        for spec in claimed_specs {
            let spec = spec.trim();
            // Settings normalization already collapses duplicate members;
            // guarding here keeps preselection order well defined anyway.
            if spec.is_empty() || !seen_specs.insert(spec) {
                continue;
            }
            // First unclaimed entry (in display order) wins, so matching is
            // deterministic when several entries would accept the same spec.
            let hit = entries
                .iter()
                .position(|entry| !claimed.contains(&entry.key) && matches(entry, spec));
            let key = if let Some(index) = hit {
                let key = entries[index].key.clone();
                entries[index].selected = true;
                key
            } else {
                // Unknown specs stay visible as extra tiles with their label.
                let mut entry = Entry::extra(spec, &extra_label(spec));
                entry.selected = true;
                let key = entry.key.clone();
                entries.push(entry);
                key
            };
            claimed.insert(key.clone());
            // The stored spec wins over the entry's own spec: saving must not
            // rewrite members the user did not touch.
            submit_specs.insert(key.clone(), spec.to_owned());
            selection_order.push(key);
        }
        // Apps owned by ANOTHER group are disabled. Entries claimed above
        // (edited-group members or seeds) are never marked as owned.
        let edited_id = group_id.as_deref();
        for entry in &mut entries {
            if claimed.contains(&entry.key) {
                continue;
            }
            let owner = groups
                .iter()
                .filter(|group| Some(group.id.as_str()) != edited_id)
                .find(|group| {
                    group
                        .member_specs
                        .iter()
                        .any(|spec| matches(entry, spec.trim()))
                });
            if let Some(owner) = owner {
                entry.owner_group_name = Some(owner.name.clone());
            }
        }
        sort_entries(&mut entries);
        let entry_positions = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.key.clone(), index))
            .collect();
        let mut model = Self {
            entries,
            entry_positions,
            visible: Vec::new(),
            group_id,
            name: group_name.to_owned(),
            query: String::new(),
            query_tokens: Vec::new(),
            selected_only: false,
            sort_descending: false,
            selection_order,
            submit_specs,
            focused_key: None,
            columns: 1,
            rows_per_page: 1,
        };
        model.refresh_visible();
        model
    }

    // ------------------------------------------------------------------
    // Identity and names
    // ------------------------------------------------------------------

    /// The edited group's id, or `None` when creating.
    #[cfg(test)]
    pub fn group_id(&self) -> Option<&str> {
        self.group_id.as_deref()
    }

    /// Current group-name input, untrimmed.
    #[cfg(test)]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Replaces the group-name input.
    pub fn set_name(&mut self, name: &str) {
        name.clone_into(&mut self.name);
    }

    /// Whether the primary button is enabled.
    ///
    /// This is exactly the core's [`validate_draft`] rule, so the editor cannot
    /// offer to save something [`opentaskbar_core::settings::upsert_group`]
    /// would reject: a non-empty trimmed name of at most
    /// [`opentaskbar_core::settings::GROUP_NAME_MAX_CHARS`] characters and at
    /// least one selected app.
    pub fn can_submit(&self) -> bool {
        validate_draft(&self.submit()).is_ok()
    }

    // ------------------------------------------------------------------
    // Selection
    // ------------------------------------------------------------------

    /// Number of selected entries.
    pub fn selected_count(&self) -> usize {
        self.selection_order.len()
    }

    /// Selected entry keys in selection order (stored members first).
    pub fn selected_keys(&self) -> &[String] {
        &self.selection_order
    }

    /// Footer summary of the current selection.
    pub fn selection_summary(&self) -> SelectionSummary {
        match self.selection_order.len() {
            0 => SelectionSummary::None,
            1 => SelectionSummary::One,
            count => SelectionSummary::Many(count),
        }
    }

    /// Toggles the visible entry at `visible_index`; disabled entries do
    /// nothing (`None`). Returns the entry's new selected state.
    ///
    /// Deselecting the last selected entry while the "selected only" filter
    /// is on turns the filter off (prototype behaviour).
    pub fn toggle_visible(&mut self, visible_index: usize) -> Option<bool> {
        let entry_index = *self.visible.get(visible_index)?;
        let key = self.entries[entry_index].key.clone();
        self.toggle_key(&key)
    }

    /// Toggles an entry by its stable key, including selected entries hidden
    /// from the installed-app grid by the current search.
    pub fn toggle_key(&mut self, key: &str) -> Option<bool> {
        let entry_index = *self.entry_positions.get(key)?;
        if self.entries[entry_index].owner_group_name.is_some() {
            return None;
        }
        if self.entries[entry_index].selected {
            self.entries[entry_index].selected = false;
            self.selection_order.retain(|selected| selected != key);
            if self.selected_only {
                if self.selection_order.is_empty() {
                    self.set_selected_only(false);
                } else {
                    self.refresh_visible();
                }
            }
            Some(false)
        } else {
            self.entries[entry_index].selected = true;
            self.selection_order.push(key.to_owned());
            Some(true)
        }
    }

    /// The core draft the primary button submits: trimmed name and members in
    /// selection order (stored members first in their stored order, then
    /// newly selected entries in click order). Entries matched to a stored
    /// member submit that member's original spec. Pass it straight to
    /// [`opentaskbar_core::settings::upsert_group`].
    pub fn submit(&self) -> AppGroupDraft {
        AppGroupDraft {
            group_id: self.group_id.clone(),
            name: self.name.trim().to_owned(),
            members: self
                .selection_order
                .iter()
                .map(|key| {
                    self.submit_specs.get(key).cloned().unwrap_or_else(|| {
                        self.entries[self.entry_positions[key]].launch_spec.clone()
                    })
                })
                .collect(),
        }
    }

    // ------------------------------------------------------------------
    // Filter and sort
    // ------------------------------------------------------------------

    /// Current search input, untrimmed.
    #[cfg(test)]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Whether the "selected only" filter is on.
    pub fn selected_only(&self) -> bool {
        self.selected_only
    }

    /// Whether the display order is reversed (Z-A).
    pub fn sort_descending(&self) -> bool {
        self.sort_descending
    }

    /// Replaces the search input. Every whitespace-separated folded token
    /// must be a substring of an entry's folded name.
    pub fn set_query(&mut self, query: &str) {
        query.clone_into(&mut self.query);
        self.query_tokens = fold_search_text(query)
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        self.refresh_visible();
    }

    /// Turns the "selected only" filter on or off. Matching the prototype,
    /// the search text is cleared with the toggle.
    pub fn set_selected_only(&mut self, on: bool) {
        self.selected_only = on;
        self.query.clear();
        self.query_tokens.clear();
        self.refresh_visible();
    }

    /// Flips between ascending and descending display order.
    pub fn toggle_sort(&mut self) {
        self.sort_descending = !self.sort_descending;
        self.refresh_visible();
    }

    /// Number of installed entries offered by the search placeholder
    /// (selectable and disabled alike; extra tiles are not counted).
    pub fn search_placeholder_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::Installed)
            .count()
    }

    /// Indices into `entries()` in display order, after filter and sort.
    pub fn visible(&self) -> &[usize] {
        &self.visible
    }

    /// All entries in natural display order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The entry displayed at `visible_index`.
    pub fn visible_entry(&self, visible_index: usize) -> Option<&Entry> {
        self.visible
            .get(visible_index)
            .map(|&entry_index| &self.entries[entry_index])
    }

    /// Recomputes the visible list from the filter, the selected-only flag,
    /// and the sort direction.
    fn refresh_visible(&mut self) {
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.kind == EntryKind::Installed
                    && (!self.selected_only || entry.selected)
                    && self
                        .query_tokens
                        .iter()
                        .all(|token| entry.folded_name.contains(token.as_str()))
            })
            .map(|(index, _)| index)
            .collect();
        if self.sort_descending {
            self.visible.reverse();
        }
    }

    // ------------------------------------------------------------------
    // Grid keyboard navigation
    // ------------------------------------------------------------------

    /// Sets the grid geometry: `columns` per row and the row count one
    /// PageUp/PageDown moves.
    pub fn set_grid_geometry(&mut self, columns: usize, rows_per_page: usize) {
        self.columns = columns.max(1);
        self.rows_per_page = rows_per_page.max(1);
    }

    /// Displayed position of the focused entry, or `None` when nothing
    /// visible is focused.
    pub fn focus_index(&self) -> Option<usize> {
        let key = self.focused_key.as_deref()?;
        self.visible
            .iter()
            .position(|&entry_index| self.entries[entry_index].key == key)
    }

    /// The focused entry, if visible.
    #[cfg(test)]
    pub fn focused_entry(&self) -> Option<&Entry> {
        self.focus_index()
            .and_then(|index| self.visible_entry(index))
    }

    /// Focuses the entry displayed at `visible_index` (no-op out of range).
    pub fn focus_visible(&mut self, visible_index: usize) {
        self.focused_key = self
            .visible
            .get(visible_index)
            .map(|&entry_index| self.entries[entry_index].key.clone());
    }

    /// Moves the focus over the visible list; returns whether it changed.
    ///
    /// Left/Right wrap within the list, Up/Down move by one row of
    /// `columns` entries and clamp at the ends, Home/End go to the list
    /// bounds, PageUp/PageDown move by `rows_per_page` rows and clamp.
    /// Disabled entries are valid focus targets (toggling them does
    /// nothing). Without focus, any move focuses the first visible entry
    /// (End and Left focus the last).
    pub fn move_focus(&mut self, direction: NavMove) -> bool {
        let len = self.visible.len();
        if len == 0 {
            self.focused_key = None;
            return false;
        }
        let columns = self.columns.max(1) as isize;
        let page = self.rows_per_page.max(1) as isize * columns;
        let target = match self.focus_index() {
            None => match direction {
                NavMove::Left | NavMove::End => len - 1,
                _ => 0,
            },
            Some(current) => {
                let current = current as isize;
                let target = match direction {
                    NavMove::Left => (current - 1 + len as isize) % len as isize,
                    NavMove::Right => (current + 1) % len as isize,
                    NavMove::Home => 0,
                    NavMove::End => len as isize - 1,
                    NavMove::Up => current - columns,
                    NavMove::Down => current + columns,
                    NavMove::PageUp => current - page,
                    NavMove::PageDown => current + page,
                };
                target.clamp(0, len as isize - 1) as usize
            }
        };
        if self.focus_index() == Some(target) {
            return false;
        }
        self.focus_visible(target);
        true
    }
}

/// Sorts entries by folded name in natural (numeric-aware) order with the
/// entry key as deterministic tie-break.
fn sort_entries(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        natural_cmp(&a.folded_name, &b.folded_name).then_with(|| a.key.cmp(&b.key))
    });
}

/// Natural order: digit runs compare numerically, everything else lexically,
/// digits sorting before non-digits at the same position.
fn natural_cmp(left: &str, right: &str) -> Ordering {
    let mut left_rest = left;
    let mut right_rest = right;
    loop {
        match (next_chunk(left_rest), next_chunk(right_rest)) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (
                Some((left_chunk, left_digits, left_next)),
                Some((right_chunk, right_digits, right_next)),
            ) => {
                let order = match (left_digits, right_digits) {
                    (true, true) => numeric_chunk_cmp(left_chunk, right_chunk),
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => left_chunk.cmp(right_chunk),
                };
                if order != Ordering::Equal {
                    return order;
                }
                left_rest = left_next;
                right_rest = right_next;
            }
        }
    }
}

/// The leading run of digits or non-digits of `text`.
fn next_chunk(text: &str) -> Option<(&str, bool, &str)> {
    let first = text.chars().next()?;
    let digits = first.is_ascii_digit();
    let end = text
        .find(|ch: char| ch.is_ascii_digit() != digits)
        .unwrap_or(text.len());
    Some((&text[..end], digits, &text[end..]))
}

/// Numeric comparison of two digit runs: by value, then fewer leading zeros first.
fn numeric_chunk_cmp(left: &str, right: &str) -> Ordering {
    let left_value = left.trim_start_matches('0');
    let right_value = right.trim_start_matches('0');
    left_value
        .len()
        .cmp(&right_value.len())
        .then_with(|| left_value.cmp(right_value))
        .then_with(|| left.len().cmp(&right.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Matcher stub: a spec matches when it equals the entry's launch spec
    /// (case-insensitive), the way the real editor compares dock specs.
    fn spec_matcher(entry: &Entry, spec: &str) -> bool {
        entry.launch_spec.eq_ignore_ascii_case(spec.trim())
    }

    fn installed(key: &str, name: &str, spec: &str) -> Entry {
        Entry::installed(key, name, spec)
    }

    fn groups(list: &[(&str, &str, &[&str])]) -> Vec<GroupInfo> {
        list.iter()
            .map(|(id, name, specs)| GroupInfo {
                id: (*id).to_owned(),
                name: (*name).to_owned(),
                member_specs: specs.iter().map(|spec| (*spec).to_owned()).collect(),
            })
            .collect()
    }

    fn specs(list: &[&str]) -> Vec<String> {
        list.iter().map(|spec| (*spec).to_owned()).collect()
    }

    fn extra_label(spec: &str) -> String {
        format!("Label for {spec}")
    }

    #[test]
    fn create_mode_starts_empty_and_unfocused() {
        let model = EditorModel::for_create(
            vec![installed("a", "Alpha App", "C:\\Apps\\alpha.exe")],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        assert_eq!(model.group_id(), None);
        assert_eq!(model.name(), "");
        assert_eq!(model.selected_count(), 0);
        assert_eq!(model.selection_summary(), SelectionSummary::None);
        assert!(!model.can_submit());
        assert_eq!(model.focus_index(), None);
        assert_eq!(model.visible().len(), 1);
        assert_eq!(model.search_placeholder_count(), 1);
    }

    #[test]
    fn seed_specs_preselect_matching_installed_entries() {
        let model = EditorModel::for_create(
            vec![
                installed("alpha", "Alpha App", "C:\\Apps\\alpha.exe"),
                installed("beta", "Beta App", "shell:AppsFolder\\Beta.App"),
            ],
            &[],
            &specs(&["C:\\Apps\\alpha.exe"]),
            extra_label,
            spec_matcher,
        );
        assert_eq!(model.selected_count(), 1);
        let alpha = model.entries().iter().find(|e| e.key == "alpha").unwrap();
        assert!(alpha.selected);
        // The seed spec is submitted unchanged.
        assert_eq!(
            model.submit().members,
            vec!["C:\\Apps\\alpha.exe".to_owned()]
        );
    }

    #[test]
    fn unknown_seed_specs_become_selected_extra_tiles() {
        let mut model = EditorModel::for_create(
            vec![installed("alpha", "Alpha App", "C:\\Apps\\alpha.exe")],
            &[],
            &specs(&["C:\\Apps\\ghost.exe"]),
            extra_label,
            spec_matcher,
        );
        let extra = model
            .entries()
            .iter()
            .find(|entry| entry.kind == EntryKind::Extra)
            .expect("unknown seed becomes an extra entry");
        assert!(extra.selected);
        assert_eq!(extra.display_name, "Label for C:\\Apps\\ghost.exe");
        assert_eq!(extra.launch_spec, "C:\\Apps\\ghost.exe");
        // Extras are not counted in the search placeholder (installed only).
        assert_eq!(model.search_placeholder_count(), 1);
        // A selected extra alone allows submit (with a name) and returns its spec.
        model.set_name("New group");
        assert!(model.can_submit());
        assert_eq!(model.submit().members, specs(&["C:\\Apps\\ghost.exe"]));
    }

    #[test]
    fn edit_mode_prefills_name_members_and_never_disables_them() {
        let model = EditorModel::for_edit(
            "group-1",
            "Work",
            &specs(&["C:\\Apps\\alpha.exe", "C:\\Apps\\beta.exe"]),
            vec![
                installed("alpha", "Alpha App", "C:\\Apps\\alpha.exe"),
                installed("beta", "Beta App", "C:\\Apps\\beta.exe"),
                installed("gamma", "Gamma App", "C:\\Apps\\gamma.exe"),
            ],
            &groups(&[
                (
                    "group-1",
                    "Work",
                    &["C:\\Apps\\alpha.exe", "C:\\Apps\\beta.exe"],
                ),
                // Another group also claims a spec matching the edited
                // group's member: members of the edited group stay selectable.
                ("group-2", "Play", &["C:\\Apps\\alpha.exe"]),
            ]),
            extra_label,
            spec_matcher,
        );
        assert_eq!(model.group_id(), Some("group-1"));
        assert_eq!(model.name(), "Work");
        assert_eq!(model.selected_count(), 2);
        for key in ["alpha", "beta"] {
            let entry = model.entries().iter().find(|e| e.key == key).unwrap();
            assert!(entry.selected, "{key} must be preselected");
            assert!(entry.selectable(), "{key} must not be disabled");
            assert_eq!(entry.owner_group_name, None);
        }
        // The untouched gamma app is not preselected.
        let gamma = model.entries().iter().find(|e| e.key == "gamma").unwrap();
        assert!(!gamma.selected);
        assert_eq!(gamma.owner_group_name, None);
    }

    #[test]
    fn members_missing_from_the_installed_list_stay_as_selected_extras() {
        let model = EditorModel::for_edit(
            "group-1",
            "Work",
            &specs(&["C:\\Apps\\retired.exe", "C:\\Apps\\alpha.exe"]),
            vec![installed("alpha", "Alpha App", "C:\\Apps\\alpha.exe")],
            &[],
            extra_label,
            spec_matcher,
        );
        let extra = model
            .entries()
            .iter()
            .find(|entry| entry.kind == EntryKind::Extra)
            .expect("missing member stays as extra");
        assert!(extra.selected);
        assert_eq!(extra.launch_spec, "C:\\Apps\\retired.exe");
        assert_eq!(extra.display_name, "Label for C:\\Apps\\retired.exe");
    }

    #[test]
    fn apps_owned_by_another_group_are_disabled_and_untoggleable() {
        let mut model = EditorModel::for_create(
            vec![
                installed("alpha", "Alpha App", "C:\\Apps\\alpha.exe"),
                installed("beta", "Beta App", "C:\\Apps\\beta.exe"),
            ],
            &[GroupInfo {
                id: "group-2".to_owned(),
                name: "Play".to_owned(),
                member_specs: specs(&["C:\\Apps\\beta.exe"]),
            }],
            &[],
            extra_label,
            spec_matcher,
        );
        let beta = model.entries().iter().find(|e| e.key == "beta").unwrap();
        assert_eq!(beta.owner_group_name.as_deref(), Some("Play"));
        assert!(!beta.selectable());
        assert!(!beta.selected);
        // Disabled entries are focusable but never toggle.
        let beta_visible = model
            .visible()
            .iter()
            .position(|&index| model.entries()[index].key == "beta")
            .unwrap();
        model.focus_visible(beta_visible);
        assert_eq!(model.focus_index(), Some(beta_visible));
        assert_eq!(model.toggle_visible(beta_visible), None);
        assert_eq!(model.selected_count(), 0);
        // Selecting the enabled entry works.
        let alpha_visible = model
            .visible()
            .iter()
            .position(|&index| model.entries()[index].key == "alpha")
            .unwrap();
        assert_eq!(model.toggle_visible(alpha_visible), Some(true));
    }

    #[test]
    fn seed_claims_shield_the_seeded_app_from_owner_disabling() {
        let model = EditorModel::for_create(
            vec![installed("alpha", "Alpha App", "C:\\Apps\\alpha.exe")],
            &[GroupInfo {
                id: "group-2".to_owned(),
                name: "Play".to_owned(),
                member_specs: specs(&["C:\\Apps\\alpha.exe"]),
            }],
            &specs(&["C:\\Apps\\alpha.exe"]),
            extra_label,
            spec_matcher,
        );
        let alpha = model.entries().iter().find(|e| e.key == "alpha").unwrap();
        assert_eq!(alpha.owner_group_name, None);
        assert!(alpha.selected);
    }

    #[test]
    fn folded_filter_matches_turkish_diacritics_case_insensitively() {
        let mut model = EditorModel::for_create(
            vec![
                installed("gorev", "Görev Yöneticisi", "C:\\Apps\\gorev.exe"),
                installed("istanbul", "İstanbul", "C:\\Apps\\ist.exe"),
                installed("plain", "Istanbul History", "C:\\Apps\\hist.exe"),
            ],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        // Dotless/dotted i and diacritics fold away.
        model.set_query("gorev");
        assert_eq!(visible_names(&model), vec!["Görev Yöneticisi"]);
        model.set_query("GÖREV");
        assert_eq!(visible_names(&model), vec!["Görev Yöneticisi"]);
        model.set_query("yöneticisi");
        assert_eq!(visible_names(&model), vec!["Görev Yöneticisi"]);
        // Dotted capital I folds to plain i in both directions.
        // Folded "istanbul" sorts before folded "istanbul history".
        model.set_query("ISTANBUL");
        assert_eq!(visible_names(&model), vec!["İstanbul", "Istanbul History"]);
        model.set_query("istanbul");
        assert_eq!(visible_names(&model), vec!["İstanbul", "Istanbul History"]);
        // All whitespace-separated tokens must match.
        model.set_query("görev  yönetici");
        assert_eq!(visible_names(&model), vec!["Görev Yöneticisi"]);
        model.set_query("gorev yok");
        assert_eq!(visible_names(&model), Vec::<String>::new());
        // Empty and whitespace-only queries show everything.
        model.set_query("   ");
        assert_eq!(model.visible().len(), 3);
    }

    fn visible_names(model: &EditorModel) -> Vec<&str> {
        model
            .visible()
            .iter()
            .map(|&index| model.entries()[index].display_name.as_str())
            .collect()
    }

    #[test]
    fn natural_sort_orders_numbers_numerically_and_ties_break_by_key() {
        let mut model = EditorModel::for_create(
            vec![
                installed("app10", "App 10", "C:\\Apps\\app10.exe"),
                installed("app2", "App 2", "C:\\Apps\\app2.exe"),
                installed("app1", "App 1", "C:\\Apps\\app1.exe"),
                installed("zeta", "Zeta App", "C:\\Apps\\zeta.exe"),
                installed("app2b", "App 2 Beta", "C:\\Apps\\app2b.exe"),
            ],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        assert_eq!(
            visible_names(&model),
            vec!["App 1", "App 2", "App 2 Beta", "App 10", "Zeta App"]
        );
        // Toggle reverses the whole order.
        model.toggle_sort();
        assert!(model.sort_descending());
        assert_eq!(
            visible_names(&model),
            vec!["Zeta App", "App 10", "App 2 Beta", "App 2", "App 1"]
        );
        model.toggle_sort();
        assert!(!model.sort_descending());

        // Equal folded names tie-break deterministically by entry key.
        let model = EditorModel::for_create(
            vec![
                installed("b", "Same Name", "C:\\Apps\\b.exe"),
                installed("a", "same name", "C:\\Apps\\a.exe"),
            ],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        let keys: Vec<&str> = model
            .visible()
            .iter()
            .map(|&index| model.entries()[index].key.as_str())
            .collect();
        assert_eq!(keys, vec!["a", "b"]);
    }

    #[test]
    fn selected_only_filter_shows_selected_and_clears_the_query() {
        let mut model = EditorModel::for_create(
            vec![
                installed("alpha", "Alpha App", "C:\\Apps\\alpha.exe"),
                installed("beta", "Beta App", "C:\\Apps\\beta.exe"),
                installed("gamma", "Gamma App", "C:\\Apps\\gamma.exe"),
            ],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        assert_eq!(model.toggle_visible(0), Some(true));
        assert_eq!(model.toggle_visible(1), Some(true));
        model.set_query("gam");
        assert_eq!(model.query(), "gam");
        // Toggling the filter clears the search text (prototype behaviour).
        model.set_selected_only(true);
        assert!(model.selected_only());
        assert_eq!(model.query(), "");
        assert_eq!(visible_names(&model), vec!["Alpha App", "Beta App"]);

        // Deselecting with entries left keeps the filter on and drops the
        // deselected entry from the filtered view.
        assert_eq!(model.toggle_visible(0), Some(false));
        assert!(model.selected_only());
        assert_eq!(visible_names(&model), vec!["Beta App"]);

        // Deselecting the last selected entry turns the filter off.
        assert_eq!(model.toggle_visible(0), Some(false));
        assert!(!model.selected_only());
        assert_eq!(model.query(), "");
        assert_eq!(model.visible().len(), 3);
    }

    #[test]
    fn submit_preserves_stored_member_specs_and_selection_order() {
        // Installed entry spec differs from the stored member spec: the stored
        // spec must be submitted, not the entry's.
        let mut model = EditorModel::for_edit(
            "group-1",
            "Work",
            &specs(&["C:\\Old\\alpha.lnk", "C:\\Old\\beta.lnk"]),
            vec![
                installed("alpha", "Alpha App", "C:\\Apps\\alpha.exe"),
                installed("beta", "Beta App", "C:\\Apps\\beta.exe"),
                installed("gamma", "Gamma App", "C:\\Apps\\gamma.exe"),
            ],
            &[],
            extra_label,
            // Matcher: accept the member specs for the installed entries.
            |entry: &Entry, spec: &str| {
                matches!(entry.key.as_str(), "alpha" if spec.eq_ignore_ascii_case("C:\\Old\\alpha.lnk"))
                    || matches!(entry.key.as_str(), "beta" if spec.eq_ignore_ascii_case("C:\\Old\\beta.lnk"))
            },
        );
        // Stored members keep their order and their original specs.
        assert_eq!(
            model.submit().members,
            vec![
                "C:\\Old\\alpha.lnk".to_owned(),
                "C:\\Old\\beta.lnk".to_owned()
            ]
        );
        // A newly selected entry lands after the stored members, submitting
        // its own spec.
        let gamma_visible = model
            .visible()
            .iter()
            .position(|&index| model.entries()[index].key == "gamma")
            .unwrap();
        model.toggle_visible(gamma_visible);
        assert_eq!(
            model.submit().members,
            vec![
                "C:\\Old\\alpha.lnk".to_owned(),
                "C:\\Old\\beta.lnk".to_owned(),
                "C:\\Apps\\gamma.exe".to_owned(),
            ]
        );
        // Deselecting a member and reselecting it moves it to the end.
        let beta_visible = model
            .visible()
            .iter()
            .position(|&index| model.entries()[index].key == "beta")
            .unwrap();
        model.toggle_visible(beta_visible);
        assert_eq!(model.submit().members.len(), 2);
        model.toggle_visible(beta_visible);
        assert_eq!(
            model.submit().members,
            vec![
                "C:\\Old\\alpha.lnk".to_owned(),
                "C:\\Apps\\gamma.exe".to_owned(),
                "C:\\Old\\beta.lnk".to_owned(),
            ]
        );
    }

    #[test]
    fn validation_rules_for_the_primary_button() {
        let mut model = EditorModel::for_create(
            vec![installed("alpha", "Alpha App", "C:\\Apps\\alpha.exe")],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        // No name and no selection.
        assert!(!model.can_submit());
        // Selection alone is not enough.
        model.toggle_visible(0);
        assert!(!model.can_submit());
        // Whitespace-only names do not count.
        model.set_name("   ");
        assert!(!model.can_submit());
        // Name alone with a selection works; the name is trimmed on submit.
        model.set_name("  Work  ");
        assert!(model.can_submit());
        assert_eq!(model.submit().name, "Work");
        // 64 characters is the inclusive limit, counted in characters.
        model.set_name(&"a".repeat(64));
        assert!(model.can_submit());
        assert_eq!(model.submit().name.chars().count(), 64);
        model.set_name(&"a".repeat(65));
        assert!(!model.can_submit());
        // Empty name again after a valid one.
        model.set_name("");
        assert!(!model.can_submit());
    }

    #[test]
    fn selection_summary_tracks_none_one_and_many() {
        let mut model = EditorModel::for_create(
            vec![
                installed("a", "A", "C:\\a.exe"),
                installed("b", "B", "C:\\b.exe"),
                installed("c", "C", "C:\\c.exe"),
            ],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        assert_eq!(model.selection_summary(), SelectionSummary::None);
        model.toggle_visible(0);
        assert_eq!(model.selection_summary(), SelectionSummary::One);
        model.toggle_visible(1);
        model.toggle_visible(2);
        assert_eq!(model.selection_summary(), SelectionSummary::Many(3));
        model.toggle_visible(1);
        assert_eq!(model.selection_summary(), SelectionSummary::Many(2));
        model.toggle_visible(0);
        model.toggle_visible(2);
        assert_eq!(model.selection_summary(), SelectionSummary::None);
    }

    #[test]
    fn grid_navigation_wraps_clamps_and_pages() {
        let mut model = EditorModel::for_create(
            vec![
                installed("a", "A", "C:\\a.exe"),
                installed("b", "B", "C:\\b.exe"),
                installed("c", "C", "C:\\c.exe"),
                installed("d", "D", "C:\\d.exe"),
                installed("e", "E", "C:\\e.exe"),
                installed("f", "F", "C:\\f.exe"),
                installed("g", "G", "C:\\g.exe"),
            ],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        model.set_grid_geometry(3, 2);
        // Moving without focus focuses the first entry; End focuses the last.
        assert!(model.move_focus(NavMove::Down));
        assert_eq!(model.focus_index(), Some(0));
        assert!(model.move_focus(NavMove::End));
        assert_eq!(model.focus_index(), Some(6));
        // Left/Right wrap within the list.
        assert!(model.move_focus(NavMove::Right));
        assert_eq!(model.focus_index(), Some(0));
        assert!(model.move_focus(NavMove::Left));
        assert_eq!(model.focus_index(), Some(6));
        // Up/Down move by one row of columns and clamp.
        assert!(model.move_focus(NavMove::Up));
        assert_eq!(model.focus_index(), Some(3));
        assert!(model.move_focus(NavMove::Down)); // 3 -> 6
        assert_eq!(model.focus_index(), Some(6));
        assert!(!model.move_focus(NavMove::Down)); // clamped at the end
        assert_eq!(model.focus_index(), Some(6));
        assert!(model.move_focus(NavMove::Up)); // 6 -> 3
        assert_eq!(model.focus_index(), Some(3));
        assert!(model.move_focus(NavMove::Up)); // 3 -> 0
        assert_eq!(model.focus_index(), Some(0));
        assert!(!model.move_focus(NavMove::Up)); // clamped at the start
        // Home/End go to the bounds.
        assert!(model.move_focus(NavMove::End));
        assert_eq!(model.focus_index(), Some(6));
        assert!(model.move_focus(NavMove::Home));
        assert_eq!(model.focus_index(), Some(0));
        // PageUp/PageDown move by rows_per_page rows and clamp.
        assert!(model.move_focus(NavMove::PageDown)); // +2 rows = +6 indices
        assert_eq!(model.focus_index(), Some(6));
        assert!(!model.move_focus(NavMove::PageDown));
        assert_eq!(model.focus_index(), Some(6));
        assert!(model.move_focus(NavMove::PageUp));
        assert_eq!(model.focus_index(), Some(0));
        // Toggling the focused entry works through focus.
        assert_eq!(model.toggle_visible(0), Some(true));
        assert_eq!(model.focused_entry().unwrap().key, "a");
    }

    #[test]
    fn navigation_over_empty_and_single_entry_lists() {
        let mut model = EditorModel::for_create(
            vec![installed("a", "Alpha", "C:\\a.exe")],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        model.set_query("nothing-matches");
        assert_eq!(model.visible().len(), 0);
        assert!(!model.move_focus(NavMove::Home));
        assert_eq!(model.focus_index(), None);

        // Single entry: wraps onto itself, so moves report no change.
        model.set_query("alph");
        assert_eq!(model.visible().len(), 1);
        assert!(model.move_focus(NavMove::Home));
        assert_eq!(model.focus_index(), Some(0));
        assert!(!model.move_focus(NavMove::Right));
        assert!(!model.move_focus(NavMove::Left));
        assert!(!model.move_focus(NavMove::Down));
        assert!(!model.move_focus(NavMove::Up));
        assert!(!model.move_focus(NavMove::PageDown));
        assert_eq!(model.focus_index(), Some(0));
    }

    #[test]
    fn focus_survives_filter_changes_by_key_while_visible() {
        let mut model = EditorModel::for_create(
            vec![
                installed("a", "Alpha App", "C:\\a.exe"),
                installed("b", "Beta App", "C:\\b.exe"),
            ],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        model.focus_visible(1);
        assert_eq!(model.focus_index(), Some(1));
        // Still visible after the query narrows: the focus follows the entry.
        model.set_query("beta");
        assert_eq!(model.focus_index(), Some(0));
        assert_eq!(model.focused_entry().unwrap().key, "b");
        // Hidden by the query: no visible focus, restored when shown again.
        model.set_query("alpha");
        assert_eq!(model.focus_index(), None);
        model.set_query("");
        assert_eq!(model.focus_index(), Some(1));
    }

    #[test]
    fn descending_sort_reverses_navigation_targets_too() {
        let mut model = EditorModel::for_create(
            vec![
                installed("a", "A", "C:\\a.exe"),
                installed("b", "B", "C:\\b.exe"),
                installed("c", "C", "C:\\c.exe"),
                installed("d", "D", "C:\\d.exe"),
            ],
            &[],
            &[],
            extra_label,
            spec_matcher,
        );
        model.set_grid_geometry(2, 1);
        model.toggle_sort();
        assert_eq!(visible_keys(&model), vec!["d", "c", "b", "a"]);
        model.move_focus(NavMove::Home);
        assert_eq!(model.focused_entry().unwrap().key, "d");
        // Right walks the displayed order, not the stored order.
        model.move_focus(NavMove::Right);
        assert_eq!(model.focused_entry().unwrap().key, "c");
        // Down moves one displayed row (2 entries) and clamps.
        model.move_focus(NavMove::Home);
        model.move_focus(NavMove::Down);
        assert_eq!(model.focused_entry().unwrap().key, "b");
    }

    fn visible_keys(model: &EditorModel) -> Vec<&str> {
        model
            .visible()
            .iter()
            .map(|&index| model.entries()[index].key.as_str())
            .collect()
    }

    #[test]
    fn matcher_stubs_drive_claiming_without_identity_helpers() {
        // The matcher closure is the only identity source: an opaque stub that
        // maps specs to entries still preselects the right one.
        let model = EditorModel::for_edit(
            "group-1",
            "Work",
            &specs(&["alpha-app-spec"]),
            vec![
                installed("alpha", "Alpha App", "C:\\Apps\\alpha.exe"),
                installed("beta", "Beta App", "C:\\Apps\\beta.exe"),
            ],
            &[],
            extra_label,
            |entry: &Entry, spec: &str| spec == "alpha-app-spec" && entry.key == "alpha",
        );
        assert_eq!(model.selected_count(), 1);
        let alpha = model.entries().iter().find(|e| e.key == "alpha").unwrap();
        assert!(alpha.selected);
        assert_eq!(model.submit().members, vec!["alpha-app-spec".to_owned()]);
    }
}
