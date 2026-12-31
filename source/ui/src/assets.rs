//! The renderer and CLI share the exact same asset allowlist and transport.
use base64::{Engine, engine::general_purpose::STANDARD};
use rune::text::fonts::{blob::FontBlob, system_fonts::mmap::snapshot_file};
use serde_json::Value;
#[path = "window_spec.rs"]
pub mod windows;
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

pub const MAX_BYTES: usize = 8 * 1024 * 1024;
pub const PREFIX: &str = "assets/";
pub const FONT_BYTES: usize = 64 * 1024 * 1024;
pub const PACKAGE_LIMIT: u64 = 104 * 1024 * 1024;

pub fn is_font(name: &str) -> bool {
    matches!(
        name.rsplit_once('.'),
        Some((_, "ttf" | "otf" | "ttc" | "woff2"))
    )
}

#[derive(Default)]
struct Budget {
    images: usize,
    fonts: usize,
}
impl Budget {
    fn remaining(&self, name: &str) -> usize {
        if is_font(name) {
            FONT_BYTES - self.fonts
        } else {
            MAX_BYTES - self.images
        }
    }

    fn check(&mut self, name: &str, bytes: &[u8]) -> Result<(), &'static str> {
        if bytes.len() > self.remaining(name) {
            return Err("E_ASSET_SIZE");
        }
        if is_font(name) {
            let header = bytes.get(..4).ok_or("E_FONT_HEADER")?;
            let valid = match name.rsplit_once('.').unwrap().1 {
                "ttf" => header == [0, 1, 0, 0] || header == b"true",
                "otf" => header == b"OTTO" || header == [0, 1, 0, 0],
                "ttc" => header == b"ttcf",
                "woff2" => header == b"wOF2",
                _ => false,
            };
            if !valid {
                return Err("E_FONT_HEADER");
            }
            self.fonts += bytes.len();
        } else {
            if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err("E_PNG");
            }
            self.images += bytes.len();
        }
        Ok(())
    }
}

pub fn safe_name(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
pub fn module(s: &str) -> bool {
    s.rsplit_once('.')
        .is_some_and(|(stem, ext)| safe_name(stem) && matches!(ext, "js" | "jsx" | "ts" | "tsx"))
}
pub fn source(name: &str) -> bool {
    module(name) || name.strip_suffix(".wgsl").is_some_and(safe_name)
}
pub const TOTAL_BYTES: usize = 2 * 1024 * 1024;
pub const MANIFEST_BYTES: usize = 64 * 1024;

pub fn read(p: &Path, limit: u64) -> Result<String, String> {
    let m = p.symlink_metadata().map_err(|_| "E_MISSING")?;
    if !m.is_file() || m.len() > limit {
        return Err("E_FILE".into());
    }
    let mut text = String::new();
    fs::File::open(p)
        .map_err(|_| "E_OPEN")?
        .take(limit + 1)
        .read_to_string(&mut text)
        .map_err(|_| "E_UTF8")?;
    if text.len() as u64 > limit {
        return Err("E_SIZE".into());
    }
    Ok(text)
}
fn validate_sources(files: &Value) -> Result<Value, &'static str> {
    let map = files.as_object().ok_or("E_PACKAGE")?;
    let raw = files["manifest.json"]
        .as_str()
        .filter(|s| s.len() <= MANIFEST_BYTES)
        .ok_or("E_MANIFEST")?;
    let manifest: Value = serde_json::from_str(raw).map_err(|_| "E_JSON")?;
    if !manifest["name"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty() && s.len() <= 96)
    {
        return Err("E_NAME");
    }
    let entry = manifest["entry"]
        .as_str()
        .filter(|v| module(v))
        .ok_or("E_ENTRY")?;
    if !files[entry].as_str().is_some_and(|s| !s.trim().is_empty()) {
        return Err("E_ENTRY");
    }
    if let Some(windows) = manifest.get("windows") {
        windows::parse(windows)?;
    }
    let mut total = 0;
    for (name, value) in map {
        if name.starts_with(PREFIX) || name == "manifest.json" {
            continue;
        }
        if !source(name) {
            return Err("E_MODULE_NAME");
        }
        let text = value.as_str().ok_or("E_FILE")?;
        total += name.len() + text.len();
        if total > TOTAL_BYTES {
            return Err("E_PACKAGE_SIZE");
        }
    }
    Ok(manifest)
}

pub fn sources(files: &Value) -> Result<(Value, Assets), &'static str> {
    let manifest = validate_sources(files)?;
    let images = from_files(files, &manifest)?;
    Ok((manifest, images))
}

pub fn directory(
    dir: &Path,
    previous: Option<&Assets>,
    font_cache: Option<&Path>,
) -> Result<(Value, Value, Assets), String> {
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("E_THEME_DIR".into());
    }
    let mut files = serde_json::Map::new();
    let mut remaining = TOTAL_BYTES;
    for item in fs::read_dir(dir).map_err(|_| "E_DIR")? {
        let item = item.map_err(|_| "E_DIR")?;
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.ends_with(".d.ts") || !source(&name) {
            continue;
        }
        // Bound disk IO before constructing the snapshot.
        remaining = remaining.checked_sub(name.len()).ok_or("E_PACKAGE_SIZE")?;
        let text = read(&item.path(), remaining as u64)?;
        remaining -= text.len();
        files.insert(name, Value::String(text));
    }
    let raw = read(&dir.join("manifest.json"), MANIFEST_BYTES as u64)?;
    files.insert("manifest.json".into(), Value::String(raw));
    let files = Value::Object(files);
    let manifest = validate_sources(&files)?;
    let images = load(dir, &manifest, previous, font_cache)?;
    Ok((files, manifest, images))
}

fn names(manifest: &Value) -> Result<Vec<&str>, &'static str> {
    let Some(list) = manifest.get("assets") else {
        return Ok(Vec::new());
    };
    let list = list.as_array().ok_or("E_ASSETS")?;
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<&str> = Vec::new();
    for item in list {
        let name = item.as_str().ok_or("E_ASSET_NAME")?;
        let stem = if is_font(name) {
            name.rsplit_once('.').unwrap().0
        } else {
            name.strip_suffix(".png").ok_or("E_ASSET_NAME")?
        };
        let lower = stem.to_ascii_lowercase();
        if !(1..=48).contains(&stem.len())
            || !stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            || matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
            || (lower.len() == 4
                && (lower.starts_with("com") || lower.starts_with("lpt"))
                && lower.as_bytes()[3].is_ascii_digit())
            || !seen.insert(name.to_ascii_lowercase())
        {
            return Err("E_ASSET_NAME");
        }
        out.push(name);
    }
    Ok(out)
}

#[derive(Clone, PartialEq, Eq)]
pub struct File {
    source: Option<(PathBuf, SystemTime)>,
    pub bytes: Bytes,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Bytes {
    Owned(Arc<[u8]>),
    // Rune compares handles by identity. Rechecking an unchanged theme must
    // not fault the entire font back in to compare its contents.
    Font(FontBlob),
}

impl std::ops::Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Owned(data) => data,
            Self::Font(blob) => blob.data(),
        }
    }
}

pub type Assets = BTreeMap<String, File>;

// Watchers can re-read a bundle frequently. Only fetch changed assets here.
// Decoding is deferred to the renderer when it actually compiles a new bundle.
fn load(
    dir: &Path,
    manifest: &Value,
    previous: Option<&Assets>,
    font_cache: Option<&Path>,
) -> Result<Assets, &'static str> {
    let names = names(manifest)?;
    let folder = dir.join("assets");
    if !names.is_empty() && !folder.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("E_ASSET_DIR");
    }
    let mut images = Assets::new();
    let mut budget = Budget::default();
    for name in names {
        let remaining = budget.remaining(name);
        let path = folder.join(name);
        let meta = path.symlink_metadata().map_err(|_| "E_ASSET_FILE")?;
        if !meta.is_file() || meta.len() > remaining as u64 {
            return Err("E_ASSET_FILE");
        }
        let source = meta.modified().ok().map(|time| (path.clone(), time));
        let bytes = if let Some(old) = previous.and_then(|m| m.get(name))
            && source.is_some()
            && old.source == source
            && old.bytes.len() as u64 == meta.len()
        {
            old.bytes.clone()
        } else if is_font(name) && !name.ends_with(".woff2") {
            Bytes::Font(snapshot_file(&path, font_cache, remaining).ok_or("E_ASSET_FILE")?)
        } else {
            let mut bytes = Vec::new();
            fs::File::open(path)
                .and_then(|f| f.take(remaining as u64 + 1).read_to_end(&mut bytes))
                .map_err(|_| "E_ASSET_FILE")?;
            Bytes::Owned(bytes.into())
        };
        budget.check(name, &bytes)?;
        images.insert(name.into(), File { bytes, source });
    }
    Ok(images)
}

// Internal snapshots contain flat "assets/filename" keys, never raw binary or paths
// resolved by the UI project. Import and export group them under the top-level assets key.
fn decode(encoded: &str, remaining: usize) -> Result<Vec<u8>, &'static str> {
    if encoded.len() > remaining.div_ceil(3) * 4 {
        return Err("E_ASSET_SIZE");
    }
    STANDARD.decode(encoded).map_err(|_| "E_ASSET_ENCODING")
}

fn images(
    manifest: &Value,
    count: usize,
    mut read: impl FnMut(&str, usize) -> Result<Vec<u8>, &'static str>,
) -> Result<Assets, &'static str> {
    let names = names(manifest)?;
    if count != names.len() {
        return Err("E_ASSETS");
    }
    let mut budget = Budget::default();
    let mut result = Assets::new();
    for name in names {
        let bytes = read(name, budget.remaining(name))?;
        budget.check(name, &bytes)?;
        result.insert(
            name.into(),
            File {
                bytes: Bytes::Owned(bytes.into()),
                source: None,
            },
        );
    }
    Ok(result)
}

pub fn from_files(files: &Value, manifest: &Value) -> Result<Assets, &'static str> {
    let map = files.as_object().ok_or("E_PACKAGE")?;
    images(
        manifest,
        map.keys().filter(|k| k.starts_with(PREFIX)).count(),
        |name, left| {
            decode(
                files[format!("{PREFIX}{name}")]
                    .as_str()
                    .ok_or("E_ASSET_FILE")?,
                left,
            )
        },
    )
}

pub fn plugin_files(view: &Value) -> Result<(Value, Value), &'static str> {
    let mut files = view["files"].clone();
    if !files
        .as_object()
        .is_some_and(|m| m.keys().all(|k| source(k)))
    {
        return Err("E_MODULE_NAME");
    }
    files["manifest.json"] = Value::String(view["manifest"].to_string());
    let manifest = validate_sources(&files)?;
    Ok((files, manifest))
}

// Resource objects are already binary. Only inline transport strings require decoding.
pub fn plugin_view(
    home: &Path,
    project: &Value,
    view: &Value,
    assets: &Value,
) -> Result<(Value, Value, Assets), &'static str> {
    let (files, manifest) = plugin_files(view)?;
    let count = if assets.is_null() {
        0
    } else {
        assets.as_object().ok_or("E_ASSETS")?.len()
    };
    let images = images(&manifest, count, |name, remaining| {
        let value = assets[name].as_str().ok_or("E_ASSET_FILE")?;
        match value.strip_prefix("resource:") {
            Some(key) => inkflow_project_data::resources::read(
                home,
                &project["resources"][key],
                remaining as u64,
            ),
            None => decode(value, remaining),
        }
    })?;
    Ok((files, manifest, images))
}

pub fn attach(files: &mut Value, assets: Value) -> Result<(), &'static str> {
    let files = files.as_object_mut().ok_or("E_MODULE_NAME")?;
    if files.keys().any(|k| k.starts_with(PREFIX)) {
        return Err("E_MODULE_NAME");
    }
    if !assets.is_null() {
        let Value::Object(images) = assets else {
            return Err("E_ASSETS");
        };
        for (name, value) in images {
            files.insert(format!("{PREFIX}{name}"), value);
        }
    }
    Ok(())
}
