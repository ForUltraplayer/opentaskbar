use super::*;

#[test]
fn theme_root_is_the_shared_uppercase_themes_folder() {
    assert_eq!(root(), opentaskbar_core::paths::theme_root());
    assert_eq!(root().file_name().unwrap(), "Themes");
    assert_eq!(
        root().parent(),
        Some(opentaskbar_core::paths::shared_app_data_dir().as_path())
    );
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("ot-theme-{tag}-{}", unique_suffix()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, contents).expect("write file");
}

fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    let mut writer = ZipWriter::new(File::create(path).expect("create zip"));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in entries {
        writer.start_file(*name, options).expect("start file");
        writer.write_all(bytes).expect("write entry");
    }
    writer.finish().expect("finish zip");
}

#[test]
fn ids_are_sanitized_and_validated() {
    assert_eq!(sanitize_id("  Cat/PP!  ").as_deref(), Some("Cat-PP"));
    assert_eq!(sanitize_id("!!!"), None);
    assert_eq!(sanitize_id(""), None);
    assert!(is_safe_id("tokyo-night"));
    assert!(is_safe_id("Tema_2"));
    assert!(!is_safe_id("../escape"));
    assert!(!is_safe_id("a/b"));
    assert!(!is_safe_id("a..b"));
    assert!(!is_safe_id(""));
    assert!(!is_safe_id(&"a".repeat(121)));
    assert_eq!(built_in_ids().len(), 12);
    assert!(is_built_in("Catppuccin"));
    assert!(!is_built_in("custom"));
}

#[test]
fn relaxed_json_keeps_string_slashes_and_drops_comments() {
    let json =
        relaxed_json("{\n // note\n \"url\":\"https://x/y\", /* block\n comment */ \"n\": 1, }");
    let value: Value = serde_json::from_str(&json).expect("valid relaxed json");
    assert_eq!(value["url"], "https://x/y");
    assert_eq!(value["n"], 1);
}

#[test]
fn discover_reads_manifest_and_widget_tokens() {
    let temp = TempDir::new("discover");
    let root = temp.path().join("themes");
    let theme = root.join("demo");
    write(
        &theme.join("theme.json"),
        r#"{ /* comment */ "NAME": "Demo Theme", "author": "A", "description": "D",
                 "preserveOriginalIcons": true, }"#,
    );
    write(
        &theme.join("widgets/pack.json"),
        r#"{"tokens":{"WidgetRadius":8}}"#,
    );

    let packs = discover(&root);
    assert_eq!(packs.len(), 1);
    assert_eq!(packs[0].id, "demo");
    assert_eq!(packs[0].manifest.name, "Demo Theme");
    assert_eq!(packs[0].manifest.author, "A");
    assert_eq!(packs[0].manifest.description, "D");
    assert_eq!(read_widget_tokens(&packs[0])["tokens"]["WidgetRadius"], 8);

    let without_widgets = ThemePack {
        id: "none".to_string(),
        directory: root.join("none"),
        manifest: ThemeManifest::default(),
        ..ThemePack::default()
    };
    assert!(
        read_widget_tokens(&without_widgets)
            .as_object()
            .is_some_and(Map::is_empty)
    );
}

#[test]
fn export_delete_import_roundtrip() {
    let temp = TempDir::new("roundtrip");
    let root = temp.path().join("themes");
    let theme = root.join("source");
    write(
        &theme.join("theme.json"),
        r#"{"name":"My Theme","author":"Me"}"#,
    );
    write(
        &theme.join("widgets/icons/pack.json"),
        r#"{"icons":{"widget:demo":"icons/start.png"}}"#,
    );
    write(&theme.join("widgets/icons/start.png"), "fake png");
    write(
        &theme.join("widgets/pack.json"),
        r#"{"tokens":{"WidgetRadius":12}}"#,
    );

    let archive = temp.path().join("out/theme.ottheme");
    export_theme(&root, "source", &archive).expect("export");

    let mut zip = ZipArchive::new(File::open(&archive).expect("open zip")).expect("read zip");
    let names: Vec<String> = (0..zip.len())
        .map(|index| {
            zip.by_index(index)
                .expect("entry")
                .name()
                .expect("entry name")
                .to_string()
        })
        .collect();
    assert!(names.iter().all(|name| name.starts_with("source/")));
    assert!(names.contains(&"source/theme.json".to_string()));
    assert!(names.contains(&"source/widgets/icons/start.png".to_string()));
    drop(zip);

    delete_theme(&root, "source").expect("delete");
    assert!(!theme.exists());

    let id = import_theme(&root, &archive).expect("import");
    assert_eq!(id, "My-Theme");
    let imported = root.join(&id);
    assert!(imported.join("theme.json").is_file());
    assert!(imported.join("widgets/icons/start.png").is_file());
    let packs = discover(&root);
    assert_eq!(packs.len(), 1);
    assert_eq!(packs[0].manifest.name, "My Theme");
    assert_eq!(read_widget_tokens(&packs[0])["tokens"]["WidgetRadius"], 12);
}

#[test]
fn import_accepts_theme_laid_out_at_archive_root() {
    let temp = TempDir::new("root-layout");
    let root = temp.path().join("themes");
    let archive = temp.path().join("root.ottheme");
    make_zip(
        &archive,
        &[
            ("theme.json", br#"{"name":"Root Layout"}"#),
            ("widgets/pack.json", b"{}"),
        ],
    );
    let id = import_theme(&root, &archive).expect("import root layout");
    assert_eq!(id, "Root-Layout");
    assert!(root.join(id).join("theme.json").is_file());
}

#[test]
fn import_rejects_unsafe_and_invalid_archives() {
    let temp = TempDir::new("reject");
    let root = temp.path().join("themes");
    let traversal = temp.path().join("traversal.ottheme");
    make_zip(
        &traversal,
        &[
            ("theme.json", br#"{"name":"Evil"}"#),
            ("../escape.txt", b"bad"),
        ],
    );
    assert!(import_theme(&root, &traversal).is_err());
    assert!(!temp.path().join("escape.txt").exists());

    let wrong_type = temp.path().join("type.ottheme");
    make_zip(
        &wrong_type,
        &[
            ("theme.json", br#"{"name":"Evil"}"#),
            ("payload.exe", b"bad"),
        ],
    );
    assert!(import_theme(&root, &wrong_type).is_err());

    let no_manifest = temp.path().join("none.ottheme");
    make_zip(&no_manifest, &[("readme.md", b"hello")]);
    assert!(import_theme(&root, &no_manifest).is_err());

    let long_fields = temp.path().join("long.ottheme");
    let author = "a".repeat(201);
    let manifest = format!(r#"{{"name":"Long","author":"{author}"}}"#);
    make_zip(&long_fields, &[("theme.json", manifest.as_bytes())]);
    assert!(import_theme(&root, &long_fields).is_err());

    assert!(delete_theme(&root, "../escape").is_err());
    assert!(delete_theme(&root, "missing").is_err());
    assert!(export_theme(&root, "../escape", &temp.path().join("x.ottheme")).is_err());
    assert!(export_theme(&root, "missing", &temp.path().join("x.ottheme")).is_err());
}

#[test]
fn validation_rejects_merged_token_overflow_but_accepts_a_working_pack() {
    let base = std::env::temp_dir().join(format!("ot-theme-limit-{}", unique_suffix()));
    let dir = base.join("pack");
    fs::create_dir_all(dir.join("widgets")).expect("create theme dir");
    fs::write(dir.join("theme.json"), r#"{"name":"Limit"}"#).expect("write manifest");

    let write_pack = |shared: usize, variant: usize| {
        let mut tokens = serde_json::Map::new();
        for i in 0..shared {
            tokens.insert(format!("Shared{i}"), Value::from("#FF000000"));
        }
        let mut dark = serde_json::Map::new();
        for i in 0..variant {
            dark.insert(format!("Dark{i}"), Value::from("#FFFFFFFF"));
        }
        let mut pack = serde_json::Map::new();
        pack.insert("tokens".into(), Value::Object(tokens));
        pack.insert("dark".into(), Value::Object(dark));
        fs::write(
            dir.join("widgets").join("pack.json"),
            Value::Object(pack).to_string(),
        )
        .expect("write pack");
    };

    // 200 shared + 200 dark = 400 merged > 256: the runtime would drop it whole.
    write_pack(200, 200);
    assert!(validate_theme(&dir).is_err());

    // 200 shared + 56 dark = 256 merged: exactly at the runtime limit, accepted.
    write_pack(200, 56);
    assert!(validate_theme(&dir).is_ok());

    let _ = fs::remove_dir_all(&base);
}
