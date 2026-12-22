//! Documentation drift gate: README editions, source-derived facts and local links.
//!
//! Facts are derived from their existing single sources instead of a new
//! metadata file: the workspace manifest, the widget registry/settings model,
//! bundled theme packs, locale catalogs and the Cargo target configuration.
//! Only local links are checked; external URLs stay out of the required gate so
//! CI never fails on network availability.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::repo_root;

const STORE_URL: &str = "https://apps.microsoft.com/detail/9p9f67j3q5h8";
const DISTRIBUTION_GUIDE: &str = "docs/guides/distribution.md";

struct Facts {
    version: String,
    msrv: String,
    members: Vec<String>,
    architectures: Vec<&'static str>,
    catalog_widgets: usize,
    total_widgets: usize,
    themes: usize,
    languages: Vec<String>,
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("Cannot read {}: {error}", path.display()))
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

fn workspace_facts(text: &str) -> Result<(String, String, Vec<String>), String> {
    let table: toml::Table = text
        .parse()
        .map_err(|error| format!("Cargo.toml: {error}"))?;
    let workspace = table
        .get("workspace")
        .ok_or("Cargo.toml has no [workspace] section")?;
    let package = workspace
        .get("package")
        .ok_or("Cargo.toml has no [workspace.package] section")?;
    let version = package
        .get("version")
        .and_then(toml::Value::as_str)
        .ok_or("missing workspace version")?
        .to_owned();
    let msrv = package
        .get("rust-version")
        .and_then(toml::Value::as_str)
        .ok_or("missing workspace rust-version")?
        .to_owned();
    let members = workspace
        .get("members")
        .and_then(toml::Value::as_array)
        .ok_or("missing workspace members")?
        .iter()
        .filter_map(toml::Value::as_str)
        .map(str::to_owned)
        .collect();
    Ok((version, msrv, members))
}

/// Reads the declared length of the widget-id table; the catalog excludes the
/// two hidden legacy ids (`Date`, `ShowDesktop`), exactly as the source does.
fn supported_widget_count(text: &str) -> Option<usize> {
    const MARKER: &str = "SUPPORTED_WIDGET_IDS: [&str; ";
    let start = text.find(MARKER)? + MARKER.len();
    let end = text[start..].find(']')?;
    text[start..start + end].trim().parse().ok()
}

fn count(text: &str, needle: &str) -> usize {
    text.match_indices(needle).count()
}

fn bundled_themes(root: &Path) -> Result<usize, String> {
    let dir = root.join("resources/themes");
    let entries =
        fs::read_dir(&dir).map_err(|error| format!("Cannot read {}: {error}", dir.display()))?;
    Ok(entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("theme.json").is_file())
        .count())
}

fn locale_tags(root: &Path) -> Result<Vec<String>, String> {
    let dir = root.join("crates/opentaskbar-core/locales");
    let entries =
        fs::read_dir(&dir).map_err(|error| format!("Cannot read {}: {error}", dir.display()))?;
    let mut tags: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            path.extension()
                .and_then(|value| value.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                .then(|| {
                    path.file_stem()
                        .and_then(|value| value.to_str())
                        .map(str::to_owned)
                })
                .flatten()
        })
        .collect();
    tags.sort();
    Ok(tags)
}

fn architectures(config: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    if config.contains("[target.x86_64-pc-windows-msvc]") {
        out.push("x64");
    }
    if config.contains("[target.i686-pc-windows-msvc]") {
        out.push("x86");
    }
    out
}

/// Extracts Markdown link targets and HTML `src`/`href` values.
fn link_targets(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(index) = rest.find("](") {
        let after = &rest[index + 2..];
        let Some(end) = after.find(')') else { break };
        let target = after[..end].split_whitespace().next().unwrap_or("");
        out.push(target.trim_matches('"').to_owned());
        rest = &after[end + 1..];
    }
    for attribute in ["src=\"", "href=\""] {
        let mut rest = text;
        while let Some(index) = rest.find(attribute) {
            let after = &rest[index + attribute.len()..];
            let Some(end) = after.find('"') else { break };
            out.push(after[..end].to_owned());
            rest = &after[end + 1..];
        }
    }
    out
}

/// GitHub-style heading anchor (Unicode letters kept, punctuation dropped).
fn anchor(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_alphanumeric() || matches!(ch, '-' | ' '))
        .collect::<String>()
        .replace(' ', "-")
}

fn heading_anchors(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let trimmed = line.trim_start();
            let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
            (hashes > 0 && hashes <= 6)
                .then(|| anchor(trimmed[hashes..].trim()))
                .filter(|value| !value.is_empty())
        })
        .collect()
}

/// Script-tolerant anchor comparison: combining marks and punctuation are
/// dropped on both sides, so translated anchors still match their heading
/// without re-implementing GitHub's exact slugger.
fn loose(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn has_anchor(text: &str, fragment: &str) -> bool {
    let wanted = loose(fragment);
    heading_anchors(text)
        .iter()
        .any(|heading| heading == fragment || loose(heading) == wanted)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_checkable(target: &str) -> bool {
    !target.is_empty()
        && !target.starts_with('#')
        && !target.starts_with("http://")
        && !target.starts_with("https://")
        && !target.starts_with("mailto:")
        && !target
            .chars()
            .any(|ch| matches!(ch, '*' | '{' | '}' | '<' | '>' | '%' | '`'))
}

fn markdown_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let entries =
        fs::read_dir(root).map_err(|error| format!("Cannot read {}: {error}", root.display()))?;
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().and_then(|name| name.to_str()) == Some("docs") {
                collect_markdown(&path, &mut out);
            }
        } else if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("README"))
            && is_markdown(&path)
        {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

fn collect_markdown(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            collect_markdown(&path, out);
        } else if path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            out.push(path);
        }
    }
}

fn check_links(files: &[PathBuf], failures: &mut Vec<String>) -> usize {
    let mut checked = 0;
    for path in files {
        let Ok(text) = read(path) else { continue };
        for raw in link_targets(&text) {
            let target = raw.trim_matches(|ch| ch == '<' || ch == '>');
            if let Some(fragment) = target.strip_prefix('#') {
                if !fragment.is_empty() {
                    checked += 1;
                    if !has_anchor(&text, fragment) {
                        failures.push(format!(
                            "{}: missing in-page anchor #{fragment}",
                            path.display()
                        ));
                    }
                }
                continue;
            }
            if !is_checkable(target) {
                continue;
            }
            checked += 1;
            let (file, fragment) = target
                .split_once('#')
                .map_or((target, None), |(file, fragment)| (file, Some(fragment)));
            let resolved = normalize(&path.parent().unwrap_or(Path::new("")).join(file));
            if !resolved.exists() {
                failures.push(format!("{}: broken link {target}", path.display()));
                continue;
            }
            if let Some(fragment) = fragment.filter(|fragment| !fragment.is_empty())
                && resolved
                    .extension()
                    .and_then(|value| value.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
                && let Ok(target_text) = read(&resolved)
                && !has_anchor(&target_text, fragment)
            {
                failures.push(format!(
                    "{}: missing anchor #{fragment} in {}",
                    path.display(),
                    resolved.display()
                ));
            }
        }
    }
    checked
}

/// Counts table entries of one constructor kind; the 4-space indent excludes
/// the `const fn` definition at the top of the registry.
fn widget_descriptors(registry: &str, constructor: &str) -> usize {
    count(registry, &format!("\n    {constructor}("))
}

fn duplicate_builtin_ids(registry: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for constructor in ["catalog_wd(", "dock_wd(", "shell_wd("] {
        let marker = format!("\n    {constructor}");
        let mut rest = registry;
        while let Some(index) = rest.find(&marker) {
            let after = &rest[index + marker.len()..];
            if let Some(start) = after.find('"') {
                let tail = &after[start + 1..];
                if let Some(end) = tail.find('"') {
                    ids.push(tail[..end].to_owned());
                }
            }
            rest = after;
        }
    }
    let mut seen = BTreeSet::new();
    ids.into_iter()
        .filter(|id| !seen.insert(id.clone()))
        .collect()
}

fn facts(root: &Path) -> Result<Facts, Vec<String>> {
    let mut failures = Vec::new();
    let cargo = read(&root.join("Cargo.toml")).map_err(|error| vec![error])?;
    let (version, msrv, members) = workspace_facts(&cargo).map_err(|error| vec![error])?;

    let model = read(&root.join("crates/opentaskbar-core/src/settings/model.rs"))
        .map_err(|error| vec![error])?;
    let supported = supported_widget_count(&model).unwrap_or(0);
    if supported == 0 {
        failures.push("cannot read SUPPORTED_WIDGET_IDS length".to_owned());
    }
    let registry = read(&root.join("crates/opentaskbar-widgets-ui/src/registry.rs"))
        .map_err(|error| vec![error])?;
    let catalog_widgets = supported.saturating_sub(2);
    let total_widgets = catalog_widgets
        + widget_descriptors(&registry, "dock_wd")
        + widget_descriptors(&registry, "shell_wd");
    for id in duplicate_builtin_ids(&registry) {
        failures.push(format!("duplicate widget id in registry: {id}"));
    }

    let themes = match bundled_themes(root) {
        Ok(value) => value,
        Err(error) => {
            failures.push(error);
            0
        }
    };
    let languages = match locale_tags(root) {
        Ok(value) => value,
        Err(error) => {
            failures.push(error);
            Vec::new()
        }
    };
    let target_config = read(&root.join(".cargo/config.toml")).unwrap_or_default();
    let architectures = architectures(&target_config);
    if architectures.len() != 2 {
        failures.push("expected x64 and x86 Cargo targets in .cargo/config.toml".to_owned());
    }

    if !failures.is_empty() {
        return Err(failures);
    }
    Ok(Facts {
        version,
        msrv,
        members,
        architectures,
        catalog_widgets,
        total_widgets,
        themes,
        languages,
    })
}

fn require(text: &str, needle: &str, source: &str, failures: &mut Vec<String>) {
    if !text.contains(needle) {
        failures.push(format!("{source}: missing {needle:?}"));
    }
}

fn readme_failures(root: &Path, facts: &Facts, failures: &mut Vec<String>) {
    let Ok(readmes) = readme_files(root) else {
        failures.push("cannot list README files".to_owned());
        return;
    };
    let expected: BTreeSet<&str> = facts
        .languages
        .iter()
        .filter(|tag| tag.as_str() != "en-US")
        .map(String::as_str)
        .collect();
    let found: BTreeSet<&str> = readmes
        .iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            name.strip_prefix("README.")?.strip_suffix(".md")
        })
        .collect();
    for tag in &expected {
        if !found.contains(tag) {
            failures.push(format!(
                "missing README.{tag}.md for the {tag} locale catalog"
            ));
        }
    }
    for tag in &found {
        if !expected.contains(tag) {
            failures.push(format!("README.{tag}.md has no matching locale catalog"));
        }
    }

    let english = match read(&root.join("README.md")) {
        Ok(text) => text,
        Err(error) => {
            failures.push(error);
            return;
        }
    };
    require(
        &english,
        &format!("Version **v{}**", facts.version),
        "README.md",
        failures,
    );
    require(
        &english,
        &format!("Rust {}+", facts.msrv),
        "README.md",
        failures,
    );
    require(
        &english,
        &format!("{} built-in widgets", facts.catalog_widgets),
        "README.md",
        failures,
    );
    require(
        &english,
        &format!("({} total including", facts.total_widgets),
        "README.md",
        failures,
    );
    require(
        &english,
        &format!("{} color themes", facts.themes),
        "README.md",
        failures,
    );
    require(
        &english,
        &format!("There are {} languages", facts.languages.len()),
        "README.md",
        failures,
    );
    for member in &facts.members {
        let name = member.rsplit('/').next().unwrap_or(member);
        if !english.contains(name) {
            failures.push(format!(
                "README.md: workspace member {name} is not described"
            ));
        }
    }
    for architecture in &facts.architectures {
        require(&english, architecture, "README.md", failures);
    }

    for path in &readmes {
        let Ok(text) = read(path) else { continue };
        let source = path.display().to_string();
        require(&text, STORE_URL, &source, failures);
        require(&text, DISTRIBUTION_GUIDE, &source, failures);
        require(&text, &format!("v{}", facts.version), &source, failures);
        require(&text, &facts.msrv, &source, failures);
        let switcher = text
            .lines()
            .find(|line| line.starts_with("[English](README.md)"))
            .unwrap_or("");
        let editions = count(switcher, "](README");
        if editions != facts.languages.len() {
            failures.push(format!(
                "{source}: language switcher lists {editions} editions, expected {}",
                facts.languages.len()
            ));
        }
        for line in text.lines() {
            for stale in stale_stable_tags(line, &facts.version) {
                failures.push(format!("{source}: stale release tag {stale}"));
            }
        }
    }
}

fn readme_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let entries =
        fs::read_dir(root).map_err(|error| format!("Cannot read {}: {error}", root.display()))?;
    let mut out: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("README"))
                && is_markdown(path)
        })
        .collect();
    out.sort();
    Ok(out)
}

/// Finds `vX.Y.Z-stable` tags that do not match the workspace version.
fn stale_stable_tags(line: &str, current: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(index) = rest.find('v') {
        let candidate = &rest[index + 1..];
        let end = candidate
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-')))
            .unwrap_or(candidate.len());
        let tag = &candidate[..end];
        let numeric_base = tag.strip_suffix("-stable").is_some_and(|base| {
            let parts: Vec<&str> = base.split('.').collect();
            parts.len() == 3
                && parts
                    .iter()
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        });
        if numeric_base && tag != current {
            out.push(format!("v{tag}"));
        }
        rest = &candidate[end..];
    }
    out
}

pub(crate) fn run() -> Result<String, Vec<String>> {
    let root = repo_root();
    let facts = facts(&root)?;
    let mut failures = Vec::new();
    readme_failures(&root, &facts, &mut failures);
    let files = markdown_files(&root).map_err(|error| vec![error])?;
    let links = check_links(&files, &mut failures);
    if failures.is_empty() {
        Ok(format!(
            "Docs gate OK: {} README editions, {links} local links, widgets={}/{} themes={} languages={} MSRV={} version={} members={}",
            facts.languages.len(),
            facts.catalog_widgets,
            facts.total_widgets,
            facts.themes,
            facts.languages.len(),
            facts.msrv,
            facts.version,
            facts.members.len()
        ))
    } else {
        Err(failures)
    }
}

/// Rewrites only machine-owned, language-independent spans: the canonical
/// language switcher line (copied verbatim from the English README) and stale
/// stable version tags. Translated prose is never edited.
pub(crate) fn sync() -> Result<String, Vec<String>> {
    let root = repo_root();
    let cargo = read(&root.join("Cargo.toml")).map_err(|error| vec![error])?;
    let (version, _, _) = workspace_facts(&cargo).map_err(|error| vec![error])?;
    let english = read(&root.join("README.md")).map_err(|error| vec![error])?;
    let switcher = english
        .lines()
        .find(|line| line.starts_with("[English](README.md)"));
    let readmes = readme_files(&root).map_err(|error| vec![error])?;
    let mut changed = Vec::new();
    for path in readmes {
        let text = read(&path).map_err(|error| vec![error])?;
        let updated = sync_text(&text, switcher, &version);
        if updated != text {
            fs::write(&path, &updated)
                .map_err(|error| vec![format!("Cannot write {}: {error}", path.display())])?;
            changed.push(path.display().to_string());
        }
    }
    Ok(if changed.is_empty() {
        "Docs sync: all README editions already current".to_owned()
    } else {
        format!("Docs sync: updated {}", changed.join(", "))
    })
}

fn sync_text(text: &str, switcher: Option<&str>, version: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for chunk in text.split_inclusive('\n') {
        let (body, ending) = match chunk.strip_suffix('\n') {
            Some(rest) => match rest.strip_suffix('\r') {
                Some(body) => (body, "\r\n"),
                None => (rest, "\n"),
            },
            None => (chunk, ""),
        };
        let mut line = body.to_owned();
        if let Some(switcher) = switcher
            && line.starts_with("[English](README.md)")
        {
            switcher.clone_into(&mut line);
        }
        for stale in stale_stable_tags(&line, version) {
            line = line.replacen(&stale, &format!("v{version}"), 1);
        }
        out.push_str(&line);
        out.push_str(ending);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_follow_github_heading_rules() {
        assert_eq!(anchor("Get it running"), "get-it-running");
        assert_eq!(anchor("Where data is stored"), "where-data-is-stored");
        assert_eq!(anchor("Widget catalog"), "widget-catalog");
        assert_eq!(anchor("Microsoft Store"), "microsoft-store");
        assert_eq!(anchor("Başlık: özel!"), "başlık-özel");
    }

    #[test]
    fn translated_anchors_match_their_headings_tolerantly() {
        let sinhala = "## ඔබේ Dock එක අභිරුචිකරණය කරන්න\n";
        assert!(has_anchor(sinhala, "ඔබේ-dock-එක-අභිරුචිකරණය-කරන්න"));
        assert!(!has_anchor(sinhala, "customize-your-dock"));
        assert!(has_anchor("## 自訂你嘅 Dock\n", "自訂你嘅-dock"));
    }

    #[test]
    fn link_targets_read_markdown_and_html() {
        let text =
            "[a](docs/a.md) [b](https://x.y \"title\") <img src=\"img.png\" /> <a href=\"b.md#x\">";
        assert_eq!(
            link_targets(text),
            vec![
                "docs/a.md".to_owned(),
                "https://x.y".to_owned(),
                "img.png".to_owned(),
                "b.md#x".to_owned()
            ]
        );
    }

    #[test]
    fn only_relative_targets_are_checkable() {
        for target in ["docs/a.md", "a.md#frag", "../x.md"] {
            assert!(is_checkable(target), "{target}");
        }
        for target in [
            "",
            "#frag",
            "https://x.y",
            "mailto:a@b",
            "docs/*.md",
            "a%20b.md",
        ] {
            assert!(!is_checkable(target), "{target}");
        }
    }

    #[test]
    fn widget_count_reads_the_declared_array_length() {
        let text = "pub const SUPPORTED_WIDGET_IDS: [&str; 64] = [\"A\", \"B\"];";
        assert_eq!(supported_widget_count(text), Some(64));
        assert_eq!(supported_widget_count("nothing"), None);
    }

    #[test]
    fn architectures_follow_the_cargo_target_table() {
        let config = "[target.x86_64-pc-windows-msvc]\nlinker = \"rust-lld\"\n[target.i686-pc-windows-msvc]\nlinker = \"rust-lld\"\n";
        assert_eq!(architectures(config), ["x64", "x86"]);
        assert_eq!(architectures(""), Vec::<&str>::new());
    }

    #[test]
    fn stale_stable_tags_are_reported_per_line() {
        assert_eq!(
            stale_stable_tags("use v0.3.5-stable here", "0.3.6-stable"),
            vec!["v0.3.5-stable".to_owned()]
        );
        assert_eq!(
            stale_stable_tags("use v0.3.6-stable here", "0.3.6-stable"),
            Vec::<String>::new()
        );
        assert_eq!(
            stale_stable_tags("use v0.3.5-0123abcd here", "0.3.6-stable"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn duplicate_widget_ids_are_detected() {
        let registry = "\n    catalog_wd(\"clock\", ...);\n    catalog_wd(\"clock\", ...);\n    dock_wd(\"stacks\", ...);";
        assert_eq!(duplicate_builtin_ids(registry), vec!["clock".to_owned()]);
    }

    #[test]
    fn workspace_facts_come_from_the_manifest_sections() {
        let cargo = "[workspace]\nmembers = [\"crates/a\", \"tools/b\"]\n\n[workspace.package]\nversion = \"9.9.9-stable\"\nrust-version = \"1.99\"\n";
        assert_eq!(
            workspace_facts(cargo),
            Ok((
                "9.9.9-stable".to_owned(),
                "1.99".to_owned(),
                vec!["crates/a".to_owned(), "tools/b".to_owned()]
            ))
        );
    }

    #[test]
    fn sync_rewrites_only_machine_owned_spans() {
        let switcher = "[English](README.md) · [Deutsch](README.de-DE.md)";
        let text = format!(
            "# Başlık\n\n{switcher}\n\nSürüm v0.3.5-stable kullanın; örnek v0.3.5-0123abcd.\n"
        );
        let updated = sync_text(&text, Some(switcher), "0.3.6-stable");
        assert!(updated.contains("Sürüm v0.3.6-stable kullanın; örnek v0.3.5-0123abcd."));
        assert!(updated.contains("# Başlık"));
        assert_eq!(updated, sync_text(&updated, Some(switcher), "0.3.6-stable"));
    }

    #[test]
    fn sync_copies_the_english_switcher_and_keeps_line_endings() {
        let text = "[English](README.md) · [Eski](README.old.md)\r\nv0.3.5-stable\r\n";
        let updated = sync_text(
            text,
            Some("[English](README.md) · [Deutsch](README.de-DE.md)"),
            "0.3.6-stable",
        );
        assert_eq!(
            updated,
            "[English](README.md) · [Deutsch](README.de-DE.md)\r\nv0.3.6-stable\r\n"
        );
    }

    #[test]
    fn sync_leaves_non_stable_tags_alone() {
        let text = "v0.3.5-0123abcd\nvX.Y.Z-stable\nv0.3.6-stable\n";
        assert_eq!(sync_text(text, None, "0.3.6-stable"), text);
    }
}
