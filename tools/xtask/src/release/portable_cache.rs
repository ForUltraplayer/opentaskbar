//! Content-addressed validation for the portable compression output.

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;

use super::artifact_cache::file_hash;

#[derive(PartialEq, Eq)]
pub(super) struct Inputs {
    source_hash: String,
    prefix: String,
}

impl Inputs {
    pub(super) fn read(source: &Path, packer: Option<&Path>) -> Result<Self, String> {
        let source_hash = file_hash(source)?;
        let packer_hash = match packer {
            Some(path) => file_hash(path)?,
            None => "uncompressed".to_owned(),
        };
        // Change the format version when compression options or validation change.
        Ok(Self {
            prefix: format!("portable-v1\n{source_hash}\n{packer_hash}\n"),
            source_hash,
        })
    }

    pub(super) fn source_matches(&self, staging: &Path) -> Result<bool, String> {
        let hash = file_hash(staging)?;
        Ok(self.source_hash == hash)
    }

    pub(super) fn current(&self, stamp: &Path, output: &Path) -> Result<bool, String> {
        let file = match fs::File::open(stamp) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(format!("cannot read {}: {error}", stamp.display())),
        };
        let mut bytes = Vec::new();
        // A valid stamp contains the prefix and one SHA-256 line. Read one
        // extra byte to reject oversized or corrupted stamps without loading them.
        file.take((self.prefix.len() + 66) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("cannot read {}: {error}", stamp.display()))?;
        let Some(expected_hash) = bytes.strip_prefix(self.prefix.as_bytes()) else {
            return Ok(false);
        };
        match fs::metadata(output) {
            Ok(metadata) if metadata.is_file() => (),
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(format!("cannot inspect {}: {error}", output.display())),
        }
        Ok(expected_hash == format!("{}\n", file_hash(output)?).as_bytes())
    }

    pub(super) fn save(&self, stamp: &Path, output: &Path) -> Result<(), String> {
        let parent = stamp.parent().ok_or("cache stamp has no parent")?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        let content = format!("{}{}\n", self.prefix, file_hash(output)?);
        let temporary = stamp.with_extension("tmp");
        fs::write(&temporary, content)
            .map_err(|error| format!("cannot write {}: {error}", temporary.display()))?;
        if let Err(error) = fs::rename(&temporary, stamp) {
            let cleanup = fs::remove_file(&temporary);
            return Err(format!(
                "cannot promote cache stamp {}: {error}; cleanup: {cleanup:?}",
                temporary.display()
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_changed_inputs_outputs_and_corrupt_stamps() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "opentaskbar-portable-cache-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&root).expect("create test directory");
        let source = root.join("source");
        let packer = root.join("packer");
        let output = root.join("output");
        let stamp = root.join("cache/stamp");
        fs::write(&source, b"source").expect("source");
        fs::write(&packer, b"packer").expect("packer");
        fs::write(&output, b"packed").expect("output");
        let inputs = Inputs::read(&source, Some(&packer)).expect("inputs");
        assert!(inputs.source_matches(&source).expect("source hash"));
        assert!(!inputs.current(&stamp, &output).expect("missing stamp"));
        inputs.save(&stamp, &output).expect("save");
        assert!(inputs.current(&stamp, &output).expect("current"));
        fs::write(&source, b"new source").expect("change source");
        assert!(!inputs.source_matches(&source).expect("changed source hash"));
        assert!(
            !Inputs::read(&source, Some(&packer))
                .expect("inputs")
                .current(&stamp, &output)
                .expect("stale source")
        );
        fs::write(&source, b"source").expect("restore source");
        fs::write(&packer, b"new packer").expect("change packer");
        assert!(
            !Inputs::read(&source, Some(&packer))
                .expect("inputs")
                .current(&stamp, &output)
                .expect("stale packer")
        );
        assert!(
            !Inputs::read(&source, None)
                .expect("uncompressed")
                .current(&stamp, &output)
                .expect("missing packer")
        );
        fs::write(&output, b"corrupt output").expect("change output");
        assert!(!inputs.current(&stamp, &output).expect("stale output"));
        fs::write(&stamp, b"corrupt stamp").expect("change stamp");
        assert!(!inputs.current(&stamp, &output).expect("corrupt stamp"));
        fs::remove_dir_all(&root).expect("remove test directory");
    }
}
