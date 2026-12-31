use super::*;
use inkflow_project_data::digest_json;
impl Store {
    // Assemble the prospective catalog in memory, even when only a switch changes.
    pub(super) fn preview_routes(&self, prefs: &V, schemes: &V, plugins: &V) -> Result<V> {
        let (_, all) = self.routes(
            &Self::input_text(prefs, schemes),
            plugins,
            &prefs["shortcuts"],
        )?;
        let mut changes = vec![];
        for (app, table) in all.as_object().unwrap() {
            for row in table["actions"].as_array().unwrap() {
                if row["owner"] != "engine" || row["explicit"] == true || !row["conflict"].is_null()
                {
                    changes.push(json!({"application":app,"id":row["id"],"binding":row["binding"],
                        "stage":row["stage"],"disabled":row["disabled"],"explicit":row["explicit"],"overrides":row["overrides"]}));
                }
            }
        }
        Ok(json!(changes))
    }
    pub(super) fn preview_selection(&self, schemes: &V, plugins: &V) -> Result<V> {
        let mut prefs = self.prefs()?;
        prefs["settings"]["scheme"] = schemes["selected"].clone();
        self.preview_routes(&prefs, schemes, plugins)
    }
    pub(super) fn preview_scheme(&self, mut item: V, activate: bool, keys: &V) -> Result<V> {
        let mut programs = self.book()?;
        let id = item["id"].as_str().context("missing_id")?.to_owned();
        if let Some(values) = programs["items"][&id].get("values") {
            item["values"] = values.clone()
        }
        programs["items"][&id] = item;
        let mut prefs = self.prefs()?;
        if activate {
            prefs["settings"]["scheme"] = json!(id)
        }
        for (k, v) in keys.as_object().into_iter().flatten() {
            if v.is_null() {
                prefs["shortcuts"].as_object_mut().unwrap().remove(k);
            } else {
                prefs["shortcuts"][k] = v.clone()
            }
        }
        validate_keys(&prefs["shortcuts"])?;
        self.preview_routes(&prefs, &programs, &self.plugin_book()?)
    }

    // TSF must be able to answer a key probe without calling an engine.
    pub(super) fn routes(&self, text: &str, book: &V, keys: &V) -> Result<(V, V)> {
        let default = text
            .lines()
            .find_map(|l| l.strip_prefix("scheme="))
            .unwrap_or_default();
        let routes: V = serde_json::from_str(
            text.lines()
                .find_map(|l| l.strip_prefix("profiles="))
                .unwrap_or("{}"),
        )?;
        use inkflow_project_data::extension as ext;
        let mut apps = std::collections::BTreeSet::from([""]);
        for m in [&routes["bindings"], &book["bindings"]].into_iter().chain(
            book["activation"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, v)| v),
        ) {
            apps.extend(m.as_object().into_iter().flatten().map(|(k, _)| k.as_str()));
        }
        let items = book["items"].as_object().context("invalid_catalog")?;
        for p in items.values().chain(
            routes["items"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, v)| v),
        ) {
            for group in ["actions", "commands"] {
                for (name, a) in p["extension"][group].as_object().into_iter().flatten() {
                    if let Some(chord) = a.get("key") {
                        check_bindings(
                            &json!({(format!("extension.{name}")):chord}),
                            a["edit"] == true,
                        )?;
                    }
                }
            }
            for row in p["input"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(p["extension"]["initial"].as_array().into_iter().flatten())
                .chain(
                    [
                        &p["extension"]["actions"],
                        &p["extension"]["commands"],
                        &p["actions"],
                    ]
                    .into_iter()
                    .flat_map(|o| o.as_object().into_iter().flatten().map(|(_, a)| a)),
                )
            {
                apps.extend(
                    row["scope"]["app"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(V::as_str),
                );
            }
        }
        let mut pipeline = json!({});
        let mut all = json!({});
        for app in apps {
            ensure!(
                app.is_empty() || valid_app(app),
                "invalid_application {app}"
            );
            let selected = routes["bindings"][app]["scheme"]
                .as_str()
                .unwrap_or(default);
            let personal = schemes::find(selected).unwrap_or(&routes["items"][selected]);
            let scheme = selected;
            let layout = personal["base"].as_str().unwrap_or(selected);
            ensure!(
                scheme.is_empty() || personal.is_object() || schemes::find(scheme).is_some(),
                "unknown_scheme {scheme}"
            );
            let caps = inkflow_project_data::schemes::capabilities(layout, personal);
            let matches = |row: &V| {
                row["lookup"]["scheme"].as_str().is_none_or(|id| {
                    schemes::find(id).unwrap_or(&routes["items"][id])["allow_temporary"] == true
                }) && ext::matches_static(&row["scope"], app, scheme, &caps)
            };
            let options = inkflow_project_data::schemes::effective_values(
                personal,
                &routes["bindings"][app]["values"],
            )
            .map_err(anyhow::Error::msg)?;
            let mut route = ext::empty_route();
            let mut rules = json!({});

            let mut add = |owner: String, p: &V, overrides: &V, epoch: &V| -> Result<()> {
                let plugin = owner.starts_with("plugin.");
                ext::validate(p, plugin).map_err(anyhow::Error::msg)?;
                let spec = &p["extension"];
                for (name, m) in spec["modes"].as_object().into_iter().flatten() {
                    let id = format!("{owner}.{name}");
                    let mut m = m.clone();
                    m["version"] =
                        json!(digest_json(&json!([p["$logic"], p["version"], m, epoch])));
                    route["modes"][id] = m;
                }
                for init in spec["initial"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|a| matches(a))
                {
                    route["initial"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"owner":owner,"scope":init["scope"],"chars":init["chars"]}));
                }
                let mut bind = |name: &str, a: &V, external: Option<String>| -> Result<()> {
                    if !matches(a) {
                        return Ok(());
                    }
                    let id = format!("{owner}.{name}");
                    let raw = overrides.get(if plugin { name } else { &id });
                    let key = raw
                        .or_else(|| a.get("key"))
                        .and_then(V::as_str)
                        .unwrap_or("");
                    let mut action = a.clone();
                    let target = external.as_deref().unwrap_or(&id);
                    check_bindings(&json!({(target):key}), a["edit"] == true)
                        .context(operations::Failure("invalid_key"))?;

                    if a["enabledBy"].as_str().is_some_and(|k| options[k] != true) {
                        action["disabled"] = json!("option");
                    }
                    action["owner"] = json!(owner);
                    action["id"] = json!(id);
                    action["route"] = json!(external);
                    action["binding"] = json!(key);
                    action["explicit"] = json!(raw.is_some());
                    route["actions"].as_array_mut().unwrap().push(action);
                    Ok(())
                };
                for (name, a) in spec["actions"].as_object().into_iter().flatten() {
                    bind(name, a, None)?;
                }
                if let Some(id) = owner.strip_prefix("plugin.") {
                    for (name, a) in p["actions"].as_object().into_iter().flatten() {
                        let trigger = a["trigger"].as_str().context("invalid_trigger")?;
                        bind(name, a, Some(format!("{trigger}.{id}.{name}")))?;
                    }
                    for name in p["channels"]["commands"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(V::as_str)
                    {
                        let empty = json!({});
                        bind(
                            name,
                            spec["commands"].get(name).unwrap_or(&empty),
                            Some(format!("command.{id}.{name}")),
                        )?;
                    }
                    if let Some(list) = p["input"].as_array() {
                        let rows: Vec<_> = list.iter().filter(|row| matches(row)).collect();
                        let mut source = p["$object"]["source"].clone();
                        if source.is_object() {
                            source["install"] = p["$object"]["install"].clone();
                        }
                        rules[id] = json!({"rules":rows,"source":source,"epoch":epoch});
                    }
                }
                Ok(())
            };
            if personal.is_object() {
                add(format!("scheme.{scheme}"), personal, keys, &V::Null)?;
            }
            for (id, p) in items {
                if plugin_source::enabled(book, id, app) {
                    let epochs = &book["activation"][id];
                    add(
                        format!("plugin.{id}"),
                        p,
                        &book["keys"][id],
                        epochs.get(app).unwrap_or(&epochs[""]),
                    )?;
                }
            }
            drop(add);
            route["base"] = json!(inkflow_project_data::schemes::initial(personal));
            for row in route["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(route["initial"].as_array().into_iter().flatten())
                .chain(
                    rules
                        .as_object()
                        .unwrap()
                        .values()
                        .flat_map(|p| p["rules"].as_array().into_iter().flatten()),
                )
            {
                for (id, _) in row["scope"]["modes"].as_object().into_iter().flatten() {
                    if id.contains('.')
                        && let Some(m) = route["modes"].get(id)
                    {
                        ensure!(m["public"] == true, "private_mode {id}")
                    }
                }
            }
            let native = native_keys(keys)?;
            for (name, value) in native.as_object().unwrap() {
                if name == "pending" || !self.frontend().supports("shortcuts", name) {
                    continue;
                }
                route["actions"].as_array_mut().unwrap().push(json!({"id":name,"owner":"engine","route":name,"binding":value,"explicit":keys.get(name).is_some()}));
            }
            bind_keys(&mut route, app)?;
            if app.is_empty() || rules != pipeline[""] {
                pipeline[app] = rules;
            }
            if app.is_empty() || route != all[""] {
                all[app] = route;
            }
        }
        Ok((pipeline, all))
    }
    pub(super) fn book_from_entry(&self, entry: &V) -> Result<V> {
        if entry.is_null() {
            return Ok(json!({"items":{},"bindings":{},"keys":{},"enabled":{},"options":{}}));
        }
        let bytes = inkflow_project_data::resources::read(
            &self.home,
            entry,
            inkflow_project_data::PROJECT_LIMIT,
        )
        .map_err(anyhow::Error::msg)?;
        let book = plugin_source::verified_directory(&self.home, serde_json::from_slice(&bytes)?)
            .map_err(anyhow::Error::msg)?;
        for (id, p) in book["items"].as_object().context("invalid_catalog")? {
            ensure!(p.get("$error").is_none(), "project_unavailable {id}")
        }
        Ok(book)
    }
    pub(super) fn action_directory(&self) -> Result<V> {
        let mut out = json!({});
        let book = self.book()?;
        for (id, p) in book["items"].as_object().into_iter().flatten() {
            let owner = format!("scheme.{id}");
            for (name, a) in p["extension"]["actions"].as_object().into_iter().flatten() {
                out[format!("{owner}.{name}")] = a.clone();
            }
        }
        for (id, reason) in self.binding_conflicts()?.as_object().unwrap() {
            if out.get(id).is_some() {
                out[id]["conflict"] = reason.clone();
            }
        }
        Ok(out)
    }
    pub(super) fn binding_conflicts(&self) -> Result<V> {
        let mut out = json!({});
        if let Some((_, _, body)) =
            inkflow_project_data::snapshot_index(&self.home, None).map_err(anyhow::Error::msg)?
            && let Some(raw) = body.lines().find_map(|l| l.strip_prefix("extensions="))
        {
            let scopes: V = serde_json::from_str(raw)?;
            for (app, route) in scopes.as_object().into_iter().flatten() {
                for a in route["actions"].as_array().into_iter().flatten() {
                    if let (Some(id), Some(conflict)) = (a["id"].as_str(), a.get("conflict")) {
                        let area = if app.is_empty() {
                            "默认"
                        } else {
                            app.as_str()
                        };
                        out[id] = json!(format!(
                            "{} · {area}",
                            conflict.as_str().unwrap_or_default()
                        ));
                    }
                }
            }
        }
        Ok(out)
    }
}

pub(super) fn physical(chord: &str) -> Result<String> {
    #[cfg(windows)]
    return windows::keymap(&json!({"pending":"raw","action":chord}))?
        .lines()
        .nth(1)
        .and_then(|s| s.split_once('='))
        .map(|p| p.0.to_owned())
        .context("invalid_key");
    #[cfg(not(windows))]
    {
        let (mods, key) = chord.rsplit_once('+').unwrap_or(("", chord));
        let name = std::ffi::CString::new(key)?;
        // XKB aliases and letter case must resolve to the same physical binding.
        let code =
            unsafe { super::xkb_keysym_to_lower(super::xkb_keysym_from_name(name.as_ptr(), 0)) };
        Ok(format!("{mods}:{code}"))
    }
}

pub(super) const EDITING_KEYS: &[&str] = &[
    "Tab",
    "space",
    "Return",
    "Left",
    "Right",
    "Up",
    "Down",
    "Home",
    "End",
    "BackSpace",
    "Delete",
    "minus",
    "equal",
    "bracketleft",
    "bracketright",
    "Page_Up",
    "Page_Down",
    "comma",
    "period",
];
pub(super) fn editing_key(k: &str) -> bool {
    EDITING_KEYS.contains(&k)
}
pub(super) fn conflict(
    chord: &str,
    a: &str,
    b: &str,
    app: &str,
    stage: &str,
    left: &V,
    right: &V,
) -> anyhow::Error {
    anyhow::anyhow!(
        "binding_conflict {}",
        json!({"key":chord,"owners":[a,b],"application":app,"stage":stage,"scopes":[left,right]})
    )
}
pub(super) fn native_only(overrides: &V) -> Result<V> {
    let mut keys = native_keys(overrides)?;
    let mut explicit = std::collections::HashSet::new();
    for (k, v) in overrides.as_object().unwrap() {
        if keys.get(k).is_some() && k != "pending" {
            for chord in v
                .as_str()
                .unwrap_or_default()
                .split(',')
                .filter(|s| !s.is_empty())
            {
                explicit.insert(physical(chord)?);
            }
        }
    }
    for (id, value) in keys.as_object_mut().unwrap() {
        if id == "pending" || overrides.get(id).is_some() {
            continue;
        }
        let mut kept = vec![];
        for chord in value.as_str().unwrap().split(',').filter(|s| !s.is_empty()) {
            if !explicit.contains(&physical(chord)?) {
                kept.push(chord)
            }
        }
        *value = json!(kept.join(","));
    }
    Ok(keys)
}
pub(super) fn composition_action(id: &str) -> bool {
    matches!(
        id,
        "expand"
            | "prev"
            | "next"
            | "first"
            | "last"
            | "second"
            | "third"
            | "remove"
            | "syllable_left"
            | "syllable_right"
            | "erase_syllable"
    )
}
pub(super) fn native_keys(overrides: &V) -> Result<V> {
    let mut keys = DEFAULT["shortcuts"].clone();
    for (k, v) in overrides.as_object().context("invalid_keys")? {
        if keys.get(k).is_some() {
            keys[k] = v.clone()
        }
    }
    Ok(keys)
}
fn bind_keys(route: &mut V, app: &str) -> Result<()> {
    let actions = route["actions"].as_array_mut().unwrap();
    ensure!(actions.len() <= 1024, "action_limit");
    let mut bound = std::collections::BTreeMap::<String, Vec<usize>>::new();
    let mut overlaps = 0;
    for i in 0..actions.len() {
        let a = &actions[i];
        let rank = if a["explicit"] == true {
            0
        } else if a["owner"] == "engine" {
            3
        } else if a["owner"].as_str().unwrap().starts_with("scheme.") {
            1
        } else {
            2
        };
        let stage = if a["edit"] == true || composition_action(a["id"].as_str().unwrap()) {
            "composition"
        } else if a["route"].is_null() || a.get("trigger").is_some() {
            "idle"
        } else {
            "any"
        };
        actions[i]["rank"] = json!(rank);
        actions[i]["stage"] = json!(stage);
        if actions[i].get("disabled").is_some() {
            continue;
        }
        let value = actions[i]["binding"].as_str().unwrap().to_owned();
        for chord in value.split(',').filter(|s| !s.is_empty()) {
            let code = physical(chord)?;
            let ids = bound.entry(code.clone()).or_default();
            for &j in ids.iter() {
                let (a, b) = (&actions[i], &actions[j]);
                if stage != "any" && b["stage"] != "any" && b["stage"] != stage
                    || !inkflow_project_data::extension::overlaps(
                        &a["scope"],
                        a["owner"].as_str().unwrap(),
                        &b["scope"],
                        b["owner"].as_str().unwrap(),
                    )
                {
                    continue;
                }
                if b["rank"] == rank {
                    return Err(conflict(
                        chord,
                        a["id"].as_str().unwrap(),
                        b["id"].as_str().unwrap(),
                        app,
                        if stage == "any" {
                            b["stage"].as_str().unwrap()
                        } else {
                            stage
                        },
                        &a["scope"],
                        &b["scope"],
                    ));
                }
                overlaps += 1;
                ensure!(overlaps <= 4096, "binding_overlap_limit");
                let (loser, winner) = if b["rank"].as_u64().unwrap() < rank {
                    (i, j)
                } else {
                    (j, i)
                };
                actions[loser]["conflict"] = actions[winner]["id"].clone();
                let displaced =
                    json!({"key":chord,"id":actions[loser]["id"],"scope":actions[loser]["scope"]});
                if !actions[winner]["overrides"].is_array() {
                    actions[winner]["overrides"] = json!([])
                }
                actions[winner]["overrides"]
                    .as_array_mut()
                    .unwrap()
                    .push(displaced);
            }
            ids.push(i);
            actions[i]["keys"][code] = json!(chord);
        }
    }
    Ok(())
}

pub(super) fn probe_key(chord: &str) -> Result<(String, u32, u32, bool)> {
    let invalid = operations::Failure("invalid_key");
    ensure!(
        !chord.is_empty() && !chord.contains(',') && key_shape(chord),
        invalid
    );
    let (mods, key) = chord.rsplit_once('+').unwrap_or(("", chord));
    ensure!(
        key != "Escape" || mods.is_empty(),
        operations::Failure("invalid_key")
    );
    let plain = if mods.is_empty() && key.len() == 1 && key.as_bytes()[0].is_ascii_graphic() {
        key.as_bytes()[0] as u32
    } else {
        0
    };
    if plain == 0 && key != "Escape" {
        check_bindings(&json!({"probe":chord}), true)
            .context(operations::Failure("invalid_key"))?;
    }
    let native = if !matches!(mods, "" | "Shift") {
        0
    } else {
        match key {
            "Up" => 256,
            "Down" => 257,
            "BackSpace" => 260,
            "Delete" => 261,
            "Left" => 262,
            "Right" => 263,
            "Home" => 264,
            "End" => 265,
            "Escape" => 266,
            "Return" => 267,
            "space" => 32,
            "comma" => 44,
            "period" => 46,
            "minus" => 45,
            "equal" => 61,
            "bracketleft" => 91,
            "bracketright" => 93,
            _ => plain,
        }
    };
    Ok((
        physical(chord)?,
        if (32..=126).contains(&native) {
            native
        } else {
            0
        },
        native,
        mods.split('+').any(|m| m == "Shift"),
    ))
}
