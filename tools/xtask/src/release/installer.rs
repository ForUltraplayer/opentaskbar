//! Unsigned multilingual MSI installer (base `en-US` plus one embedded
//! language transform per WiX localization file) using pinned WiX.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const WIX_VERSION: &str = "5.0.2";

/// Extracts the primary numeric LCID from an MSI `PID_TEMPLATE` value such as
/// `"x64;1055"` or `"Intel;3082"`.
#[cfg(any(windows, test))]
pub(crate) fn extract_template_language(template: &str) -> Result<String, String> {
    let (_, langs) = template
        .split_once(';')
        .ok_or_else(|| format!("malformed MSI PID_TEMPLATE: {template:?}"))?;
    let primary = langs
        .split(',')
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| format!("missing numeric LCID in MSI PID_TEMPLATE: {template:?}"))?;
    Ok(primary.to_owned())
}

/// Appends embedded transform LCIDs onto the base MSI `PID_TEMPLATE` value
/// (`"x64;1033"` -> `"x64;1033,1031,1055,..."`) while preserving architecture
/// prefix, base language order, and deduplicating entries.
#[cfg(any(windows, test))]
pub(crate) fn merge_template_languages(
    existing: &str,
    extra_lcids: &[String],
) -> Result<String, String> {
    let (arch_prefix, langs) = existing
        .split_once(';')
        .ok_or_else(|| format!("malformed MSI PID_TEMPLATE: {existing:?}"))?;
    let mut merged: Vec<String> = langs
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect();
    if merged.is_empty() {
        return Err(format!(
            "empty language list in MSI PID_TEMPLATE: {existing:?}"
        ));
    }
    for lcid in extra_lcids {
        let trimmed = lcid.trim();
        if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid LCID for MSI template: {lcid:?}"));
        }
        if !merged.iter().any(|entry| entry == trimmed) {
            merged.push(trimmed.to_owned());
        }
    }
    Ok(format!("{arch_prefix};{}", merged.join(",")))
}

#[cfg(windows)]
pub(crate) mod msi_db {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    const ERROR_SUCCESS: u32 = 0;
    const ERROR_MORE_DATA: u32 = 234;
    const ERROR_NO_MORE_ITEMS: u32 = 259;
    const PID_TEMPLATE: u32 = 7;
    const VT_LPSTR: u32 = 30;
    const MSIDBOPEN_READONLY: *const u16 = std::ptr::null();
    const MSIDBOPEN_TRANSACT: *const u16 = std::ptr::without_provenance(1);

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "msi")]
    unsafe extern "system" {
        fn MsiCloseHandle(handle: u32) -> u32;
        fn MsiCreateRecord(params: u32) -> u32;
        fn MsiDatabaseCommit(db: u32) -> u32;
        fn MsiDatabaseOpenViewW(db: u32, query: *const u16, view: *mut u32) -> u32;
        fn MsiGetSummaryInformationW(
            db: u32,
            db_path: *const u16,
            update_count: u32,
            summary: *mut u32,
        ) -> u32;
        fn MsiOpenDatabaseW(db_path: *const u16, persist: *const u16, db: *mut u32) -> u32;
        fn MsiRecordGetStringW(
            record: u32,
            field: u32,
            value_buf: *mut u16,
            cch_value_buf: *mut u32,
        ) -> u32;
        fn MsiRecordGetInteger(record: u32, field: u32) -> i32;
        fn MsiRecordSetStreamW(record: u32, field: u32, file_path: *const u16) -> u32;
        fn MsiRecordSetStringW(record: u32, field: u32, value: *const u16) -> u32;
        fn MsiSummaryInfoGetPropertyW(
            summary: u32,
            property: u32,
            data_type: *mut u32,
            int_value: *mut i32,
            ft_value: *mut FileTime,
            str_value: *mut u16,
            cch_str_value: *mut u32,
        ) -> u32;
        fn MsiSummaryInfoPersist(summary: u32) -> u32;
        fn MsiSummaryInfoSetPropertyW(
            summary: u32,
            property: u32,
            data_type: u32,
            int_value: i32,
            ft_value: *const FileTime,
            str_value: *const u16,
        ) -> u32;
        fn MsiViewExecute(view: u32, record: u32) -> u32;
        fn MsiViewFetch(view: u32, record: *mut u32) -> u32;
    }

    struct MsiHandle(u32);

    impl Drop for MsiHandle {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: `self.0` is an owned live MSI handle returned by `msi.dll`.
                unsafe {
                    let _ = MsiCloseHandle(self.0);
                }
            }
        }
    }

    fn wide_os(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn wide_str(value: &str) -> Vec<u16> {
        wide_os(OsStr::new(value))
    }

    fn check(code: u32, context: &str) -> Result<(), String> {
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("{context} failed (Win32 MSI error {code})"))
        }
    }

    fn open_db(path: &Path, persist: *const u16) -> Result<MsiHandle, String> {
        let wide = wide_os(path.as_os_str());
        let mut handle = 0u32;
        // SAFETY: `wide` is NUL-terminated UTF-16 and `persist` is a documented MSI open mode.
        let code = unsafe { MsiOpenDatabaseW(wide.as_ptr(), persist, &raw mut handle) };
        check(code, &format!("MsiOpenDatabaseW({})", path.display()))?;
        Ok(MsiHandle(handle))
    }

    fn read_summary_template(db: &MsiHandle) -> Result<String, String> {
        let mut summary_raw = 0u32;
        // SAFETY: `db.0` is a valid open MSI database handle.
        let code =
            unsafe { MsiGetSummaryInformationW(db.0, std::ptr::null(), 0, &raw mut summary_raw) };
        check(code, "MsiGetSummaryInformationW(read)")?;
        let summary = MsiHandle(summary_raw);
        let mut data_type = 0u32;
        let mut int_val = 0i32;
        let mut ft = FileTime::default();
        let mut buf = vec![0u16; 256];
        let mut cch = buf.len() as u32;
        // SAFETY: output pointers and buffer length match `buf` capacity.
        let mut code = unsafe {
            MsiSummaryInfoGetPropertyW(
                summary.0,
                PID_TEMPLATE,
                &raw mut data_type,
                &raw mut int_val,
                &raw mut ft,
                buf.as_mut_ptr(),
                &raw mut cch,
            )
        };
        if code == ERROR_MORE_DATA {
            buf.resize(cch as usize + 1, 0);
            cch = buf.len() as u32;
            // SAFETY: resized buffer now fits `cch` UTF-16 code units plus NUL.
            code = unsafe {
                MsiSummaryInfoGetPropertyW(
                    summary.0,
                    PID_TEMPLATE,
                    &raw mut data_type,
                    &raw mut int_val,
                    &raw mut ft,
                    buf.as_mut_ptr(),
                    &raw mut cch,
                )
            };
        }
        check(code, "MsiSummaryInfoGetPropertyW(PID_TEMPLATE)")?;
        let end = buf.iter().position(|&ch| ch == 0).unwrap_or(cch as usize);
        Ok(String::from_utf16_lossy(&buf[..end]))
    }

    pub(crate) fn read_template_language(msi_path: &Path) -> Result<String, String> {
        let db = open_db(msi_path, MSIDBOPEN_READONLY)?;
        let template = read_summary_template(&db)?;
        super::extract_template_language(&template)
    }

    pub(crate) fn read_template(msi_path: &Path) -> Result<String, String> {
        let db = open_db(msi_path, MSIDBOPEN_READONLY)?;
        read_summary_template(&db)
    }

    fn write_summary_template(db: &MsiHandle, template: &str) -> Result<(), String> {
        let mut summary_raw = 0u32;
        // SAFETY: request summary info stream with 1 property update slot.
        let code =
            unsafe { MsiGetSummaryInformationW(db.0, std::ptr::null(), 1, &raw mut summary_raw) };
        check(code, "MsiGetSummaryInformationW(write)")?;
        let summary = MsiHandle(summary_raw);
        let template_w = wide_str(template);
        // SAFETY: `PID_TEMPLATE` takes a NUL-terminated `VT_LPSTR` string.
        let code = unsafe {
            MsiSummaryInfoSetPropertyW(
                summary.0,
                PID_TEMPLATE,
                VT_LPSTR,
                0,
                std::ptr::null(),
                template_w.as_ptr(),
            )
        };
        check(code, "MsiSummaryInfoSetPropertyW(PID_TEMPLATE)")?;
        // SAFETY: persist updated summary stream before closing and committing DB.
        let code = unsafe { MsiSummaryInfoPersist(summary.0) };
        check(code, "MsiSummaryInfoPersist")
    }

    /// Replaces the summary template of a package, used to make a copy of a
    /// multi-language package single-language so WiX/ICE can open it.
    pub(crate) fn set_summary_template(msi_path: &Path, template: &str) -> Result<(), String> {
        let db = open_db(msi_path, MSIDBOPEN_TRANSACT)?;
        write_summary_template(&db, template)?;
        // SAFETY: commit the updated summary stream atomically.
        let code = unsafe { MsiDatabaseCommit(db.0) };
        check(code, "MsiDatabaseCommit(set template)")
    }

    pub(crate) fn embed_transforms_and_update_template(
        base_msi: &Path,
        transforms: &[(String, PathBuf)],
    ) -> Result<(), String> {
        let db = open_db(base_msi, MSIDBOPEN_TRANSACT)?;
        let query = wide_str("INSERT INTO `_Storages` (`Name`, `Data`) VALUES (?, ?)");
        for (lcid, mst_path) in transforms {
            let mut view_raw = 0u32;
            // SAFETY: `db.0` is an open transacted MSI database and `query` is NUL-terminated.
            let code = unsafe { MsiDatabaseOpenViewW(db.0, query.as_ptr(), &raw mut view_raw) };
            check(code, "MsiDatabaseOpenViewW(INSERT _Storages)")?;
            let view = MsiHandle(view_raw);
            // SAFETY: creating a 2-field MSI record.
            let rec = MsiHandle(unsafe { MsiCreateRecord(2) });
            if rec.0 == 0 {
                return Err("MsiCreateRecord(2) returned null handle".to_owned());
            }
            let name_w = wide_str(lcid);
            let path_w = wide_os(mst_path.as_os_str());
            // SAFETY: `rec.0` is a live 2-field record and strings are NUL-terminated UTF-16.
            let code = unsafe { MsiRecordSetStringW(rec.0, 1, name_w.as_ptr()) };
            check(code, &format!("MsiRecordSetStringW({lcid})"))?;
            // SAFETY: `mst_path` is an existing transform file streamed into `_Storages.Data`.
            let code = unsafe { MsiRecordSetStreamW(rec.0, 2, path_w.as_ptr()) };
            check(
                code,
                &format!("MsiRecordSetStreamW({})", mst_path.display()),
            )?;
            // SAFETY: `view.0` and `rec.0` are valid handles matching the 2-parameter INSERT.
            let code = unsafe { MsiViewExecute(view.0, rec.0) };
            check(code, &format!("MsiViewExecute(embed {lcid})"))?;
        }

        let existing = read_summary_template(&db)?;
        let lcids: Vec<String> = transforms.iter().map(|(lcid, _)| lcid.clone()).collect();
        let updated = super::merge_template_languages(&existing, &lcids)?;
        write_summary_template(&db, &updated)?;

        // SAFETY: commit all embedded `_Storages` and summary stream changes atomically.
        let code = unsafe { MsiDatabaseCommit(db.0) };
        check(code, "MsiDatabaseCommit")
    }

    pub(crate) fn inspect_embedded_transforms(
        msi_path: &Path,
    ) -> Result<(String, Vec<String>), String> {
        let db = open_db(msi_path, MSIDBOPEN_READONLY)?;
        let template = read_summary_template(&db)?;
        let query = wide_str("SELECT `Name` FROM `_Storages`");
        let mut view_raw = 0u32;
        // SAFETY: read-only SELECT against `_Storages` system table.
        let code = unsafe { MsiDatabaseOpenViewW(db.0, query.as_ptr(), &raw mut view_raw) };
        check(code, "MsiDatabaseOpenViewW(SELECT _Storages)")?;
        let view = MsiHandle(view_raw);
        // SAFETY: parameterless SELECT execution.
        let code = unsafe { MsiViewExecute(view.0, 0) };
        check(code, "MsiViewExecute(SELECT _Storages)")?;
        let mut storages = Vec::new();
        loop {
            let mut rec_raw = 0u32;
            // SAFETY: fetch next row from executed `_Storages` view.
            let code = unsafe { MsiViewFetch(view.0, &raw mut rec_raw) };
            if code == ERROR_NO_MORE_ITEMS {
                break;
            }
            check(code, "MsiViewFetch(_Storages)")?;
            let rec = MsiHandle(rec_raw);
            let mut buf = vec![0u16; 128];
            let mut cch = buf.len() as u32;
            // SAFETY: read column 1 (`Name`) into `buf`.
            let mut rcode =
                unsafe { MsiRecordGetStringW(rec.0, 1, buf.as_mut_ptr(), &raw mut cch) };
            if rcode == ERROR_MORE_DATA {
                buf.resize(cch as usize + 1, 0);
                cch = buf.len() as u32;
                // SAFETY: resized buffer fits the string plus NUL terminator.
                rcode = unsafe { MsiRecordGetStringW(rec.0, 1, buf.as_mut_ptr(), &raw mut cch) };
            }
            check(rcode, "MsiRecordGetStringW(_Storages.Name)")?;
            let end = buf.iter().position(|&ch| ch == 0).unwrap_or(cch as usize);
            storages.push(String::from_utf16_lossy(&buf[..end]));
        }
        Ok((template, storages))
    }

    fn record_string(rec: &MsiHandle, field: u32) -> Result<String, String> {
        let mut buf = vec![0u16; 128];
        let mut cch = buf.len() as u32;
        // SAFETY: `rec.0` is a live record and `buf` is writable for `cch` UTF-16 units.
        let mut code = unsafe { MsiRecordGetStringW(rec.0, field, buf.as_mut_ptr(), &raw mut cch) };
        if code == ERROR_MORE_DATA {
            buf.resize(cch as usize + 1, 0);
            cch = buf.len() as u32;
            // SAFETY: resized buffer fits the string plus NUL terminator.
            code = unsafe { MsiRecordGetStringW(rec.0, field, buf.as_mut_ptr(), &raw mut cch) };
        }
        check(code, &format!("MsiRecordGetStringW(field {field})"))?;
        let end = buf.iter().position(|&ch| ch == 0).unwrap_or(cch as usize);
        Ok(String::from_utf16_lossy(&buf[..end]))
    }

    fn view_rows(
        db: &MsiHandle,
        query: &str,
        context: &str,
        mut visit: impl FnMut(&MsiHandle) -> Result<(), String>,
    ) -> Result<(), String> {
        let query = wide_str(query);
        let mut view_raw = 0u32;
        // SAFETY: `db.0` is an open MSI database and `query` is NUL-terminated.
        let code = unsafe { MsiDatabaseOpenViewW(db.0, query.as_ptr(), &raw mut view_raw) };
        check(code, context)?;
        let view = MsiHandle(view_raw);
        // SAFETY: parameterless SELECT execution.
        let code = unsafe { MsiViewExecute(view.0, 0) };
        check(code, context)?;
        loop {
            let mut rec_raw = 0u32;
            // SAFETY: fetch next row from the executed view.
            let code = unsafe { MsiViewFetch(view.0, &raw mut rec_raw) };
            if code == ERROR_NO_MORE_ITEMS {
                return Ok(());
            }
            check(code, context)?;
            let rec = MsiHandle(rec_raw);
            visit(&rec)?;
        }
    }

    /// Reads a value from the MSI `Property` table, if present.
    pub(crate) fn read_property(msi_path: &Path, name: &str) -> Result<Option<String>, String> {
        let db = open_db(msi_path, MSIDBOPEN_READONLY)?;
        let mut found = None;
        view_rows(
            &db,
            "SELECT `Property`, `Value` FROM `Property`",
            "read MSI properties",
            |rec| {
                if record_string(rec, 1)? == name {
                    found = Some(record_string(rec, 2)?);
                }
                Ok(())
            },
        )?;
        Ok(found)
    }

    /// One row of the MSI `Upgrade` table used by FindRelatedProducts.
    #[derive(Debug)]
    pub(crate) struct UpgradeRow {
        pub(crate) upgrade_code: String,
        pub(crate) version_min: String,
        pub(crate) version_max: String,
        pub(crate) language: String,
        pub(crate) attributes: i32,
        pub(crate) action_property: String,
    }

    pub(crate) fn read_upgrade_rows(msi_path: &Path) -> Result<Vec<UpgradeRow>, String> {
        let db = open_db(msi_path, MSIDBOPEN_READONLY)?;
        let mut rows = Vec::new();
        view_rows(
            &db,
            "SELECT `UpgradeCode`, `VersionMin`, `VersionMax`, `Language`, `Attributes`, `ActionProperty` FROM `Upgrade`",
            "read MSI Upgrade table",
            |rec| {
                // SAFETY: `rec.0` is a live record from the Upgrade view.
                let attributes = unsafe { MsiRecordGetInteger(rec.0, 5) };
                rows.push(UpgradeRow {
                    upgrade_code: record_string(rec, 1)?,
                    version_min: record_string(rec, 2)?,
                    version_max: record_string(rec, 3)?,
                    language: record_string(rec, 4)?,
                    attributes,
                    action_property: record_string(rec, 6)?,
                });
                Ok(())
            },
        )?;
        Ok(rows)
    }

    /// Returns `(Action, Sequence)` rows from `InstallExecuteSequence`.
    pub(crate) fn read_install_execute_sequence(
        msi_path: &Path,
    ) -> Result<Vec<(String, i32)>, String> {
        let db = open_db(msi_path, MSIDBOPEN_READONLY)?;
        let mut rows = Vec::new();
        view_rows(
            &db,
            "SELECT `Action`, `Sequence` FROM `InstallExecuteSequence`",
            "read MSI InstallExecuteSequence",
            |rec| {
                // SAFETY: `rec.0` is a live sequence record.
                let sequence = unsafe { MsiRecordGetInteger(rec.0, 2) };
                rows.push((record_string(rec, 1)?, sequence));
                Ok(())
            },
        )?;
        Ok(rows)
    }

    #[cfg(test)]
    pub(super) fn create_test_database(msi_path: &Path, template: &str) -> Result<(), String> {
        const MSIDBOPEN_CREATE: *const u16 = std::ptr::without_provenance(3);
        let db = open_db(msi_path, MSIDBOPEN_CREATE)?;
        {
            let mut summary_raw = 0u32;
            // SAFETY: create summary info stream with 1 property slot on new test DB.
            let code = unsafe {
                MsiGetSummaryInformationW(db.0, std::ptr::null(), 1, &raw mut summary_raw)
            };
            check(code, "MsiGetSummaryInformationW(create)")?;
            let summary = MsiHandle(summary_raw);
            let template_w = wide_str(template);
            // SAFETY: write initial `PID_TEMPLATE` string to summary stream.
            let code = unsafe {
                MsiSummaryInfoSetPropertyW(
                    summary.0,
                    PID_TEMPLATE,
                    VT_LPSTR,
                    0,
                    std::ptr::null(),
                    template_w.as_ptr(),
                )
            };
            check(code, "MsiSummaryInfoSetPropertyW(create)")?;
            // SAFETY: persist summary stream before committing DB.
            let code = unsafe { MsiSummaryInfoPersist(summary.0) };
            check(code, "MsiSummaryInfoPersist(create)")?;
        }
        // SAFETY: commit the newly created test MSI database.
        let code = unsafe { MsiDatabaseCommit(db.0) };
        check(code, "MsiDatabaseCommit(create)")
    }
}

fn wix_output(root: &Path, tool: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(tool)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| error.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        return Err(format!("WiX failed ({}): {detail}", output.status));
    }
    Ok(stdout)
}

fn has_ui_extension(extensions_output: &str) -> bool {
    extensions_output.lines().any(|line| {
        let mut fields = line.split_whitespace();
        fields.next() == Some("WixToolset.UI.wixext") && fields.next() == Some(WIX_VERSION)
    })
}

pub(super) fn resolve_wix(root: &Path, install: bool) -> Result<PathBuf, String> {
    let directory = root.join(format!("artifacts/tools/wix-{WIX_VERSION}"));
    let local = directory.join("wix.exe");
    let global = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map(|home| home.join(".dotnet/tools/wix.exe"));
    let mut candidates = vec![local.clone(), PathBuf::from("wix.exe")];
    candidates.extend(global);
    let correct_version = |tool: &Path| {
        wix_output(root, tool, &["--version"])
            .is_ok_and(|version| version.trim().split('+').next() == Some(WIX_VERSION))
    };
    let tool = if let Some(tool) = candidates.into_iter().find(|tool| correct_version(tool)) {
        tool
    } else if install {
        let directory = directory.to_str().ok_or("invalid WiX directory")?;
        super::execute(
            root,
            Path::new("dotnet"),
            &[
                "tool",
                "install",
                "--tool-path",
                directory,
                "wix",
                "--version",
                WIX_VERSION,
            ],
        )?;
        if !correct_version(&local) {
            return Err("installed WiX version does not match".to_owned());
        }
        local
    } else {
        return Err(format!("WiX {WIX_VERSION} required; use --install-tool"));
    };
    // WiX 5 exits non-zero when the global extension cache is empty on a fresh
    // runner; treat a non-zero `extension list` as not installed so
    // `--install-tool` can add `WixToolset.UI.wixext` instead of aborting early.
    let installed = wix_output(root, &tool, &["extension", "list", "-g"])
        .is_ok_and(|extensions| has_ui_extension(&extensions));
    if !installed {
        if !install {
            return Err("WiX UI extension missing; use --install-tool".to_owned());
        }
        let extension = format!("WixToolset.UI.wixext/{WIX_VERSION}");
        super::execute(root, &tool, &["extension", "add", "-g", &extension])?;
    }
    Ok(tool)
}

fn license_rtf(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('{', "\\{")
        .replace('}', "\\}")
        .replace("\r\n", "\\par ")
        .replace('\n', "\\par ");
    format!("{{\\rtf1\\ansi\\deff0{{\\fonttbl{{\\f0 Calibri;}}}}\\f0\\fs20 {escaped}}}")
}

/// Installer cultures are the WiX localization files, independently of the
/// in-app catalogs: the app can ship a language WiX has no culture for
/// (Cantonese is installed as `zh-HK`), and one app language can have several
/// installer scripts (Serbian Cyrillic and Latin).
pub(crate) fn cultures(root: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in
        fs::read_dir(root.join("packaging/msi/localization")).map_err(|error| error.to_string())?
    {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.extension().and_then(|value| value.to_str()) == Some("wxl") {
            let name = path
                .file_stem()
                .and_then(|value| value.to_str())
                .ok_or("invalid WiX localization filename")?;
            names.push(name.to_owned());
        }
    }
    names.sort();
    if !names.iter().any(|name| name == "en-US") {
        return Err("the WiX localization set must include en-US".to_owned());
    }
    Ok(names)
}

fn build_localizations(
    cultures: &[&str],
    workers: usize,
    build: impl Fn(&str) -> Result<(PathBuf, PathBuf), String> + Sync,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let chunk_size = cultures.len().div_ceil(workers.clamp(1, 4)).max(1);
    // Join every worker before validation or staging cleanup, even on failure.
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut failure = None;
        for chunk in cultures.chunks(chunk_size) {
            let build = &build;
            match std::thread::Builder::new().spawn_scoped(scope, move || {
                chunk
                    .iter()
                    .map(|culture| build(culture))
                    .collect::<Result<Vec<_>, _>>()
            }) {
                Ok(handle) => handles.push(handle),
                Err(error) => {
                    failure = Some(format!("cannot start MSI localization worker: {error}"));
                    break;
                }
            }
        }
        let mut files = Vec::new();
        for handle in handles {
            match handle.join() {
                Ok(Ok(mut completed)) => files.append(&mut completed),
                Ok(Err(error)) => {
                    failure.get_or_insert(error);
                }
                Err(_) => {
                    failure.get_or_insert_with(|| "MSI localization worker failed".to_owned());
                }
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(files),
        }
    })
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "Usage: cargo xtask release msi [--tag TAG] [--arch x64|x86] [--install-tool] [--dry-run]"
        );
        return Ok(());
    }
    let mut tag = None;
    let mut install = false;
    let mut build_args = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--tag" => tag = Some(iter.next().ok_or("--tag requires a value")?.as_str()),
            "--install-tool" => install = true,
            "--arch" => {
                build_args.push(arg.clone());
                build_args.push(iter.next().ok_or("--arch requires a value")?.clone());
            }
            "--dry-run" => build_args.push(arg.clone()),
            _ => return Err(format!("unknown MSI option: {arg}")),
        }
    }
    let tag = tag.ok_or("--tag is required")?;
    let (version, channel) = crate::version::parse_tag(tag).ok_or("invalid release tag")?;
    let options = super::parse(&build_args)?;
    let arch = &options.arch;
    let root = crate::repo_root();
    let cultures = cultures(&root)?;
    println!(
        "Unsigned multilingual MSI: {} ({} embedded transforms)",
        super::msi_name(arch),
        cultures.len().saturating_sub(1)
    );
    if options.dry_run {
        return Ok(());
    }
    if !cfg!(windows) {
        return Err("MSI packaging requires Windows".to_owned());
    }
    crate::version::run(Some(tag)).map_err(|errors| errors.join("\n"))?;
    let commit = super::source_commit(&root)?;
    let payload = root.join(format!("artifacts/release/OpenTaskbar-{arch}.exe"));
    super::validate(&payload, if arch == "x64" { 0x8664 } else { 0x014c })?;
    let wix = resolve_wix(&root, install)?;
    let output = root.join("artifacts/msi-rust");
    fs::create_dir_all(&output).map_err(|error| error.to_string())?;
    let destination = output.join(super::msi_name(arch));
    let stamp = root.join(format!("artifacts/msi-cache/{arch}.stamp"));
    let inputs =
        super::msi_cache::Inputs::read(&root, tag, arch, &payload, &wix, WIX_VERSION, &cultures)?;
    if let Some(inputs) = &inputs
        && inputs.current(&stamp, &destination)?
    {
        if super::source_commit(&root)? != commit {
            return Err("source changed during MSI validation".to_owned());
        }
        println!("MSI is current: {}", destination.display());
        return Ok(());
    }
    let staging = output.join(format!("transform-build-{arch}-{}", std::process::id()));
    fs::create_dir(&staging).map_err(|error| error.to_string())?;
    let result: Result<(), String> = (|| {
        let license = root.join("LICENSE");
        let rtf = staging.join("License.rtf");
        let license_text = fs::read_to_string(&license).map_err(|error| error.to_string())?;
        fs::write(&rtf, license_rtf(&license_text)).map_err(|error| error.to_string())?;
        let field = u8::from(channel == "stable");
        let definitions = [
            format!("Platform={arch}"),
            format!("Version={version}.{field}"),
            format!("Payload={}", payload.display()),
            format!(
                "IconFile={}",
                root.join("crates/opentaskbar-app/resources/OpenTaskBar.ico")
                    .display()
            ),
            format!("Readme={}", root.join("README.md").display()),
            format!("License={}", license.display()),
            format!("LicenseRtf={}", rtf.display()),
        ];
        let wxs = root.join("packaging/msi/OpenTaskbar.wxs");
        let loc_dir = root.join("packaging/msi/localization");
        let extension = inputs
            .as_ref()
            .map_or(Ok("WixToolset.UI.wixext"), |inputs| {
                inputs
                    .extension
                    .to_str()
                    .ok_or("invalid WiX extension path")
            })?;
        let build = |culture: &str, destination: &Path| {
            let loc_file = loc_dir.join(format!("{culture}.wxl"));
            if !loc_file.is_file() {
                return Err(format!(
                    "missing WiX localization file: {}",
                    loc_file.display()
                ));
            }
            let mut args = vec![
                "build",
                "-nologo",
                "-arch",
                arch.as_str(),
                "-ext",
                extension,
            ];
            for definition in &definitions {
                args.extend(["-d", definition.as_str()]);
            }
            args.extend(["-culture", culture]);
            // The WiX UI extension 5.0.2 has no wizard localization for a few
            // app cultures (for example id-ID, si-LK and ta-LK). Those WXL
            // files carry the WixUI variables themselves, and en-US remains the
            // fallback for extension strings a WXL does not override.
            if culture != "en-US" {
                args.extend(["-culture", "en-US"]);
            }
            args.extend([
                "-pdbtype",
                "none",
                "-loc",
                loc_file.to_str().ok_or("invalid WiX localization path")?,
                "-out",
                destination.to_str().ok_or("invalid MSI output path")?,
                wxs.to_str().ok_or("invalid WiX source path")?,
            ]);
            super::execute(&root, &wix, &args)
        };
        let base = format!("OpenTaskbar-{arch}");
        let msi = staging.join(format!("{base}.msi"));
        build("en-US", &msi)?;
        let msi_path = msi.to_str().ok_or("invalid MSI path")?;
        let translations: Vec<_> = cultures
            .iter()
            .filter(|name| name.as_str() != "en-US")
            .map(String::as_str)
            .collect();
        let workers = std::thread::available_parallelism().map_or(1, usize::from);
        // Each culture has distinct output files and reads the completed base MSI.
        let localized_files = build_localizations(&translations, workers, |culture| {
            let localized = staging.join(format!("{culture}.msi"));
            let transform = staging.join(format!("{base}-{culture}.mst"));
            // WiX exports fixed names such as _ForceCodepage.idt into
            // its intermediate folder during a transform.
            let intermediate = staging.join(format!("transform-{culture}"));
            fs::create_dir(&intermediate).map_err(|error| error.to_string())?;
            build(culture, &localized)?;
            super::execute(
                &root,
                &wix,
                &[
                    "msi",
                    "transform",
                    msi_path,
                    localized.to_str().ok_or("invalid localized MSI path")?,
                    "-out",
                    transform.to_str().ok_or("invalid transform path")?,
                    "-intermediateFolder",
                    intermediate.to_str().ok_or("invalid intermediate path")?,
                    "-t",
                    "language",
                ],
            )?;
            Ok((localized, transform))
        })?;
        let mut embedded_transforms: Vec<(String, PathBuf)> = Vec::new();
        for (localized, transform) in localized_files {
            #[cfg(windows)]
            {
                let lcid = msi_db::read_template_language(&localized)?;
                embedded_transforms.push((lcid, transform));
            }
            #[cfg(not(windows))]
            let _ = (&mut embedded_transforms, localized, transform);
        }
        // Validate the single-language base package: WiX cannot open a package
        // whose template lists several languages (WIX0309), and the transforms
        // embedded below only add language storages. Run the complete ICE set
        // and accept only the documented same-version and per-user exceptions.
        let product_version = format!("{version}.{field}");
        let diagnostics = super::execute_captured(&root, &wix, &["msi", "validate", msi_path])?;
        crate::msi_ice::validate(&diagnostics, &product_version)
            .map_err(|failures| failures.join("; "))?;
        #[cfg(windows)]
        msi_db::embed_transforms_and_update_template(&msi, &embedded_transforms)?;
        if !msi.is_file() {
            return Err(format!("missing WiX output: {}", msi.display()));
        }
        if super::source_commit(&root)? != commit {
            return Err("source changed during MSI build".to_owned());
        }
        if super::msi_cache::Inputs::read(&root, tag, arch, &payload, &wix, WIX_VERSION, &cultures)?
            != inputs
        {
            return Err("MSI inputs changed during build".to_owned());
        }
        fs::rename(&msi, &destination).map_err(|error| error.to_string())?;
        if let Some(inputs) = &inputs {
            inputs.save(&stamp, &destination)?;
        }
        Ok(())
    })();
    let cleanup = fs::remove_dir_all(&staging);
    result?;
    cleanup.map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localization_workers_preserve_culture_order() {
        let cultures = ["de-DE", "fr-FR", "ja-JP", "zh-CN"];
        let files = build_localizations(&cultures, 2, |culture| {
            Ok((PathBuf::from(culture), PathBuf::from(culture)))
        })
        .expect("localizations");
        assert_eq!(
            files
                .iter()
                .map(|(path, _)| path.as_path())
                .collect::<Vec<_>>(),
            cultures.map(Path::new)
        );
        assert_eq!(
            build_localizations(&[], 0, |_| unreachable!()).expect("empty"),
            Vec::new()
        );
    }

    #[test]
    fn localization_failure_waits_for_other_workers() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let completed = AtomicUsize::new(0);
        let result = build_localizations(&["de-DE", "fr-FR"], 2, |culture| {
            completed.fetch_add(1, Ordering::SeqCst);
            if culture == "de-DE" {
                Err("translation failed".to_owned())
            } else {
                Ok((PathBuf::from(culture), PathBuf::from(culture)))
            }
        });
        assert_eq!(result, Err("translation failed".to_owned()));
        assert_eq!(completed.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn localization_worker_panic_is_reported() {
        let result = build_localizations(&["de-DE"], 1, |_| panic!("worker failed"));
        assert_eq!(result, Err("MSI localization worker failed".to_owned()));
    }

    #[test]
    fn escapes_rtf_control_characters() {
        assert!(license_rtf("a{b}\\c\n").contains("a\\{b\\}\\\\c\\par "));
    }

    #[test]
    fn ui_extension_parser_matches_exact_pinned_version() {
        assert!(has_ui_extension("WixToolset.UI.wixext 5.0.2\n"));
        assert!(!has_ui_extension("WixToolset.UI.wixext 5.0.1\n"));
        assert!(!has_ui_extension(""));
    }

    #[test]
    fn template_language_extraction_and_merge_preserve_arch_and_dedupe() {
        assert_eq!(extract_template_language("x64;1055").as_deref(), Ok("1055"));
        assert_eq!(
            extract_template_language("Intel;3082").as_deref(),
            Ok("3082")
        );
        assert!(extract_template_language("x64").is_err());

        let merged = merge_template_languages(
            "x64;1033",
            &[
                "1031".to_owned(),
                "1055".to_owned(),
                "1033".to_owned(),
                "3082".to_owned(),
                "1055".to_owned(),
            ],
        )
        .expect("valid template merge");
        assert_eq!(merged, "x64;1033,1031,1055,3082");
        assert!(merge_template_languages("x64;1033", &["tr-TR".to_owned()]).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn msi_db_embeds_transforms_and_updates_summary_template() {
        let stage = super::super::workspace::Stage::new(&std::env::temp_dir(), "msi-embed-test")
            .expect("temporary test directory");
        let base_msi = stage.path().join("base.msi");
        let mst_de = stage.path().join("de.mst");
        let mst_tr = stage.path().join("tr.mst");
        // `_Storages` requires valid OLE compound-file substorages (which real
        // WiX `.mst` transforms are); minimal MSI databases satisfy that format.
        msi_db::create_test_database(&mst_de, "x64;1031").expect("create de storage fixture");
        msi_db::create_test_database(&mst_tr, "x64;1055").expect("create tr storage fixture");

        msi_db::create_test_database(&base_msi, "x64;1033").expect("create test msi");
        assert_eq!(
            msi_db::read_template_language(&base_msi).as_deref(),
            Ok("1033")
        );

        msi_db::embed_transforms_and_update_template(
            &base_msi,
            &[("1031".to_owned(), mst_de), ("1055".to_owned(), mst_tr)],
        )
        .expect("embed transforms");

        let (template, storages) =
            msi_db::inspect_embedded_transforms(&base_msi).expect("inspect embedded transforms");
        assert_eq!(template, "x64;1033,1031,1055");
        assert!(storages.iter().any(|name| name == "1031"));
        assert!(storages.iter().any(|name| name == "1055"));
    }
}
