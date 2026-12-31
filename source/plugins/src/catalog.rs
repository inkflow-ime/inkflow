//! Pure publication rules shared by the Store and worker processes.
use inkflow_project_data::valid_id;
use serde_json::Value as V;
use std::collections::HashSet;
pub fn enabled(book: &V, id: &str, app: &str) -> bool {
    if !selected(book, id, app) {
        return false;
    }
    let mut pending = vec![&book["items"][id]];
    let mut visited = std::collections::HashSet::new();
    while let Some(item) = pending.pop() {
        if !item.is_object() || item.get("$error").is_some() {
            return false;
        }
        for link in item["imports"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, v)| v)
        {
            if link["optional"] == true {
                continue;
            }
            let Some(target) = link["plugin"].as_str() else {
                return false;
            };
            let dep = &book["items"][target];
            if !selected(book, target, app)
                || dep["$logic"] != link["version"]
                || !link["export"]
                    .as_str()
                    .is_some_and(|e| dep["exports"][e].is_string())
            {
                return false;
            }
            if visited.insert(target) {
                pending.push(dep);
            }
        }
    }
    true
}
pub fn selected(book: &V, id: &str, app: &str) -> bool {
    book["bindings"][app][id]
        .as_bool()
        .unwrap_or(book["enabled"][id] == true)
}
pub fn version(value: &V) -> String {
    inkflow_project_data::digest_json(value)
}

pub fn provider<'a>(book: &'a V, link: &V, app: &str) -> Result<(&'a V, String), &'static str> {
    let id = link["plugin"].as_str().ok_or("invalid_import")?;
    let item = book["items"].get(id).ok_or("dependency_missing")?;
    if !enabled(book, id, app) {
        return Err("dependency_disabled");
    }
    if link["version"] != item["$logic"] {
        return Err("dependency_version");
    }
    let export = link["export"].as_str().ok_or("invalid_import")?;
    let job = item["exports"][export].as_str().ok_or("export_missing")?;
    Ok((item, job.into()))
}
fn activation<'a>(book: &'a V, id: &str, app: &str) -> &'a V {
    let epochs = &book["activation"][id];
    epochs.get(app).unwrap_or(&epochs[""])
}

// Advance only affected effective scopes. This metadata is deliberately
// outside undo deltas: reverting a publication must never resurrect a ticket.
pub fn advance(before: &V, after: &V, index: &mut V) {
    let serial = before["serial"]
        .as_u64()
        .unwrap_or_default()
        .wrapping_add(1);
    let mut touched = false;
    for id in before["items"].as_object().unwrap().keys() {
        if after["items"].get(id).is_none() {
            if let Some(ids) = index["activation"].as_object_mut() {
                ids.remove(id);
            }
            touched = true;
        }
    }
    for (id, item) in after["items"].as_object().unwrap() {
        let reset = before["items"][id]["$logic"] != item["$logic"]
            || before["options"][id] != after["options"][id];
        let scopes = |b: &V| -> Vec<String> {
            b["bindings"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, v)| v.get(id).is_some())
                .map(|(app, _)| app.clone())
                .collect()
        };
        let mut apps: HashSet<_> = scopes(before).into_iter().chain(scopes(after)).collect();
        apps.extend(
            before["activation"][id]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, _)| k.clone()),
        );
        let next = |app: &str| {
            if reset || selected(before, id, app) != selected(after, id, app) {
                V::from(serial)
            } else {
                activation(before, id, app).clone()
            }
        };
        let global = next("");
        let mut epochs = serde_json::json!({"":global});
        for app in apps {
            let value = next(&app);
            if value != global {
                epochs[app] = value;
            }
        }
        if global == serial || epochs.as_object().unwrap().values().any(|v| *v == serial) {
            touched = true;
            index["activation"][id] = epochs;
        }
    }
    if touched {
        index["serial"] = serial.into();
    }
}
pub fn required<'a>(book: &'a V, id: &'a str) -> impl Iterator<Item = &'a str> {
    let mut pending = vec![id];
    let mut seen = HashSet::new();
    std::iter::from_fn(move || {
        while let Some(key) = pending.pop() {
            if !seen.insert(key) {
                continue;
            }
            for (_, link) in book["items"][key]["imports"]
                .as_object()
                .into_iter()
                .flatten()
            {
                if link["optional"] != true
                    && let Some(target) = link["plugin"].as_str()
                {
                    pending.push(target);
                }
            }
            return Some(key);
        }
        None
    })
}
// Stable across view edits, ordinary preference saves and changes to other applications.
pub fn generation(book: &V, id: &str, app: &str) -> String {
    let mut deps: Vec<_> = required(book, id).collect();
    deps.sort_unstable();
    version(&V::Array(
        deps.into_iter()
            .map(|k| {
                serde_json::json!([
                    k,
                    book["items"][k]["$logic"],
                    book["options"][k],
                    activation(book, k, app)
                ])
            })
            .collect(),
    ))
}
pub fn changed(before: &V, after: &V, id: &str, app: &str) -> bool {
    !enabled(after, id, app)
        || required(before, id).any(|key| {
            before["items"][key]["$logic"] != after["items"][key]["$logic"]
                || before["options"][key] != after["options"][key]
                || activation(before, key, app) != activation(after, key, app)
        })
}
pub fn validate(book: &V) -> Result<(), String> {
    validate_change(&V::Null, book)
}
pub fn validate_change(before: &V, book: &V) -> Result<(), String> {
    let items = book["items"].as_object().ok_or("invalid_catalog")?;
    let mut edges = std::collections::HashMap::new();
    for (caller, p) in items {
        validate_channels(p).map_err(|reason| format!("{reason} {caller}"))?;
        let mut targets = Vec::new();
        for (name, job) in p["exports"].as_object().into_iter().flatten() {
            if !valid_id(name) || !job.as_str().is_some_and(|k| p["jobs"][k].is_string()) {
                return Err(format!("invalid_export {caller}.{name}"));
            }
        }
        for (alias, link) in p["imports"].as_object().into_iter().flatten() {
            let target = link["plugin"].as_str().unwrap_or_default();
            if !valid_id(alias)
                || !valid_id(target)
                || !link["export"].as_str().is_some_and(valid_id)
                || !link["version"]
                    .as_str()
                    .is_some_and(inkflow_project_data::digest_id)
                || link.get("optional").is_some_and(|v| !v.is_boolean())
                || p["jobs"].get(alias).is_some()
            {
                return Err(format!("invalid_import {caller}.{alias}"));
            }
            if items.contains_key(target) {
                targets.push(target);
            }
            if link["optional"] == true {
                continue;
            }
            let dep = &book["items"][target];
            // A broken installed provider blocks its consumers at runtime.
            // Only an unchanged dependency may remain broken across an unrelated edit.
            if dep.get("$error").is_some()
                && before["items"][caller] == *p
                && before["items"][target] == *dep
                && std::iter::once("")
                    .chain(
                        book["bindings"]
                            .as_object()
                            .unwrap()
                            .keys()
                            .map(String::as_str),
                    )
                    .all(|app| !selected(book, caller, app) || selected(before, caller, app))
            {
                continue;
            }
            if dep.is_null() {
                return Err(format!("dependency_missing {caller}.{alias} -> {target}"));
            }
            if !dep["exports"][link["export"].as_str().unwrap()].is_string() {
                return Err(format!("export_missing {caller}.{alias} -> {target}"));
            }
            for app in std::iter::once("").chain(
                book["bindings"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str),
            ) {
                if selected(book, caller, app) {
                    if before["items"][caller] == *p
                        && before["items"][target] == *dep
                        && selected(before, caller, app)
                        && !enabled(before, target, app)
                        && !enabled(book, target, app)
                    {
                        continue;
                    }
                    provider(book, link, app)
                        .map_err(|e| format!("{e} {caller}.{alias} -> {target} ({app})"))?;
                }
            }
        }
        edges.insert(caller.as_str(), targets);
    }
    // Non-recursive cycle detection keeps deep graphs off the stack.
    let mut resolved = HashSet::new();
    while !edges.is_empty() {
        let n = edges.len();
        edges.retain(|id, targets| {
            if targets.iter().all(|k| resolved.contains(k)) {
                resolved.insert(*id);
                false
            } else {
                true
            }
        });
        if n == edges.len() {
            return Err(format!(
                "dependency_cycle {:?}",
                edges.keys().collect::<Vec<_>>()
            ));
        }
    }
    Ok(())
}

// Channels are optional live links. Unlike imported jobs they do not pin the
// other plugin's code or prevent either side from being installed on its own.
pub fn validate_channels(p: &V) -> Result<(), &'static str> {
    for (_, a) in p["actions"].as_object().into_iter().flatten() {
        if a.get("callable").is_some_and(|v| !v.is_boolean()) {
            return Err("invalid_callable");
        }
    }
    let Some(channels) = p.get("channels") else {
        return Ok(());
    };
    for (key, values) in channels.as_object().ok_or("invalid_channels")? {
        let list = values
            .as_array()
            .filter(|l| l.len() <= 128)
            .ok_or("invalid_channels")?;
        if !matches!(key.as_str(), "events" | "states" | "commands" | "listen") {
            return Err("invalid_channels");
        }
        let mut unique = HashSet::new();
        for v in list {
            if !unique.insert(v) {
                return Err("duplicate_channel");
            }
            if key == "listen" {
                if !v.as_object().is_some_and(|o| o.len() == 2)
                    || !v["plugin"].as_str().is_some_and(valid_id)
                    || !["event", "state"]
                        .iter()
                        .any(|k| v[*k].as_str().is_some_and(valid_id))
                {
                    return Err("invalid_subscription");
                }
            } else if !v.as_str().is_some_and(valid_id)
                || (key == "commands" && p["actions"].get(v.as_str().unwrap()).is_some())
            {
                return Err("invalid_channel_name");
            }
        }
    }
    Ok(())
}
