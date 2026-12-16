//! Builds the editor's view-model from the installed-app list and settings.
//!
//! Runs on the editor's worker thread: identity matching may resolve
//! shortcuts and packaged apps (filesystem + COM), so none of it touches the
//! UI thread. The result is plain data the view takes over.

use opentaskbar_core::settings::{AppGroupEditorArgs, DockSettings};
use opentaskbar_platform::installed_apps::{AppIdentityKeys, InstalledApp};
use opentaskbar_platform::pins;

use super::model::{EditorModel, Entry, EntryKind, GroupInfo};

/// Key prefix of installed-app entries; the suffix indexes the identity list.
const INSTALLED_KEY_PREFIX: &str = "app:";

/// Everything the view needs once the worker is done.
pub(crate) struct Catalog {
    /// The editor view-model, preselection and owner disabling applied.
    pub model: EditorModel,
    /// Icon source per entry key, in display order.
    pub icon_sources: Vec<(String, String)>,
}

/// The group the editor edits, resolved from the command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditTarget {
    pub id: String,
    pub name: String,
    pub members: Vec<String>,
}

/// Resolves `--group-id` against the settings. `Ok(None)` means create mode;
/// `Err(())` means the id names no group (the editor must not open).
pub(crate) fn edit_target(
    settings: &DockSettings,
    args: &AppGroupEditorArgs,
) -> Result<Option<EditTarget>, ()> {
    let Some(id) = args.group_id.as_deref() else {
        return Ok(None);
    };
    settings
        .app_groups
        .iter()
        .find(|group| pins::eq_ignore_unicode_case(group.id.trim(), id.trim()))
        .map(|group| {
            Some(EditTarget {
                id: group.id.clone(),
                name: group.name.clone(),
                members: group.executable_paths.clone(),
            })
        })
        .ok_or(())
}

/// Every stored group as the model sees it.
pub(crate) fn group_infos(settings: &DockSettings) -> Vec<GroupInfo> {
    settings
        .app_groups
        .iter()
        .map(|group| GroupInfo {
            id: group.id.clone(),
            name: group.name.clone(),
            member_specs: group.executable_paths.clone(),
        })
        .collect()
}

/// Label of a stored spec the installed list does not know: the resolved
/// pin name when there is one, else the file stem, else the spec itself.
pub(crate) fn extra_label(spec: &str, resolved_name: Option<&str>) -> String {
    if let Some(name) = resolved_name.map(str::trim).filter(|name| !name.is_empty()) {
        return name.to_owned();
    }
    let trimmed = spec.trim();
    let tail = trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|tail| !tail.is_empty())
        .unwrap_or(trimmed);
    let stem = tail.rsplit_once('.').map_or(tail, |(stem, _)| stem).trim();
    if stem.is_empty() {
        trimmed.to_owned()
    } else {
        stem.to_owned()
    }
}

/// Builds the editor model for create or edit mode.
///
/// `matches_spec` is the identity test of one installed app against a
/// stored spec; injected so tests run without the shell.
pub(crate) fn build_catalog(
    apps: &[InstalledApp],
    settings: &DockSettings,
    target: Option<&EditTarget>,
    seed_specs: &[String],
    matches_spec: impl Fn(&AppIdentityKeys, &str) -> bool,
    resolve_pin: impl Fn(&str) -> Option<(String, String)>,
) -> Catalog {
    let entries: Vec<Entry> = apps
        .iter()
        .enumerate()
        .map(|(index, app)| {
            Entry::installed(
                format!("{INSTALLED_KEY_PREFIX}{index}"),
                app.name.clone(),
                app.launch_spec.clone(),
            )
        })
        .collect();
    let matches = |entry: &Entry, spec: &str| match entry.kind {
        EntryKind::Installed => entry
            .key
            .strip_prefix(INSTALLED_KEY_PREFIX)
            .and_then(|index| index.parse::<usize>().ok())
            .and_then(|index| apps.get(index))
            .is_some_and(|app| matches_spec(&app.identity, spec)),
        EntryKind::Extra => pins::eq_ignore_unicode_case(entry.launch_spec.trim(), spec.trim()),
    };
    let extra = |spec: &str| {
        let resolved = resolve_pin(spec);
        extra_label(spec, resolved.as_ref().map(|(name, _)| name.as_str()))
    };
    let groups = group_infos(settings);
    let model = match target {
        Some(target) => EditorModel::for_edit(
            &target.id,
            &target.name,
            &target.members,
            entries,
            &groups,
            extra,
            matches,
        ),
        None => EditorModel::for_create(entries, &groups, seed_specs, extra, matches),
    };
    let icon_sources = model
        .entries()
        .iter()
        .map(|entry| {
            let source = match entry.kind {
                EntryKind::Installed => entry
                    .key
                    .strip_prefix(INSTALLED_KEY_PREFIX)
                    .and_then(|index| index.parse::<usize>().ok())
                    .and_then(|index| apps.get(index))
                    .map(|app| app.icon_source.clone())
                    .unwrap_or_default(),
                EntryKind::Extra => resolve_pin(&entry.launch_spec)
                    .map(|(_, icon)| icon)
                    .filter(|icon| !icon.trim().is_empty())
                    .unwrap_or_else(|| entry.launch_spec.clone()),
            };
            (entry.key.clone(), source)
        })
        .collect();
    Catalog {
        model,
        icon_sources,
    }
}

/// The production pin resolver: `(display name, icon source)` of a spec.
pub(crate) fn resolve_pin(spec: &str) -> Option<(String, String)> {
    pins::pin_from_path(spec).map(|pin| (pin.name, pin.icon_source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::DockAppGroup;

    fn app(name: &str, exe: &str) -> InstalledApp {
        InstalledApp {
            name: name.to_owned(),
            launch_spec: exe.to_owned(),
            icon_source: format!("{exe},0"),
            identity: AppIdentityKeys {
                exe_path: Some(exe.to_lowercase()),
                ..AppIdentityKeys::default()
            },
        }
    }

    fn by_exe(identity: &AppIdentityKeys, spec: &str) -> bool {
        identity
            .exe_path
            .as_deref()
            .is_some_and(|exe| exe.eq_ignore_ascii_case(spec))
    }

    fn no_pin(_: &str) -> Option<(String, String)> {
        None
    }

    fn settings_with_group() -> DockSettings {
        let mut settings = DockSettings::default();
        settings.app_groups.push(DockAppGroup {
            id: "media".to_owned(),
            name: "Media".to_owned(),
            executable_paths: vec![r"C:\Apps\player.exe".to_owned()],
        });
        settings
    }

    fn names(model: &EditorModel) -> Vec<String> {
        model
            .visible()
            .iter()
            .map(|&index| model.entries()[index].display_name.clone())
            .collect()
    }

    #[test]
    fn extra_labels_prefer_the_resolved_name_then_the_file_stem() {
        assert_eq!(extra_label(r"C:\Tools\tool.exe", Some("Tool")), "Tool");
        assert_eq!(extra_label(r"C:\Tools\tool.exe", Some("  ")), "tool");
        assert_eq!(extra_label(r"C:\Links\My App.lnk", None), "My App");
        assert_eq!(
            extra_label(r"shell:AppsFolder\Example.App", None),
            "Example"
        );
        assert_eq!(extra_label("plain", None), "plain");
    }

    #[test]
    fn edit_target_resolves_case_insensitively_and_rejects_unknown_ids() {
        let settings = settings_with_group();
        let mut args = AppGroupEditorArgs::default();
        assert_eq!(edit_target(&settings, &args), Ok(None));
        args.group_id = Some("MEDIA".to_owned());
        let target = edit_target(&settings, &args).unwrap().unwrap();
        assert_eq!(target.id, "media");
        assert_eq!(target.members, vec![r"C:\Apps\player.exe".to_owned()]);
        args.group_id = Some("gone".to_owned());
        assert_eq!(edit_target(&settings, &args), Err(()));
    }

    #[test]
    fn create_preselects_the_seed_and_disables_other_group_members() {
        let apps = [
            app("Editor", r"C:\Apps\editor.exe"),
            app("Player", r"C:\Apps\player.exe"),
            app("Browser", r"C:\Apps\browser.exe"),
        ];
        let settings = settings_with_group();
        let catalog = build_catalog(
            &apps,
            &settings,
            None,
            &[r"C:\Apps\EDITOR.exe".to_owned()],
            by_exe,
            no_pin,
        );
        let model = &catalog.model;
        assert_eq!(names(model), vec!["Browser", "Editor", "Player"]);
        let editor = model
            .entries()
            .iter()
            .find(|entry| entry.display_name == "Editor")
            .unwrap();
        assert!(editor.selected);
        let player = model
            .entries()
            .iter()
            .find(|entry| entry.display_name == "Player")
            .unwrap();
        assert_eq!(player.owner_group_name.as_deref(), Some("Media"));
        // The seed keeps its stored spelling on submit.
        let mut model = catalog.model.clone();
        model.set_name("Work");
        assert_eq!(
            model.submit().members,
            vec![r"C:\Apps\EDITOR.exe".to_owned()]
        );
        // Icons follow the display order and come from the installed list.
        assert_eq!(catalog.icon_sources.len(), 3);
        assert_eq!(catalog.icon_sources[0].1, r"C:\Apps\browser.exe,0");
    }

    #[test]
    fn edit_keeps_own_members_selectable_and_shows_unknown_members() {
        let apps = [app("Player", r"C:\Apps\player.exe")];
        let mut settings = settings_with_group();
        settings.app_groups[0]
            .executable_paths
            .push(r"D:\Portable\viewer.exe".to_owned());
        let args = AppGroupEditorArgs {
            group_id: Some("media".to_owned()),
            ..AppGroupEditorArgs::default()
        };
        let target = edit_target(&settings, &args).unwrap();
        let resolve = |spec: &str| {
            spec.ends_with("viewer.exe")
                .then(|| ("Viewer".to_owned(), r"D:\Portable\viewer.ico".to_owned()))
        };
        let catalog = build_catalog(&apps, &settings, target.as_ref(), &[], by_exe, resolve);
        let model = &catalog.model;
        assert_eq!(model.group_id(), Some("media"));
        assert_eq!(model.name(), "Media");
        assert_eq!(names(model), vec!["Player"]);
        assert!(model.entries().iter().all(|entry| entry.selected));
        let selected_names: Vec<_> = model
            .selected_keys()
            .iter()
            .filter_map(|key| model.entries().iter().find(|entry| &entry.key == key))
            .map(|entry| entry.display_name.as_str())
            .collect();
        assert_eq!(selected_names, ["Player", "Viewer"]);
        assert!(
            model
                .entries()
                .iter()
                .all(|entry| entry.owner_group_name.is_none())
        );
        assert!(model.can_submit());
        let viewer_icon = catalog
            .icon_sources
            .iter()
            .find(|(key, _)| key.starts_with("extra:"))
            .map(|(_, icon)| icon.as_str());
        assert_eq!(viewer_icon, Some(r"D:\Portable\viewer.ico"));
    }
}
