use serde_json::Value as V;
pub fn digest_json(value: &V) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, value).expect("serialize JSON");
    format!("{:x}", hash.finalize())
}
pub fn logic_digest(source: &mut V) -> String {
    let views = source.as_object_mut().unwrap().remove("views");
    let digest = digest_json(source);
    if let Some(v) = views {
        source["views"] = v;
    }
    digest
}

pub const PROJECT_LIMIT: u64 = 4_800_000;
pub fn valid_id(id: &str) -> bool {
    (1..=48).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}
pub fn digest_id(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub fn valid_path(path: &str) -> bool {
    !path
        .split('/')
        .any(|s| s.is_empty() || s == "." || s == "..")
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-/".contains(&c))
}

pub mod schemes;
pub mod pack;
pub mod extension;
pub mod pipeline;
pub mod resources;
pub mod voice;
#[cfg(feature = "view")]
pub mod view;
use std::path::Path;
use std::path::PathBuf;

pub fn data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    return std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("InkFlow"));
    #[cfg(not(windows))]
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::home_dir().map(|p| p.join(".local/share")))
}
pub const STUDIO: &str = if cfg!(windows) {
    "studio"
} else {
    "inkflow-studio"
};

pub const CATALOG: &str = "runtime.conf";
pub fn snapshot(
    home: &Path,
    revision: Option<&str>,
) -> Result<Option<(String, V, String)>, String> {
    let value = snapshot_index(home, revision)?;
    if let Some((_, _, body)) = &value {
        runtime_fields(body)?;
    }
    Ok(value)
}
pub fn snapshot_index(
    home: &Path,
    revision: Option<&str>,
) -> Result<Option<(String, V, String)>, String> {
    let path = home.join(CATALOG);
    let metadata = match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return if revision.is_some() {
                Err("stale_target".into())
            } else {
                Ok(None)
            };
        }
        Err(_) => return Err("catalog_read".into()),
        Ok(m) => m,
    };
    if !metadata.is_file() || metadata.len() > PROJECT_LIMIT {
        return Err("invalid_catalog".into());
    }
    let snapshot = std::fs::read_to_string(path).map_err(|_| "catalog_read")?;
    parse_index(&snapshot, revision).map(Some)
}

pub fn parse_snapshot(
    snapshot: &str,
    revision: Option<&str>,
) -> Result<(String, V, String), String> {
    let result = parse_index(snapshot, revision)?;
    runtime_fields(&result.2)?;
    Ok(result)
}
fn runtime_fields(body: &str) -> Result<(), String> {
    if !["pipeline=", "extensions="]
        .iter()
        .all(|field| body.lines().any(|l| l.starts_with(field)))
    {
        return Err("missing_runtime_routes".into());
    }
    Ok(())
}
pub fn parse_index(snapshot: &str, revision: Option<&str>) -> Result<(String, V, String), String> {
    if snapshot.len() > PROJECT_LIMIT as usize {
        return Err("invalid_catalog".into());
    }
    let (header, body) = snapshot.split_once('\n').ok_or("invalid_catalog")?;
    let actual = header.strip_prefix("revision=").ok_or("invalid_catalog")?;
    if revision.is_some_and(|expected| expected != actual) {
        return Err("stale_target".into());
    }
    if actual != crate::resources::digest(body.as_bytes()) {
        return Err("invalid_catalog".into());
    }
    let mut names = std::collections::HashSet::new();
    for line in body.lines() {
        let (name, value) = line.split_once('=').ok_or("invalid_catalog")?;
        if name.is_empty()
            || name == "revision" || (name=="input_api" && value!="1")
            || !names.insert(name)
            || (name == "ui_language" && !matches!(value, "en" | "zh-CN" | "zh-TW"))
            || (name == "key.pending" && !matches!(value, "raw" | "finish" | "cancel"))
        {
            return Err("invalid_catalog".into());
        }
    }
    if !["ui_language", "key.pending", "input_api", "input", "priorities"].iter().all(|name| names.contains(name)) {
        return Err("invalid_catalog".into());
    }
    let entry: V = body
        .strip_suffix("\ncomplete=1\n")
        .and_then(|s| s.lines().next()?.strip_prefix("catalog="))
        .and_then(|s| serde_json::from_str(s).ok())
        .ok_or("invalid_catalog")?;
    if !entry.is_null()
        && (!entry["sha256"].as_str().is_some_and(digest_id) || entry["size"].as_u64().is_none())
    {
        return Err("invalid_catalog".into());
    }
    Ok((actual.to_owned(), entry, body.to_owned()))
}

// Open off the input thread. claim is the exclusive admission right for both
// programmatic and keyboard starts. The instance itself owns the state lock.
pub fn action_claim(home: &std::path::Path, id: &str, name: &str) -> Option<std::fs::File> {
    if !valid_id(id) || !valid_id(name) {
        return None;
    }
    let dir = home.join("status").join(id);
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(format!("action-{name}.lock")))
        .ok()
}

#[cfg(windows)]
pub mod admission;

#[derive(Clone, Copy)]
pub enum Event {
    Typing,
    Delete,
    Select,
    Commit,
    Enter,
    EnterCommit,
    Chinese,
    English,
    Focus,
    Committed(u32),
    Delivery(u64, &'static str),
    Composition(u64),
    Candidates(u64, u32, u32),
}
impl Event {
    pub fn data(self) -> serde_json::Value {
        use Event::*;
        use serde_json::json;
        let label = match self {
            Typing => "typing",
            Delete => "delete",
            Select => "select",
            Commit => "commit",
            Enter => "enter",
            EnterCommit => "enter_commit",
            Chinese | English => {
                return json!({"type":"mode.changed","category":if matches!(self,Chinese){"chinese"}else{"english"}});
            }
            Focus => return json!({"type":"focus.changed"}),
            Delivery(id, status) => return json!({"type":"input.delivery","request":id.to_string(),"target":"input","status":status}),
            Committed(n) => return json!({"type":"input.committed","count":n}),
            Composition(v) => return json!({"type":"composition.changed","version":v.to_string()}),
            Candidates(v, i, n) => {
                return json!({"type":"candidates.changed","page":v.to_string(),"selected":i,"count":n});
            }
        };
        json!({"type":"key.handled","category":label})
    }
}
