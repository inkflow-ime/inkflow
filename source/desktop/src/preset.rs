//! Static composition only. A preset contributes to one Store publication,
// never a list of independently committed CLI commands.
use super::*;
use inkflow_plugins::catalog;
use inkflow_project_data::{digest_json, valid_id};

pub(super) fn read_source(path: &Path) -> Result<V> {
    let file = if path.is_dir() {
        path.join("preset.json")
    } else {
        path.to_owned()
    };
    operations::parse(read(&file, 8 << 20)?.as_bytes())
}
fn ui_files(ui: &V) -> Result<V> {
    ensure!(
        ui.as_object().is_some_and(|o| o
            .keys()
            .all(|k| matches!(k.as_str(), "manifest" | "files" | "assets"))),
        "invalid_ui"
    );
    let files = themes::unpack(&ui["manifest"], ui["files"].clone(), ui["assets"].clone())?;
    assets::sources(&files).map_err(anyhow::Error::msg)?;
    Ok(files)
}
impl Store {
    fn presets(&self) -> Result<V> {
        let v = self.read_saved("presets.json")?;
        Ok(if v.is_null() { json!({}) } else { v })
    }
    pub(super) fn preset_list(&self) -> Result<V> {
        let _guard = self.lock()?;
        Ok(self
            .presets()?
            .as_object()
            .context("invalid_presets")?
            .iter()
            .map(|(id, p)| (id.clone(), p["revision"].clone()))
            .collect())
    }
    pub(super) fn inspect_preset(&self, p: &V) -> Result<V> {
        ensure!(
            p.as_object().is_some_and(|m| m.keys().all(|k| matches!(
                k.as_str(),
                "api" | "id" | "license" | "scheme" | "ui" | "plugins" | "settings" | "packs"
            ))) && p["api"] == 1
                && p["id"].as_str().is_some_and(valid_id)
                && p["license"].as_str().is_some_and(|s| !s.trim().is_empty()),
            "invalid_preset"
        );
        let mut summary = json!({"id":p["id"],"license":p["license"],"digest":digest_json(p),"ui":false,"plugins":[]});
        if let Some(scheme) = p.get("scheme") {
            self.validate_manifest(scheme)?;
            ensure!(
                scheme.get("values").is_none()
                    && scheme["license"].is_string()
                    && schemes::find(scheme["id"].as_str().unwrap()).is_none(),
                "invalid_scheme"
            );
            summary["scheme"] = operations::risk(scheme);
        }
        if let Some(ui) = p.get("ui") {
            ui_files(ui)?;
            summary["ui"] = json!(true);
        }
        let mut ids = std::collections::HashSet::new();
        if let Some(items) = p.get("plugins") {
            for item in items.as_array().context("invalid_plugins")? {
                self.check_project(item, &V::Null, true)?;
                ensure!(ids.insert(item["id"].as_str().unwrap()), "duplicate_plugin");
                summary["plugins"]
                    .as_array_mut()
                    .unwrap()
                    .push(operations::risk(item));
            }
        }
        if let Some(settings) = p.get("settings") {
            for (k, v) in settings.as_object().context("invalid_settings")? {
                ensure!(
                    k != "scheme" && valid(k, v) && self.frontend().supports("settings", k),
                    "invalid_setting"
                );
            }
        }
        if let Some(packs) = p.get("packs") {
            let mut test = DEFAULT.clone();
            test["packs"] = packs.clone();
            collections::validate(&test)?;
        }
        Ok(summary)
    }
    fn preset_state(&self) -> Result<V> {
        let index = self.plugin_index()?;
        let theme = self.current()?;
        let files = self.files(&theme)?;
        let mut index = index;
        // Activation epochs are regenerated on undo, never restored.
        for key in ["activation", "serial"] {
            index.as_object_mut().unwrap().remove(key);
        }
        Ok(
            json!({"priorities":self.input_order()?["priorities"],"schemes":self.book()?,"plugins":index,"prefs":self.prefs()?,"owners":self.presets()?,"ui":themes::revision(&theme,&files)}),
        )
    }
    pub(super) fn preset(
        &self,
        p: V,
        activate: bool,
        expected: Option<&str>,
        preview: bool,
    ) -> Result<V> {
        let mut report = self.inspect_preset(&p)?;
        let id = p["id"].as_str().unwrap();
        let before = {
            let _guard = self.lock()?;
            self.preset_state()?
        };
        let old = &before["owners"][id];
        ensure!(
            old.is_null() && expected.is_none()
                || old["revision"]
                    .as_str()
                    .is_some_and(|v| Some(v) == expected),
            operations::Failure("conflict")
        );
        if old["revision"] == report["digest"] {
            report["applied"] = json!(false);
            report["revision"] = old["revision"].clone();
            return Ok(report);
        }
        let mut next = before.clone();
        let mut owner = json!({"revision":digest_json(&p),"plugins":{},"packs":{},"settings":{}});
        if let Some(src) = p.get("scheme") {
            let name = src["id"].as_str().unwrap();
            let book = &mut next["schemes"];
            let current = &book["items"][name];
            ensure!(
                current.is_null()
                    || old["scheme"] == name
                        && old["version"] == current["version"]
                        && old["install"] == book["installs"][name],
                operations::Failure("conflict")
            );
            let mut source = src.clone();
            self.prepare_scheme(&mut source, current)?;
            self.validate_scheme_runtime(&source, preview)?;
            let version = digest_json(&source);
            source["version"] = json!(version);
            if current.is_null() {
                book["installs"][name] =
                    json!(digest_json(&json!([id, name, timestamp().to_string()])));
            }
            owner["scheme"] = json!(name);
            owner["version"] = json!(version);
            owner["install"] = book["installs"][name].clone();
            book["items"][name] = source;
            if activate {
                book["selected"] = json!(name);
                next["prefs"]["settings"]["scheme"] = json!(name);
            }
        }
        for plugin in p["plugins"].as_array().into_iter().flatten() {
            let name = plugin["id"].as_str().unwrap();
            let current = &before["plugins"]["items"][name];
            ensure!(
                current.is_null() || old["plugins"][name] == *current,
                operations::Failure("conflict")
            );
            if preview {
                packages::validate(&self.home, plugin).context(operations::Issue::new(
                    "invalid_resource",
                    "preset.plugins.*.resources",
                    "Install and verify each referenced resource before applying the preset.",
                ))?;
                let mut src = plugin.clone();
                let entry = Self::split_project(&mut src, current, |v| {
                    let data = serde_json::to_vec(v)?;
                    Ok(
                        json!({"size":data.len(),"sha256":inkflow_project_data::resources::digest(&data)}),
                    )
                })?;
                next["plugins"]["items"][name] = entry;
                if current.is_null() {
                    next["plugins"]["enabled"][name] = json!(activate);
                }
            } else {
                self.check_project(plugin, current, false)?;
                let entry = self.store_project(plugin.clone(), current)?;
                next["plugins"]["items"][name] = entry.clone();
                owner["plugins"][name] = entry;
                if current.is_null() {
                    next["plugins"]["enabled"][name] = json!(activate);
                }
            }
        }
        let mut kept = vec![];
        for group in ["settings", "packs"] {
            for (k, v) in p[group].as_object().into_iter().flatten() {
                let current = &before["prefs"][group][k];
                let shared = before["owners"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .any(|(other, record)| other != id && record[group].get(k).is_some());
                let changed = if old[group].get(k).is_some() {
                    old[group][k] != digest_json(current)
                } else {
                    current != &DEFAULT[group][k]
                };
                if shared || changed {
                    kept.push(format!("{group}.{k}"));
                    continue;
                }
                owner["previous"][group][k] = if old[group][k] == digest_json(current) {
                    old["previous"][group][k].clone()
                } else {
                    current.clone()
                };
                next["prefs"][group][k] = v.clone();
                owner[group][k] = json!(digest_json(v));
            }
        }
        let ui = p.get("ui").map(ui_files).transpose()?;
        if let Some(files) = &ui {
            if !preview {
                self.check_theme(files)?
            }
            let key = if let Some(key) = old["ui"]["id"].as_str() {
                ensure!(
                    themes::revision(key, &self.files(key)?) == old["ui"],
                    operations::Failure("conflict")
                );
                key.to_owned()
            } else {
                format!("studio-{:016x}", timestamp() as u64)
            };
            owner["ui"] = themes::revision(&key, files);
            if activate || before["ui"]["id"] == key {
                next["ui"] = owner["ui"].clone();
            }
        }
        report["preserved"] = json!(kept);
        report["activate"] = json!(activate);
        report["revision"] = owner["revision"].clone();
        next["owners"][id] = owner;
        programs::check_book(&next["schemes"])?;
        collections::validate(&next["prefs"])?;
        if preview {
            let original = plugin_source::directory(&self.home, before["plugins"].clone())
                .map_err(anyhow::Error::msg)?;
            let mut projects = original.clone();
            projects["enabled"] = next["plugins"]["enabled"].clone();
            for plugin in p["plugins"].as_array().into_iter().flatten() {
                let name = plugin["id"].as_str().unwrap();
                projects["items"][name] = plugin_source::summarize(
                    plugin.clone(),
                    next["plugins"]["items"][name].clone(),
                )
                .map_err(anyhow::Error::msg)?;
            }
            self.validate_catalog(&original, &projects)?;
            self.routes(
                &Self::input_text(&next["prefs"], &next["schemes"]),
                &projects,
                &next["prefs"]["shortcuts"],
            )?;
            return Ok(report);
        }
        let _guard = self.lock()?;
        ensure!(
            before == self.preset_state()?,
            operations::Failure("conflict")
        );
        let added = next["owners"][id]["ui"].clone();
        self.commit(false, |tx| {
            let mut replaced=V::Null;
            if let Some(files) = ui {
                let key = added["id"].as_str().unwrap();
                if old["ui"]["id"]==key {
                    let original=self.files(key)?;
                    ensure!(themes::revision(key,&original)==old["ui"],operations::Failure("conflict"));
                    self.replace_theme(tx,key,&original,&files)?;
                    replaced=json!({"files":self.ui_snapshot(original)?});
                } else {
                    ensure!(
                        !self.theme_dir(key).try_exists()?
                            && !self.home.join("themes").join(key).try_exists()?,
                        "theme_conflict"
                    );
                    self.stage_theme(tx, true, key, &files)?;
                    if !activate { self.stage_theme(tx, false, key, &files)? }
                }
                if activate { self.select(tx, key, &files)?; }
                report["ui"] = added.clone();
            }
            self.stage_preset(tx, &before, &next)?;
            self.record(
                tx,
                json!({"preset":true,"before":before,"after":next,"added":added,"replaced":replaced}),
            )
        })?;
        Ok(report)
    }
    fn stage_preset(&self, tx: &mut Publication, from: &V, to: &V) -> Result<()> {
        let mut book = to["schemes"].clone();
        programs::check_book(&book)?;
        book.as_object_mut().unwrap().remove("selected");
        ensure!(
            book.to_string().len() <= 1_000_000 && dump(&to["owners"]).len() <= 1_200_000,
            "directory_limit"
        );
        let index = self.plugin_index()?;
        let original =
            plugin_source::directory(&self.home, index.clone()).map_err(anyhow::Error::msg)?;
        let mut target = to["plugins"].clone();
        for key in ["activation", "serial"] {
            if let Some(v) = index.get(key) {
                target[key] = v.clone()
            }
        }
        let projects = plugin_source::verified_directory(&self.home, target.clone())
            .map_err(anyhow::Error::msg)?;
        self.validate_catalog(&original, &projects)?;
        catalog::advance(&original, &projects, &mut target);
        let entry = self.plugin_object(&target)?;
        tx.text("priorities", to["priorities"].to_string());
        tx.json("programs.json", &book);
        tx.json("presets.json", &to["owners"]);
        let prefs = &to["prefs"];
        let changes = diff(&from["prefs"], prefs);
        collections::validate(prefs)?;
        if changes.get("packs").is_some() {
            tx.json("packs.json", &prefs["packs"]);
        }
        if changes.get("settings").is_some() {
            tx.json("preferences.json", &wire(&prefs["settings"]));
        }
        Self::publish_input(tx, prefs, &book);
        self.publish_bindings(tx, prefs, Some((&projects, &entry, &target["activation"])))
    }
    pub(super) fn remove_preset(&self, id: &str, revision: &str, preview: bool) -> Result<V> {
        let _guard = self.lock()?;
        let before = self.preset_state()?;
        let owner = &before["owners"][id];
        ensure!(
            owner["revision"] == revision,
            operations::Failure("conflict")
        );
        let mut next = before.clone();
        let mut kept = vec![];
        let mut removed = vec![];
        if let Some(name) = owner["scheme"].as_str() {
            let book = &mut next["schemes"];
            if book["items"][name]["version"] != owner["version"]
                || book["installs"][name] != owner["install"]
                || book["selected"] == name
                || book["bindings"]
                    .as_object()
                    .unwrap()
                    .values()
                    .any(|v| v["scheme"] == name)
            {
                kept.push(format!("scheme.{name}"));
            } else {
                for k in ["items", "installs", "sharing"] {
                    if let Some(m) = book[k].as_object_mut() {
                        m.remove(name);
                    }
                }
                removed.push(format!("scheme.{name}"));
            }
        }
        for (name, v) in owner["plugins"].as_object().into_iter().flatten() {
            let index = &mut next["plugins"];
            if &index["items"][name] != v
                || ["options", "keys"]
                    .iter()
                    .any(|k| index[*k].get(name).is_some())
                || index["bindings"]
                    .as_object()
                    .into_iter()
                    .flat_map(|m| m.values())
                    .any(|m| m.get(name).is_some())
            {
                kept.push(format!("plugin.{name}"));
                continue;
            }
            for k in ["items", "enabled"] {
                index[k].as_object_mut().unwrap().remove(name);
            }
            next["priorities"].as_object_mut().unwrap().remove(name);
            removed.push(format!("plugin.{name}"));
        }
        for group in ["settings", "packs"] {
            for (k, hash) in owner[group].as_object().into_iter().flatten() {
                if digest_json(&next["prefs"][group][k]) != *hash
                    || group == "packs" && before["prefs"]["pack_scopes"].get(k).is_some()
                {
                    kept.push(format!("{group}.{k}"));
                    continue;
                }
                let prev = &owner["previous"][group][k];
                if prev.is_null() {
                    next["prefs"][group].as_object_mut().unwrap().remove(k);
                } else {
                    next["prefs"][group][k] = prev.clone();
                }
                removed.push(format!("{group}.{k}"));
            }
        }
        let mut detach = None;
        if let Some(key) = owner["ui"]["id"].as_str() {
            if before["ui"]["id"] == key
                || before["schemes"]["bindings"]
                    .as_object()
                    .unwrap()
                    .values()
                    .any(|v| v["theme"] == key)
                || self
                    .files(key)
                    .ok()
                    .is_none_or(|files| themes::revision(key, &files) != owner["ui"])
            {
                kept.push(format!("ui.{key}"));
            } else {
                detach = Some(key);
                removed.push(format!("ui.{key}"));
            }
        }
        next["owners"].as_object_mut().unwrap().remove(id);
        let report = json!({"id":id,"removed":removed,"preserved":kept});
        if preview {
            if let Some(key) = detach {
                self.removable_ui(
                    None,
                    key,
                    owner["ui"]["revision"].as_str().context("invalid_ui")?,
                )?;
            }
            self.check_preset_state(&before, &next)?;
        } else {
            self.commit(false, |tx| {
                let mut saved = V::Null;
                if let Some(key) = detach {
                    let files = self.detach_ui(
                        tx,
                        key,
                        owner["ui"]["revision"].as_str().context("invalid_ui")?,
                    )?;
                    saved = json!({"id":key,"files":files});
                }
                self.stage_preset(tx, &before, &next)?;
                self.record(
                    tx,
                    json!({"preset":true,"before":before,"after":next,"removed":saved}),
                )
            })?;
        }
        Ok(report)
    }
    fn check_preset_state(&self, from: &V, to: &V) -> Result<()> {
        programs::check_book(&to["schemes"])?;
        collections::validate(&to["prefs"])?;
        let previous = plugin_source::directory(&self.home, from["plugins"].clone())
            .map_err(anyhow::Error::msg)?;
        let next = plugin_source::verified_directory(&self.home, to["plugins"].clone())
            .map_err(anyhow::Error::msg)?;
        self.validate_catalog(&previous, &next)?;
        self.preview_routes(&to["prefs"], &to["schemes"], &next)?;
        Ok(())
    }
    pub(super) fn restore_preset(
        &self,
        before: &V,
        after: &V,
        added: &V,
        removed: &V,
        replaced: &V,
        preview: bool,
    ) -> Result<V> {
        ensure!(
            self.preset_state()? == *after,
            operations::Failure("conflict")
        );
        if preview {
            self.check_preset_state(after, before)?;
            if let Some(key) = removed["id"].as_str() {
                ensure!(
                    themes::id(key)
                        && key.starts_with("studio-")
                        && !self.theme_dir(key).try_exists()?
                        && !self.home.join("themes").join(key).try_exists()?,
                    operations::Failure("conflict")
                );
                self.expand_ui(removed["files"].clone())?;
            }
            if let Some(key) = added["id"].as_str() {
                self.check_update(key, added["revision"].as_str().context("invalid_ui")?)?;
            }
            return Ok(V::Null);
        }
        self.commit(true, |tx| {
            if let Some(key) = removed["id"].as_str() {
                ensure!(
                    key.starts_with("studio-")
                        && themes::id(key)
                        && !self.theme_dir(key).try_exists()?
                        && !self.home.join("themes").join(key).try_exists()?,
                    operations::Failure("conflict")
                );
                let files = self.expand_ui(removed["files"].clone())?;
                self.stage_theme(tx, true, key, &files)?;
                self.stage_theme(tx, false, key, &files)?;
            }
            if replaced.is_object() {
                self.restore_theme(tx, replaced, added)?;
                if before["ui"]["id"] != after["ui"]["id"] {
                    let previous = before["ui"]["id"].as_str().context("invalid_ui")?;
                    let files = self.files(previous)?;
                    ensure!(
                        themes::revision(previous, &files) == before["ui"],
                        operations::Failure("conflict")
                    );
                    self.select(tx, previous, &files)?;
                }
            } else if let Some(key) = added["id"].as_str() {
                ensure!(key.starts_with("studio-") && themes::id(key), "invalid_ui");
                for (studio, root) in [(true, &self.home), (false, &self.base)] {
                    let dir = root.join("themes");
                    ensure!(
                        themes::revision(key, &Self::read_ui_dir(&dir.join(key))?) == *added,
                        operations::Failure("conflict")
                    );
                    tx.remove_theme(studio, key, &dir)?;
                }
                let previous = before["ui"]["id"].as_str().context("invalid_ui")?;
                let files = self.files(previous)?;
                ensure!(
                    themes::revision(previous, &files) == before["ui"],
                    operations::Failure("conflict")
                );
                self.select(tx, previous, &files)?;
            }
            self.stage_preset(tx, after, before)?;
            Ok(json!({"restored":true}))
        })
    }
}
