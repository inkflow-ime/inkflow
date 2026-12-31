use super::*;
use serde_json::json;
// The persisted directory only names immutable objects. Keep the same directory
// for publication, undo and export. Workers carry only the dispatch metadata.
fn object(home: &Path, reference: &V) -> Result<V, String> {
    let bytes = crate::resources::read(home, reference, PROJECT_LIMIT)?;
    serde_json::from_slice(&bytes).map_err(|_| "invalid_project".into())
}

pub fn source(home: &Path, row: &V) -> Result<V, String> {
    let p = object(home, &row["$object"]["source"])?;
    if p["id"] != row["id"] {
        return Err("invalid_project".into());
    }
    Ok(p)
}

pub fn view_assets(home: &Path, row: &V, slot: &str) -> Result<V, String> {
    match row["$object"]["assets"].get(slot) {
        Some(r) => object(home, r),
        None => Ok(V::Null),
    }
}

pub fn complete(home: &Path, row: &V) -> Result<V, String> {
    let mut p = source(home, row)?;
    for (slot, r) in row["$object"]["assets"]
        .as_object()
        .ok_or("invalid_assets")?
    {
        p["views"][slot]
            .as_object_mut()
            .ok_or("invalid_view")?
            .insert("assets".into(), object(home, r)?);
    }
    Ok(p)
}

pub fn summarize(mut row: V, entry: V) -> Result<V, String> {
    let mut views = row
        .as_object_mut()
        .ok_or("invalid_project")?
        .remove("views");
    let logic = digest_json(&row);
    row.as_object_mut().unwrap().remove("files");
    row["$logic"] = logic.into();
    if let Some(ref mut views) = views {
        for (slot, v) in views.as_object_mut().ok_or("invalid_view")? {
            let scripts = v
                .as_object_mut()
                .ok_or("invalid_view")?
                .remove("files")
                .ok_or("invalid_files")?;
            let shaders: std::collections::BTreeMap<_, _> = scripts
                .as_object()
                .ok_or("invalid_files")?
                .iter()
                .filter(|(name, _)| name.ends_with(".wgsl"))
                .collect();
            *v = json!({"scripts":digest_json(&scripts), "manifest":digest_json(v),
                "shaders":digest_json(&json!(shaders)), "assets":entry["assets"][slot]});
        }
        row["views"] = views.take();
    }
    row["$object"] = entry;
    Ok(row)
}

// A cache miss costs one source read, never an asset read. One replaceable
// record per ID bounds hot edits. This cache is not the source of executable code.
pub fn metadata(home: &Path, id: &str, entry: V) -> Result<V, String> {
    use std::{fs, io::Write};
    if !valid_id(id) || !entry["assets"].is_object() {
        return Err("invalid_catalog".into());
    }
    let dir = home.join("cache");
    let path = dir.join(format!("plugin-{id}.json"));
    let cached = || -> Option<V> {
        let stat = path.symlink_metadata().ok()?;
        if !stat.is_file() || stat.len() > PROJECT_LIMIT {
            return None;
        }
        let bytes = fs::read(&path).ok()?;
        let (sum, data) = bytes.split_at_checked(64)?;
        if crate::resources::digest(data).as_bytes() != sum {
            return None;
        }
        let row: V = serde_json::from_slice(data).ok()?;
        (row["id"] == id && row["$object"] == entry).then_some(row)
    };
    if let Some(row) = cached() {
        return Ok(row);
    }
    let row = object(home, &entry["source"])?;
    if row["id"] != id {
        return Err("invalid_project".into());
    }
    let row = summarize(row, entry)?;
    if let Ok(bytes) = serde_json::to_vec(&row)
        && fs::create_dir_all(&dir).is_ok()
        && let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&dir)
        && tmp
            .write_all(crate::resources::digest(&bytes).as_bytes())
            .is_ok()
        && tmp.write_all(&bytes).is_ok()
    {
        let _ = tmp.persist(path);
    }
    Ok(row)
}

pub fn index(home: &Path, revision: Option<&str>) -> Result<Option<V>, String> {
    let Some((_, entry, _)) = snapshot(home, revision)? else {
        return Ok(None);
    };
    if entry.is_null() {
        return Ok(None);
    }
    let bytes = crate::resources::read(home, &entry, PROJECT_LIMIT).map_err(str::to_owned)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| "invalid_catalog".into())
}
pub fn view_id(source: &V, name: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    source["id"].hash(&mut h);
    source["$logic"].hash(&mut h);
    source["views"][name].hash(&mut h);
    name.hash(&mut h);
    format!("plugin-{:016x}", h.finish())
}

pub fn installation(row: &V) -> String {
    digest_json(&json!([row["id"], row["$object"]["install"]]))
}
