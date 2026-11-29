//! A pack folder on disk as a `PackSource`, for tests and examples only (the
//! library itself never touches the file system).

#![allow(dead_code)]

use std::io::Read;
use std::path::PathBuf;

use deck_icons::PackSource;

pub struct DirSource(pub PathBuf);

impl PackSource for DirSource {
    fn read(&self, path: &str, max: usize) -> Result<Vec<u8>, String> {
        let f = std::fs::File::open(self.0.join(path)).map_err(|e| format!("{path}: {e}"))?;
        let mut out = Vec::new();
        f.take(max as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|e| format!("{path}: {e}"))?;
        if out.len() > max {
            return Err(format!("{path} is larger than {max} bytes"));
        }
        Ok(out)
    }
}

pub fn fixture() -> DirSource {
    DirSource(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/fixture"))
}

pub fn repo_file(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}
