#![cfg(windows)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    PostMessageW, WM_CLOSE,
};
use windows_sys::core::BOOL;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileFingerprint {
    size: u64,
    sha256: String,
}

fn sha256_hex(data: &[u8]) -> String {
    // Standard FIPS 180-4 SHA-256 (self-contained so the test crate adds zero dependencies).
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0_u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::with_capacity(64);
    for word in h {
        if write!(out, "{word:08x}").is_err() {
            return String::new();
        }
    }
    out
}

fn snapshot_tree(root: &Path) -> TestResult<BTreeMap<String, FileFingerprint>> {
    fn walk(
        base: &Path,
        dir: &Path,
        out: &mut BTreeMap<String, FileFingerprint>,
    ) -> TestResult<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let rel = path
                .strip_prefix(base)?
                .to_string_lossy()
                .replace('\\', "/");
            let meta = entry.metadata()?;
            if meta.is_dir() {
                walk(base, &path, out)?;
            } else {
                let bytes = std::fs::read(&path)?;
                out.insert(
                    rel,
                    FileFingerprint {
                        size: meta.len(),
                        sha256: sha256_hex(&bytes),
                    },
                );
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out)?;
    Ok(out)
}

struct WindowSearch {
    pid: u32,
    matches: Vec<(isize, String)>,
}

unsafe extern "system" fn collect_pid_windows(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` points to our stack-owned `WindowSearch` for the duration of `EnumWindows`.
    let state = unsafe { &mut *(lparam as *mut WindowSearch) };
    let mut win_pid = 0_u32;
    // SAFETY: queries owning process ID of a valid enumerated HWND.
    unsafe {
        GetWindowThreadProcessId(hwnd, &raw mut win_pid);
    }
    if win_pid == state.pid {
        // SAFETY: visibility query on valid HWND.
        let visible = unsafe { IsWindowVisible(hwnd) } != 0;
        if visible {
            // SAFETY: reads title length on valid enumerated HWND.
            let len = unsafe { GetWindowTextLengthW(hwnd) };
            let title = if len > 0 {
                let mut buf = vec![0_u16; (len as usize) + 1];
                // SAFETY: `buf` has capacity `len + 1`, matching the reported length plus terminator.
                let copied = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
                String::from_utf16_lossy(&buf[..copied.max(0) as usize])
            } else {
                String::new()
            };
            state.matches.push((hwnd as isize, title));
        }
    }
    1
}

fn find_visible_windows(pid: u32) -> Vec<(isize, String)> {
    let mut search = WindowSearch {
        pid,
        matches: Vec::new(),
    };
    // SAFETY: callback only accesses `search` synchronously during enumeration.
    unsafe {
        EnumWindows(Some(collect_pid_windows), (&raw mut search) as LPARAM);
    }
    search.matches
}

fn wait_for_window(child: &mut Child, timeout: Duration) -> Result<Vec<(isize, String)>, String> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if let Some(status) = child.try_wait().map_err(|e| format!("try_wait: {e}"))? {
            return Err(format!("preview process exited early with {status}"));
        }
        let windows = find_visible_windows(child.id());
        if !windows.is_empty() {
            return Ok(windows);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!(
        "timed out after {timeout:?} waiting for visible window from PID {}",
        child.id()
    ))
}

fn terminate_child(child: &mut Child) {
    if let Err(err) = child.kill() {
        eprintln!("child.kill failed: {err}");
    }
    if let Err(err) = child.wait() {
        eprintln!("child.wait failed: {err}");
    }
}

fn close_windows_and_wait(
    mut child: Child,
    windows: &[(isize, String)],
    timeout: Duration,
) -> Result<(), String> {
    for &(hwnd, _) in windows {
        // SAFETY: sends standard WM_CLOSE to the child process's enumerated top-level window.
        unsafe {
            PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
        }
    }
    let start = Instant::now();
    while start.elapsed() < timeout {
        if let Ok(Some(status)) = child.try_wait() {
            let output = child.wait_with_output().ok();
            let stdout = output
                .as_ref()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let stderr = output
                .as_ref()
                .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
                .unwrap_or_default();
            if status.success() {
                return Ok(());
            }
            return Err(format!(
                "exited abnormally: {status}; stdout={stdout}; stderr={stderr}"
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    terminate_child(&mut child);
    Err(format!(
        "did not exit cleanly within {timeout:?} after WM_CLOSE"
    ))
}

fn create_sentinel_tree(root: &Path) -> TestResult<PathBuf> {
    let local_app_data = root.join("LocalAppData");
    let data_dir = local_app_data.join("OpenTaskbar");
    let theme_dir = data_dir.join("Themes").join("sentinel-theme");
    let custom_dir = data_dir.join("CustomWidgets").join("sentinel-widget");
    std::fs::create_dir_all(&theme_dir)?;
    std::fs::create_dir_all(&custom_dir)?;

    std::fs::write(
        data_dir.join("settings.json"),
        br#"{"WeatherCity":"SentinelE2ECity","Language":"tr-TR","Theme":"Light"}"#,
    )?;
    std::fs::write(data_dir.join("log.txt"), b"SENTINEL-LOG-LINE\n")?;
    std::fs::write(
        data_dir.join("widget-data.json"),
        br#"{"notes":["sentinel note"],"tasks":[{"text":"sentinel task","done":false}]}"#,
    )?;
    std::fs::write(
        data_dir.join("reminders.json"),
        br#"[{"id":"r1","title":"Sentinel reminder"}]"#,
    )?;
    std::fs::write(
        data_dir.join("sticky-notes.json"),
        br#"[{"id":"s1","text":"Sentinel sticky"}]"#,
    )?;
    std::fs::write(
        data_dir.join("power-mode-settings.json"),
        br#"{"mode":"balanced","sentinel":true}"#,
    )?;
    std::fs::write(
        theme_dir.join("theme.json"),
        br#"{"id":"sentinel-theme","name":"Sentinel Theme"}"#,
    )?;
    std::fs::write(
        custom_dir.join("widget.json"),
        br#"{"id":"sentinel-widget","name":"Sentinel Widget"}"#,
    )?;

    Ok(local_app_data)
}

fn cleanup_dir(path: &Path) {
    if path.exists()
        && let Err(err) = std::fs::remove_dir_all(path)
    {
        eprintln!("cleanup_dir({}) failed: {err}", path.display());
    }
}

#[test]
fn real_windows_preview_exe_leaves_isolated_sentinel_tree_untouched() -> TestResult<()> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let root = std::env::temp_dir().join(format!("otb-preview-e2e-{}-{nanos}", std::process::id()));
    cleanup_dir(&root);
    let local_app_data = create_sentinel_tree(&root)?;
    let isolated_temp = root.join("Temp");
    std::fs::create_dir_all(&isolated_temp)?;

    let before = snapshot_tree(&local_app_data)?;
    assert_eq!(before.len(), 8, "expected all 8 sentinel files");

    let exe = PathBuf::from(env!("CARGO_BIN_EXE_OpenTaskBar"));
    assert!(
        exe.is_file(),
        "OpenTaskBar.exe must exist at {}",
        exe.display()
    );

    // Launch real preview windows across surfaces, themes, and a full restart.
    let scenarios: &[(&str, &[&str])] = &[
        (
            "dark-island",
            &[
                "--preview",
                "--preview-theme=dark",
                "--preview-surface=island",
            ],
        ),
        (
            "light-widgets",
            &[
                "--preview",
                "--preview-theme=light",
                "--preview-surface=widgets",
            ],
        ),
        (
            "flyouts",
            &[
                "--preview",
                "--preview-theme=dark",
                "--preview-surface=flyouts",
            ],
        ),
        (
            "settings",
            &[
                "--preview",
                "--preview-theme=dark",
                "--preview-surface=settings",
            ],
        ),
        (
            "restart-dark",
            &[
                "--preview",
                "--preview-theme=dark",
                "--preview-surface=island",
            ],
        ),
    ];

    let mut scenario_errors = Vec::new();
    for &(label, args) in scenarios {
        let mut child = match Command::new(&exe)
            .args(args)
            .env("LOCALAPPDATA", &local_app_data)
            .env("TEMP", &isolated_temp)
            .env("TMP", &isolated_temp)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(err) => {
                scenario_errors.push(format!("{label}: failed to launch: {err}"));
                continue;
            }
        };

        let windows = match wait_for_window(&mut child, Duration::from_secs(15)) {
            Ok(windows) => windows,
            Err(err) => {
                terminate_child(&mut child);
                let output = child.wait_with_output().ok();
                let stderr = output
                    .as_ref()
                    .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
                    .unwrap_or_default();
                scenario_errors.push(format!("{label}: {err}; stderr={stderr}"));
                continue;
            }
        };
        eprintln!(
            "E2E scenario={label} pid={} windows={windows:?}",
            child.id()
        );
        // Let the rendered preview stay alive briefly to exercise post-startup ticks.
        std::thread::sleep(Duration::from_millis(800));
        if let Some(status) = child.try_wait()? {
            scenario_errors.push(format!("{label}: crashed while idle with {status}"));
            continue;
        }
        if let Err(err) = close_windows_and_wait(child, &windows, Duration::from_secs(10)) {
            scenario_errors.push(format!("{label}: {err}"));
        } else {
            eprintln!("E2E scenario={label} closed cleanly (exit 0)");
        }
    }

    let after = snapshot_tree(&local_app_data)?;
    let temp_after = snapshot_tree(&isolated_temp)?;
    eprintln!(
        "E2E isolated_temp entries={:?}",
        temp_after.keys().collect::<Vec<_>>()
    );
    for (rel, fp) in &before {
        eprintln!("SENTINEL {rel} size={} sha256={}", fp.size, fp.sha256);
    }

    cleanup_dir(&root);
    let tree_ok = before == after;
    if !tree_ok {
        eprintln!("SENTINEL DIFF BEFORE={before:?}");
        eprintln!("SENTINEL DIFF AFTER={after:?}");
    }
    if !scenario_errors.is_empty() {
        eprintln!("SCENARIO ERRORS:\n{}", scenario_errors.join("\n"));
    }
    assert!(
        tree_ok,
        "sentinel file tree, size, or SHA-256 changed during real --preview E2E run"
    );
    assert!(
        scenario_errors.is_empty(),
        "real --preview E2E failures:\n{}",
        scenario_errors.join("\n")
    );
    Ok(())
}
