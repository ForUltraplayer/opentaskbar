use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[test]
fn init_disabled_prevents_log_directory_creation_and_writes() -> std::io::Result<()> {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "opentaskbar-log-disabled-{}-{seq}",
        std::process::id()
    ));
    let log_path = root.join("nested").join("log.txt");
    if root.exists() {
        std::fs::remove_dir_all(&root)?;
    }

    opentaskbar_core::log::init_disabled();
    assert!(opentaskbar_core::log::is_disabled());

    opentaskbar_core::log::init(log_path.clone());
    opentaskbar_core::log::info("must not be written");
    opentaskbar_core::log::warn("must not be written");
    opentaskbar_core::log::error("must not be written");

    assert!(!log_path.exists());
    assert!(!root.exists());
    Ok(())
}
