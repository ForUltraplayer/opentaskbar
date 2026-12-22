//! Content fingerprints and bounded stamps for generated release artifacts.

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub(super) fn hash(mut reader: impl Read) -> Result<String, String> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    key(digest)
}

pub(super) fn file_hash(path: &Path) -> Result<String, String> {
    hash(fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?)
}

pub(super) fn add_field(hash: &mut Sha256, value: &[u8]) {
    hash.update((value.len() as u64).to_le_bytes());
    hash.update(value);
}

fn collect_files(root: &Path, directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(directory).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_dir() {
            collect_files(root, &entry.path(), files)?;
        } else if kind.is_file() {
            files.push(
                entry
                    .path()
                    .strip_prefix(root)
                    .map_err(|error| error.to_string())?
                    .to_owned(),
            );
            if files.len() > 2048 {
                return Err("artifact input directory contains too many files".to_owned());
            }
        } else {
            return Err("artifact input directory contains an unsupported file type".to_owned());
        }
    }
    Ok(())
}

pub(super) fn add_directory(hash: &mut Sha256, root: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    collect_files(root, root, &mut files)?;
    if files.is_empty() {
        return Err("artifact input directory is empty".to_owned());
    }
    files.sort();
    for relative in files {
        add_field(hash, relative.as_os_str().as_encoded_bytes());
        add_field(hash, file_hash(&root.join(relative))?.as_bytes());
    }
    Ok(())
}

pub(super) fn key(hash: Sha256) -> Result<String, String> {
    use std::fmt::Write as _;
    let mut key = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(&mut key, "{byte:02x}").map_err(|error| error.to_string())?;
    }
    Ok(key)
}

pub(super) fn current(kind: &str, key: &str, stamp: &Path, output: &Path) -> Result<bool, String> {
    let file = match fs::File::open(stamp) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("cannot read {}: {error}", stamp.display())),
    };
    if !output.is_file() {
        return Ok(false);
    }
    let mut content = Vec::new();
    let expected = format!("{kind}\n{key}\n");
    file.take((expected.len() + 66) as u64)
        .read_to_end(&mut content)
        .map_err(|error| format!("cannot read {}: {error}", stamp.display()))?;
    let Some(output_hash) = content.strip_prefix(expected.as_bytes()) else {
        return Ok(false);
    };
    Ok(output_hash == format!("{}\n", file_hash(output)?).as_bytes())
}

pub(super) fn save(kind: &str, key: &str, stamp: &Path, output: &Path) -> Result<(), String> {
    let parent = stamp.parent().ok_or("artifact cache stamp has no parent")?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let content = format!("{kind}\n{key}\n{}\n", file_hash(output)?);
    let temporary = stamp.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temporary, content).map_err(|error| error.to_string())?;
    if let Err(error) = fs::rename(&temporary, stamp) {
        let cleanup = fs::remove_file(&temporary);
        return Err(format!(
            "cannot promote {}: {error}; cleanup: {cleanup:?}",
            stamp.display()
        ));
    }
    Ok(())
}
