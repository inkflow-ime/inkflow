use super::*;
use crate::{Frontend, GROUPS, packages, plugin_source};
use anyhow::{Context, Result, bail, ensure};
use inkflow_project_data::{digest_json, resources};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct Failure(pub &'static str);
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Failure {}

// serde_json::Value accepts duplicate keys. Reject duplicates before normalization,
// including nested maps in project sources and service headers.
struct Unique(V);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Unique;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut m: M) -> Result<Unique, M::Error> {
                let mut out = serde_json::Map::new();
                while let Some((k, v)) = m.next_entry::<String, Unique>()? {
                    if out.insert(k, v.0).is_some() {
                        return Err(serde::de::Error::custom("duplicate_key"));
                    }
                }
                Ok(Unique(V::Object(out)))
            }
            fn visit_seq<S: serde::de::SeqAccess<'de>>(self, mut s: S) -> Result<Unique, S::Error> {
                let mut out = Vec::new();
                while let Some(v) = s.next_element::<Unique>()? {
                    out.push(v.0)
                }
                Ok(Unique(V::Array(out)))
            }
            fn visit_unit<E>(self) -> Result<Unique, E> {
                Ok(Unique(V::Null))
            }
            fn visit_str<E>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_bool<E>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
        }
        d.deserialize_any(Visitor)
    }
}
pub fn parse(bytes: &[u8]) -> Reply {
    let v = serde_json::from_slice::<Unique>(bytes)?.0;
    ensure!(v.is_object(), Failure("invalid_request"));
    Ok(v)
}

macro_rules! request {
    ($name:ident {$($k:ident:$t:ty),*})=>{
        #[derive(Deserialize,JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub(super) struct $name {$(pub(super) $k:$t),*}
    }
}
request!(Query{group:String,key:Option<String>});
request!(Backup { profile: V });
#[derive(Deserialize, JsonSchema, Default, Clone, Copy)]
#[serde(rename_all = "lowercase")]
#[repr(u32)]
pub(super) enum Field {
    #[default]
    Text,
    Terminal,
    Address,
    Number,
    Private,
}
unsafe extern "C" {
    fn inkflow_mode(
        policy: *const std::ffi::c_char,
        field: u32,
        memory: u32,
        smart: bool,
        remember: bool,
        direct: bool,
    ) -> u32;
}
request!(Application{application:String,class:Option<String>,title:Option<String>,field:Option<Field>,
    chord:Option<String>,composing:Option<bool>,candidates:Option<bool>,tool:Option<bool>,url:Option<bool>,
    modes:Option<std::collections::BTreeMap<String,bool>>});
request!(Dictionary {
    path: PathBuf,
    name: String,
    action: String
});
request!(Clear{target:String,application:Option<String>,plugin:Option<String>,scope:Option<String>});
request!(Sharing{ids:Vec<String>,join:bool,revision:String});
request!(Priority {
    id: String,
    priority: i64,
    revision: String
});
request!(Source{kind:Kind,path:Option<PathBuf>,id:Option<String>,digest:Option<String>,application:Option<String>});
request!(Digest { sha256: String });
request!(Object {
    sha256: String,
    size: u64
});
request!(Import {
    path: PathBuf,
    sha256: String,
    size: u64
});
request!(Fetch {
    url: String,
    sha256: String,
    size: u64
});
request!(Endpoint {
    plugin: String,
    service: String
});
request!(Credentials{plugin:String,service:String,headers:Option<BTreeMap<String,String>>,backup:Option<PathBuf>});
request!(Save {
    id: String,
    revision: String,
    text: String
});
request!(SavedDraft{id:String,revision:String,start:usize,end:usize,options:Option<V>});
request!(TrialDraft{text:String,plugin_paths:Vec<PathBuf>,options:Option<V>});
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
pub(super) enum Suggest {
    Saved(SavedDraft),
    Trial(TrialDraft),
}
request!(Decision{id:String,revision:String,start:usize,end:usize,receipt:String,choice:Option<usize>});

pub fn policy(name: &str) -> &'static str {
    match name {
        "config_dictionary" | "project_share" | "project_apply" | "project_select"
        | "project_remove" | "project_bind" | "project_priority" | "config_apply"
        | "config_import" | "config_clear" | "history_undo" | "resource_remove"
        | "voice_install" | "voice_remove" | "resource_import" | "connection_apply" | "connection_remove" => "preview_or_commit",
        "lexicon_compile" => "create_file",
        "resource_fetch" => "network_download",
        "project_package" => "inspect_export_or_preview_import",
        "project_preview" | "project_launch" | "input_simulate" | "draft_suggest" => "execute",
        "runtime_reload" | "runtime_restart" | "runtime_retry" => "runtime_action",
        "draft_save" | "draft_accept" | "draft_reject" => "versioned_draft",
        "config_export" => "private_export",
        _ => "read",
    }
}

impl Store {
    fn state_files(&self, c: &Clear) -> Result<(PathBuf, PathBuf)> {
        let id = c
            .plugin
            .as_deref()
            .filter(|id| inkflow_project_data::valid_id(id))
            .context(Failure("invalid_request"))?;
        let scope = c
            .scope
            .as_deref()
            .filter(|s| {
                *s == "events"
                    || s.strip_prefix("action-")
                        .is_some_and(inkflow_project_data::valid_id)
            })
            .context(Failure("invalid_request"))?;
        let entry = self.plugin_index()?["items"][id].clone();
        ensure!(
            entry["install"].as_str().is_some_and(resources::digest_id),
            Failure("conflict")
        );
        let owner = digest_json(&json!([id, entry["install"]]));
        let suffix = if scope == "events" { "lock" } else { "writer" };
        Ok((
            self.home
                .join("state")
                .join(owner)
                .join(format!("{scope}.json")),
            self.home
                .join("status")
                .join(id)
                .join(format!("{scope}.{suffix}")),
        ))
    }
    fn learning_dir(&self) -> PathBuf {
        self.work_path()
            .with_file_name(if cfg!(windows) {
                "user"
            } else {
                "inkflow-user"
            })
            .join("input-v1")
    }
    fn imports(&self) -> Reply {
        let saved = self.read_saved("imports.json")?;
        let mut rows = if saved.is_null() { json!({}) } else { saved };
        let dir = self.home.join("package-objects");
        if dir.try_exists()? {
            for file in fs::read_dir(dir)? {
                let file = file?;
                let id = file.file_name().to_string_lossy().to_string();
                if resources::digest_id(&id)
                    && file.file_type()?.is_file()
                    && let Ok(size) = read(&file.path(), 24)?.parse::<u64>()
                {
                    rows[id] = json!(size);
                }
            }
        }
        Ok(rows)
    }
    fn track(&self, meta: V) -> Reply {
        let _guard = self.lock()?;
        self.verify_expected()?;
        let mut entries = self.imports()?;
        let id = meta["sha256"].as_str().context(Failure("resource_error"))?;
        entries[id] = meta["size"].clone();
        let data = serde_json::to_vec(&entries)?;
        ensure!(data.len() <= 1_200_000, Failure("request_limit"));
        crate::put(&self.home.join("imports.json"), data)?;
        Ok(meta)
    }
    fn references_to(&self, d: &str) -> Result<Vec<&'static str>> {
        ensure!(
            !self.home.join("store-publication.json").try_exists()?,
            Failure("busy")
        );
        let (_, _, body) = inkflow_project_data::snapshot(&self.home, None)
            .map_err(|_| Failure("resource_error"))?
            .context(Failure("resource_error"))?;
        let mut refs = vec![];
        if body.contains(d) {
            refs.push("runtime")
        }
        let meta: V = serde_json::from_str(
            body.lines()
                .find_map(|l| l.strip_prefix("input="))
                .context(Failure("resource_error"))?,
        )?;
        let input = resources::read(&self.home, &meta, inkflow_project_data::PROJECT_LIMIT)
            .map_err(|_| Failure("resource_error"))?;
        if std::str::from_utf8(&input)?.contains(d) {
            refs.push("input")
        }
        // Both history deltas and preset ownership records can refer to a project
        // source indirectly even after the active plugin has been removed.
        fn referenced(
            home: &Path,
            v: &V,
            d: &str,
            seen: &mut std::collections::HashSet<String>,
        ) -> Result<bool> {
            match v {
                V::Object(m) => {
                    if let Some(meta) = m.get("source")
                        && let Some(hash) = meta["sha256"].as_str()
                        && seen.insert(hash.to_owned())
                    {
                        let src = resources::read(home, meta, inkflow_project_data::PROJECT_LIMIT)
                            .map_err(|_| Failure("resource_error"))?;
                        if std::str::from_utf8(&src)?.contains(d) {
                            return Ok(true);
                        }
                    }
                    for val in m.values() {
                        if referenced(home, val, d, seen)? {
                            return Ok(true);
                        }
                    }
                }
                V::Array(values) => {
                    for val in values {
                        if referenced(home, val, d, seen)? {
                            return Ok(true);
                        }
                    }
                }
                V::String(s) => return Ok(s == d),
                _ => {}
            }
            Ok(false)
        }
        for (kind, v) in [
            ("plugins", self.plugin_index()?),
            ("schemes", self.book()?),
            ("history", json!(self.history()?)),
            ("presets", self.read_saved("presets.json")?),
        ] {
            if referenced(&self.home, &v, d, &mut Default::default())? {
                refs.push(kind)
            }
        }
        Ok(refs)
    }
    fn stamp(&self) -> Result<String> {
        let mut parts = vec![];
        for name in [
            "imports.json",
            "origins.json",
            "runtime.conf",
            "presets.json",
            "history.json",
            "preferences.json",
            "programs.json",
            "selection.json",
            "applications.json",
            "packs.json",
            "pack-scopes.json",
            "bindings.json",
            "vocabulary.txt",
        ] {
            let path = self.home.join(name);
            if path.try_exists()? {
                parts.push((name, resources::digest(read(&path, 8_000_000)?.as_bytes())))
            }
        }
        let secrets = self.home.join("services.json");
        if secrets.try_exists()? {
            let date = secrets
                .metadata()?
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)?;
            parts.push(("service_epoch", date.as_nanos().to_string()));
        }
        Ok(digest_json(&json!(parts)))
    }
    pub(crate) fn verify_expected(&self) -> Result<()> {
        if let Some(expected) = &self.expected {
            ensure!(*expected == self.stamp()?, Failure("conflict"));
        }
        Ok(())
    }
    fn disk(&self) -> V {
        inkflow_project_data::snapshot_index(&self.home, None)
            .ok()
            .flatten()
            .map(|v| json!(v.0))
            .unwrap_or(V::Null)
    }
}

impl Operations {
    pub fn schema(name: &str) -> Reply {
        let mut spec = Self::request_schema(name)?;
        match name {
            "config_read" => {
                spec["properties"]["group"]["enum"] = json!([
                    "settings",
                    "shortcuts",
                    "applications",
                    "packs",
                    "pack_scopes",
                    "phrases",
                    "bindings",
                    "plugin"
                ])
            }
            "config_dictionary" => {
                spec["properties"]["action"]["enum"] = json!(["new", "append", "replace"])
            }
            "config_clear" => {
                spec["properties"]["target"]["enum"] = json!(["modes", "learning", "plugin"])
            }
            "input_simulate" => {
                let mut keys: V = serde_json::from_str::<V>(include_str!(
                    "../../bindings/spec/protocol.json"
                ))?["actions"]
                    .take();
                keys.as_object_mut().unwrap().retain(|_, v| {
                    matches!(v.as_u64(), Some(256..=267 | 289..=294 | 296 | 312..=313))
                });
                spec["events"] = json!({"keys":keys,"positions":inkflow_project_data::schemes::positions().collect::<Vec<_>>(),"max":256,"examples":["a",{"chord":"Tab"},{"key":266},{"select":0,"delivery":"failed"},{"position":17}]});
            }
            "project_package" => {
                spec["properties"]["operation"]["enum"] = json!([
                    "build",
                    "inspect",
                    "export",
                    "import",
                    "scheme-build",
                    "scheme-inspect",
                    "scheme-export",
                    "scheme-import",
                    "ui-build",
                    "ui-inspect",
                    "ui-export",
                    "ui-import",
                    "preset-build",
                    "preset-inspect",
                    "preset-import"
                ])
            }
            _ => {}
        }
        if matches!(
            policy(name),
            "preview_or_commit" | "inspect_export_or_preview_import"
        ) {
            spec["properties"]["mode"] = json!({"enum":["preview","commit"],"default":"preview"});
            spec["properties"]["preview_id"] = json!({"type":"string","description":"Required for sensitive commits. Preview the same request first."});
        }
        spec["description"] = json!(purpose(name));
        spec["effect"] = json!(policy(name));
        Ok(spec)
    }
    pub fn invoke(name: &str, mut args: V) -> Reply {
        if name == "project_package"
            && args["operation"].as_str().is_some_and(|op| {
                matches!(
                    op,
                    "build"
                        | "inspect"
                        | "ui-build"
                        | "ui-inspect"
                        | "scheme-build"
                        | "scheme-inspect"
                        | "preset-build"
                        | "preset-inspect"
                )
            })
        {
            let tmp = tempfile::tempdir()?;
            let mut store = Store::locate()?;
            store.home = tmp.path().join("studio");
            store.base = tmp.path().join("base");
            fs::create_dir(&store.home)?;
            return Self(store, false).dispatch(name, args);
        }
        let mut ops = if matches!(
            name,
            "project_sdk"
                | "runtime_status"
                | "config_describe"
                | "diagnostics_read"
                | "project_check"
                | "lexicon_compile"
                | "lexicon_inspect"
        ) {
            Self(Store::locate()?, false)
        } else {
            Self::open()?
        };
        let writing = policy(name) == "preview_or_commit"
            || name == "project_package"
                && matches!(
                    args["operation"].as_str(),
                    Some("import" | "scheme-import" | "ui-import" | "preset-import")
                );
        // Cover staging as well as the final publication. Readers may run together.
        let _lease = if writing
            || matches!(
                name,
                "resource_fetch" | "input_simulate" | "project_package" | "project_preview"
            ) {
            let file = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(ops.0.home.join("resources.lock"))?;
            if matches!(name, "resource_remove" | "voice_install" | "voice_remove") {
                file.try_lock()
            } else {
                file.try_lock_shared()
            }
            .map_err(|_| Failure("busy"))?;
            Some(file)
        } else {
            None
        };
        if !writing {
            return ops.dispatch(name, args);
        }
        let fields = args.as_object_mut().context(Failure("invalid_request"))?;
        let preview = match fields.remove("mode").as_ref().map(V::as_str) {
            None | Some(Some("preview")) => true,
            Some(Some("commit")) => false,
            _ => bail!(Failure("invalid_request")),
        };
        let proof = fields.remove("preview_id");
        ensure!(
            proof.as_ref().is_none_or(|p| !preview && p.is_string()),
            Failure("invalid_request")
        );
        ops.1 = preview;
        let mut normalized = args.clone();
        if name == "connection_apply" {
            ensure!(
                !preview || args.get("headers").is_none(),
                Failure("invalid_request")
            );
            normalized.as_object_mut().unwrap().remove("headers");
            if !preview && args.get("headers").is_some() {
                ensure!(args.get("backup").is_none(), Failure("invalid_request"));
            }
        }
        if name == "config_apply"
            && ["pack_scopes", "packs"]
                .iter()
                .any(|k| args.get(k).is_some())
        {
            normalized.as_object_mut().unwrap().remove("revision");
        }
        let stamp = ops.0.stamp()?;
        let _snapshot;
        let mut bytes = V::Null;
        if matches!(name, "voice_install" | "voice_remove") {
            bytes = inkflow_project_data::voice::manifest(ops.0.active_root()).unwrap_or_default();
        }
        if name == "connection_apply" && args.get("backup").is_some() {
            let c: Credentials = serde_json::from_value(args.clone())?;
            let path = c.backup.as_deref().context(Failure("invalid_request"))?;
            let meta = path.symlink_metadata()?;
            ensure!(meta.is_file(), Failure("resource_error"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                ensure!(
                    meta.permissions().mode() & 0o077 == 0,
                    Failure("resource_error")
                );
            }
            let backup = parse(read(path, 1 << 20)?.as_bytes())?;
            // Bind the exact privately read snapshot to the preview. Never reopen it on dispatch.
            bytes = json!(digest_json(&backup));
            let entry = &backup["plugins"][&c.plugin][&c.service];
            let book = ops.0.plugin_book()?;
            let p = &book["items"][&c.plugin];
            ensure!(
                entry["url"].is_string()
                    && ["services", "sockets"]
                        .iter()
                        .any(|k| p[*k][&c.service]["url"] == entry["url"]),
                Failure("conflict")
            );
            ensure!(entry["headers"].is_object(), Failure("invalid_request"));
            args.as_object_mut().unwrap().remove("backup");
            args["headers"] = entry["headers"].clone();
        }
        if name == "config_clear" {
            let path = if args["target"] == "plugin" {
                let c: Clear = serde_json::from_value(args.clone())?;
                ops.0.state_files(&c)?.0
            } else if args["target"] == "learning" {
                ops.0.learning_dir().join("words.json")
            } else {
                ops.0.home.join("modes.conf")
            };
            if path.try_exists()? {
                bytes = json!(
                    path.metadata()?
                        .modified()?
                        .duration_since(std::time::UNIX_EPOCH)?
                        .as_nanos()
                        .to_string()
                )
            }
            ops.0.clear_epoch = Some(bytes.clone());
        }
        if name == "project_package" || name == "config_dictionary" {
            ensure!(
                args.get("source").is_none() && args.get("id").is_none(),
                Failure("invalid_request")
            );
            let path = Path::new(args["path"].as_str().context(Failure("invalid_request"))?);
            use std::io::Read;
            ensure!(
                path.symlink_metadata()?.is_file(),
                Failure("resource_error")
            );
            let mut snapshot = tempfile::Builder::new()
                .suffix(if name == "config_dictionary" {
                    if path.to_string_lossy().ends_with(".dict.yaml") {
                        ".dict.yaml"
                    } else {
                        ".txt"
                    }
                } else {
                    ".zip"
                })
                .tempfile()?;
            let count = std::io::copy(
                &mut fs::File::open(path)?.take((1 << 30) + 1),
                &mut snapshot,
            )?;
            ensure!(count <= 1 << 30, Failure("request_limit"));
            bytes = json!(file_digest(snapshot.path())?);
            args["path"] = json!(snapshot.path());
            _snapshot = snapshot;
        }
        if name == "project_remove" {
            ops.0.delivery = json!({"kind":args["kind"],"local_id":args["id"],"remove":true});
        }
        let id = digest_json(&json!([name, stamp, normalized, bytes]));
        let sensitive = match name {
            "config_apply" => {
                [
                    "applications",
                    "packs",
                    "pack_scopes",
                    "phrases",
                    "scheme",
                    "plugin",
                ]
                .iter()
                .any(|k| args.get(k).is_some())
                    || ["scheme", "learning", "renderer"]
                        .iter()
                        .any(|k| args["settings"].get(k).is_some())
            }
            "project_priority" | "resource_import" => false,
            "project_select" => {
                let id = args["id"].as_str().unwrap_or_default();
                let book = ops.0.book()?;
                let item = crate::schemes::find(id).unwrap_or(&book["items"][id]);
                args["kind"] != "scheme"
                    || item.get("module").is_some()
                    || item["create_words"] == true
            }
            _ => true,
        };
        if preview {
            let mut result = ops.dispatch(name, args)?;
            result["preview_id"] = json!(id);
            result["preview_required"] = json!(sensitive);
            result["applied"] = json!(false);
            result["undoable"] = json!(!matches!(
                name,
                "config_clear"
                    | "resource_import"
                    | "resource_remove"
                    | "connection_apply"
                    | "connection_remove"
                    | "history_undo"
                    | "voice_remove"
                    | "voice_install"
            ));
            return Ok(result);
        }
        ensure!(!sensitive || proof.is_some(), Failure("preview_required"));
        ensure!(proof.is_none_or(|v| v == id), Failure("conflict"));
        ops.0.expected = Some(stamp);
        let mut result = ops.dispatch(name, args)?;
        if result.is_object() {
            if ops.0.notified.load(std::sync::atomic::Ordering::Acquire) == 2 {
                result["warnings"] = json!([{"code":"notification_failed","next":"Read current state before reload. Do not repeat the commit."}]);
            }
            result["publication"] = json!({"disk":ops.0.disk(),"observed":"unknown","notification":match ops.0.notified.load(std::sync::atomic::Ordering::Acquire){1=>"sent",2=>"failed",_=>"none"}});
        }
        Ok(result)
    }
    pub(super) fn config_read(&self, q: Query) -> Reply {
        let s = &self.0;
        if q.group == "plugin" {
            let id = q.key.context("missing_id")?;
            let book = s.plugin_book()?;
            ensure!(book["items"].get(&id).is_some(), "missing_plugin");
            return Ok(
                json!({"settings":plugin_source::settings(&book,&id),"options":book["items"][&id]["options"],"keys":book["keys"][&id],"revision":plugin_source::revision(&book)}),
            );
        }
        let _guard = s.lock()?;
        let p = s.prefs()?;
        let v = match q.group.as_str() {
            "bindings" => s.book()?["bindings"].clone(),
            k if GROUPS.contains(&k) => p[k].clone(),
            _ => bail!(Failure("invalid_request")),
        };
        Ok(json!({"value":if let Some(k)=q.key{v[&k].clone()}else{v},"revision":s.disk()}))
    }
    pub(super) fn config_import(&self, a: Backup) -> Reply {
        self.0.import_profile(&a.profile, self.1)
    }
    pub(super) fn config_dictionary(&self, a: Dictionary) -> Reply {
        use crate::collections::PackMode;
        let mode = match a.action.as_str() {
            "new" => PackMode::New,
            "append" => PackMode::Append(a.name.clone()),
            "replace" => PackMode::Replace(a.name.clone()),
            _ => bail!(Failure("invalid_request")),
        };
        let preview = self.0.preview_pack(mode, &a.path)?;
        preview.check_limits(&a.name)?;
        ensure!(
            inkflow_project_data::pack::valid_name(&a.name) && preview.count() > 0,
            Failure("invalid_request")
        );
        if a.action == "new" {
            ensure!(
                self.0.prefs()?["packs"].get(&a.name).is_none(),
                Failure("conflict")
            );
        }
        if !self.1 {
            self.0.save_pack(&preview, &a.name)?;
        }
        Ok(
            json!({"name":a.name,"added":preview.count(),"previous":preview.previous(),"total":preview.total(),"duplicates":preview.duplicates,"invalid":preview.invalid}),
        )
    }
    pub(super) fn config_resolve(&self, a: Application) -> Reply {
        ensure!(crate::collections::valid_app(&a.application), "invalid_app");
        let s = &self.0;
        let _guard = s.lock()?;
        let p = s.prefs()?;
        let book = s.book()?;
        let binding = &book["bindings"][&a.application];
        let options = inkflow_engine::config::Options::parse(&Store::input_text(&p, &book), false)
            .context("invalid_configuration")?
            .effective(true, &a.application, false)
            .map_err(|_| Failure("invalid_request"))?;
        let mut policy = p["applications"][&a.application]
            .as_str()
            .unwrap_or("default");
        let mut origin = if p["applications"].get(&a.application).is_some() {
            "application"
        } else {
            "global"
        };
        let (mut mode, mut native, mut preedit) = crate::split_rule(policy);
        if let Some(class) = &a.class {
            ensure!(s.frontend() == Frontend::Tsf, Failure("unsupported"));
            let key = format!("{}|{}", a.application, class);
            for (k, where_) in std::iter::once((key.clone(), "class"))
                .chain(a.title.map(|t| (format!("{key}|{t}"), "title")))
            {
                ensure!(crate::valid_rule_key(&k), Failure("invalid_request"));
                if let Some(rule) = p["applications"][&k].as_str() {
                    policy = rule;
                    let (m, n, v) = crate::split_rule(rule);
                    if m != "inherit" && m != "native" && rule.split(':').next() != Some("native") {
                        mode = m;
                        origin = where_;
                    }
                    native |= n;
                    if v != "inherit" {
                        preedit = v;
                    }
                }
            }
        } else {
            ensure!(a.title.is_none(), Failure("invalid_request"))
        }
        let field = a.field.unwrap_or_default();
        let private = matches!(field, Field::Private);
        let remembered = s.home.join("modes.conf");
        let mut memory = 0;
        if !private && remembered.try_exists()? {
            let contents = read(&remembered, 256 * 144)?;
            if let Some(v) = contents
                .lines()
                .filter_map(|l| l.split_once('='))
                .find(|(id, _)| *id == a.application)
                .map(|(_, v)| v)
            {
                memory = match v {
                    "process" => 1,
                    "passthrough" => 2,
                    _ => bail!(Failure("invalid_mode")),
                };
            }
        }
        let policy_name = std::ffi::CString::new(mode)?;
        // SAFETY: the C++ helper reads this validated string only for the call.
        let decision = unsafe {
            inkflow_mode(
                policy_name.as_ptr(),
                field as u32,
                memory,
                p["settings"]["smart"] == true,
                p["settings"]["remember"] == true,
                p["settings"]["passthrough"] == true,
            )
        };
        if decision & 2 != 0 && memory != 0 {
            origin = "memory";
        }
        if private {
            origin = "protected_field";
        }
        let plugins =
            plugin_source::directory(&s.home, s.plugin_index()?).map_err(anyhow::Error::msg)?;
        let routing=if let Some(chord)=a.chord {
            let (code,plain,_,_)=crate::routes::probe_key(&chord)?;
            let composing=a.composing.unwrap_or(false);
            let candidates=a.candidates.unwrap_or(false);
            ensure!(!candidates || composing,Failure("invalid_request"));
            let (_,all)=s.routes(&Store::input_text(&p,&book),&plugins,&p["shortcuts"])?;
            let table=all.get(&a.application).unwrap_or(&all[""]);
            let mut modes=json!({});
            for (id,m) in table["modes"].as_object().into_iter().flatten(){modes[id]=m["default"].clone()}
            for (id,v) in a.modes.unwrap_or_default(){ensure!(modes.get(&id).is_some(),Failure("invalid_request"));modes[id]=json!(v)}
            let mut rows=vec![];
            let mut skipped=vec![];
            for (i,row) in table["actions"].as_array().into_iter().flatten().enumerate() {
                if row["keys"].get(&code).is_none(){
                    if row["disabled"]=="option" && row["binding"].as_str().unwrap_or_default().split(',').any(|s| !s.is_empty() && crate::routes::physical(s).ok().as_ref()==Some(&code)){
                        skipped.push(json!({"id":row["id"],"reason":"option","option":row["enabledBy"]}));
                    }
                    continue
                }
                if private || !inkflow_project_data::extension::matches_modes(&row["scope"],row["owner"].as_str().unwrap_or(""),&modes) {
                    skipped.push(json!({"id":row["id"],"reason":if private{"protected"}else{"mode"}}));
                    continue
                }
                rows.push((inkflow_engine::routing::binding_name(row,i),row.clone()));
            }
            rows.sort_by_key(|(_,row)|row["rank"].as_u64());
            let state=composing as u32 | ((candidates as u32)<<1) | ((a.tool.unwrap_or(false) as u32)<<2) | ((a.url.unwrap_or(false) as u32)<<3) | ((decision&1)<<4);
            let (_,mut result)=inkflow_engine::routing::explain(&rows,state,plain,[0;2]);
            result["chord"]=json!(chord);
            result["excluded"]=json!(skipped);
            result["synthetic"]=json!(true);
            result
        } else {V::Null};
        let active = plugins["items"]
            .as_object()
            .unwrap()
            .keys()
            .filter(|id| !private && plugin_source::enabled(&plugins, id, &a.application))
            .collect::<Vec<_>>();
        let preedit = if preedit == "inherit" {
            p["settings"].get("preedit").cloned().unwrap_or_else(|| {
                json!(if p["settings"]["inline"] == true {
                    "inline"
                } else {
                    "panel"
                })
            })
        } else {
            json!(preedit)
        };
        Ok(
            json!({"routing":routing,"scheme":binding.get("scheme").unwrap_or(&p["settings"]["scheme"]),"values":options.values,
            "origin":if binding.get("scheme").is_some(){"application"}else{"global"},"rule":policy,"theme":binding.get("theme").cloned().unwrap_or(json!(s.current()?)),
            "input_mode":if decision&1!=0{"passthrough"}else{"process"},"mode_origin":origin,"remember":decision&2!=0,"internal_modes":"unknown","plugins":active,
            "native":native||p["settings"]["renderer"]=="native","preedit":preedit,"pack_mask":if private{0}else{options.sources}}),
        )
    }
    pub(super) fn config_data(&self) -> Reply {
        let mut data = json!({});
        for k in ["modes.conf", "state", "drafts", "objects"] {
            data[k] = json!({"present":self.0.home.join(k).try_exists()?})
        }
        let size = |p: PathBuf| {
            p.symlink_metadata()
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len())
        };
        let bytes = size(self.0.learning_dir().join("words.json"));
        data["learning"] = json!({"present":bytes.is_some(),"bytes":bytes,"clear":"all_when_idle"});
        data["modes.conf"]["bytes"] = json!(size(self.0.home.join("modes.conf")));
        data["modes.conf"]["clear"] = json!("application_or_all");
        let b = plugin_source::directory(&self.0.home, self.0.plugin_index()?)
            .map_err(anyhow::Error::msg)?;
        for (id, row) in b["items"].as_object().unwrap() {
            let dir = self
                .0
                .home
                .join("state")
                .join(inkflow_project_data::view::installation(row));
            for scope in std::iter::once("events".to_owned()).chain(
                row["actions"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, _)| format!("action-{k}")),
            ) {
                if let Some(n) = size(dir.join(format!("{scope}.json"))) {
                    data["state"]["plugins"][id][scope] = json!(n);
                }
            }
        }
        Ok(data)
    }
    pub(super) fn config_clear(&self, c: Clear) -> Reply {
        let s = &self.0;
        let _guard = s.lock()?;
        s.verify_expected()?;
        ensure!(
            c.target == "plugin" || c.plugin.is_none() && c.scope.is_none(),
            Failure("invalid_request")
        );
        ensure!(
            c.target == "modes" || c.application.is_none(),
            Failure("invalid_request")
        );
        let (file, lease) = match c.target.as_str() {
            "plugin" => s.state_files(&c)?,
            "learning" => (
                s.learning_dir().join("words.json"),
                s.learning_dir().join("writer.lock"),
            ),
            "modes" => (s.home.join("modes.conf"), s.home.join("modes.lock")),
            _ => bail!(Failure("unsupported")),
        };
        let present = file.try_exists()?;
        if present {
            ensure!(
                file.parent().unwrap().symlink_metadata()?.is_dir()
                    && file.symlink_metadata()?.is_file(),
                Failure("resource_error")
            );
            let writer = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(c.target == "modes")
                .truncate(false)
                .open(lease)?;
            writer.try_lock().map_err(|_| Failure("busy"))?;
            let epoch = json!(
                file.metadata()?
                    .modified()?
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos()
                    .to_string()
            );
            ensure!(s.clear_epoch.as_ref() == Some(&epoch), Failure("conflict"));
            if c.target == "modes" {
                let mut next = String::new();
                if let Some(app) = &c.application {
                    ensure!(
                        crate::collections::valid_app(app),
                        Failure("invalid_request")
                    );
                    for row in read(&file, 256 * 144)?.lines() {
                        let (name, value) = row.split_once('=').context(Failure("invalid_mode"))?;
                        ensure!(
                            crate::collections::valid_app(name)
                                && matches!(value, "process" | "passthrough"),
                            Failure("invalid_mode")
                        );
                        if name != app {
                            next.push_str(row);
                            next.push('\n');
                        }
                    }
                }
                if !self.1 {
                    crate::put(&file, next)?;
                    s.notify();
                }
            } else if !self.1 {
                fs::remove_file(file)?;
            }
        }
        Ok(json!({"target":c.target,"present":present,"undoable":false}))
    }
    pub(super) fn input_simulate(&self, a: Simulation) -> Reply {
        self.0.simulate(a)
    }
    pub(super) fn project_order(&self) -> Reply {
        self.0.input_order()
    }
    pub(super) fn project_share(&self, s: Sharing) -> Reply {
        self.0.share(&s.ids, s.join, &s.revision, self.1)
    }
    pub(super) fn project_priority(&self, a: Priority) -> Reply {
        if self.1 {
            ensure!(
                self.0.input_order()?["revision"] == a.revision,
                Failure("conflict")
            );
            ensure!(
                (-1000..=1000).contains(&a.priority)
                    && self.0.plugin_book()?["items"][&a.id].get("input").is_some(),
                "invalid_priority"
            );
            return Ok(json!({"id":a.id,"priority":a.priority}));
        }
        self.0.set_input_priority(&a.id, a.priority, &a.revision)
    }
    fn checked_digest(source: &V, expected: Option<String>) -> Result<String> {
        let digest = digest_json(source);
        ensure!(expected.is_none_or(|d| d == digest), Failure("conflict"));
        Ok(digest)
    }
    pub(super) fn project_check(&self, a: Source) -> Reply {
        let s = &self.0;
        let p = match (a.kind, a.path, a.id) {
            (Kind::Scheme, Some(path), None) => s.source_scheme(&path)?.manifest,
            (Kind::Scheme, None, Some(id)) => s.program_read(&id, None)?["source"].clone(),
            (Kind::Plugin, Some(path), None) => {
                let tmp = tempfile::tempdir()?;
                let mut isolated = s.clone();
                isolated.home = tmp.path().into();
                isolated.import_trial_plugin(s, &path)?
            }
            (Kind::Plugin, None, Some(id)) => {
                let p = s.plugin_read(Some(&id), true)?["plugin"].clone();
                s.check_project(&p, &V::Null, true)?;
                p
            }
            (Kind::Ui, path, id) => {
                return Ok(
                    json!({"digest":Self::checked_digest(&self.ui_files(path,id)?,a.digest)?,"execution":"none"}),
                );
            }
            _ => bail!(Failure("invalid_request")),
        };
        if p["kind"] == "scheme" {
            s.validate_manifest(&p)?
        }
        Self::checked_digest(&p, a.digest)?;
        let mut report=risk(&p);
        if let Some(app)=a.application {
            ensure!(p["kind"]=="scheme" && crate::collections::valid_app(&app),Failure("invalid_request"));
            let mut schemes=s.book()?;
            let id=p["id"].as_str().context(Failure("invalid_request"))?;
            schemes["items"][id]=p.clone();
            schemes["bindings"][&app]=json!({"scheme":id});
            report["routing"]=s.preview_selection(&schemes,&s.plugin_book()?)?;
        }
        Ok(report)
    }
    fn ui_files(&self, path: Option<PathBuf>, id: Option<String>) -> Reply {
        match (path, id) {
            (Some(path), None) if path.is_dir() => Store::read_ui_dir(&path),
            (Some(path), None) => themes::read_package(&path),
            (None, Some(id)) => self.0.files(&id),
            _ => bail!(Failure("invalid_request")),
        }
    }
    pub(super) fn project_preview(&self, a: Source) -> Reply {
        ensure!(matches!(a.kind, Kind::Ui), Failure("invalid_request"));
        let ui = self.ui_files(a.path, a.id)?;
        let digest = Self::checked_digest(&ui, a.digest)?;
        let mut preview = self.0.theme_preview(&ui)?;
        preview["digest"] = json!(digest);
        Ok(preview)
    }
    pub(super) fn runtime_status(&self) -> Reply {
        let s = &self.0;
        let f = s.frontend();
        let configuration = if !s.installed() {
            "uninstalled"
        } else if s.prefs().is_err() {
            "invalid_settings"
        } else if s.book().is_err() {
            "invalid_programs"
        } else if s.disk().is_null() {
            "invalid_snapshot"
        } else {
            "readable"
        };
        Ok(
            json!({"voice":inkflow_project_data::voice::status(s.active_root(),true),"configuration":configuration,"actions":if f==Frontend::Fcitx{vec!["runtime reload","runtime restart","runtime retry"]}else{vec!["runtime retry"]},"version":env!("CARGO_PKG_VERSION"),"installed":s.installed(),"frontend":f.name(),"routing":["process","passthrough"],"events":{"text":true,"position":"layout_dependent","modifiers":true,"repeat":f!=Frontend::IBus,"release":"actions_only","time":false},"direction":if f.rune_panel(){"theme_hint"}else{"system"},"disk":s.disk(),"observed":"unknown","capabilities":f.plugin_features(),"rune":f.rune_panel(),"page_limit":f.page_limit(),"lexicon":read(&s.active_root().join("resources/lexicon/manifest.json"),65536).ok().and_then(|v|serde_json::from_str::<V>(&v).ok()).map(|v|v["resources"]["phonetic"]["sha256"].clone()),"schemes":crate::schemes::CATALOG.profiles.keys().collect::<Vec<_>>()}),
        )
    }
    fn panel(&self, cmd: &str) -> Reply {
        ensure!(self.0.frontend() == Frontend::Fcitx, Failure("unsupported"));
        health::command(cmd)?;
        self.diagnostics_read()
    }
    pub(super) fn runtime_restart(&self) -> Reply {
        self.panel("RestartPanel")
    }
    pub(super) fn runtime_reload(&self) -> Reply {
        self.panel("ReloadDisplay")
    }
    pub(super) fn runtime_retry(&self) -> Reply {
        self.0.retry_plugins()?;
        self.diagnostics_read()
    }
    pub(super) fn history_list(&self) -> Reply {
        let _guard = self.0.lock()?;
        Ok(
            json!({"entries":self.0.history()?.iter().rev().enumerate().map(|(i,e)|json!({"kind":(["preset","plugin","program","theme","theme_edit","priority","ui_create","ui_remove"].iter().find(|k|e[**k]==true).unwrap_or(&"config")),"top":i==0})).collect::<Vec<_>>()}),
        )
    }
}
fn file_digest(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let m = path.symlink_metadata()?;
    ensure!(
        m.is_file() && m.len() <= (1 << 30) + 1048576,
        "invalid_package"
    );
    let mut h = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}
pub(crate) fn risk(p: &V) -> V {
    json!({"id":p["id"],"digest":digest_json(p),"capabilities":{"learning":p["personal"],"context":p["input"].as_array().into_iter().flatten().filter_map(|r|r["beforeCursor"].as_u64()).max(),"events":p["events"],"actions":p["actions"].as_object().map(|a|a.len()),"imports":p["imports"].as_object().map(|m|m.keys().collect::<Vec<_>>()),"communication":p["channels"].is_object(),"resources":p["resources"].as_object().map(|m|m.len())},"license":p["license"],"base":p["base"],"requires":p["requires"],"native":p["workers"].is_object(),"services":p["services"].is_object()||p["sockets"].is_object(),"script":p["module"].is_string()||p["entry"].is_string(),"rules":p["input"].as_array().map(Vec::len),"temporary":p["allow_temporary"],"creation":p["create_words"],"execution":"none"})
}
fn read_plugin(path: &Path) -> Reply {
    let file = if path.is_dir() {
        path.join("project.json")
    } else {
        path.to_owned()
    };
    parse(read(&file, inkflow_project_data::PROJECT_LIMIT)?.as_bytes())
}

impl Operations {
    pub(super) fn target(
        &self,
        kind: &Kind,
        id: &str,
        revision: Option<&str>,
        remove: bool,
    ) -> Reply {
        let s = &self.0;
        let mut summary = match kind {
            Kind::Ui => themes::revision(id, &s.files(id)?),
            Kind::Plugin => {
                let b = s.plugin_book()?;
                let mut v = risk(b["items"].get(id).context("missing_plugin")?);
                v["revision"] = json!(plugin_source::revision(&b));
                v
            }
            Kind::Scheme => {
                let mut v = if id.is_empty() {
                    json!({"id":""})
                } else {
                    risk(&s.program_read(id, None)?["source"])
                };
                v["revision"] = s.programs()?["revision"].clone();
                v
            }
        };
        ensure!(
            revision.is_none_or(|r| summary["revision"] == r),
            Failure("conflict")
        );
        summary["remove"] = json!(remove);
        Ok(summary)
    }
    pub(super) fn package(&self, p: Package) -> Reply {
        let path = Path::new(&p.path);
        let mut store = self.0.clone();
        let import = matches!(
            p.operation.as_str(),
            "import" | "scheme-import" | "ui-import" | "preset-import"
        );
        let export = matches!(
            p.operation.as_str(),
            "export" | "ui-export" | "scheme-export"
        );
        ensure!(
            export == p.id.is_some()
                && (import || !p.activate && p.revision.is_none())
                && (!import || p.source.is_none()),
            Failure("invalid_request")
        );
        ensure!(
            p.external.is_empty() || matches!(p.operation.as_str(), "build" | "scheme-build"),
            Failure("invalid_request")
        );
        ensure!(
            import || p.release.is_none() && p.update.is_none() && !p.replace_modified,
            Failure("invalid_request")
        );
        if import {
            let kind = match p.operation.as_str() {
                "import" => "plugin",
                "scheme-import" => "scheme",
                "preset-import" => "preset",
                _ => "ui",
            };
            let upstream = match kind {
                "plugin" => packages::plugin_package(path)?.0["id"].clone(),
                "scheme" => store.inspect_scheme(path)?.manifest["id"].clone(),
                "preset" => crate::preset::read_source(path)?["id"].clone(),
                _ => json!(p.release.as_ref().map(|r| &r.upstream_id)),
            };
            let rows = store.origins()?;
            let mut local = upstream.as_str().unwrap_or_default().to_owned();
            if let Some(r) = &p.release {
                let safe = |v: &str| {
                    !v.is_empty()
                        && v.len() <= 256
                        && v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_./:".contains(&b))
                };
                ensure!(
                    [&r.source, &r.version, &r.tag, &r.upstream_id]
                        .iter()
                        .all(|v| safe(v))
                        && upstream == r.upstream_id,
                    Failure("invalid_origin")
                );
                ensure!(
                    file_digest(path)? == r.sha256,
                    Failure("resource_integrity")
                );
                if let Some(old) = rows
                    .as_object()
                    .unwrap()
                    .values()
                    .find(|o| o["kind"] == kind && o["upstream_id"] == upstream)
                {
                    ensure!(old["source"] == r.source, Failure("source_conflict"));
                    local = old["local_id"]
                        .as_str()
                        .context(Failure("invalid_origin"))?
                        .into();
                    if old["version"] == r.version || old["tag"] == r.tag {
                        ensure!(
                            old["sha256"] == r.sha256
                                && old["version"] == r.version
                                && old["tag"] == r.tag,
                            Failure("release_conflict")
                        );
                        if old["modified"] == false {
                            return Ok(json!({"reused":true,"applied":false,"origin":old}));
                        }
                    }
                    ensure!(
                        p.update.as_ref() == Some(&local) && p.revision.is_some(),
                        Failure("update_target_required")
                    );
                    ensure!(
                        old["modified"] == false || p.replace_modified,
                        Failure("local_edits")
                    );
                    ensure!(!p.activate, Failure("update_preserves_activation"));
                } else {
                    ensure!(p.update.is_none(), Failure("unknown_origin"));
                }
                store.delivery = json!({"kind":kind,"source":r.source,"version":r.version,"tag":r.tag,"upstream_id":upstream,"local_id":local,"sha256":r.sha256});
            } else {
                ensure!(
                    p.update.is_none() && !p.replace_modified,
                    Failure("unknown_origin")
                );
            }
            if kind != "ui" && p.update.is_none() {
                ensure!(
                    store.installed_source(kind, &local)?.is_null(),
                    Failure("id_conflict")
                );
            }
            if kind == "ui"
                && let Some(key) = &p.update
            {
                ensure!(
                    key.starts_with("studio-")
                        && themes::revision(key, &store.files(key)?)["revision"]
                            == json!(p.revision),
                    Failure("conflict")
                );
            }
        }
        let s = &store;
        if let Some(src) = p.source {
            let objects = if src.is_dir() {
                src.join("objects")
            } else {
                src.with_file_name("objects")
            };
            let external = |resource: &V| {
                p.external.iter().any(|id| resource["sha256"] == *id)
                    || resource["redistribute"] == false
            };
            let load = |home: &Path, meta: &V| -> Result<()> {
                let id = meta["sha256"]
                    .as_str()
                    .filter(|s| resources::digest_id(s))
                    .context(Failure("invalid_resource"))?;
                if external(meta) {
                    return Ok(());
                }
                let file = objects.join(id);
                ensure!(
                    file.symlink_metadata()
                        .is_ok_and(|m| m.is_file() && Some(m.len()) == meta["size"].as_u64()),
                    Failure("missing_embedded_resource")
                );
                packages::stage_checked(home, fs::File::open(file)?, Some(id))?;
                Ok(())
            };
            return match p.operation.as_str() {
                "preset-build" => {
                    let p = crate::preset::read_source(&src)?;
                    s.inspect_preset(&p)?;
                    write_new(path, &serde_json::to_vec(&p)?)
                }
                "scheme-build" => {
                    let bundle = s.scheme_inputs(&src, Some(&p.external))?;
                    ensure!(
                        p.external
                            .iter()
                            .all(|id| inkflow_project_data::schemes::TABLES
                                .iter()
                                .any(|k| bundle.manifest[*k]["sha256"] == *id)),
                        Failure("invalid_resource")
                    );
                    let tmp = tempfile::tempdir()?;
                    let mut isolated = s.clone();
                    isolated.home = tmp.path().into();
                    bundle.stage(&isolated.home)?;
                    for k in inkflow_project_data::schemes::TABLES {
                        if let Some(meta) = bundle.manifest.get(k)
                            && resources::verify(&isolated.home, meta).is_err()
                        {
                            load(&isolated.home, meta)?;
                        }
                    }
                    isolated.write_scheme(bundle.manifest, path, &p.external.into_iter().collect())
                }
                "ui-build" => write_new(
                    path,
                    &serde_json::to_vec(&themes::bundle(Store::read_ui_dir(&src)?))?,
                ),
                "build" => {
                    let project = read_plugin(&src)?;
                    for (_, meta) in project["resources"].as_object().into_iter().flatten() {
                        load(&s.home, meta)?;
                    }
                    ensure!(
                        p.external.iter().all(|id| project["resources"]
                            .as_object()
                            .into_iter()
                            .flatten()
                            .any(|(_, m)| m["sha256"] == *id)),
                        Failure("invalid_resource")
                    );
                    s.check_project(&project, &V::Null, true)?;
                    s.write_plugin(&project, path, Some(&p.external))
                }
                _ => bail!(Failure("invalid_request")),
            };
        }
        match p.operation.as_str() {
            "preset-inspect" => s.inspect_preset(&crate::preset::read_source(path)?),
            "preset-import" => s.preset(
                crate::preset::read_source(path)?,
                p.activate,
                p.revision.as_deref(),
                self.1,
            ),
            "ui-export" => write_new(
                path,
                &serde_json::to_vec(&themes::bundle(
                    s.files(p.id.as_deref().context("missing_id")?)?,
                ))?,
            ),
            "scheme-import" if self.1 => {
                ensure!(
                    s.programs()?["revision"] == json!(p.revision),
                    Failure("conflict")
                );
                let item = s.inspect_scheme(path)?.manifest;
                let mut result = risk(&item);
                let mut item = item;
                if let Some(id) = &p.update
                    && let Some(values) = s.book()?["items"][id].get("values")
                {
                    item["values"] = values.clone();
                    inkflow_project_data::schemes::option_values(&item)
                        .map_err(|_| Failure("incompatible_options"))?;
                }
                result["routing"] = s.preview_scheme(item, p.activate, &V::Null)?;
                Ok(result)
            }
            "ui-import" | "ui-inspect" => {
                let files = themes::read_package(path)?;
                if self.1 || p.operation == "ui-inspect" {
                    return Ok(json!({"revision":digest_json(&files),"execution":"none"}));
                }
                if let Some(key) = p.update {
                    s.update_theme(
                        &key,
                        p.revision.as_deref().context(Failure("conflict"))?,
                        files,
                    )
                } else if p.activate {
                    s.switch_theme(None, Some(files), true, false)
                } else {
                    s.install_ui(files)
                }
            }
            op => {
                if op == "import" && self.1 {
                    let (project, files) = packages::plugin_package(path)?;
                    let mut missing = vec![];
                    let mut objects = std::collections::HashSet::new();
                    let mut bytes = 0usize;
                    for (id, meta) in project["resources"].as_object().into_iter().flatten() {
                        if resources::verify(&s.home, meta).is_err() {
                            let digest = meta["sha256"]
                                .as_str()
                                .context(Failure("invalid_resource"))?;
                            ensure!(
                                !s.home.join("objects").join(digest).try_exists()?,
                                Failure("resource_integrity")
                            );
                            if let Some(data) = files.get(&format!("objects/{digest}")) {
                                if objects.insert(digest) {
                                    bytes += data.len();
                                }
                            } else {
                                missing.push(id);
                            }
                        }
                    }
                    ensure!(missing.is_empty(), Failure("missing_external_resource"));
                    let mut plan = s.preview_batch(
                        vec![project.clone()],
                        p.activate,
                        p.revision.as_deref().context(Failure("conflict"))?,
                    )?;
                    plan["origin"] = s.delivery.clone();
                    plan["new_object_bytes"] = json!(bytes);
                    plan["workers"] = project["workers"].clone();
                    plan["network"] = json!({"services":project["services"].as_object().map(|m|m.keys().collect::<Vec<_>>()),"sockets":project["sockets"].as_object().map(|m|m.keys().collect::<Vec<_>>())});
                    return Ok(plan);
                }
                s.package(
                    op,
                    &p.path,
                    p.id.as_deref(),
                    p.revision.as_deref(),
                    p.activate,
                )
            }
        }
    }
    pub(super) fn resource_list(&self) -> Reply {
        let mut entries = BTreeMap::<String, V>::new();
        let b = self.0.plugin_book()?;
        let schemes = self.0.book()?;
        for (id, p) in b["items"]
            .as_object()
            .into_iter()
            .flatten()
            .chain(schemes["items"].as_object().into_iter().flatten())
        {
            for r in p["resources"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, v)| v)
                .chain(inkflow_project_data::schemes::TABLES.iter().filter_map(|k| p.get(*k)))
            {
                if let Some(d) = r["sha256"].as_str() {
                    let e=entries.entry(d.to_owned()).or_insert_with(||json!({"size":r["size"],"owners":[],"redistribute":true,"present":resources::locate(&self.0.home,r).is_ok()}));
                    if r["redistribute"] != true {
                        e["redistribute"] = json!(false)
                    }
                    e["owners"].as_array_mut().unwrap().push(json!(id));
                }
            }
        }
        for (d, size) in self
            .0
            .imports()?
            .as_object()
            .context(Failure("resource_error"))?
        {
            let row=entries.entry(d.clone()).or_insert_with(||json!({"size":size,"owners":[],"present":resources::locate(&self.0.home,&json!({"sha256":d,"size":size})).is_ok()}));
            row["imported"] = json!(true);
        }
        Ok(json!({"objects":entries,"lexicon":self.runtime_status()?["lexicon"]}))
    }
    pub(super) fn resource_inspect(&self, a: Digest) -> Reply {
        ensure!(resources::digest_id(&a.sha256), Failure("invalid_request"));
        let meta = self
            .0
            .home
            .join("objects")
            .join(&a.sha256)
            .symlink_metadata()?;
        ensure!(meta.is_file(), "invalid_object");
        Ok(
            json!({"sha256":a.sha256,"size":meta.len(),"references":self.resource_list()?["objects"][&a.sha256]}),
        )
    }
    pub(super) fn resource_verify(&self, a: Object) -> Reply {
        resources::verify(&self.0.home, &json!({"sha256":a.sha256,"size":a.size}))
            .map_err(|_| Failure("resource_error"))?;
        Ok(json!({"verified":true}))
    }
    pub(super) fn resource_import(&self, a: Import) -> Reply {
        ensure!(
            a.size == a.path.symlink_metadata()?.len() && file_digest(&a.path)? == a.sha256,
            Failure("resource_error")
        );
        if self.1 {
            return Ok(json!({"verified":true,"sha256":a.sha256,"size":a.size}));
        }
        ensure!(a.size <= 1 << 30, Failure("request_limit"));
        let meta = packages::stage_checked(&self.0.home, fs::File::open(a.path)?, Some(&a.sha256))?;
        self.0.track(meta)
    }
    pub(super) fn resource_fetch(&self, a: Fetch) -> Reply {
        ensure!(a.size <= 1 << 30, Failure("request_limit"));
        self.0.track(self.0.fetch(&a.url, &a.sha256, a.size)?)
    }

    pub(super) fn resource_remove(&self, a: Digest) -> Reply {
        let s = &self.0;
        let _guard = s.lock()?;
        s.verify_expected()?;
        let d = &a.sha256;
        let mut imports = s.imports()?;
        ensure!(
            resources::digest_id(d) && imports[d].is_u64(),
            Failure("unmanaged_resource")
        );
        let refs = s.references_to(d)?;
        if !self.1 {
            ensure!(refs.is_empty(), Failure("in_use"));
            let path = s.home.join("objects").join(d);
            if path.try_exists()? {
                ensure!(
                    path.symlink_metadata()?.is_file(),
                    Failure("resource_error")
                );
                fs::remove_file(path)?;
            }
            let marker=s.home.join("package-objects").join(d);
            if marker.try_exists()?{fs::remove_file(marker)?;}
            imports.as_object_mut().unwrap().remove(d);
            crate::put(&s.home.join("imports.json"), serde_json::to_vec(&imports)?)?;
        }
        Ok(json!({"sha256":d,"blocked_by":refs,"removed":!self.1,"undoable":false}))
    }
    fn connection(&self, target: Option<Endpoint>, update: Option<Option<Credentials>>) -> Reply {
        let s = &self.0;
        let _guard = s.lock()?;
        s.verify_expected()?;
        let book =
            plugin_source::directory(&s.home, s.plugin_index()?).map_err(anyhow::Error::msg)?;
        let path = s.home.join("services.json");
        let mut saved = if path.try_exists()? {
            parse(read(&path, 1 << 20)?.as_bytes())?
        } else {
            json!({"plugins":{}})
        };
        ensure!(saved["plugins"].is_object(), Failure("resource_error"));
        let mut items = vec![];
        for (id, p) in book["items"].as_object().unwrap() {
            for kind in ["services", "sockets"] {
                for (name, endpoint) in p[kind].as_object().into_iter().flatten() {
                    if target
                        .as_ref()
                        .is_some_and(|t| t.plugin != *id || t.service != *name)
                    {
                        continue;
                    }
                    let install = &p["$object"]["install"];
                    let old = &saved["plugins"][id][name];
                    let url = endpoint["url"].as_str().context("missing_url")?;
                    let state = if old.is_null() {
                        "missing"
                    } else if old["url"] != url
                        || !install.is_string()
                        || old["install"] != *install
                    {
                        "mismatch"
                    } else {
                        "configured"
                    };
                    let mut result = json!({"plugin":id,"service":name,"kind":kind,"required":endpoint["requiresConnection"]==true,"state":state,"verified":false,"network":false});
                    if let Some(change) = update {
                        ensure!(install.is_string(), Failure("conflict"));
                        if !self.1 {
                            if let Some(c) = change {
                                let headers = c.headers.context(Failure("invalid_request"))?;
                                ensure!(
                                    !headers.is_empty()
                                        && headers.len() <= 32
                                        && headers.iter().all(|(k, v)| !k.is_empty()
                                            && k.len() <= 128
                                            && k.bytes()
                                                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                                            && !matches!(
                                                k.to_ascii_lowercase().as_str(),
                                                "host"
                                                    | "connection"
                                                    | "content-length"
                                                    | "transfer-encoding"
                                            )
                                            && v.len() <= 8192
                                            && !v.chars().any(char::is_control)),
                                    Failure("invalid_request")
                                );
                                ensure!(
                                    saved["plugins"].get(id).is_none_or(V::is_object),
                                    Failure("resource_error")
                                );
                                saved["plugins"][id][name] =
                                    json!({"install":install,"url":url,"headers":headers});
                                result["state"] = json!("configured");
                            } else {
                                if let Some(map) = saved["plugins"][id].as_object_mut() {
                                    map.remove(name);
                                }
                                result["state"] = json!("missing");
                            }
                            saved["epoch"] = json!(crate::timestamp().to_string());
                            let data = serde_json::to_vec(&saved)?;
                            ensure!(data.len() <= 1 << 20, "connection_limit");
                            crate::put(&path, data)?;
                        }
                        result["reconnect"] = json!(kind == "sockets");
                        return Ok(result);
                    }
                    items.push(result)
                }
            }
        }
        ensure!(target.is_none() || !items.is_empty(), "missing_endpoint");
        Ok(json!({"endpoints":items}))
    }
    pub(super) fn connection_list(&self) -> Reply {
        self.connection(None, None)
    }
    pub(super) fn connection_describe(&self, a: Endpoint) -> Reply {
        self.connection(Some(a), None)
    }
    pub(super) fn connection_check(&self, a: Endpoint) -> Reply {
        self.connection_describe(a)
    }
    pub(super) fn connection_apply(&self, a: Credentials) -> Reply {
        self.connection(
            Some(Endpoint {
                plugin: a.plugin.clone(),
                service: a.service.clone(),
            }),
            Some(Some(a)),
        )
    }
    pub(super) fn connection_remove(&self, a: Endpoint) -> Reply {
        self.connection(Some(a), Some(None))
    }
    pub(super) fn draft_open(&self, a: Launch) -> Reply {
        self.0.draft(&["open", &a.id], V::Null)
    }
    pub(super) fn draft_save(&self, a: Save) -> Reply {
        self.0.draft(&["save", &a.id, &a.revision], json!(a.text))
    }
    pub(super) fn draft_suggest(&self, a: Suggest) -> Reply {
        match a {
            Suggest::Saved(a) => self.0.draft(
                &[
                    "propose",
                    &a.id,
                    &a.revision,
                    &a.start.to_string(),
                    &a.end.to_string(),
                ],
                a.options.unwrap_or(json!({})),
            ),
            Suggest::Trial(a) => {
                ensure!(
                    a.text.len() <= 65536
                        && !a.text.contains(char::from(0))
                        && (1..=32).contains(&a.plugin_paths.len()),
                    Failure("invalid_request")
                );
                let options = a.options.unwrap_or(json!({}));
                ensure!(
                    options["workflow"].get("jobs").is_none(),
                    Failure("unsupported")
                );
                let tmp = tempfile::tempdir()?;
                let mut isolated = self.0.clone();
                isolated.home = tmp.path().join(inkflow_project_data::STUDIO);
                isolated.base = tmp.path().join("work");
                let mut digests = vec![];
                let mut index =
                    json!({"items":{},"enabled":{},"keys":{},"options":{},"bindings":{}});
                for path in a.plugin_paths {
                    let p = isolated.import_trial_plugin(&self.0, &path)?;
                    let id = p["id"]
                        .as_str()
                        .context(Failure("invalid_request"))?
                        .to_owned();
                    ensure!(
                        index["items"].get(&id).is_none(),
                        Failure("invalid_request")
                    );
                    digests.push(digest_json(&p));
                    index["items"][&id] = isolated.store_project(p, &V::Null)?;
                    index["enabled"][id] = json!(true);
                }
                let projects = plugin_source::directory(&isolated.home, index.clone())
                    .map_err(anyhow::Error::msg)?;
                inkflow_plugins::catalog::validate(&projects).map_err(anyhow::Error::msg)?;
                let entry = isolated.plugin_object(&index)?;
                {
                    let _guard = isolated.lock()?;
                    isolated.commit(false, |tx| {
                        Store::publish_input(tx, &crate::DEFAULT, &isolated.book()?);
                        isolated.publish_bindings(
                            tx,
                            &crate::DEFAULT,
                            Some((&projects, &entry, &V::Null)),
                        )
                    })?;
                }
                let saved = isolated.draft(&["save", "trial", "new"], json!(a.text))?;
                let mut preview = isolated.draft(
                    &[
                        "propose",
                        "trial",
                        saved["revision"].as_str().unwrap(),
                        "0",
                        &a.text.len().to_string(),
                    ],
                    options,
                )?;
                preview.as_object_mut().unwrap().remove("receipt");
                preview["synthetic"] = json!(true);
                preview["digests"] = json!(digests);
                Ok(preview)
            }
        }
    }
    fn decide(&self, action: &str, a: Decision) -> Reply {
        self.0.draft(
            &[
                action,
                &a.id,
                &a.revision,
                &a.start.to_string(),
                &a.end.to_string(),
                &a.receipt,
                &a.choice.unwrap_or(0).to_string(),
            ],
            V::Null,
        )
    }
    pub(super) fn draft_accept(&self, a: Decision) -> Reply {
        self.decide("accept", a)
    }
    pub(super) fn draft_reject(&self, a: Decision) -> Reply {
        self.decide("reject", a)
    }
}
pub(super) fn write_new(path: &Path, bytes: &[u8]) -> Reply {
    use std::io::Write;
    let mut temp = tempfile::NamedTempFile::new_in(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?;
    temp.write_all(bytes)?;
    temp.persist_noclobber(path)?;
    Ok(json!({"sha256":resources::digest(bytes),"size":bytes.len()}))
}
