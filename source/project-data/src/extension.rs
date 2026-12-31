//! Only declarative facts cross the publication boundary. No script evaluation.
use crate::valid_id;
use serde_json::{Value as V, json};
type Check = Result<(), &'static str>;

pub fn qualified(id: &str) -> bool {
    matches!(id.split('.').collect::<Vec<_>>().as_slice(), ["scheme"|"plugin",owner,name] if valid_id(owner)&&valid_id(name))
}
fn fields(v: &V, allowed: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.keys().all(|k| allowed.contains(&k.as_str())))
}
fn label(v: &V) -> bool {
    v.as_str()
        .is_some_and(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
}
pub fn check_scope(s: &V, stable: bool) -> Check {
    let Some(map) = s.as_object() else {
        return Err("invalid_scope");
    };
    for (key, value) in map {
        match key.as_str() {
            "app" | "scheme" | "capability"
                if value.as_array().is_some_and(|a| {
                    !a.is_empty()
                        && a.len() <= 64
                        && a.iter().all(|v| {
                            v.as_str().is_some_and(|id| {
                                if key == "app" {
                                    !id.is_empty()
                                        && id.len() <= 192
                                        && id.bytes().all(|b| {
                                            b.is_ascii_lowercase()
                                                || b.is_ascii_digit()
                                                || b"._-".contains(&b)
                                        })
                                } else {
                                    valid_id(id)
                                }
                            })
                        })
                }) => {}
            "modes"
                if !stable
                    && value.as_object().is_some_and(|m| {
                        !m.is_empty()
                            && m.len() <= 16
                            && m.iter().all(|(k, v)| {
                                v.is_boolean()
                                    && (valid_id(k) || qualified(k) && !k.starts_with("plugin."))
                            })
                    }) => {}
            _ => return Err("invalid_scope_field_or_stage"),
        }
    }
    Ok(())
}
fn check_refs(row: &V, modes: &V, stable: bool) -> Check {
    if let Some(s) = row.get("scope") {
        check_scope(s, stable)?;
        for (k, _) in s["modes"].as_object().into_iter().flatten() {
            if valid_id(k) && modes.get(k).is_none() {
                return Err("unknown_local_mode");
            }
        }
    }
    Ok(())
}
pub fn validate(project: &V, plugin: bool) -> Check {
    let ext = &project["extension"];
    if project.get("extension").is_some()
        && !fields(ext, &["actions", "modes", "initial", "commands"])
    {
        return Err("invalid_extension");
    }
    for (field, max) in [("actions", 64), ("modes", 16)] {
        if ext.get(field).is_some_and(|o| {
            !o.as_object()
                .is_some_and(|m| m.len() <= max && m.keys().all(|k| valid_id(k)))
        }) {
            return Err("invalid_extension_map");
        }
    }
    let modes = &ext["modes"];
    for (_, m) in modes.as_object().into_iter().flatten() {
        if !fields(m, &["title", "lifetime", "default", "public"])
            || !label(&m["title"])
            || !matches!(
                m["lifetime"].as_str(),
                Some("focus" | "application" | "runtime")
            )
            || !m["default"].is_boolean()
            || m.get("public").is_some_and(|v| plugin || !v.is_boolean())
        {
            return Err("invalid_mode");
        }
    }
    for (name, a) in ext["actions"].as_object().into_iter().flatten() {
        if !fields(
            a,
            &[
                "title",
                "key",
                "toggle",
                "prefix",
                "lookup",
                "scope",
                "continuation",
                "edit",
                "enabledBy",
            ],
        ) || !label(&a["title"])
            || a.get("key").is_some_and(|v| !v.is_string())
            || project["actions"].get(name).is_some()
            || project["channels"]["commands"]
                .as_array()
                .is_some_and(|arr| arr.iter().any(|c| c == name))
            || ["prefix", "toggle", "edit"]
                .iter()
                .filter(|k| a.get(**k).is_some())
                .count()
                != 1
            || a.get("prefix").is_some_and(|v| !plugin || !label(v))
            || a.get("lookup")
                .is_some_and(|v| !a["prefix"].is_string() || !crate::pipeline::valid_dictionary(v))
            || a.get("continuation")
                .is_some_and(|v| !a["prefix"].is_string() || !label(v))
            || a.get("toggle").is_some_and(|v| {
                !v.as_str().is_some_and(|k| modes.get(k).is_some())
                    || a["scope"].get("modes").is_some()
            })
        {
            return Err("invalid_extension_action");
        }
        if a.get("edit").is_some() {
            if plugin
                || a["edit"] != true
                || a["scope"]["composing"] != true
                || a["scope"].get("candidates").is_some_and(|v| v != true)
                || a.get("enabledBy").is_some_and(|v| {
                    v.as_str()
                        .is_none_or(|k| project["options"][k]["type"] != "boolean")
                })
                || !project["decisions"]
                    .as_array()
                    .is_some_and(|d| d.iter().any(|x| x == "action"))
            {
                return Err("invalid_edit_action");
            }
            let mut row = a.clone();
            let scope = row["scope"].as_object_mut().ok_or("invalid_scope")?;
            scope.remove("composing");
            scope.remove("candidates");
            check_refs(&row, modes, false)?;
        } else {
            if a.get("enabledBy").is_some() {
                return Err("invalid_edit_action");
            }
            check_refs(a, modes, false)?;
        }
    }
    if let Some(initial) = ext.get("initial") {
        for item in initial
            .as_array()
            .filter(|l| l.len() <= 32)
            .ok_or("invalid_initial")?
        {
            if !fields(item, &["chars", "scope"])
                || !item["chars"].as_str().is_some_and(|s| {
                    !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control)
                })
            {
                return Err("invalid_initial");
            }
            check_refs(item, modes, false)?;
        }
    }
    if let Some(commands) = ext.get("commands") {
        if !plugin {
            return Err("invalid_commands");
        }
        for (id, a) in commands.as_object().ok_or("invalid_commands")? {
            if !project["channels"]["commands"]
                .as_array()
                .is_some_and(|l| l.iter().any(|k| k == id))
                || !fields(a, &["key", "scope"])
                || a.get("key").is_some_and(|k| !k.is_string())
            {
                return Err("invalid_command");
            }
            check_refs(a, modes, false)?;
        }
    }
    if plugin {
        for row in project["input"].as_array().into_iter().flatten() {
            check_refs(
                row,
                modes,
                matches!(row["op"].as_str(), Some("lexeme" | "no_learning")),
            )?;
        }
        for (_, a) in project["actions"].as_object().into_iter().flatten() {
            check_refs(a, modes, false)?
        }
    }
    Ok(())
}
pub fn matches_static(scope: &V, app: &str, scheme: &str, caps: &V) -> bool {
    [("app", app), ("scheme", scheme)].iter().all(|(key, id)| {
        scope.get(*key).is_none_or(|v| {
            v.as_array()
                .is_some_and(|a| !id.is_empty() && a.iter().any(|val| val == *id))
        })
    }) && scope.get("capability").is_none_or(|v| {
        v.as_array().is_some_and(|a| {
            a.iter()
                .any(|id| caps.as_array().is_some_and(|l| l.contains(id)))
        })
    })
}
pub fn mode_id(owner: &str, key: &str) -> String {
    if key.contains('.') {
        key.into()
    } else {
        format!("{owner}.{key}")
    }
}
pub fn matches_modes(scope: &V, owner: &str, values: &V) -> bool {
    scope["modes"]
        .as_object()
        .into_iter()
        .flatten()
        .all(|(key, value)| values.get(mode_id(owner, key)) == Some(value))
}
pub fn overlaps(a: &V, owner: &str, b: &V, other: &str) -> bool {
    !a["modes"]
        .as_object()
        .into_iter()
        .flatten()
        .any(|(name, value)| {
            b["modes"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(key, v)| v != value && mode_id(owner, name) == mode_id(other, key))
        })
}
pub fn filter(rules: &crate::pipeline::Rules, values: &V) -> crate::pipeline::Rules {
    if !rules.iter().any(|r| r.scope.get("modes").is_some()) {
        return rules.clone();
    }
    std::sync::Arc::new(
        rules
            .iter()
            .filter(|r| matches_modes(&r.scope, &format!("plugin.{}", r.owner), values))
            .cloned()
            .collect(),
    )
}
pub fn empty_route() -> V {
    json!({"actions":[],"modes":{},"initial":[]})
}
