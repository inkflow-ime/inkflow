//! Only synthetic, explicitly selected inputs enter this session.
use super::*;
use inkflow_project_data::{digest_json, resources, schemes as api};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Simulation {
    /// Set exactly one of id, path (directory or scheme ZIP), scheme (inline source).
    id: Option<String>,
    path: Option<PathBuf>,
    scheme: Option<V>,
    /// Optional digest from project check. Refuse a changed scheme or single synthetic event target.
    digest: Option<String>,
    /// An alternative to the scheme selectors. Static preset file or directory.
    preset: Option<PathBuf>,
    /// Local plugin source directories, project.json or ZIP files.
    #[serde(default)]
    plugin_paths: Vec<PathBuf>,
    /// Installed plugin IDs. Only sources and declared objects are copied.
    #[serde(default)]
    plugin_ids: Vec<String>,
    /// Temporary local order overrides, keyed by participating plugin ID, -1000 to 1000.
    #[serde(default)]
    priorities: std::collections::BTreeMap<String, i64>,
    /// Text shorthand for synthetic input.
    text: Option<String>,
    /// Each entry is one character or exactly one of chord, key, position or select.
    events: Option<Vec<V>>,
    /// Temporary explicit shortcut overrides for this isolated session.
    shortcuts: Option<std::collections::BTreeMap<String, String>>,
    /// Temporary option values declared by this scheme.
    values: Option<V>,
    application: Option<String>,
    settings: Option<V>,
    /// Complete synchronous input plugins. No installed observers or services are contacted.
    #[serde(default)]
    plugins: Vec<V>,
    #[serde(default)]
    execute: bool,
    /// Run candidate jobs from the supplied plugins, using only temporary objects.
    #[serde(default)]
    tasks: bool,
    #[serde(default)]
    native: bool,
    #[serde(default)]
    network: bool,
    before_cursor: Option<String>,
    /// Instead of keys, deliver one subscribed synthetic event to one explicit plugin.
    event: Option<V>,
    /// Explicitly dispatch one proposed local sound. Does not verify audibility.
    #[serde(default)]
    audition: bool,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    trace: bool,
}

impl Store {
    pub(super) fn import_trial_plugin(&self, original: &Store, path: &Path) -> Result<V> {
        let p = if path.extension().is_some_and(|s| s == "zip") {
            let (p, files) = packages::plugin_package(path)?;
            for data in files.values() {
                packages::stage(&self.home, &data[..])?;
            }
            p
        } else {
            let file = if path.is_dir() {
                path.join("project.json")
            } else {
                path.to_owned()
            };
            ensure!(file.symlink_metadata()?.is_file(), "invalid_source");
            operations::parse(read(&file, inkflow_project_data::PROJECT_LIMIT)?.as_bytes())?
        };
        self.trial_dependencies(original, &p)?;
        self.check_project(&p, &V::Null, true)?;
        Ok(p)
    }
    fn trial_dependencies(&self, original: &Store, p: &V) -> Result<()> {
        for meta in p["resources"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .chain(inkflow_project_data::schemes::TABLES.iter().filter_map(|k| p.get(*k)))
        {
            if resources::verify(&self.home, meta).is_err() {
                let path = resources::verify(&original.home, meta).map_err(anyhow::Error::msg)?;
                packages::stage_checked(&self.home, File::open(path)?, meta["sha256"].as_str())?;
            }
        }
        Ok(())
    }
    pub(super) fn simulate(&self, mut a: Simulation) -> Result<V> {
        let tmp = tempfile::tempdir()?;
        let work = tmp.path().join("work");
        fs::create_dir(&work)?;
        let home = resources::home(&work);
        let mut sandbox = self.clone();
        sandbox.home = home.to_owned();
        let mut packs = V::Null;
        let mut preset_digest = V::Null;
        if let Some(path) = a.preset {
            ensure!(
                a.scheme.is_none() && a.path.is_none() && a.id.is_none() && a.event.is_none(),
                "invalid_preset"
            );
            let preset = crate::preset::read_source(&path)?;
            self.inspect_preset(&preset)?;
            preset_digest = json!(digest_json(&preset));
            a.scheme = Some(preset.get("scheme").context("missing_scheme")?.clone());
            if let Some(rows) = preset["plugins"].as_array() {
                a.plugins.extend(rows.iter().cloned())
            }
            let mut settings = preset.get("settings").cloned().unwrap_or(json!({}));
            if let Some(extra) = a.settings {
                settings
                    .as_object_mut()
                    .unwrap()
                    .extend(extra.as_object().context("invalid_settings")?.clone());
            }
            a.settings = Some(settings);
            packs = preset["packs"].clone();
        }
        ensure!(
            a.plugin_paths.len() + a.plugin_ids.len() + a.plugins.len() <= 32,
            "plugin_limit"
        );
        for path in a.plugin_paths {
            a.plugins.push(sandbox.import_trial_plugin(self, &path)?)
        }
        for id in a.plugin_ids {
            a.plugins
                .push(self.plugin_read(Some(&id), true)?["plugin"].clone())
        }
        for plugin in &a.plugins {
            sandbox.trial_dependencies(self, plugin)?;
        }
        ensure!(!a.tasks || a.execute, "execution_required");
        ensure!(!a.native && !a.network || a.tasks, "tasks_required");
        ensure!(
            a.before_cursor
                .as_ref()
                .is_none_or(|s| s.len() <= 1024 && !s.contains('\0')),
            "invalid_context"
        );
        ensure!(
            !a.audition || a.event.is_some(),
            operations::Failure("invalid_request")
        );
        if let Some(mut event) = a.event {
            ensure!(
                a.execute
                    && !a.private
                    && a.plugins.len() == 1
                    && a.scheme.is_none()
                    && a.id.is_none()
                    && a.path.is_none()
                    && a.text.is_none()
                    && a.events.is_none(),
                "invalid_event"
            );

            let p = &a.plugins[0];
            ensure!(
                a.digest.is_none_or(|expected| expected == digest_json(p)),
                operations::Failure("conflict")
            );
            sandbox.check_project(p, &V::Null, true)?;
            ensure!(
                p["events"]
                    .as_array()
                    .is_some_and(|list| list.contains(&event["type"])),
                "not_subscribed"
            );
            let id = p["id"].as_str().context("missing_id")?;
            event["settings"] = inkflow_plugins::project::settings(&json!({"items":{(id):p}}), id);
            event["state"] = json!({});
            let (mut vm, root) = inkflow_plugins::prepare(p).map_err(anyhow::Error::msg)?;
            let response = vm
                .enter(|ctx| {
                    let f = ctx.get_root(root)?;
                    let data = ctx.string(&event.to_string());
                    let value = ctx.call(f, psychoscript::Val::undefined(), &[data]).ok()?;
                    let text = ctx.text(value)?;
                    if text.len() > 65536 {
                        return None;
                    }
                    serde_json::from_str::<V>(&text).ok().filter(V::is_object)
                })
                .ok()
                .flatten()
                .context("event_failed")?;
            let audition = a.audition && response.get("play").is_some();
            if audition {
                self.plugin_request(
                    &json!({"cue":response["play"],"resources":p["resources"],"home":sandbox.home}),
                )?;
            }
            return Ok(
                json!({"digest":digest_json(p),"dispatched":true,"effects_applied":audition,"audio_dispatched":audition,"proposals":response.as_object().unwrap().keys().collect::<Vec<_>>()}),
            );
        }
        let mut source = match (a.id, a.path, a.scheme) {
            (Some(id), None, None) => self.program_read(&id, None)?["source"].clone(),
            (None, Some(path), None) => {
                let package = self.source_scheme(&path)?;
                package.stage(&home)?;
                package.manifest
            }
            (None, None, Some(source)) => {
                ensure!(
                    source.is_object(),
                    operations::Issue::new(
                        "invalid_scheme",
                        "scheme",
                        "Supply an inline source object. Use id for an installed scheme."
                    )
                );
                source
            }
            _ => bail!("select_one_scheme"),
        };
        self.validate_manifest(&source)?;
        ensure!(
            a.execute || source.get("module").is_none(),
            "execution_required"
        );
        let id = source["id"].as_str().context("invalid_id")?.to_owned();
        for name in inkflow_project_data::schemes::TABLES {
            if let Some(meta) = source.get(name)
                && resources::verify(&home, meta).is_err()
            {
                let path = resources::verify(&self.home, meta).map_err(anyhow::Error::msg)?;
                packages::stage(&home, File::open(path)?)?;
            }
        }
        let mut prefs = DEFAULT.clone();
        prefs["shortcuts"] = json!(a.shortcuts.unwrap_or_default());
        validate_keys(&prefs["shortcuts"])?;
        for name in prefs["shortcuts"].as_object().unwrap().keys() {
            ensure!(
                self.frontend().supports("shortcuts", name),
                operations::Failure("unsupported")
            );
            if extension_key(name) {
                let action = name
                    .strip_prefix(&format!("scheme.{id}."))
                    .and_then(|name| source["extension"]["actions"].get(name));
                ensure!(action.is_some(), operations::Failure("unknown_action"));
            }
        }
        if !packs.is_null() {
            prefs["packs"] = packs;
        }
        if let Some(fields) = a.settings {
            for (k, v) in fields.as_object().context("invalid_settings")? {
                ensure!(
                    matches!(
                        k.as_str(),
                        "count"
                            | "learning"
                            | "split"
                            | "mixed"
                            | "chinese"
                            | "inline"
                            | "output_script"
                    ) && valid(k, v),
                    "invalid_setting"
                );
                prefs["settings"][k] = v.clone();
            }
        }
        prefs["settings"]["scheme"] = json!(id);
        let digest = digest_json(&source);
        ensure!(
            a.digest.is_none_or(|expected| expected == digest),
            operations::Failure("conflict")
        );
        let mut book = json!({"items":{},"bindings":{}});
        if let Some(stock) = schemes::find(&id) {
            ensure!(stock == &source, "reserved_id");
        } else {
            source["version"] = json!(digest);
            book["items"][&id] = source.clone();
        }
        if let Some(values) = a.values {
            api::effective_values(&source, &values).map_err(operations::Failure)?;
            book["bindings"][a.application.as_deref().unwrap_or_default()] =
                json!({"scheme":id,"values":values});
        }
        let mut input = Self::input_text(&prefs, &book);
        let mut plugins = json!({"items":{},"enabled":{},"bindings":{},"options":{},"keys":{}});
        ensure!(a.plugins.len() <= 32, "plugin_limit");
        let digests = a.plugins.iter().map(digest_json).collect::<Vec<_>>();
        let mut skipped = vec![];
        for mut plugin in a.plugins {
            sandbox.check_project(&plugin, &V::Null, true)?;
            let name = plugin["id"].as_str().context("invalid_id")?.to_string();
            ensure!(plugins["items"].get(&name).is_none(), "duplicate_plugin");
            if let Some(list) = plugin.get("input") {
                let rules = inkflow_project_data::pipeline::rules(&name, list)
                    .map_err(anyhow::Error::msg)?;
                if rules.iter().any(|r| r.scripted()) {
                    if !a.tasks || a.private {
                        let rows = list
                            .as_array()
                            .unwrap()
                            .iter()
                            .zip(&rules)
                            .filter(|(_, r)| !r.scripted())
                            .map(|(v, _)| v.clone())
                            .collect::<Vec<_>>();
                        skipped.push(name.clone());
                        plugin["input"] = json!(rows);
                    } else {
                        ensure!(
                            a.native || plugin.get("workers").is_none(),
                            "native_access_required"
                        );
                        ensure!(
                            a.network || plugin.get("services").is_none(),
                            "network_access_required"
                        );
                    }
                }
            }
            plugins["enabled"][&name] = json!(true);
            let entry = Store::split_project(&mut plugin, &V::Null, |v| {
                packages::stage(&home, serde_json::to_vec(v)?.as_slice())
            })?;
            plugins["items"][name] =
                inkflow_project_data::view::summarize(plugin, entry).map_err(anyhow::Error::msg)?;
        }
        inkflow_plugins::catalog::validate(&plugins).map_err(anyhow::Error::msg)?;
        let (mut pipeline, extensions) = self.routes(&input, &plugins, &prefs["shortcuts"])?;
        ensure!(
            a.priorities
                .iter()
                .all(|(id, n)| plugins["items"][id]["input"].is_array()
                    && (-1000..=1000).contains(n)),
            operations::Failure("invalid_request")
        );
        Self::order_pipeline(&mut pipeline, &json!(a.priorities))?;
        input += &format!("pipeline={pipeline}\nextensions={extensions}\n");
        let mut events = match (a.text, a.events) {
            (Some(s), None) if !s.chars().any(char::is_control) => {
                s.chars().map(|c| json!(c)).collect()
            }
            (None, Some(list)) => list,
            _ => bail!("select_text_or_events"),
        };
        ensure!((1..=256).contains(&events.len()), "invalid_events");
        for (i, e) in events.iter_mut().enumerate() {
            let invalid = || {
                operations::Issue::new(
                    "invalid_event",
                    format!("events[{i}]"),
                    "Use one printable character or one of key, position, select (0–31) or chord with valid modifiers.",
                )
            };
            if let Some(s) = e.as_str() {
                ensure!(
                    s.chars().count() == 1 && !s.chars().any(char::is_control),
                    invalid()
                );
                continue;
            }
            let obj = e.as_object().with_context(invalid)?;
            ensure!(
                obj.keys().all(|k| matches!(
                    k.as_str(),
                    "key" | "flags" | "position" | "select" | "delivery" | "chord"
                )) && ["key", "position", "select", "chord"]
                    .iter()
                    .filter(|k| obj.contains_key(**k))
                    .count()
                    == 1
                    && obj.get("key").is_none_or(|n| matches!(
                        n.as_u64(),
                        Some(
                            32..=126
                            | 256..=267
                            | 289..=294
                            | 296
                            | 312..=313
                            | 0x10000a0..=0x110ffff,
                        )
                    ))
                    && obj.get("position").is_none_or(|v| v
                        .as_u64()
                        .is_some_and(|n| api::positions().any(|(i, _)| u64::from(i) == n)))
                    && obj
                        .get("select")
                        .is_none_or(|v| matches!(v.as_u64(), Some(0..=31)))
                    && obj
                        .get("flags")
                        .is_none_or(|v| matches!(v.as_u64(), Some(0..=65535)))
                    && obj
                        .get("delivery")
                        .is_none_or(|v| v == "failed" || v == "success"),
                invalid()
            );
            if let Some(chord) = e.get("chord") {
                ensure!(
                    e.get("flags").is_none(),
                    operations::Failure("invalid_request")
                );
                let chord = chord.as_str().context(operations::Failure("invalid_key"))?;
                let (code, plain, native, shift) = routes::probe_key(chord)?;
                e["code"] = json!(code);
                e["plain"] = json!(plain);
                e["fallback"] = json!(native);
                e["flags"] = json!(u32::from(shift));
            }
        }
        ensure!(
            a.application.as_deref().is_none_or(valid_app),
            "invalid_application"
        );
        let mut out=self.run_dictionary(json!({"action":"scheme_trial","input":input,"events":events,"private":a.private,"tasks":a.tasks,"before":a.before_cursor,"application":a.application,"trace":a.trace}),&work)?;
        out["plugin_digests"] = json!(digests);
        out["preset_digest"] = preset_digest;
        out["skipped_tasks"] = json!(skipped);
        out["digest"] = json!(digest);
        out["input_digest"] = json!(resources::digest(input.as_bytes()));
        if a.trace {
            let plan = api::Plan::resolve(&source).map_err(anyhow::Error::msg)?;
            let selected = pipeline
                .get(a.application.as_deref().unwrap_or(""))
                .unwrap_or(&pipeline[""]);
            let rules =
                inkflow_project_data::pipeline::compile(selected).map_err(anyhow::Error::msg)?;
            out["order"] = json!(
                rules
                    .iter()
                    .map(|r| json!({"owner":r.owner,"action":r.action,"order":r.order}))
                    .collect::<Vec<_>>()
            );
            out["assembly"] = json!({"parser":format!("{:?}",plan.parser),"sources":format!("{:?}",plan.sources),"scoring":format!("{:?}",plan.score),"search":format!("{:?}",plan.search),"module":source.get("module").is_some(),"rules":selected.as_object().map(|o|o.keys().collect::<Vec<_>>())});
        }
        Ok(out)
    }
}
