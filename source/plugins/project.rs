// The catalog is immutable during an event. User options and application
// bindings never become part of the exported source.
pub use crate::catalog::{enabled, selected};
pub use inkflow_project_data::{view::*, *};
use serde_json::{Value as V, json};
use std::path::Path;
pub const EVENTS: &[&str] = &[
    "key.handled",
    "mode.changed",
    "input.committed",
    "input.delivery",
    "focus.changed",
    "composition.changed",
    "candidates.changed",
];
pub fn directory(home: &Path, index: V) -> Result<V, String> {
    load(home, index, None,true)
}

// Private editor processes need only their own immutable dependency graph.
// Keep this subset out of revision calculation and publication.
pub fn target(home: &Path, revision: Option<&str>, id: &str) -> Option<V> {
    load(home, index(home, revision).ok()??, Some(id),true).ok()
}
pub fn verified_directory(home:&Path,index:V)->Result<V,String>{load(home,index,None,false)}
fn load(home: &Path, mut index: V, target: Option<&str>,cache:bool) -> Result<V, String> {
    for k in ["items", "enabled", "options", "keys", "bindings"] {
        if !index[k].is_object() {
            return Err(format!("invalid_catalog {k}"));
        }
    }
    for group in ["options", "keys", "bindings"] {
        if !index[group].as_object().unwrap().values().all(V::is_object) {
            return Err(format!("invalid_catalog {group}"));
        }
    }
    let mut remaining = index["items"].take();
    let items = remaining.as_object_mut().unwrap();
    let mut queue = match target {
        Some(id) => vec![id.to_owned()],
        None => items.keys().cloned().collect(),
    };
    index["items"] = json!({});
    while let Some(id) = queue.pop() {
        let Some(raw) = items.remove(&id) else {
            continue;
        };
        if !valid_id(&id) {
            return Err("invalid_plugin_id".into());
        }
        let loaded = if cache {metadata(home, &id, raw.clone())}else{
            let bytes=resources::read(home,&raw["source"],PROJECT_LIMIT)?;
            let source:V=serde_json::from_slice(&bytes).map_err(|_|"invalid_project")?;
            if source["id"]!=id{return Err("invalid_project".into())}
            summarize(source,raw.clone())
        }.and_then(|row| {
            // Cache entries are hints. Never advertise a lost or corrupted object.
            resources::verify(home, &raw["source"])?;
            for asset in raw["assets"].as_object().ok_or("invalid_assets")?.values() {
                resources::verify(home, asset)?;
            }
            for (_, resource) in row["resources"].as_object().into_iter().flatten() {
                resources::locate(home, resource)?;
            }
            if target.is_some() {
                queue.extend(
                    row["imports"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter_map(|(_, link)| link["plugin"].as_str().map(str::to_owned)),
                );
            }
            Ok(row)
        });
        index["items"][&id] =
            loaded.unwrap_or_else(|reason| json!({"id":id,"$object":raw,"$error":reason}));
    }
    Ok(index)
}

pub fn references(book: &V) -> V {
    let mut index = json!({});
    for (name, value) in book.as_object().unwrap() {
        if name != "items" {
            index[name] = value.clone();
        }
    }
    index["items"] = book["items"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, p)| (id.clone(), p["$object"].clone()))
        .collect();
    index
}

pub fn load_revision(home: &Path, revision: Option<&str>) -> Result<V, String> {
    directory(home, index(home, revision)?.ok_or("catalog_missing")?)
}

pub fn revision(book: &V) -> String {
    digest_json(&references(book))
}
pub fn command(p: &V, name: &str) -> bool {
    p["channels"]["commands"]
        .as_array()
        .is_some_and(|a| a.iter().any(|n| n == name))
}
pub fn settings(book: &V, id: &str) -> V {
    let source = &book["items"][id];
    let mut values = source.get("settings").cloned().unwrap_or(json!({}));
    for (k, spec) in source["options"].as_object().into_iter().flatten() {
        values[k] = book["options"][id]
            .get(k)
            .or_else(|| source["settings"].get(k))
            .unwrap_or(&spec["default"])
            .clone();
    }
    values
}
// A resident handler can be driven exclusively by other plugins.
pub fn observes(p: &V) -> bool {
    p["events"].as_array().is_some_and(|a| !a.is_empty())
        || ["listen", "commands"]
            .iter()
            .any(|&k| p["channels"][k].as_array().is_some_and(|a| !a.is_empty()))
}

pub fn has_subscribers(book: &V) -> bool {
    book["items"].as_object().is_some_and(|items| {
        items.iter().any(|(id, p)| {
            (observes(p)
                || p["channels"].is_object()
                || p["actions"].as_object().is_some_and(|actions| {
                    actions.iter().any(|(name, a)| {
                        book["keys"][id]
                            .get(name)
                            .unwrap_or(&a["key"])
                            .as_str()
                            .is_some_and(|k| !k.is_empty())
                    })
                }))
                && (book["enabled"][id] == true
                    || book["bindings"]
                        .as_object()
                        .is_some_and(|apps| apps.values().any(|a| a[id] == true)))
        })
    })
}
