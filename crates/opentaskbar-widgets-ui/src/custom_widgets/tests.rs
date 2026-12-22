#![allow(clippy::map_unwrap_or)]
use super::*;

#[test]
fn stderr_reader_truncates_long_lines_and_drains_unterminated_output() {
    let mut input = vec![b'x'; MAX_STDERR_LINE_BYTES + 32];
    input.push(b'\n');
    input.extend(vec![b'y'; MAX_STDERR_LINE_BYTES + 32]);
    let mut reader = std::io::Cursor::new(input);
    let total_bytes = reader.get_ref().len() as u64;
    let mut messages = Vec::new();

    consume_stderr(&mut reader, "test", |message| messages.push(message)).unwrap();

    assert_eq!(reader.position(), total_bytes);
    assert_eq!(messages.len(), 2);
    assert!(
        messages
            .iter()
            .all(|message| message.ends_with("[truncated]"))
    );
    assert!(messages.iter().all(|message| {
        message.len() <= "[widget:test] ".len() + MAX_STDERR_LINE_BYTES + " [truncated]".len()
    }));
}

#[test]
fn stderr_reader_preserves_normal_errors_and_handles_invalid_utf8_and_eof() {
    let mut reader = std::io::Cursor::new(b"\xffpermission denied\r\npartial error".to_vec());
    let mut messages = Vec::new();

    consume_stderr(&mut reader, "test", |message| messages.push(message)).unwrap();

    assert_eq!(messages.len(), 2);
    assert!(messages[0].contains('\u{fffd}'));
    assert!(messages[0].ends_with("permission denied"));
    assert_eq!(messages[1], "[widget:test] partial error");

    let mut empty_messages = Vec::new();
    consume_stderr(std::io::Cursor::new([]), "test", |message| {
        empty_messages.push(message);
    })
    .unwrap();
    assert_eq!(empty_messages, Vec::<String>::new());
}

#[test]
fn stderr_reader_handles_exact_line_boundaries_and_following_normal_line() {
    let mut input = Vec::new();
    input.extend(vec![b'a'; MAX_STDERR_LINE_BYTES - 1]);
    input.push(b'\n');
    input.extend(vec![b'b'; MAX_STDERR_LINE_BYTES]);
    input.push(b'\n');
    input.extend(vec![b'c'; MAX_STDERR_LINE_BYTES + 1]);
    input.push(b'\n');
    input.extend_from_slice(b"normal after truncated\n");

    let mut reader = std::io::Cursor::new(input);
    let total_bytes = reader.get_ref().len() as u64;
    let mut messages = Vec::new();

    consume_stderr(&mut reader, "test", |message| messages.push(message)).unwrap();

    assert_eq!(reader.position(), total_bytes);
    assert_eq!(messages.len(), 4);
    assert_eq!(
        messages[0],
        format!("[widget:test] {}", "a".repeat(MAX_STDERR_LINE_BYTES - 1))
    );
    assert_eq!(
        messages[1],
        format!("[widget:test] {}", "b".repeat(MAX_STDERR_LINE_BYTES))
    );
    assert_eq!(
        messages[2],
        format!(
            "[widget:test] {} [truncated]",
            "c".repeat(MAX_STDERR_LINE_BYTES)
        )
    );
    assert_eq!(messages[3], "[widget:test] normal after truncated");
}

#[test]
fn stderr_reader_bounds_lossy_utf8_expansion() {
    let mut input = vec![0xFF; MAX_STDERR_LINE_BYTES];
    input.push(b'\n');
    input.extend_from_slice(b"recovery line\n");

    let mut messages = Vec::new();
    consume_stderr(std::io::Cursor::new(input), "test", |message| {
        messages.push(message);
    })
    .unwrap();

    assert_eq!(messages.len(), 2);
    let prefix = "[widget:test] ";
    let suffix = " [truncated]";
    assert!(messages[0].starts_with(prefix));
    assert!(messages[0].ends_with(suffix));
    let body = &messages[0][prefix.len()..messages[0].len() - suffix.len()];
    assert!(body.len() <= MAX_STDERR_LOG_TEXT_BYTES);
    assert!(body.chars().all(|ch| ch == '\u{fffd}'));
    assert_eq!(body.len(), (MAX_STDERR_LOG_TEXT_BYTES / 3) * 3);
    assert_eq!(messages[1], "[widget:test] recovery line");
}

#[test]
fn stderr_reader_retries_interrupted_and_flushes_summary_on_terminal_error() {
    enum Step {
        Interrupted,
        Bytes(&'static [u8]),
        TerminalError,
    }
    struct ScriptedReader {
        steps: VecDeque<Step>,
    }
    impl Read for ScriptedReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.steps.pop_front() {
                Some(Step::Interrupted) => Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "transient interrupt",
                )),
                Some(Step::Bytes(bytes)) => {
                    let count = bytes.len().min(buf.len());
                    buf[..count].copy_from_slice(&bytes[..count]);
                    Ok(count)
                }
                Some(Step::TerminalError) => Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "pipe broken",
                )),
                None => Ok(0),
            }
        }
    }

    let mut steps = VecDeque::new();
    steps.push_back(Step::Interrupted);
    steps.push_back(Step::Bytes(b"first line\n"));
    for _ in 0..(usize::from(STDERR_LOG_BURST) + 3) {
        steps.push_back(Step::Bytes(b"burst line\n"));
    }
    steps.push_back(Step::Interrupted);
    steps.push_back(Step::Bytes(b"trailing partial"));
    steps.push_back(Step::TerminalError);

    let mut messages = Vec::new();
    let result = consume_stderr(ScriptedReader { steps }, "test", |message| {
        messages.push(message);
    });

    let err = result.expect_err("terminal read error must be returned");
    assert_eq!(err.kind(), std::io::ErrorKind::BrokenPipe);
    assert_eq!(messages[0], "[widget:test] first line");
    assert!(
        messages
            .iter()
            .any(|message| message.contains("rate limit reached"))
    );
    // 1 initial line + (BURST + 3) burst lines + 1 trailing partial = BURST + 5 total lines;
    // BURST are emitted and 5 are suppressed.
    assert!(
        messages
            .last()
            .is_some_and(|message| message.contains("suppressed 5 stderr lines"))
    );
}

#[test]
fn ensure_child_cleans_up_and_triggers_backoff_when_stderr_spawn_fails() {
    if !initialize_isolated_sidecar_state(
        "ensure_child_cleans_up_and_triggers_backoff_when_stderr_spawn_fails",
    ) {
        return;
    }

    let tag = unique_test_tag("stderr-spawn-fail");
    let dir = TestDir::new(&tag);
    let spec = CustomWidgetSpec {
        id: format!("custom:{tag}"),
        slug: tag,
        name: "SpawnFail".to_owned(),
        names: HashMap::new(),
        category: "Productivity",
        width: 120.0,
        poll_seconds: 5,
        exec: vec![
            std::env::var_os("WINDIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
                .join(r"System32\cmd.exe")
                .to_string_lossy()
                .into_owned(),
            "/c".to_owned(),
            "ping -n 30 127.0.0.1 >nul".to_owned(),
        ],
        root: dir.path().to_path_buf(),
        manifest_hash: "test".to_owned(),
        secrets: Vec::new(),
    };
    let id = spec.id.clone();
    let handle = sidecar(&id);
    let generation = handle.generation.load(Ordering::Relaxed);

    let mut state = handle.state.lock().expect("sidecar state lock");
    let spawn_err = ensure_child_with_stderr_spawner(&id, &spec, &mut state, |_id, _stderr| {
        Err(std::io::Error::other("simulated thread spawn failure"))
    })
    .expect_err("stderr thread spawn failure must fail child startup");
    assert!(spawn_err.contains("failed to spawn stderr reader"));
    assert!(state.child.is_none());
    assert!(state.job.is_none());
    assert!(state.pipes.is_none());
    drop(state);

    assert!(apply_reply(&id, Err(spawn_err), &handle, generation).is_none());
    assert_eq!(handle.failures.load(Ordering::Relaxed), 1);
    assert!(handle.attempt_ms.load(Ordering::Relaxed) > 0);
    assert_eq!(
        error(&id),
        Some(loc::t(loc::Key::SystemDataUnavailable).to_owned())
    );
}

#[test]
fn stderr_rate_limiter_bounds_memory_and_suppresses_intense_output() {
    let now = Instant::now();
    let mut limiter = StderrLogLimiter::new(now);
    let mut messages = Vec::new();

    for _ in 0..100_000 {
        if limiter.permit(now, "test", &mut |message| messages.push(message)) {
            messages.push("stderr line".to_owned());
        }
    }
    let refilled_at = now + STDERR_LOG_REFILL_INTERVAL;
    assert!(limiter.permit(refilled_at, "test", &mut |message| messages.push(message)));
    messages.push("refilled stderr line".to_owned());
    limiter.finish("test", &mut |message| messages.push(message));

    assert!(std::mem::size_of::<StderrLogLimiter>() <= 32);
    assert_eq!(messages.len(), STDERR_LOG_BURST as usize + 3);
    assert!(messages[STDERR_LOG_BURST as usize].contains("rate limit reached"));
    assert_eq!(
        messages[STDERR_LOG_BURST as usize + 1],
        "refilled stderr line"
    );
    assert!(
        messages
            .last()
            .unwrap()
            .contains("suppressed 99992 stderr lines")
    );
}

#[test]
fn shared_watchdog_worker_fires_due_entries() {
    // One worker thread must expire a due entry without any per-request sleeper thread.
    let sidecar = Arc::new(Sidecar::new());
    let token = sidecar.seq.fetch_add(1, Ordering::Relaxed) + 1;
    let generation = sidecar.generation.load(Ordering::Acquire);
    sidecar.active_token.store(token, Ordering::Release);
    let (tx, rx) = mpsc::sync_channel::<WatchdogCommand>(4);
    std::thread::Builder::new()
        .name("otb-test-watchdog".to_owned())
        .spawn(move || watchdog_worker(rx))
        .expect("test watchdog worker");
    tx.send(WatchdogCommand::Entry(WatchdogEntry {
        deadline: Instant::now(),
        sidecar: Arc::clone(&sidecar),
        token,
        generation,
        kind: RequestKind::Poll,
    }))
    .expect("enqueue watchdog entry");
    let wait_until = Instant::now() + Duration::from_secs(10);
    while sidecar.failures.load(Ordering::Relaxed) == 0 && Instant::now() < wait_until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(sidecar.failures.load(Ordering::Relaxed), 1);
    assert_eq!(sidecar.active_token.load(Ordering::Acquire), 0);
}

static TEST_UNIQUE: AtomicU64 = AtomicU64::new(0);

/// Unique per invocation, even when several test binaries run at once.
fn unique_test_tag(tag: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{tag}-{}-{}-{nanos}",
        std::process::id(),
        TEST_UNIQUE.fetch_add(1, Ordering::Relaxed)
    )
}

/// Private `%TEMP%` directory for a test; removed on drop (also after a panic).
struct TestDir(PathBuf);

impl TestDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("otb-{tag}"));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs tests that need the global registry and sidecar map in a private test process.
fn initialize_isolated_sidecar_state(test: &str) -> bool {
    const TEST_PROCESS: &str = "OPENTASKBAR_ISOLATED_SIDECAR_TEST";
    let name = format!("{}::{test}", module_path!().split_once("::").unwrap().1);
    if std::env::var(TEST_PROCESS).as_deref() != Ok(name.as_str()) {
        let executable = std::env::current_exe().expect("test executable path");
        let output = std::process::Command::new(executable)
            .args(["--exact", &name])
            .env(TEST_PROCESS, &name)
            .output()
            .expect("run isolated sidecar test");
        assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("1 passed; 0 failed"),
            "isolated sidecar test {name} failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return false;
    }
    *REGISTRY.write().expect("test registry lock") = CustomRegistry {
        loaded: true,
        ..Default::default()
    };
    true
}

#[test]
fn failed_poll_hides_stale_data_and_recovers_on_success() {
    if !initialize_isolated_sidecar_state("failed_poll_hides_stale_data_and_recovers_on_success") {
        return;
    }
    let id = format!("custom:{}", unique_test_tag("health"));
    let handle = sidecar(&id);
    let generation = handle.generation.load(Ordering::Relaxed);
    let first = serde_json::json!({
        "chip": {"label": "Metric", "value": "42"},
        "flyout": {"title": "Metric", "blocks": [{"kind": "note", "text": "42"}], "details": [["Metric", "42"]]}
    });
    assert!(apply_reply(&id, Ok(first), &handle, generation).is_some());
    assert_eq!(chip(&id).map(|chip| chip.value), Some("42".to_owned()));
    assert!(
        apply_reply(
            &id,
            Err("internal diagnostic".to_owned()),
            &handle,
            generation
        )
        .is_none()
    );
    assert_eq!(
        handle.snapshot.read().unwrap().chip.as_ref().unwrap().value,
        "42"
    );
    assert!(chip(&id).is_none());
    assert_eq!(
        error(&id),
        Some(loc::t(loc::Key::SystemDataUnavailable).to_owned())
    );
    assert_eq!(details(&id)[0].1, loc::t(loc::Key::SystemDataUnavailable));
    let unavailable = flyout(&id).expect("unavailable flyout");
    assert!(
        matches!(&unavailable.blocks[..], [FlyoutBlock::Note(text)] if *text == loc::t(loc::Key::SystemDataUnavailable))
    );

    let recovered = serde_json::json!({"chip": {"label": "Metric", "value": "43"}});
    assert!(apply_reply(&id, Ok(recovered), &handle, generation).is_some());
    assert_eq!(chip(&id).map(|chip| chip.value), Some("43".to_owned()));
    assert!(error(&id).is_none());
    assert!(matches!(
        &flyout(&id).unwrap().blocks[..],
        [FlyoutBlock::Note(_)]
    ));
}

#[test]
fn poll_timeout_marks_unavailable_without_accepting_late_reply() {
    if !initialize_isolated_sidecar_state(
        "poll_timeout_marks_unavailable_without_accepting_late_reply",
    ) {
        return;
    }
    let id = format!("custom:{}", unique_test_tag("timeout"));
    let handle = sidecar(&id);
    let initial = serde_json::json!({"chip": {"label": "Metric", "value": "42"}});
    assert!(apply_reply(&id, Ok(initial), &handle, 0).is_some());
    handle.active_token.store(1, Ordering::Release);
    expire_request(&handle, 1, 0, RequestKind::Poll);
    assert!(chip(&id).is_none());
    assert_eq!(
        error(&id),
        Some(loc::t(loc::Key::SystemDataUnavailable).to_owned())
    );
    let late = serde_json::json!({"chip": {"label": "Metric", "value": "99"}});
    assert!(apply_reply(&id, Ok(late), &handle, 0).is_none());
    assert!(chip(&id).is_none());

    let recovered = serde_json::json!({"chip": {"label": "Metric", "value": "43"}});
    assert!(apply_reply(&id, Ok(recovered), &handle, 1).is_some());
    handle.active_token.store(2, Ordering::Release);
    expire_request(&handle, 2, 1, RequestKind::Click(1));
    assert_eq!(chip(&id).map(|chip| chip.value), Some("43".to_owned()));
    assert!(error(&id).is_none());

    handle.active_token.store(3, Ordering::Release);
    handle.invalidate();
    expire_request(&handle, 3, 2, RequestKind::Poll);
    assert!(chip(&id).is_none());
    assert!(error(&id).is_none());
}

#[test]
fn manifest_parses_and_clamps() {
    let dir = TestDir::new(&unique_test_tag("manifest-parse"));
    let text = r#"{"name":"USD/TRY","category":"Time & Weather","width":9999,"pollSeconds":1,"exec":["python","widget.py"]}"#;
    let value: Value = serde_json::from_str(text).unwrap();
    let spec = parse_manifest(&value, text, "usd-try", dir.path(), "abc").unwrap();
    assert_eq!(spec.id, "custom:usd-try");
    assert_eq!(spec.category, "Time & Weather");
    assert_eq!(spec.width, 512.0);
    assert_eq!(spec.poll_seconds, MIN_POLL_SECS);
    assert_eq!(spec.exec, ["python", "widget.py"]);
    assert_eq!(spec.manifest_hash, "abc");
}

#[test]
fn localized_names_and_manifest_hashes() {
    let dir = TestDir::new(&unique_test_tag("manifest-names"));
    let text = r#"{"name":{"en-US":"Weather","tr-TR":"Hava Durumu"},"exec":["python","w.py"]}"#;
    let value: Value = serde_json::from_str(text).unwrap();
    let spec = parse_manifest(&value, text, "weather", dir.path(), "hash").unwrap();
    assert_eq!(spec.name, "Weather");
    assert_eq!(spec.names.get("tr-TR").unwrap(), "Hava Durumu");
    assert_eq!(hex_hash(b"abc"), hex_hash(b"abc"));
    assert_ne!(hex_hash(b"abc"), hex_hash(b"abd"));

    // Without en-US/en the *first JSON entry* wins, deterministically.
    let text = r#"{"name":{"de-DE":"Wetter","fr-FR":"Meteo"},"exec":["python","w.py"]}"#;
    let value: Value = serde_json::from_str(text).unwrap();
    let spec = parse_manifest(&value, text, "weather", dir.path(), "hash").unwrap();
    assert_eq!(spec.name, "Wetter");
}

#[test]
fn manifest_hash_change_forces_sidecar_restart() {
    let mut old = HashMap::new();
    old.insert(
        "custom:demo".to_owned(),
        CustomWidgetSpec {
            id: "custom:demo".to_owned(),
            slug: "demo".to_owned(),
            name: "Demo".to_owned(),
            names: HashMap::new(),
            category: "Productivity",
            width: 120.0,
            poll_seconds: 5,
            exec: vec!["python".to_owned(), "old.py".to_owned()],
            root: PathBuf::from("C:\\old"),
            manifest_hash: "old-hash".to_owned(),
            secrets: Vec::new(),
        },
    );
    let mut next = old["custom:demo"].clone();
    assert!(!hash_changed(&old, &next));
    next.manifest_hash = "new-hash".to_owned();
    next.root = PathBuf::from("C:\\new");
    assert!(hash_changed(&old, &next));
    // The descriptor is reusable (it does not depend on the hash), but the sidecar is not.
    let descriptor = descriptor_for(&next);
    assert!(descriptor_matches(&next, &descriptor));
    assert_eq!(next.root, PathBuf::from("C:\\new"));
}

#[test]
fn descriptor_snapshots_survive_concurrent_generation_reload() {
    if !initialize_isolated_sidecar_state(
        "descriptor_snapshots_survive_concurrent_generation_reload",
    ) {
        return;
    }

    fn handle(id: String) -> WidgetDescriptorHandle {
        WidgetDescriptorHandle::owned(WidgetDescriptor {
            id: std::borrow::Cow::Owned(id),
            name: std::borrow::Cow::Borrowed("Generation"),
            name_key: std::borrow::Cow::Borrowed("Generation"),
            category: std::borrow::Cow::Borrowed("Productivity"),
            width_dips: 120.0,
            catalog: true,
            dock_descriptor: true,
            has_flyout: true,
            has_settings: false,
            live_preview: true,
            shrink_priority: ShrinkPriority::Normal,
            hardware: HardwareNeed::None,
        })
    }

    *REGISTRY.write().expect("test registry lock") = CustomRegistry {
        descriptors: Arc::new(vec![handle("custom:first".to_owned())]),
        specs: HashMap::new(),
        loaded: true,
    };
    let held_snapshot = descriptors_arc();
    let start = Arc::new(std::sync::Barrier::new(2));
    let writer_start = Arc::clone(&start);
    let writer = std::thread::spawn(move || {
        writer_start.wait();
        for index in 0..32 {
            *REGISTRY.write().expect("test registry lock") = CustomRegistry {
                descriptors: Arc::new(vec![handle(format!("custom:generation-{index}"))]),
                specs: HashMap::new(),
                loaded: true,
            };
        }
    });

    start.wait();
    for _ in 0..32 {
        let snapshot = descriptors_arc();
        assert_eq!(snapshot.len(), 1);
        assert!(snapshot[0].id.starts_with("custom:"));
    }
    writer.join().expect("generation writer");

    // The old generation remains valid for a renderer that retained its snapshot,
    // while the registry now exposes only the latest generation.
    assert_eq!(held_snapshot[0].id, "custom:first");
    assert!(descriptors_arc()[0].id.starts_with("custom:generation-"));
}

#[test]
fn manifest_rejects_missing_exec_and_bad_names() {
    let text = r#"{"name":"No exec"}"#;
    let value: Value = serde_json::from_str(text).unwrap();
    assert!(parse_manifest(&value, text, "x", Path::new("C:\\w"), "h").is_none());
    let text = r#"{"name":"","exec":["python"]}"#;
    let value: Value = serde_json::from_str(text).unwrap();
    assert!(parse_manifest(&value, text, "x", Path::new("C:\\w"), "h").is_none());
}

#[test]
fn protocol_maps_chips_and_blocks() {
    let reply: Value = serde_json::from_str(
        r#"{"protocol":1,"seq":4,
                 "chip":{"label":"USD","value":"42","ratio":0.5,"icon":"M0 0 L1 1 Z"},
                 "flyout":{"title":"Kur","details":[["Kur","42"]],
                   "blocks":[{"kind":"stat","label":"USD","value":"42"},
                   {"kind":"progress","label":"Dolu","ratio":0.5},{"kind":"note","text":"ok"},
                   {"kind":"chart","label":"C","series":[{"name":"s","samples":[1,2]}]},
                   {"kind":"iconBar","buttons":[{"id":1,"label":"A","glyph":58321}]}]}}"#,
    )
    .unwrap();
    let chip = chip_from_value(&reply).unwrap();
    assert_eq!(chip.value, "42");
    assert_eq!(chip.ratio, Some(0.5));
    let flyout = flyout_from_value(&reply).unwrap();
    assert_eq!(flyout.title, "Kur");
    assert_eq!(flyout.blocks.len(), 5);
    assert!(matches!(flyout.blocks[0], FlyoutBlock::StatRow { .. }));
    assert!(matches!(flyout.blocks[1], FlyoutBlock::ProgressBar { .. }));
    assert!(matches!(flyout.blocks[2], FlyoutBlock::Note(_)));
    assert!(matches!(flyout.blocks[3], FlyoutBlock::Chart { .. }));
    assert!(matches!(flyout.blocks[4], FlyoutBlock::IconBar { .. }));
    assert_eq!(
        details_from_value(&reply),
        [("Kur".to_owned(), "42".to_owned())]
    );
}

#[test]
fn replies_require_protocol_and_exact_sequence() {
    assert!(reply_matches(&serde_json::json!({"protocol":1,"seq":4}), 4));
    assert!(!reply_matches(&serde_json::json!({"seq":4}), 4));
    assert!(!reply_matches(&serde_json::json!({"protocol":1}), 4));
    assert!(!reply_matches(
        &serde_json::json!({"protocol":1,"seq":3}),
        4
    ));
    assert!(!reply_matches(
        &serde_json::json!({"protocol":2,"seq":4}),
        4
    ));
}

#[test]
fn oversized_reply_collections_are_capped_and_ranges_normalized() {
    let blocks: Vec<serde_json::Value> = (0..MAX_BLOCKS + 20)
        .map(|_| serde_json::json!({"kind":"note","text":"x"}))
        .collect();
    let samples: Vec<f64> = (0..MAX_SAMPLES + 50).map(|i| i as f64).collect();
    let reply = serde_json::json!({
        "flyout": {
            "title": "many",
            "blocks": blocks,
            "details": (0..MAX_DETAILS + 10).map(|i| serde_json::json!([i.to_string(), "v"])).collect::<Vec<_>>()
        },
        "chart": {"series":[{"name":"s","samples":samples}]}
    });
    let flyout = flyout_from_value(&reply).unwrap();
    assert_eq!(flyout.blocks.len(), MAX_BLOCKS);
    assert_eq!(details_from_value(&reply).len(), MAX_DETAILS);

    let bad_range = serde_json::json!({"kind":"textInput","min":100.0,"max":1.0});
    let FlyoutBlock::TextInput { min, max, .. } = block_from_value(&bad_range).unwrap() else {
        panic!("expected text input");
    };
    assert_eq!((min, max), (1.0, 100.0));
    // Huge u64 values are clamped to the field width instead of truncating silently.
    let huge = serde_json::json!({"kind":"button","id":u64::MAX,"label":"x"});
    assert!(matches!(
        block_from_value(&huge),
        Some(FlyoutBlock::ActionRow { .. })
    ));
}

#[test]
fn custom_ids_are_recognized_without_unicode_panics() {
    assert!(is_custom("custom:clock"));
    assert!(is_custom("CUSTOM:x"));
    assert!(!is_custom("clock"));
    assert!(!is_custom("custom:"));
    // The 7th byte falls inside the 2-byte 'ğ' — a byte slice used to panic here.
    assert!(!is_custom("customğx"));
    assert!(!is_custom("😀custom"));
    assert!(is_custom("custom:ğ"));
}

#[test]
fn sidecar_secret_handshake() {
    let _guard = opentaskbar_design::theme::theme_test_guard();
    let tag = unique_test_tag("secret");
    let slug = format!("secret-{tag}");
    let secret_name = format!("widget:{slug}:token");
    assert!(opentaskbar_widgets::telemetry::save_dpapi_secret(
        &secret_name,
        "secret-value"
    ));
    let dir = TestDir::new(&tag);
    let script = dir.path().join("secret.ps1");
    std::fs::write(
            &script,
            format!(
                r#"while (($line = [Console]::In.ReadLine()) -ne $null) {{
    $msg = $line | ConvertFrom-Json
    if ($msg.cmd -eq 'poll') {{
        '{{"cmd":"secret","name":"{secret_name}","seq":99,"protocol":1}}'
        $allowed = [Console]::In.ReadLine() | ConvertFrom-Json
        '{{"cmd":"secret","name":"api-key:deepseek","seq":100,"protocol":1}}'
        $denied = [Console]::In.ReadLine() | ConvertFrom-Json
        '{{"protocol":1,"seq":' + $msg.seq + ',"chip":{{"label":"S","value":"' + $allowed.value + '|' + $denied.value + '"}}}}'
    }}
}}
"#
            ),
        )
        .unwrap();
    let spec = CustomWidgetSpec {
        id: format!("custom:{slug}"),
        slug,
        name: "Secret".to_owned(),
        names: HashMap::new(),
        category: "Productivity",
        width: 120.0,
        poll_seconds: 5,
        exec: vec![
            "powershell.exe".to_owned(),
            "-NoProfile".to_owned(),
            "-NonInteractive".to_owned(),
            "-ExecutionPolicy".to_owned(),
            "Bypass".to_owned(),
            "-File".to_owned(),
            script.to_string_lossy().into_owned(),
        ],
        root: dir.path().to_path_buf(),
        manifest_hash: "test".to_owned(),
        secrets: vec![secret_name.clone()],
    };
    let id = spec.id.clone();
    let state = Sidecar::new();
    let reply = request(&id, &spec, &state, &serde_json::json!({"cmd":"poll"}), 1).unwrap();
    // The scoped name resolves; the AI-provider namespace gets an empty secretResult.
    assert_eq!(chip_from_value(&reply).unwrap().value, "secret-value|");
    let _ = opentaskbar_widgets::telemetry::clear_dpapi_secret(&secret_name);
}

#[test]
fn backoff_is_bounded() {
    assert_eq!(backoff(0), Duration::from_secs(1));
    assert_eq!(backoff(1), Duration::from_secs(2));
    assert_eq!(backoff(99), Duration::from_secs(MAX_BACKOFF_SECS));
}

#[test]
fn one_request_worker_serves_every_queued_request() {
    let handle = Arc::new(Sidecar::new());
    // Pretend the worker is busy executing a request: dispatch must only queue
    // and must never start a second worker for the same sidecar.
    handle.worker_running.store(true, Ordering::Release);
    let spec = CustomWidgetSpec {
        id: "custom:demo".to_owned(),
        slug: "demo".to_owned(),
        name: "Demo".to_owned(),
        names: HashMap::new(),
        category: "Productivity",
        width: 120.0,
        poll_seconds: 5,
        exec: vec!["python".to_owned()],
        root: PathBuf::from("C:\\demo"),
        manifest_hash: "h".to_owned(),
        secrets: Vec::new(),
    };
    for action in 0..3 {
        dispatch(
            &handle,
            spec.id.clone(),
            spec.clone(),
            RequestKind::Click(action),
        );
    }
    assert_eq!(handle.pending.lock().unwrap().len(), 3);
    assert!(handle.worker_running.load(Ordering::Acquire));
    assert!(matches!(
        handle.pending.lock().unwrap().front(),
        Some((_, _, RequestKind::Click(0)))
    ));
    handle.invalidate();
    assert_eq!(handle.pending.lock().unwrap().len(), 0);
}

#[test]
fn invalidated_sidecar_discards_late_replies() {
    let handle = Arc::new(Sidecar::new());
    handle.snapshot.write().unwrap().chip = Some(CustomChip {
        label: "old".to_owned(),
        ..Default::default()
    });
    handle.invalidate();
    assert!(handle.snapshot.read().unwrap().chip.is_none());
    let late = serde_json::json!({"protocol":1,"seq":7,"chip":{"label":"late","value":"99"}});
    assert!(apply_reply("custom:demo", Ok(late), &handle, 0).is_none());
    assert!(handle.snapshot.read().unwrap().chip.is_none());
    assert_eq!(handle.failures.load(Ordering::Relaxed), 0);
    assert!(
        apply_reply(
            "custom:demo",
            Ok(serde_json::json!({"chip":{"label":"fresh"}})),
            &handle,
            handle.generation.load(Ordering::Relaxed)
        )
        .is_some()
    );
    assert_eq!(
        handle.snapshot.read().unwrap().chip.as_ref().unwrap().label,
        "fresh"
    );
}

#[test]
fn sidecar_process_round_trip_while_draining_oversized_stderr() {
    let _guard = opentaskbar_design::theme::theme_test_guard();
    let dir = TestDir::new(&unique_test_tag("sidecar"));
    let script = dir.path().join("sidecar.ps1");
    std::fs::write(
            &script,
            r#"[Console]::Error.Write(('x' * 1048576))
while (($line = [Console]::In.ReadLine()) -ne $null) {
    $msg = $line | ConvertFrom-Json
    if ($msg.cmd -eq 'poll') {
        '{"protocol":1,"seq":' + $msg.seq + ',"chip":{"label":"TEMP","value":"42","ratio":0.5},"flyout":{"title":"TEMP","blocks":[{"kind":"stat","label":"Kur","value":"42"}]}}'
    } elseif ($msg.cmd -eq 'click') {
        '{"protocol":1,"seq":' + $msg.seq + ',"action":"none"}'
    }
}
"#,
        )
        .unwrap();

    let slug = format!("smoke-{}", unique_test_tag("widget"));
    let spec = CustomWidgetSpec {
        id: format!("custom:{slug}"),
        slug,
        name: "Smoke".to_owned(),
        names: HashMap::new(),
        category: "Productivity",
        width: 120.0,
        poll_seconds: 5,
        exec: vec![
            std::env::var_os("WINDIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
                .join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
                .to_string_lossy()
                .into_owned(),
            "-NoProfile".to_owned(),
            "-NonInteractive".to_owned(),
            "-ExecutionPolicy".to_owned(),
            "Bypass".to_owned(),
            "-File".to_owned(),
            script.to_string_lossy().into_owned(),
        ],
        root: dir.path().to_path_buf(),
        manifest_hash: "test".to_owned(),
        secrets: Vec::new(),
    };
    let id = spec.id.clone();
    let state = Sidecar::new();
    let reply = request(&id, &spec, &state, &serde_json::json!({"cmd": "poll"}), 1).unwrap();
    let chip = chip_from_value(&reply).unwrap();
    assert_eq!(chip.value, "42");
    assert_eq!(chip.ratio, Some(0.5));
    let flyout = flyout_from_value(&reply).unwrap();
    assert_eq!(flyout.title, "TEMP");
}

#[test]
fn bounded_manifest_read_accepts_under_and_exact_limit_files() {
    let dir = TestDir::new(&unique_test_tag("manifest-valid"));
    let base = r#"{"name":"Bounded","exec":["python","widget.py"]}"#;

    let under_path = dir.path().join("under.json");
    std::fs::write(&under_path, base).unwrap();
    let under_text = read_bounded_utf8_file(&under_path, MAX_MANIFEST_BYTES).unwrap();
    assert_eq!(under_text, base);
    let under_val = parse_json_lenient(&under_text).unwrap();
    assert!(parse_manifest(&under_val, &under_text, "under", dir.path(), "h").is_some());

    let exact_path = dir.path().join("exact.json");
    let mut exact = base.to_owned();
    let pad = (MAX_MANIFEST_BYTES as usize)
        .checked_sub(exact.len())
        .expect("base manifest must fit within MAX_MANIFEST_BYTES");
    exact.extend(std::iter::repeat_n(' ', pad));
    assert_eq!(exact.len() as u64, MAX_MANIFEST_BYTES);
    std::fs::write(&exact_path, &exact).unwrap();

    let exact_text = read_bounded_utf8_file(&exact_path, MAX_MANIFEST_BYTES).unwrap();
    assert_eq!(exact_text.len() as u64, MAX_MANIFEST_BYTES);
    let exact_val = parse_json_lenient(&exact_text).unwrap();
    assert!(parse_manifest(&exact_val, &exact_text, "exact", dir.path(), "h").is_some());
}

#[test]
fn bounded_manifest_read_rejects_over_limit_files_and_unbounded_streams() {
    struct CountingRepeat {
        bytes_read: u64,
    }
    impl Read for CountingRepeat {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            buf.fill(b' ');
            self.bytes_read += buf.len() as u64;
            Ok(buf.len())
        }
    }

    let dir = TestDir::new(&unique_test_tag("manifest-oversized"));
    let base = r#"{"name":"Oversized","exec":["python","widget.py"]}"#;

    let over_by_one_path = dir.path().join("over-one.json");
    let mut over_by_one = base.to_owned();
    let pad = (MAX_MANIFEST_BYTES as usize + 1)
        .checked_sub(over_by_one.len())
        .expect("base manifest must fit within MAX_MANIFEST_BYTES + 1");
    over_by_one.extend(std::iter::repeat_n(' ', pad));
    assert_eq!(over_by_one.len() as u64, MAX_MANIFEST_BYTES + 1);
    std::fs::write(&over_by_one_path, &over_by_one).unwrap();
    assert!(read_bounded_utf8_file(&over_by_one_path, MAX_MANIFEST_BYTES).is_none());

    let huge_path = dir.path().join("huge.json");
    let huge = vec![b' '; (MAX_MANIFEST_BYTES as usize) * 4];
    std::fs::write(&huge_path, &huge).unwrap();
    assert!(read_bounded_utf8_file(&huge_path, MAX_MANIFEST_BYTES).is_none());

    let mut stream = CountingRepeat { bytes_read: 0 };
    assert!(read_bounded_utf8(&mut stream, MAX_MANIFEST_BYTES).is_none());
    assert_eq!(stream.bytes_read, MAX_MANIFEST_BYTES + 1);
}

#[test]
fn bounded_manifest_read_rejects_invalid_utf8_and_missing_files() {
    let dir = TestDir::new(&unique_test_tag("manifest-invalid-utf8"));
    let bad_utf8_path = dir.path().join("invalid-utf8.json");
    std::fs::write(&bad_utf8_path, b"{\"name\":\"\xff\xfe\",\"exec\":[\"a\"]}").unwrap();
    assert!(read_bounded_utf8_file(&bad_utf8_path, MAX_MANIFEST_BYTES).is_none());

    let missing_path = dir.path().join("missing.json");
    assert!(read_bounded_utf8_file(&missing_path, MAX_MANIFEST_BYTES).is_none());
}

#[test]
fn one_registry_snapshot_sees_reloads_and_approval_changes() {
    if !initialize_isolated_sidecar_state("one_registry_snapshot_sees_reloads_and_approval_changes")
    {
        return;
    }
    let id = "custom:snapshot";
    let installed = CustomWidgetSpec {
        id: id.to_owned(),
        slug: "snapshot".to_owned(),
        name: "Snapshot".to_owned(),
        names: HashMap::new(),
        category: "Productivity",
        width: 120.0,
        poll_seconds: 5,
        exec: vec!["python".to_owned(), "widget.py".to_owned()],
        root: PathBuf::from("C:\\widgets"),
        manifest_hash: "hash-a".to_owned(),
        secrets: Vec::new(),
    };
    REGISTRY
        .write()
        .expect("registry lock")
        .specs
        .insert(id.to_owned(), installed);
    let mut settings = DockSettings::default();
    assert_eq!(spec(id).map(|s| s.manifest_hash), Some("hash-a".to_owned()));
    assert!(!is_approved(id, &settings));
    assert!(approve(&mut settings, id));
    assert!(is_approved(id, &settings));

    // A reload replaces the manifest; the next snapshot must observe it and
    // the old approval must no longer match.
    REGISTRY
        .write()
        .expect("registry lock")
        .specs
        .get_mut(id)
        .expect("installed spec")
        .manifest_hash = "hash-b".to_owned();
    assert_eq!(spec(id).map(|s| s.manifest_hash), Some("hash-b".to_owned()));
    assert!(!is_approved(id, &settings));
}

#[test]
fn manifest_secret_allowlist_fails_closed_and_validates_entries() {
    let dir = TestDir::new(&unique_test_tag("manifest-secrets"));
    let omitted = r#"{"name":"S","exec":["python","widget.py"]}"#;
    let omitted_val = parse_json_lenient(omitted).unwrap();
    let spec = parse_manifest(&omitted_val, omitted, "demo", dir.path(), "h").unwrap();
    assert_eq!(spec.secrets, Vec::<String>::new());

    let declared =
        r#"{"name":"S","exec":["python","widget.py"],"secrets":["token","widget:demo:api"]}"#;
    let declared_val = parse_json_lenient(declared).unwrap();
    let spec = parse_manifest(&declared_val, declared, "demo", dir.path(), "h").unwrap();
    assert_eq!(spec.secrets, vec!["widget:demo:token", "widget:demo:api"]);

    for bad in [
        r#"{"name":"S","exec":["python","widget.py"],"secrets":"token"}"#,
        r#"{"name":"S","exec":["python","widget.py"],"secrets":["../escape"]}"#,
        r#"{"name":"S","exec":["python","widget.py"],"secrets":["a:b"]}"#,
    ] {
        let val = parse_json_lenient(bad).unwrap();
        assert!(parse_manifest(&val, bad, "demo", dir.path(), "h").is_none());
    }
}

#[test]
fn entry_trust_suffix_hashes_equals_arguments_and_images_stay_contained() {
    let dir = TestDir::new(&unique_test_tag("trust-and-image"));
    let script = dir.path().join("helper.ps1");
    std::fs::write(&script, "Write-Output ok").unwrap();
    let (suffix, _guards) = entry_trust_suffix(
        dir.path(),
        &["pwsh".to_owned(), "--file=helper.ps1".to_owned()],
    )
    .expect("trust suffix");
    assert!(suffix.contains("helper.ps1="), "suffix was: {suffix}");

    let outside_dir = TestDir::new(&unique_test_tag("outside-image"));
    let outside_img = outside_dir.path().join("secret.png");
    std::fs::write(&outside_img, b"png").unwrap();
    let mut flyout = FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed("t"),
        subtitle: None,
        width_dips: 280.0,
        blocks: vec![
            FlyoutBlock::Image {
                glyph: 0,
                path: Some(script.to_string_lossy().into_owned()),
                pixels: None,
                size_dips: 32.0,
                centered: false,
            },
            FlyoutBlock::Image {
                glyph: 0,
                path: Some(outside_img.to_string_lossy().into_owned()),
                pixels: None,
                size_dips: 32.0,
                centered: false,
            },
        ],
    };
    sanitize_flyout_images(&mut flyout, dir.path());
    match (&flyout.blocks[0], &flyout.blocks[1]) {
        (FlyoutBlock::Image { path: kept, .. }, FlyoutBlock::Image { path: dropped, .. }) => {
            assert!(kept.is_some());
            assert!(dropped.is_none());
        }
        _ => panic!("expected image blocks"),
    }
}

#[test]
fn widget_toggle_allowlist_blocks_sensitive_settings() {
    assert!(is_safe_widget_toggle_key("FocusMode"));
    assert!(is_safe_widget_toggle_key("ClockShowSeconds"));
    for blocked in [
        "AutoUpdate",
        "CheckUpdates",
        "ReplaceWindowsTaskbar",
        "TaskbarReplacementConsented",
        "CustomWidgetConsent",
        "AiLocalCredentialConsent",
        "StartWithWindows",
        "UnknownKey",
    ] {
        assert!(
            !is_safe_widget_toggle_key(blocked),
            "{blocked} must be blocked"
        );
    }
}

#[cfg(windows)]
#[test]
fn plain_directory_rejects_windows_ntfs_junction() {
    let root = TestDir::new(&unique_test_tag("junction-root"));
    let target = TestDir::new(&unique_test_tag("junction-target"));
    let real_dir = root.path().join("real");
    std::fs::create_dir(&real_dir).expect("create real dir");
    let junction = root.path().join("link");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(target.path())
        .status()
        .expect("run mklink /J");
    assert!(status.success(), "mklink /J failed: {status}");

    let mut seen_real = false;
    let mut seen_link = false;
    for entry in std::fs::read_dir(root.path()).expect("read root") {
        let entry = entry.expect("dir entry");
        match entry.file_name().to_str() {
            Some("real") => seen_real = is_plain_directory(&entry),
            Some("link") => seen_link = is_plain_directory(&entry),
            _ => {}
        }
    }
    assert!(seen_real, "real directory must be accepted");
    assert!(!seen_link, "NTFS junction must be rejected");
    let _ = std::fs::remove_dir(&junction);
}

#[test]
fn entry_file_hash_fails_closed_past_limit_and_quotes_windows_args() {
    let dir = TestDir::new(&unique_test_tag("hash-limit"));
    let file = dir.path().join("entry.ps1");
    std::fs::write(&file, b"0123456789").expect("write entry");
    let (digest, _guard) = hash_entry_file_with_limit(&file, 10).expect("exact limit allowed");
    assert_eq!(digest.len(), 64);
    assert!(hash_entry_file_with_limit(&file, 9).is_err());

    let mut quoted = String::new();
    quote_windows_arg(r#"C:\dir name\say "hi"\"#, &mut quoted);
    assert_eq!(quoted, r#""C:\dir name\say \"hi\"\\""#);
    let mut plain = String::new();
    quote_windows_arg("widget.py", &mut plain);
    assert_eq!(plain, "widget.py");

    assert!(build_windows_command_line(Path::new("tool.exe"), &["a\0b".to_owned()]).is_err());
    let nul_manifest = r#"{"name":"Bad","exec":["tool.exe","a\u0000b"]}"#;
    let nul_val = parse_json_lenient(nul_manifest).expect("parse json");
    assert!(parse_manifest(&nul_val, nul_manifest, "bad", dir.path(), "h").is_none());
}
