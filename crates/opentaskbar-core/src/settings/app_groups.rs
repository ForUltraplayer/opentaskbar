//! Pure app-group editing shared by the dock and the app-group editor process.
//!
//! The dock lets users merge icons into a group by dragging, and the separate
//! editor process creates and edits the same groups. Both need identical rules
//! for ids, member deduplication and the "keep apps on the dock" behaviour when a
//! group is dissolved, so the logic lives here without any Win32 dependency.
//!
//! Persisted ordering facts that shape [`ungroup`] and [`remove_member`]:
//! * `DockSettings::user_pinned_apps` is the list of extra pins the user added to
//!   the dock (launch specs, compared case-insensitively). `user_unpinned_apps`
//!   holds specs that must be removed first.
//! * `DockSettings::pin_order` stores the persisted order of pinned apps as
//!   launch paths (see `persist_pin_order` in the dock), not content tokens.
//!   Group tiles are ordered through `dock_item_order`, whose token for a group
//!   is `group:<id lowercase>` (built in `crates/opentaskbar-app/src/dock/slots.rs`).
//!   Because `pin_order` never contains the group token in practice, the lookup
//!   below usually misses and the released members are appended at the end; when
//!   a caller does store the token there it is honoured and replaced in place.

use crate::settings::{DockAppGroup, DockSettings, ordinal_ignore_case_key};

/// Maximum number of characters (not bytes) accepted for a group name.
///
/// Mirrors the editor input's `maxlength` of 64.
pub const GROUP_NAME_MAX_CHARS: usize = 64;

/// Command-line switch that starts the app-group editor process.
pub const APP_GROUP_EDITOR_ARG: &str = "--app-group-editor";

/// What the editor submits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppGroupDraft {
    /// `None` creates a new group, `Some(id)` edits an existing group.
    pub group_id: Option<String>,
    /// Display name; trimmed by [`upsert_group`].
    pub name: String,
    /// Launch specs in the user's selection order.
    pub members: Vec<String>,
}

/// Why a draft cannot be saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppGroupDraftError {
    /// The trimmed name is empty.
    EmptyName,
    /// The trimmed name has more than [`GROUP_NAME_MAX_CHARS`] characters.
    NameTooLong,
    /// No non-blank member was supplied.
    NoMembers,
    /// The draft edits a group id that is not present in the settings.
    UnknownGroup,
}

/// Validates the user-editable part of a draft.
///
/// # Errors
///
/// Returns [`AppGroupDraftError::EmptyName`] for a blank trimmed name,
/// [`AppGroupDraftError::NameTooLong`] when it exceeds
/// [`GROUP_NAME_MAX_CHARS`] characters, and [`AppGroupDraftError::NoMembers`]
/// when every supplied member is blank.
pub fn validate_draft(draft: &AppGroupDraft) -> Result<(), AppGroupDraftError> {
    let name = draft.name.trim();
    if name.is_empty() {
        return Err(AppGroupDraftError::EmptyName);
    }
    if name.chars().count() > GROUP_NAME_MAX_CHARS {
        return Err(AppGroupDraftError::NameTooLong);
    }
    if !draft.members.iter().any(|member| !member.trim().is_empty()) {
        return Err(AppGroupDraftError::NoMembers);
    }
    Ok(())
}

/// Generates a unique group id from a display name.
///
/// Lowercases the name, maps every non-ASCII-alphanumeric character to `-`, and
/// falls back to `group-N` when the slug has no alphanumerics. Collisions are
/// resolved with `group-<suffix>`, matching the dock's drag-merge path.
#[must_use]
pub fn unique_group_id(settings: &DockSettings, name: &str) -> String {
    let base_id = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>();
    let mut id = if base_id.trim_matches('-').is_empty() {
        format!("group-{}", settings.app_groups.len() + 1)
    } else {
        base_id
    };
    let mut suffix = 2usize;
    while settings
        .app_groups
        .iter()
        .any(|group| group.id.eq_ignore_ascii_case(&id))
    {
        id = format!("group-{suffix}");
        suffix += 1;
    }
    id
}

/// Trims, drops blanks and deduplicates members case-insensitively, keeping the
/// first occurrence of each value.
fn normalized_members(members: &[String]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut result = Vec::with_capacity(members.len());
    for member in members {
        let trimmed = member.trim();
        if !trimmed.is_empty() && seen.insert(ordinal_ignore_case_key(trimmed)) {
            result.push(trimmed.to_owned());
        }
    }
    result
}

/// Removes `members` from every group whose id differs from `keep_group_id`,
/// dropping groups that end up with no members.
fn remove_from_other_groups(settings: &mut DockSettings, keep_group_id: &str, members: &[String]) {
    let keep = ordinal_ignore_case_key(keep_group_id);
    let removed: std::collections::BTreeSet<String> = members
        .iter()
        .map(|member| ordinal_ignore_case_key(member))
        .collect();
    settings.app_groups.retain_mut(|group| {
        if ordinal_ignore_case_key(&group.id) == keep {
            return true;
        }
        group
            .executable_paths
            .retain(|path| !removed.contains(&ordinal_ignore_case_key(path)));
        !group.executable_paths.is_empty()
    });
}

/// Adds `member` to the user pins and clears any matching unpin entry.
fn pin_member(settings: &mut DockSettings, member: &str) {
    let key = ordinal_ignore_case_key(member);
    settings
        .user_unpinned_apps
        .retain(|entry| ordinal_ignore_case_key(entry) != key);
    if !settings
        .user_pinned_apps
        .iter()
        .any(|entry| ordinal_ignore_case_key(entry) == key)
    {
        settings.user_pinned_apps.push(member.to_owned());
    }
}

/// Inserts `members` into `pin_order` at the position of `token` when present,
/// otherwise appends them. When `replace_token` is set the token itself is
/// removed first (used when the group disappears).
fn insert_pin_order_members(
    order: &mut Vec<String>,
    members: &[String],
    token: Option<&str>,
    replace_token: bool,
) {
    let mut index = order.len();
    if let Some(token) = token {
        let token_key = ordinal_ignore_case_key(token);
        if let Some(position) = order
            .iter()
            .position(|entry| ordinal_ignore_case_key(entry) == token_key)
        {
            index = position;
            if replace_token {
                order.remove(position);
            }
        }
    }
    for member in members {
        let key = ordinal_ignore_case_key(member);
        if order
            .iter()
            .any(|entry| ordinal_ignore_case_key(entry) == key)
        {
            continue;
        }
        let at = index.min(order.len());
        order.insert(at, member.clone());
        index = at + 1;
    }
}

/// Creates or updates a group and returns its id.
///
/// The name is trimmed and members are deduplicated case-insensitively. Any
/// member claimed here is removed from every other group because an app can
/// belong to at most one group; groups left empty are dropped. New groups get
/// an id from [`unique_group_id`].
///
/// # Errors
///
/// Returns the [`validate_draft`] errors, and
/// [`AppGroupDraftError::UnknownGroup`] when `draft.group_id` names a group that
/// does not exist.
pub fn upsert_group(
    settings: &mut DockSettings,
    draft: &AppGroupDraft,
) -> Result<String, AppGroupDraftError> {
    validate_draft(draft)?;
    let name = draft.name.trim().to_owned();
    let members = normalized_members(&draft.members);

    let group_id = match &draft.group_id {
        Some(raw_id) => {
            let key = ordinal_ignore_case_key(raw_id.trim());
            settings
                .app_groups
                .iter()
                .find(|group| ordinal_ignore_case_key(&group.id) == key)
                .map(|group| group.id.clone())
                .ok_or(AppGroupDraftError::UnknownGroup)?
        }
        None => unique_group_id(settings, &name),
    };

    remove_from_other_groups(settings, &group_id, &members);

    if let Some(group) = settings
        .app_groups
        .iter_mut()
        .find(|group| ordinal_ignore_case_key(&group.id) == ordinal_ignore_case_key(&group_id))
    {
        group.name = name;
        group.executable_paths = members;
    } else {
        settings.app_groups.push(DockAppGroup {
            id: group_id.clone(),
            name,
            executable_paths: members,
        });
    }
    Ok(group_id)
}

/// Removes a group and keeps its apps pinned on the dock in place.
///
/// Every member becomes a user pin (and is removed from the unpin list); when
/// `pin_order` is set, the members are written where the group's
/// `group:<id>` token stands, or appended. Returns `false` when the id is
/// unknown.
#[must_use]
pub fn ungroup(settings: &mut DockSettings, group_id: &str) -> bool {
    let key = ordinal_ignore_case_key(group_id.trim());
    let Some(position) = settings
        .app_groups
        .iter()
        .position(|group| ordinal_ignore_case_key(&group.id) == key)
    else {
        return false;
    };
    let group = settings.app_groups.remove(position);
    for member in &group.executable_paths {
        pin_member(settings, member);
    }
    if let Some(order) = settings.pin_order.as_mut() {
        let token = format!("group:{}", group.id.to_lowercase());
        insert_pin_order_members(order, &group.executable_paths, Some(&token), true);
    }
    true
}

/// Removes one member and keeps that app pinned on the dock.
///
/// A group left with no members is removed. Returns `false` when the group or
/// the member is not found.
#[must_use]
pub fn remove_member(settings: &mut DockSettings, group_id: &str, member_spec: &str) -> bool {
    let group_key = ordinal_ignore_case_key(group_id.trim());
    let member_key = ordinal_ignore_case_key(member_spec.trim());
    let Some(position) = settings
        .app_groups
        .iter()
        .position(|group| ordinal_ignore_case_key(&group.id) == group_key)
    else {
        return false;
    };
    let group = &mut settings.app_groups[position];
    let Some(member_index) = group
        .executable_paths
        .iter()
        .position(|path| ordinal_ignore_case_key(path) == member_key)
    else {
        return false;
    };
    let removed = group.executable_paths.remove(member_index);
    let group_id_owned = group.id.clone();
    let emptied = group.executable_paths.is_empty();
    if emptied {
        settings.app_groups.remove(position);
    }

    pin_member(settings, &removed);
    if let Some(order) = settings.pin_order.as_mut() {
        let token = format!("group:{}", group_id_owned.to_lowercase());
        // The group still exists in the non-emptied case, so keep its token.
        insert_pin_order_members(order, std::slice::from_ref(&removed), Some(&token), emptied);
    }
    true
}

/// Index of the group that already contains `spec`, ignoring `except_group_id`.
///
/// Members are compared case-insensitively with the same ordinal rule the
/// settings normalizer uses.
#[must_use]
pub fn group_owning(
    settings: &DockSettings,
    spec: &str,
    except_group_id: Option<&str>,
) -> Option<usize> {
    let spec_key = ordinal_ignore_case_key(spec.trim());
    let except_key = except_group_id.map(|id| ordinal_ignore_case_key(id.trim()));
    settings.app_groups.iter().position(|group| {
        if except_key
            .as_ref()
            .is_some_and(|key| *key == ordinal_ignore_case_key(&group.id))
        {
            return false;
        }
        group
            .executable_paths
            .iter()
            .any(|member| ordinal_ignore_case_key(member.trim()) == spec_key)
    })
}

/// Command-line flags shared by the dock (spawner) and the editor (parser).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppGroupEditorArgs {
    /// `--group-id <id>`: edit an existing group instead of creating one.
    pub group_id: Option<String>,
    /// `--seed <spec>` (repeatable): preselected apps for a new group.
    pub seed_specs: Vec<String>,
    /// `--monitor-work-area <left>,<top>,<right>,<bottom>` in physical pixels.
    pub monitor_work_area: Option<(i32, i32, i32, i32)>,
    /// `--dock-reserve <px>`: dock height plus gap on that monitor, physical px.
    pub dock_reserve_px: Option<i32>,
}

impl AppGroupEditorArgs {
    /// Serializes the flags. The [`APP_GROUP_EDITOR_ARG`] switch itself is added
    /// by the spawner and is not part of this list.
    #[must_use]
    pub fn to_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(group_id) = &self.group_id {
            args.push("--group-id".to_owned());
            args.push(group_id.clone());
        }
        for spec in &self.seed_specs {
            args.push("--seed".to_owned());
            args.push(spec.clone());
        }
        if let Some((left, top, right, bottom)) = self.monitor_work_area {
            args.push("--monitor-work-area".to_owned());
            args.push(format!("{left},{top},{right},{bottom}"));
        }
        if let Some(reserve) = self.dock_reserve_px {
            args.push("--dock-reserve".to_owned());
            args.push(reserve.to_string());
        }
        args
    }

    /// Parses the flags produced by [`Self::to_args`].
    ///
    /// Unknown switches are ignored. A recognized switch that is missing a value
    /// or carries a malformed one rejects the whole argument list.
    #[must_use]
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Option<Self> {
        let mut parsed = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--group-id" => parsed.group_id = Some(args.next()?),
                "--seed" => parsed.seed_specs.push(args.next()?),
                "--monitor-work-area" => {
                    parsed.monitor_work_area = Some(parse_monitor_rect(&args.next()?)?);
                }
                "--dock-reserve" => parsed.dock_reserve_px = Some(args.next()?.parse().ok()?),
                _ => {}
            }
        }
        Some(parsed)
    }
}

/// Parses `left,top,right,bottom`, accepting negative coordinates.
fn parse_monitor_rect(raw: &str) -> Option<(i32, i32, i32, i32)> {
    let mut parts = raw.split(',');
    let left = parts.next()?.trim().parse().ok()?;
    let top = parts.next()?.trim().parse().ok()?;
    let right = parts.next()?.trim().parse().ok()?;
    let bottom = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((left, top, right, bottom))
}

#[cfg(test)]
#[path = "../../tests/unit/app_group_tests.rs"]
mod tests;
