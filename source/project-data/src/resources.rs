//! Immutable objects shared across projects. Archive entries are never extracted as paths.
pub use crate::digest_id;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn locate(home: &Path, entry: &Value) -> Result<PathBuf, &'static str> {
    let id = entry["sha256"]
        .as_str()
        .filter(|v| digest_id(v))
        .ok_or("invalid_resource")?;
    let path = home.join("objects").join(id);
    let m = path.symlink_metadata().map_err(|_| "resource_missing")?;
    if !m.is_file() || entry["size"].as_u64() != Some(m.len()) {
        return Err("resource_size");
    }
    Ok(path)
}
pub fn verify(home: &Path, entry: &Value) -> Result<PathBuf, &'static str> {
    let path = locate(home, entry)?;
    verify_file(&path, entry)?;
    Ok(path)
}
pub fn verify_file(path: &Path, entry: &Value) -> Result<(), &'static str> {
    let mut file = fs::File::open(path).map_err(|_| "resource_missing")?;
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).map_err(|_| "resource_read")?;
    if entry["sha256"] != format!("{:x}", hash.finalize()) {
        return Err("resource_integrity");
    }
    Ok(())
}
pub fn read(home: &Path, entry: &Value, limit: u64) -> Result<Vec<u8>, &'static str> {
    let path = locate(home, entry)?;
    if entry["size"].as_u64().unwrap() > limit {
        return Err("resource_limit");
    }
    let bytes = fs::read(path).map_err(|_| "resource_read")?;
    if entry["sha256"] != digest(&bytes) {
        return Err("resource_integrity");
    }
    Ok(bytes)
}
pub fn home(work: &Path) -> PathBuf {
    work.with_file_name(crate::STUDIO)
}
