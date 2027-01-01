// The same catalog drives CLI, native key dispatch and worker discovery.
use super::*;
use inkflow_plugins::{catalog, diagnostics};
use plugin_source as project;
use programs::{hash, key, validate_jobs};

pub(super) const ID_PATTERN: &str = "^[a-z0-9_]{1,48}$";

pub(super) fn check_id(id: &V) -> Result<()> {
    ensure!(id.as_str().is_some_and(key), operations::Issue::new(
        "invalid_id", "id",
        "Use 1–48 lowercase ASCII letters, digits or underscores. Replace hyphens with underscores, e.g. nihao_greeting.",
    ).expected(json!({"type":"string","pattern":ID_PATTERN}), id));
    Ok(())
}

pub(super) fn check_revision(current: &str, supplied: &str) -> Result<()> {
    ensure!(current == supplied, operations::Issue::new(
        "conflict", "revision",
        "Plugin catalog changed. Review project list data.plugins, then preview again using data.plugins.revision. Do not reuse a previous preview_id.",
    ).expected(json!(current), &json!(supplied)));
    Ok(())
}

fn option_valid(spec: &V, name: &str, v: &V) -> bool {
    if spec["type"] == "device" {
        return v.as_str().is_some_and(|s| {
            s == "auto" || s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
        });
    }
    preferences::valid(spec, name, v)
}

// A null leaf means remove the override. Options, action keys and application
// bindings are sparse maps, so adjacent edits must remain independent.
fn plugin_delta(from: &V, to: &V) -> V {
    let mut out = json!({});
    for group in ["items", "enabled", "keys", "bindings", "options"] {
        let changed = group_diff(&from[group], &to[group]);
        if matches!(group, "items" | "enabled") {
            if !empty(&changed) {
                out[group] = changed;
            }
            continue;
        }
        let absent = json!({});
        for id in changed.as_object().unwrap().keys() {
            let patch = group_diff(
                from[group].get(id).unwrap_or(&absent),
                to[group].get(id).unwrap_or(&absent),
            );
            if !empty(&patch) {
                out[group][id] = patch;
            }
        }
    }
    out
}

fn restore(target: &mut V, expected: &V, patch: &V) -> Result<()> {
    let changes = patch.as_object().context("插件撤销记录无效")?;
    ensure!(
        expected
            .as_object()
            .is_some_and(|m| m.len() == changes.len()),
        "插件撤销记录不完整"
    );
    for (key, new) in changes {
        let old = expected.get(key).context("插件撤销记录不完整")?;
        ensure!(
            target.get(key).unwrap_or(&V::Null) == old,
            "revision_conflict 插件字段已修改 {key}"
        );
        if new.is_null() {
            target.as_object_mut().context("插件字段缺失")?.remove(key);
        } else {
            target[key] = new.clone();
        }
    }
    Ok(())
}

impl Store {
    fn encode_object(value: &V) -> Result<(Vec<u8>, V)> {
        let bytes = serde_json::to_vec(value)?;
        ensure!(
            bytes.len() <= project::PROJECT_LIMIT as usize,
            "插件项目或索引过大"
        );
        let meta =
            json!({"size":bytes.len(),"sha256":inkflow_project_data::resources::digest(&bytes)});
        Ok((bytes, meta))
    }
    pub(super) fn plugin_object(&self, value: &V) -> Result<V> {
        let (bytes, meta) = Self::encode_object(value)?;
        if inkflow_project_data::resources::verify(&self.home, &meta).is_ok() {
            return Ok(meta);
        }
        packages::stage(&self.home, bytes.as_slice())
    }
    // Inline Rune assets are opaque to the catalog. Keep them independently
    // addressable so a script edit reuses the same frame data.
    pub(super) fn store_project(&self, mut source: V, current: &V) -> Result<V> {
        let mut entry = Self::split_project(&mut source, current, |data| self.plugin_object(data))?;
        entry["install"] = current
            .get("install")
            .cloned()
            .unwrap_or_else(|| json!(hash(&json!([source["id"], timestamp().to_string()]))));
        Ok(entry)
    }
    pub(super) fn split_project(
        source: &mut V,
        current: &V,
        put: impl Fn(&V) -> Result<V>,
    ) -> Result<V> {
        let mut assets = json!({});
        if let Some(views) = source.get_mut("views").and_then(V::as_object_mut) {
            for (slot, view) in views {
                if let Some(data) = view
                    .as_object_mut()
                    .context("invalid_view")?
                    .remove("assets")
                {
                    if let Some(digest) = data["reuse"].as_str() {
                        let object = &current["assets"][slot];
                        ensure!(
                            object["sha256"] == digest,
                            "revision_conflict 视图素材已更新"
                        );
                        assets[slot] = object.clone();
                    } else {
                        assets[slot] = put(&data)?;
                    }
                }
            }
        }
        Ok(json!({"source":put(source)?,"assets":assets}))
    }
    pub(super) fn plugin_index(&self) -> Result<V> {
        ensure!(
            self.home.join(project::CATALOG).try_exists()?,
            "missing_snapshot"
        );
        Ok(project::index(&self.home, None)
            .map_err(anyhow::Error::msg)?
            .unwrap_or_else(
                || json!({"items":{},"enabled":{},"bindings":{},"keys":{},"options":{}}),
            ))
    }
    // Explicit audition runs in the playback host.
    pub(super) fn plugin_request(&self, cue: &V) -> Result<V> {
        use std::{
            process::{Command, Stdio},
            time::{Duration, Instant},
        };
        let executable = env::current_exe()?.with_file_name(if cfg!(windows) {
            "InkFlow-Plugins.exe"
        } else {
            "inkflow-plugins"
        });
        let mut cmd = Command::new(executable);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut output = tempfile::tempfile()?;
        let (action, input) = {
            let mut f = tempfile::tempfile()?;
            let bytes = serde_json::to_vec(cue)?;
            ensure!(bytes.len() <= 1048576, "invalid_sound");
            std::io::Write::write_all(&mut f, &bytes)?;
            f.rewind()?;
            ("--audition", Stdio::from(f))
        };
        let mut child = cmd
            .arg(action)
            .stdin(input)
            .stdout(output.try_clone()?)
            .stderr(Stdio::null())
            .spawn()
            .context("plugin_host_unavailable")?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait()? {
                ensure!(status.success(), "audition_unavailable");
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                std::thread::spawn(move || child.wait());
                bail!("audition_timeout");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        use std::io::Seek;
        output.rewind()?;
        Ok(serde_json::from_reader(std::io::BufReader::new(output))?)
    }
    pub fn retry_plugins(&self) -> Result<()> {
        let book = self.plugin_book()?;
        self.publish_plugin(&book, &book, &V::Null, None, false)?;
        self.wake_plugins()
    }
    fn wake_plugins(&self) -> Result<()> {
        // Rechecking unchanged content must wake observers even when the transaction
        // correctly elided an identical snapshot. Do not change its revision.
        std::fs::OpenOptions::new()
            .write(true)
            .open(self.home.join(project::CATALOG))?
            .set_modified(std::time::SystemTime::now())?;
        Ok(())
    }
    pub(super) fn plugin_book(&self) -> Result<V> {
        let index = {
            let _guard = self.lock()?;
            self.plugin_index()?
        };
        // Only immutable objects are accessed after the publication lock is released.
        project::directory(&self.home, index).map_err(anyhow::Error::msg)
    }
    // Caller already holds the publication lock.
    pub(super) fn locked_plugins(&self) -> Result<V> {
        project::directory(&self.home, self.plugin_index()?).map_err(anyhow::Error::msg)
    }
    fn lock_plugin(&self, expected: &V) -> Result<File> {
        let guard = self.lock()?;
        let current = self.plugin_index()?;
        if current != *expected {
            return Err(operations::Issue::new(
                "conflict", "revision",
                "Plugin catalog changed during publication. Review project list data.plugins and preview again with data.plugins.revision.",
            ).into());
        }
        Ok(guard)
    }
    fn plugin_capabilities(&self) -> V {
        let frontend = self.frontend();
        json!({"frontend":frontend.name(),"features":frontend.plugin_features(),
        "target":{"scope":"action","current":"unknown","view":["rune","auxiliary"],"preedit":"boolean","position":["verified","unknown"],"call":null},"events":project::EVENTS,"input":{"ops":["rewrite","recode","map","pass","consume","emit","provide","suggest","hide","pin","swap","annotate","replace","commit","document","reject_document","temporary","offer","predict","rank","view","accept","cancel","expand","review","block","confirm","writer","writer_job","no_learning","prefer","lexeme","button"],"limit":64,"activation":"local","maxAlternatives":8,"order":"local_priority",
        "extension":["actions","commands","initial","modes"],"conditions":["is","not","prefix","suffix","contains"],"arrayConditions":["is","prefix"],"scriptLimit":8,"scopeLimit":128,
        "document":{"fragmentBytes":65536,"alternatives":7,"network":"explicit_writer_job","events":["manual","change","before_save"],"workflow":["providers","jobs","before","after","materials","independent"],"targets":["local_draft","editor_selection"]},
        "prediction":{"native":{"modes":["exec","session"],"scope":"active_input_project"},"beforeCursor":{"ops":["predict","rank","prefer"],"min":1,"max":256,"unit":"unicode_scalar","snapshot":"composition_start","unavailable":""},"pool":{"min":1,"max":128},"compact":{"op":"rank","fields":["id","text","end"]},"evidence":{"op":"rank","fields":["score","match","segments","provider"]},"debounceMs":{"op":"rank","min":0,"max":100},"span":"utf8_bytes","mergedOrder":"rank","changes":["pin","hide","replace","annotate","accept"]},
        "confirmation":{"target":"input_session","maxBytes":56000,"previewChars":512,"async":"rewrite","taskDelivery":true},"learning":{"scope":"in_memory_per_focus","job":"prefer","feedback":"selected_id"}},"triggers":["hold","toggle","press"],"state":true,"playback":true,"imports":true,"publicCommandKeys":true,"batchPublish":true,"resourcePackages":true,"viewReload":true,"diagnostics":true,"websocket":{"schemes":["ws","wss"],"frameBytes":1048576,"queue":8},
        "channels":{"publish":["emit","share"],"invoke":["invoke","reply","finishCall","cancelCall"],"events":["plugin.event","plugin.state","action.call","action.done","action.failed","action.cancelled","channel.failed"]},
        "native":{"target":inkflow_plugins::native::target(),"modes":["exec","session"],"protocol":1,"upload":["upload","fetch","stage"],"surface":{"node":"imeSurface","input":if cfg!(windows){["bgra","d3d12"]}else{["bgra","dma_buf"]},"requiresRendererSupport":true}},"audio":{"formats":["wav","pcm16","float32"],"sampleRate":{"min":8000,"max":192000},
        "whole":true,"chunks":true,"bytes":"Uint8Array","encoding":["toBase64","toHex","TextEncoder"]},
        "http":{"body":["string","Uint8Array","ArrayBuffer","DataView","TypedArray"],"contentType":true,"audioRequestBytes":64<<20},
        "nativeWindows":themes::window_capabilities(),"views":{"task":frontend.task_view(),"window":"rune"}})
    }
    pub fn plugins(&self) -> Result<V> {
        let b = self.plugin_book()?;
        let connections = inkflow_plugins::connections(&self.work_path());
        let scope = diagnostics::coverage(&self.home);
        let items=b["items"].as_object().unwrap().iter().map(|(id,p)|json!({
            "id":id,"error":p["$error"],"blocked":project::selected(&b,id,"") && !project::enabled(&b,id,""),"name":p["name"],"enabled":b["enabled"][id]==true,"version":hash(p),"logicVersion":p["$logic"],"runtime":diagnostics::inspect(&self.home,p,&connections,false),"observerFailure":scope["$failures"][id],"matched":scope[id],"imports":p["imports"],"exports":p["exports"],
            "optionsOverride":b["options"][id],"actions":p["actions"],"extension":p["extension"],"channels":p["channels"],"keys":b["keys"][id],"events":p["events"],"input":p["input"],"options":p["options"],
            "settings":project::settings(&b,id)
        })).collect::<Vec<_>>();
        Ok(
            json!({"revision":project::revision(&b),"conflicts":self.binding_conflicts()?,"upstreamDropped":scope["$upstream"],"items":items,"bindings":b["bindings"],"capabilities":self.plugin_capabilities()}),
        )
    }
    pub fn plugin_diagnostics(&self) -> Result<V> {
        let b = self.plugin_book()?;
        let config = inkflow_plugins::connections(&self.work_path());
        let mut owners = json!({});
        let mut items = Vec::new();
        let scope = diagnostics::coverage(&self.home);
        let features = self.frontend().plugin_features();
        for (id, p) in b["items"].as_object().unwrap() {
            let mut runtime = diagnostics::inspect(&self.home, p, &config, true);
            if p["views"]["window"].is_object() {
                runtime["windowMemorySample"] =
                    inkflow_services::memory_sample(&self.home, &format!("window-{id}"));
            }
            for (_, r) in p["resources"].as_object().into_iter().flatten() {
                if let Some(key) = r["sha256"].as_str() {
                    if !owners[key].is_array() {
                        owners[key] = json!([]);
                    }
                    if !owners[key].as_array().unwrap().contains(&json!(id)) {
                        owners[key].as_array_mut().unwrap().push(json!(id));
                    }
                }
            }
            let missing = |key: &str| {
                p[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|k| !features.contains(&k.as_str().unwrap_or_default()))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let mut imports = json!({});
            for (alias, link) in p["imports"].as_object().into_iter().flatten() {
                let target = link["plugin"].as_str().unwrap_or_default();
                imports[alias] = json!({"project":target,"optional":link["optional"]==true,
                    "globalError":catalog::provider(&b,link,"").err(),"matched":scope[target]});
            }
            items.push(json!({"id":id,"error":p["$error"],"installed":true,"version":hash(p),"enabled":b["enabled"][id],
                "matched":scope[id],"imports":imports,"missingRequired":missing("requires"),"missingOptional":missing("optional"),"runtime":runtime}));
        }
        Ok(
            json!({"items":items,"upstreamDropped":scope["$upstream"],"observerFailures":scope["$failures"],"objects":owners,"capabilities":self.plugin_capabilities(),
            "guidance":diagnostics::guidance()}),
        )
    }
    pub fn plugin_read(&self, id: Option<&str>, assets: bool) -> Result<V> {
        let b = self.plugin_book()?;
        let id = id.context(operations::Issue::new("missing_field", "id", "Choose a plugin ID from project list."))?;
        check_id(&json!(id))?;
        let p = b["items"].get(id).context("插件未安装")?;
        if let Some(reason) = p["$error"].as_str() {
            bail!("plugin_unavailable {id} {reason}");
        }
        let mut source = if assets {
            project::complete(&self.home, p)
        } else {
            project::source(&self.home, p)
        }
        .map_err(anyhow::Error::msg)?;
        if !assets {
            for (slot, object) in p["$object"]["assets"].as_object().unwrap() {
                source["views"][slot]["assets"] = json!({"reuse":object["sha256"]});
            }
        }
        let mut result = json!({"revision":project::revision(&b),"native":inkflow_plugins::native::describe(p),"logicVersion":p["$logic"],"enabled":b["enabled"][id],"options":b["options"][id],"keys":b["keys"][id]});
        result["bindings"] = b["bindings"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(app, map)| map.get(id).map(|v| (app.clone(), v.clone())))
            .collect();
        result["plugin"] = source;
        Ok(result)
    }
    pub fn plugin_sdk(&self, part: &str) -> Result<V> {
        Ok(match part {
            "overview" => json!({"capabilities":self.plugin_capabilities(),
                "id_pattern":ID_PATTERN,
                "revision":"Start with project list data.plugins.revision. Each successful plugin commit returns data.revision for the next plugin catalog change.",
                "connections":"connection describe",
                "parts":["guide","types","native","example","writer"],
                "read":"Use project sdk with part for details. project read returns reusable view assets. Keep reuse unchanged on apply or pass include_assets=true to read all images."}),
            "example" => {
                operations::parse(include_bytes!("../../../sdk/plugin/examples/wording.json"))?
            }
            "writer" => {
                operations::parse(include_bytes!("../../../sdk/plugin/examples/editor.json"))?
            }
            "guide" => json!({"authoring":include_str!("../../../sdk/plugin/README.md")}),
            "types" => json!({"windowTypes":include_str!("../../../sdk/types.d.ts")}),
            "native" => themes::native_example(),
            _ => bail!("unknown_part"),
        })
    }
    pub(super) fn check_project(&self, p: &V, current: &V, static_only: bool) -> Result<()> {
        for k in p
            .as_object()
            .context(operations::Issue::new(
                "invalid_request",
                "$",
                "Supply a plugin object.",
            ))?
            .keys()
        {
            ensure!(
                matches!(
                    k.as_str(),
                    "id" | "name"
                        | "entry"
                        | "files"
                        | "actions"
                        | "events"
                        | "extension"
                        | "input"
                        | "channels"
                        | "settings"
                        | "options"
                        | "views"
                        | "services"
                        | "jobs"
                        | "resources"
                        | "workers"
                        | "sockets"
                        | "imports"
                        | "exports"
                        | "requires"
                        | "optional"
                ),
                operations::Issue::new(
                    "unknown_field",
                    operations::Issue::key("", k),
                    "Remove fields not declared by project sdk for plugins."
                )
            );
        }
        check_id(&p["id"])?;
        ensure!(
            p["name"].as_str().is_some_and(|s| !s.trim().is_empty()),
            operations::Issue::new("invalid_name", "name", "Supply a non-empty plugin name.")
        );
        for field in [
            "settings",
            "options",
            "views",
            "actions",
            "jobs",
            "resources",
            "workers",
            "sockets",
            "imports",
            "exports",
        ] {
            ensure!(
                p.get(field).is_none_or(V::is_object),
                operations::Issue::new("invalid_request", field, "Supply a JSON object.")
            );
        }
        ensure!(
            p["files"]
                .as_object()
                .is_some_and(|files| files.iter().all(|(k, v)| !k.is_empty() && v.is_string())),
            operations::Issue::new(
                "invalid_files",
                "files",
                "Provide a map of script names to source strings."
            )
        );
        ensure!(
            p.get("events")
                .is_none_or(|ev| ev.as_array().is_some_and(|l| l
                    .iter()
                    .all(|v| v.as_str().is_some_and(|s| project::EVENTS.contains(&s))))),
            operations::Issue::new(
                "invalid_event",
                "events",
                "Choose event names from the plugin SDK."
            )
        );
        if let Some(input) = p.get("input") {
            for r in project::pipeline::rules(p["id"].as_str().unwrap(), input).map_err(|_| {
                operations::Issue::new(
                    "invalid_input",
                    "input",
                    "Check each input rule operation and required fields in the plugin SDK.",
                )
            })? {
                if r.scripted() {
                    ensure!(
                        p["jobs"].get(&r.to).is_some(),
                        operations::Issue::new(
                            "missing_job",
                            "jobs",
                            "Declare the task referenced by the input rule."
                        )
                    );
                }
            }
        }
        catalog::validate_channels(p).map_err(anyhow::Error::msg)?;
        inkflow_project_data::extension::validate(p, true).map_err(operations::Failure)?;
        for group in ["actions", "commands"] {
            for (_, a) in p["extension"][group].as_object().into_iter().flatten() {
                if let Some(k) = a.get("key") {
                    validate_bindings(&json!({"extension":k}))
                        .context(operations::Failure("invalid_key"))?
                }
            }
        }
        for (name, a) in p["actions"].as_object().into_iter().flatten() {
            ensure!(
                key(name)
                    && matches!(a["trigger"].as_str(), Some("hold" | "toggle" | "press"))
                    && a["key"].is_string(),
                "无效动作 {name}"
            );
            validate_bindings(
                &json!({(format!("{}.{}",a["trigger"].as_str().unwrap(),name)):a["key"]}),
            )?;
        }
        for (name, spec) in p["options"].as_object().into_iter().flatten() {
            ensure!(
                key(name)
                    && spec["title"].is_string()
                    && option_valid(spec, name, &spec["default"])
                    && p["settings"]
                        .get(name)
                        .is_none_or(|v| option_valid(spec, name, v)),
                "无效选项 {name}"
            );
        }
        for kind in ["requires", "optional"] {
            if let Some(items) = p.get(kind) {
                for name in items.as_array().context("invalid_capabilities")? {
                    let feature = name.as_str().context("invalid_capability")?;
                    ensure!(key(feature), "invalid_capability");
                    ensure!(
                        kind != "requires"
                            || feature == "capture"
                            || self.frontend().plugin_features().contains(&feature),
                        "missing_capability {feature}"
                    );
                }
            }
        }
        packages::validate_refs(&self.home, p, !static_only)?;
        inkflow_plugins::native::validate(p).map_err(anyhow::Error::msg)?;
        for (name, socket) in p["sockets"].as_object().into_iter().flatten() {
            ensure!(
                key(name)
                    && socket["url"]
                        .as_str()
                        .is_some_and(inkflow_plugins::socket::valid_url)
                    && p["services"].get(name).is_none()
                    && socket.get("requiresConnection").is_none_or(V::is_boolean)
                    && socket
                        .get("timeout_ms")
                        .is_none_or(|v| v.as_u64().is_some_and(|n| (100..=30000).contains(&n))),
                "invalid_socket {name}"
            );
        }
        let rt = psychoscript::Runtime::make();
        if static_only {
            inkflow_plugins::check(p)
        } else {
            inkflow_plugins::prepare(p).map(|_| ())
        }
        .map_err(|_| operations::Issue::new("invalid_entry","entry","Check the entry file, imports, syntax and default export. Use project check on the plugin."))?;
        let jobs = inkflow_services::jobs(p).context("缺少任务脚本")?;
        validate_jobs(&jobs)?;
        for script in jobs["scripts"].as_object().unwrap().values() {
            rt.compile(script.as_str().unwrap())
                .map_err(|e| anyhow::anyhow!("任务编译失败 {e:?}"))?;
        }
        for (name, view) in p["views"].as_object().into_iter().flatten() {
            ensure!(
                matches!(name.as_str(), "task" | "window")
                    && ((name == "window")
                        == view["manifest"]["windows"]
                            .as_array()
                            .is_some_and(|a| !a.is_empty())),
                "视图类型错误 {name}"
            );
            if let Some(digest) = view["assets"]["reuse"].as_str() {
                ensure!(
                    view["assets"].as_object().is_some_and(|m| m.len() == 1),
                    "invalid_assets"
                );
                let object = &current["assets"][name];
                ensure!(
                    object["sha256"] == digest,
                    "revision_conflict 视图素材已更新"
                );
                // Retain no decoded input after validating this particular view.
                let data = inkflow_project_data::resources::read(
                    &self.home,
                    object,
                    project::PROJECT_LIMIT,
                )
                .map_err(anyhow::Error::msg)?;
                let assets = serde_json::from_slice(&data)?;
                drop(data);
                if static_only {
                    assets::plugin_view(&self.home, p, view, &assets)
                        .map_err(anyhow::Error::msg)?;
                } else {
                    self.check_view(p, view, &assets)?;
                }
            } else {
                if static_only {
                    assets::plugin_view(&self.home, p, view, &view["assets"])
                        .map_err(anyhow::Error::msg)?;
                } else {
                    self.check_view(p, view, &view["assets"])?;
                }
            }
        }
        Ok(())
    }

    pub fn configure_plugin(
        &self,
        revision: &str,
        edit: &V,
        preview: bool,
        remote: bool,
    ) -> Result<V> {
        let before = self.plugin_book()?;
        check_revision(&project::revision(&before), revision)?;
        let id = edit["id"].as_str().context(operations::Issue::new(
            "missing_field",
            "plugin.id",
            "Choose an installed plugin from project list.",
        ))?;
        let p = before["items"].get(id).context("插件未安装")?;
        let mut b = before.clone();
        ensure!(
            edit.as_object()
                .unwrap()
                .keys()
                .all(|k| matches!(k.as_str(), "id" | "options" | "keys")),
            "未知插件选项字段"
        );
        for group in ["options", "keys"] {
            let Some(patch) = edit.get(group) else {
                continue;
            };
            for (name, v) in patch.as_object().context("请提供选项映射")? {
                if v.is_null() && b[group][id].get(name).is_some() {
                    b[group][id].as_object_mut().unwrap().remove(name);
                    continue;
                }
                if group == "options" {
                    ensure!(
                        p["options"].get(name).is_some()
                            && (v.is_null() || option_valid(&p["options"][name], name, v)),
                        operations::Issue::new(
                            "invalid_option",
                            operations::Issue::key("plugin.options", name),
                            "Use project read to check the option type and allowed values."
                        )
                    );
                } else {
                    let trigger = if p["extension"]["actions"].get(name).is_some() {
                        "plugin"
                    } else if project::command(p, name) {
                        "command"
                    } else {
                        p["actions"][name]["trigger"]
                            .as_str()
                            .context("动作不存在")?
                    };
                    if !v.is_null() {
                        validate_bindings(&json!({(format!("{trigger}.{id}.{name}")):v}))?;
                    }
                }
                if v.is_null() {
                    if let Some(o) = b[group][id].as_object_mut() {
                        o.remove(name);
                    }
                } else {
                    b[group][id][name] = v.clone();
                }
            }
            if b[group][id].as_object().is_some_and(|o| o.is_empty()) {
                b[group].as_object_mut().unwrap().remove(id);
            }
        }
        if preview {
            self.validate_catalog(&before, &b)?;
            let mut index = project::references(&b);
            catalog::advance(&before, &b, &mut index);
            let (_, reference) = Self::encode_object(&index)?;
            let _guard = self.lock_plugin(&project::references(&before))?;
            self.publish_bindings(
                &mut Publication::default(),
                &self.prefs()?,
                Some((&b, &reference, &index["activation"])),
            )?;
            return Ok(
                json!({"revision":revision,"settings":project::settings(&b,id),"keys":b["keys"][id]}),
            );
        }
        self.publish_plugin(&before, &b, &V::Null, None, remote)
    }
    pub fn input_order(&self) -> Result<V> {
        let (revision, _, body) = project::snapshot(&self.home, None)
            .map_err(anyhow::Error::msg)?
            .context("missing_publication")?;
        let order: V = serde_json::from_str(
            body.lines()
                .find_map(|s| s.strip_prefix("priorities="))
                .context("missing_priorities")?,
        )?;
        Ok(json!({"revision":revision,"priorities":order}))
    }
    pub fn set_input_priority(
        &self,
        id: &str,
        priority: i64,
        expected: &str,
        preview: bool,
    ) -> Result<V> {
        let has_rules = self.plugin_book()?["items"][id].get("input").is_some();
        let _guard = self.lock()?;
        let mut current = self.input_order()?;
        ensure!(current["revision"] == expected, "revision_conflict");
        ensure!(
            (-1000..=1000).contains(&priority) && has_rules,
            "invalid_priority"
        );
        if preview {
            return Ok(json!({"id":id,"priority":priority}));
        }
        if current["priorities"][id] == priority {
            return Ok(current);
        }
        let before = current["priorities"].clone();
        current["priorities"][id] = json!(priority);
        self.commit(false, |tx| {
            self.record(
                tx,
                json!({"priority":true,"before":before,"after":current["priorities"]}),
            )?;
            tx.text("priorities", current["priorities"].to_string());
            Ok(())
        })?;
        self.input_order()
    }
    pub fn set_plugin(
        &self,
        id: &str,
        enabled: Option<bool>,
        app: Option<&str>,
        rev: &str,
        preview: bool,
    ) -> Result<V> {
        check_id(&json!(id))?;
        let before = self.plugin_book()?;
        check_revision(&project::revision(&before), rev)?;
        ensure!(before["items"].get(id).is_some(), "插件未安装");
        let mut b = before.clone();
        ensure!(
            enabled != Some(true) || before["items"][id].get("$error").is_none(),
            "project_unavailable"
        );
        if let Some(app) = app {
            ensure!(valid_app(app), "无效应用");
            if let Some(v) = enabled {
                b["bindings"][app][id] = json!(v);
            } else if let Some(o) = b["bindings"][app].as_object_mut() {
                o.remove(id);
            }
        } else {
            b["enabled"][id] = json!(enabled.context("请指定 enabled")?);
        }
        if preview {
            self.validate_catalog(&before, &b)?;
            return self.preview_selection(&self.book()?, &b);
        }
        self.publish_plugin(&before, &b, &V::Null, None, true)
    }
    fn prepare_batch(&self, sources: Vec<V>, preview: bool) -> Result<Vec<V>> {
        let mut versions = std::collections::HashMap::new();
        let mut sources = sources;
        let mut existing = None;
        for (i, p) in sources.iter_mut().enumerate() {
            // Resolve only an explicit reference to an earlier project in this
            // submission. Persist an exact digest, never a floating reference.
            if let Some(imports) = p.get_mut("imports").and_then(V::as_object_mut) {
                for link in imports.values_mut() {
                    if link["version"] == "batch" {
                        let id = link["plugin"].as_str().context(operations::Issue::new(
                            "invalid_import",
                            format!("plugins[{i}].imports.*.plugin"),
                            "Specify the provider plugin ID.",
                        ))?;
                        let exact: &String = versions.get(id).context(operations::Issue::new(
                            "batch_provider",
                            format!("plugins[{i}].imports.*.plugin"),
                            "Place the provider before this plugin in the batch.",
                        ))?;
                        link["version"] = json!(exact);
                    }
                }
            }
            if existing.is_none()
                && p["views"]
                    .as_object()
                    .is_some_and(|views| views.values().any(|v| v["assets"]["reuse"].is_string()))
            {
                existing = Some(self.plugin_index()?);
            }
            let current = &existing.as_ref().unwrap_or(&V::Null)["items"]
                [p["id"].as_str().unwrap_or_default()];
            self.check_project(p, current, preview).map_err(|err| {
                let prefix = format!("plugins[{i}]");
                match err.downcast::<operations::Issue>() {
                    Ok(mut issue) => {
                        issue.field = format!("{prefix}.{}", issue.field);
                        anyhow::Error::new(issue)
                    }
                    Err(e) => e.context(operations::PluginIndex(i)),
                }
            })?;
            let id = p["id"].as_str().unwrap().to_owned();
            ensure!(
                versions.insert(id, project::logic_digest(p)).is_none(),
                operations::Issue::new(
                    "duplicate_plugin",
                    format!("plugins[{i}].id"),
                    "Use each plugin ID once per batch."
                )
            );
        }
        drop(existing);
        Ok(sources)
    }
    pub(super) fn preview_batch(
        &self,
        sources: Vec<V>,
        activate: bool,
        revision: &str,
        shortcuts: Option<V>,
    ) -> Result<V> {
        let before = self.plugin_book()?;
        check_revision(&project::revision(&before), revision)?;
        let mut next = before.clone();
        let mut changes = vec![];
        for mut p in self.prepare_batch(sources, true)? {
            let id = p["id"].as_str().unwrap().to_owned();
            let current = &before["items"][&id]["$object"];
            let mut risk = operations::risk(&p);
            if activate || next["enabled"].get(&id).is_none() {
                next["enabled"][&id] = json!(activate);
            }
            risk["enabled"] = next["enabled"][&id].clone();
            risk["update"] = json!(!current.is_null());
            let mut entry =
                Self::split_project(&mut p, current, |v| Ok(Self::encode_object(v)?.1))?;
            entry["install"] = current["install"].clone();
            next["items"][id] = project::summarize(p, entry).map_err(anyhow::Error::msg)?;
            changes.push(risk);
        }
        let affected = self.validate_catalog(&before, &next)?;
        let link = shortcuts
            .map(|v| json!({"patch":{"shortcuts":v}}))
            .unwrap_or_default();
        let (prefs, _) = self.linked_shortcuts(&link, false, true)?;
        let routing = self.preview_routes(&prefs, &self.book()?, &next)?;
        Ok(json!({"changes":changes,"affected":affected,"activate":activate,"routing":routing}))
    }
    pub(super) fn drop_plugin(b: &mut V, id: &str) -> Result<()> {
        ensure!(b["items"].get(id).is_some(), "插件未安装");
        for k in ["items", "enabled", "options", "keys"] {
            b[k].as_object_mut().unwrap().remove(id);
        }
        for a in b["bindings"].as_object_mut().unwrap().values_mut() {
            a.as_object_mut().unwrap().remove(id);
        }
        Ok(())
    }
    pub fn change_plugins(
        &self,
        sources: Vec<V>,
        activate: bool,
        remove: Option<&str>,
        revision: &str,
        shortcuts: Option<V>,
    ) -> Result<V> {
        ensure!(remove.is_some() || !sources.is_empty(), "empty_batch");
        let sources = self.prepare_batch(sources, false)?;
        let before = self.plugin_book()?;
        check_revision(&project::revision(&before), revision)?;
        let mut b = before.clone();
        for p in sources {
            let id = p["id"].as_str().unwrap().to_owned();
            if activate || b["enabled"].get(&id).is_none() {
                b["enabled"][&id] = json!(activate);
            }
            let entry = self.store_project(p, &before["items"][&id]["$object"])?;
            b["items"][&id] =
                project::metadata(&self.home, &id, entry).map_err(anyhow::Error::msg)?;
            for asset in b["items"][&id]["$object"]["assets"]
                .as_object()
                .context("invalid_assets")?
                .values()
            {
                inkflow_project_data::resources::verify(&self.home, asset)
                    .map_err(anyhow::Error::msg)?;
            }
        }
        if let Some(id) = remove {
            Self::drop_plugin(&mut b, id)?;
        }
        let link = shortcuts
            .map(|s| json!({"patch":{"shortcuts":s}}))
            .unwrap_or_default();
        self.publish_plugin(&before, &b, &link, None, true)
    }
    pub(super) fn undo_plugin(&self, action: &V, remote: bool, preview: bool) -> Result<V> {
        let (before, after, linked) = (&action["before"], &action["after"], &action["linked"]);
        let current = self.plugin_book()?;
        let mut index = project::references(&current);
        for (group, patch) in before.as_object().context("撤销记录无效")? {
            match group.as_str() {
                "items" | "enabled" => restore(&mut index[group], &after[group], patch)?,
                "options" | "keys" | "bindings" => {
                    for (id, fields) in patch.as_object().context("撤销字段无效")? {
                        restore(&mut index[group][id], &after[group][id], fields)?;
                        if empty(&index[group][id]) {
                            index[group].as_object_mut().unwrap().remove(id);
                        }
                    }
                }
                _ => bail!("撤销字段无效"),
            }
        }
        let restored = project::directory(&self.home, index).map_err(anyhow::Error::msg)?;
        for (id, source) in restored["items"].as_object().unwrap() {
            if current["items"][id] != *source {
                let restored = project::complete(&self.home, source).map_err(anyhow::Error::msg)?;
                if preview {
                    packages::validate(&self.home, &restored).context(operations::Issue::new(
                        "missing_resource",
                        "history",
                        "Restore the referenced plugin resources before undo.",
                    ))?;
                }
                self.check_project(&restored, &V::Null, preview)?;
            }
        }
        if preview {
            self.validate_catalog(&current, &restored)?;
            let (prefs, _) = self.linked_shortcuts(linked, true, remote)?;
            ensure!(
                !action["priorities"].is_object()
                    || self.input_order()?["priorities"] == action["retained"],
                operations::Failure("conflict")
            );
            return self.preview_routes(&prefs, &self.book()?, &restored);
        }
        self.publish_plugin(&current, &restored, linked, Some(action), remote)
    }
    pub(super) fn validate_catalog(&self, before: &V, after: &V) -> Result<Vec<V>> {
        let mut affected = vec![];
        for (id, p) in after["items"].as_object().unwrap() {
            for (name, link) in p["imports"].as_object().into_iter().flatten() {
                for app in std::iter::once("").chain(
                    after["bindings"]
                        .as_object()
                        .unwrap()
                        .keys()
                        .map(String::as_str),
                ) {
                    if let Err(reason) = catalog::provider(after, link, app)
                        && (project::selected(after, id, app) || reason == "dependency_missing")
                        && (before["items"][id]["imports"][name] != *link
                            || catalog::provider(before, link, app).is_ok()
                            || !project::enabled(before, id, app)
                            || reason == "dependency_missing")
                    {
                        affected.push(json!({"caller":id,"import":name,"provider":link["plugin"],"application":app,"reason":reason}));
                    }
                }
            }
        }
        if let Err(e) = catalog::validate_change(before, after) {
            let (code, next) = match e.split_whitespace().next() {
                Some("dependency_missing") => (
                    "dependency_missing",
                    "Install the provider first, or remove its consumers before removing it.",
                ),
                Some("dependency_disabled") => (
                    "dependency_disabled",
                    "Enable the provider for every application using its consumer.",
                ),
                Some("dependency_version") => (
                    "dependency_version",
                    "Update the import to the provider logicVersion from project list.",
                ),
                Some("dependency_cycle") => (
                    "dependency_cycle",
                    "Remove circular imports between plugins.",
                ),
                Some("export_missing") => (
                    "export_missing",
                    "Choose a job exported by the provider in project read.",
                ),
                _ => (
                    "invalid_catalog",
                    "Check plugin imports, exports and channel declarations against project sdk.",
                ),
            };
            bail!(operations::Issue::new(code, "plugins.*.imports", next));
        }
        for group in ["options", "keys"] {
            for (id, values) in after[group].as_object().unwrap() {
                let source = &after["items"][id];
                for (name, v) in values.as_object().context("无效插件设置")? {
                    if source.get("$error").is_some() && before[group][id][name] == *v {
                        continue;
                    }
                    if group == "keys" {
                        let trigger = if source["extension"]["actions"].get(name).is_some() {
                            "plugin"
                        } else if project::command(source, name) {
                            "command"
                        } else {
                            source["actions"][name]["trigger"]
                                .as_str()
                                .with_context(|| format!("revision_conflict {group}.{id}.{name}"))?
                        };
                        validate_bindings(&json!({(format!("{trigger}.{id}.{name}")):v}))?;
                    } else {
                        ensure!(
                            option_valid(&source["options"][name], name, v),
                            "revision_conflict {group}.{id}.{name}"
                        );
                    }
                }
            }
        }
        for scope in after["bindings"].as_object().unwrap().values() {
            ensure!(
                scope
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|id| after["items"].get(id).is_some()),
                "revision_conflict 应用绑定已修改"
            );
        }
        for (id, source) in after["items"].as_object().unwrap() {
            let newly_selected = std::iter::once("")
                .chain(
                    after["bindings"]
                        .as_object()
                        .unwrap()
                        .keys()
                        .map(String::as_str),
                )
                .chain(
                    before["bindings"]
                        .as_object()
                        .unwrap()
                        .keys()
                        .map(String::as_str),
                )
                .any(|app| {
                    project::selected(after, id, app) && !project::selected(before, id, app)
                });
            if before["items"][id] == *source && !newly_selected {
                continue;
            }
            if inkflow_project_data::voice::uses(source)
                && inkflow_project_data::voice::selected(after, id)
            {
                ensure!(
                    inkflow_project_data::voice::ready(self.active_root(), true),
                    operations::Failure("voice_required")
                );
            }
            ensure!(source.get("$error").is_none(), "project_unavailable {id}");
            for cap in source["requires"].as_array().into_iter().flatten() {
                ensure!(
                    cap == "capture"
                        || self
                            .frontend()
                            .plugin_features()
                            .contains(&cap.as_str().unwrap_or_default()),
                    "missing_capability {id} {cap}"
                );
            }
        }
        Ok(affected)
    }
    fn publish_plugin(
        &self,
        before: &V,
        after: &V,
        link: &V,
        history: Option<&V>,
        remote: bool,
    ) -> Result<V> {
        let affected = self.validate_catalog(before, after)?;
        let old = project::references(before);
        let mut index = project::references(after);
        catalog::advance(before, after, &mut index);
        let entry = self.plugin_object(&index)?;
        let _guard = self.lock_plugin(&old)?;
        if let Some(expected) = history {
            ensure!(
                self.history()?.last() == Some(expected),
                "revision_conflict 撤销记录已变化"
            );
        }
        let undo = history.is_some();
        let (prefs, inverse) = self.linked_shortcuts(link, undo, remote)?;
        let priorities = self.input_order()?["priorities"].clone();
        let mut retained = priorities.clone();
        retained
            .as_object_mut()
            .unwrap()
            .retain(|id, _| index["items"].get(id).is_some());
        let result=self.commit(undo, |tx| {
            if let Some(h)=history && h["priorities"].is_object(){
                ensure!(priorities==h["retained"],operations::Failure("conflict"));
                tx.text("priorities",h["priorities"].to_string());
            }
            self.publish_bindings(tx,&prefs,Some((after,&entry,&index["activation"])))?;
            if !empty(&inverse) { tx.json("bindings.json",&json!({"overrides":prefs["shortcuts"]})); }
            if remote && !undo && (old != index || !empty(&inverse) || !self.delivery.is_null()) {
                self.record(tx,json!({"plugin":true,"priorities":if priorities!=retained{Some(&priorities)}else{None},"retained":retained,"before":plugin_delta(&index,&old),
                    "after":plugin_delta(&old,&index),"linked":inverse}))?;
            }
            Ok(json!({"enabled":after["enabled"],"revision":project::digest_json(&index),
                "revision_scope":"plugins",
                "next":"Use this data.revision for the next plugin catalog change, including remove. If state may have changed, refresh project list data.plugins.revision.",
                "bindings":after["bindings"],"affected":affected}))
        })?;
        if before != after && old == index {
            self.wake_plugins()?;
        }
        Ok(result)
    }
}
