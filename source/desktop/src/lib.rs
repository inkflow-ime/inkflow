//! Shared, non-UI configuration engine.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value as V, json};
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;
#[path = "../../ui/src/assets.rs"]
pub mod assets;
pub mod collections;
mod voice;
mod releases;
mod drafts;
#[cfg_attr(windows, path = "../../windows/desktop/health.rs")]
pub mod health;
pub mod lexicon;
pub mod locale;
mod preferences;
mod programs;
mod routes;
mod scheme_package;
mod schemes;
pub use scheme_package::SchemePackage;
mod frontend;
pub use frontend::Frontend;
mod authoring;
pub mod operations;
mod packages;
mod plugins;
mod preset;

use inkflow_plugins::project as plugin_source;
mod publication;
use publication::Publication;
mod scopes;
pub mod themes;
#[cfg(windows)]
#[path = "../../windows/desktop/mod.rs"]
mod windows;

const PROFILE_FORMAT: &str = "inkflow-settings-11";
pub mod updates;
const BASE_POLICIES: [&str; 8] = [
    "default",
    "process",
    "passthrough",
    "remember",
    "native",
    "process-native",
    "passthrough-native",
    "remember-native",
];
static POLICIES: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut rules = Vec::new();
    for base in BASE_POLICIES {
        rules.push(base.to_owned());
        if let Some(modes) = REG["settings"]["preedit"]["enum"].as_array() {
            for mode in modes {
                rules.push(format!("{base}:{}", mode.as_str().unwrap()));
            }
        }
    }
    rules
});
fn valid_policy(value: &str) -> bool {
    POLICIES.iter().any(|p| p == value)
}
pub fn valid_rule_key(key: &str) -> bool {
    if valid_app(key) {
        return true;
    }
    if !cfg!(windows) {
        return false;
    }
    let mut parts = key.split('|');
    let field = |s: &str| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control);
    valid_app(parts.next().unwrap_or_default())
        && parts.next().is_some_and(field)
        && parts.next().is_none_or(field)
        && parts.next().is_none()
}
fn valid_rule(key: &str, value: &str) -> bool {
    valid_rule_key(key)
        && (valid_policy(value)
            || (key.contains('|')
                && matches!(
                    value,
                    "inherit:panel"
                        | "inherit:inline"
                        | "inherit-native"
                        | "inherit-native:panel"
                        | "inherit-native:inline"
                        | "inherit"
                )))
}
pub fn split_rule(value: &str) -> (&str, bool, &str) {
    let (rule, preedit) = value.split_once(':').unwrap_or((value, "inherit"));
    (language_policy(rule), rule.ends_with("native"), preedit)
}
fn language_policy(rule: &str) -> &str {
    if rule == "native" {
        "default"
    } else {
        rule.strip_suffix("-native").unwrap_or(rule)
    }
}

pub fn application_policy(language: &str, native: bool, preedit: &str) -> String {
    let base = if !native {
        language.to_owned()
    } else if language == "default" {
        "native".into()
    } else {
        format!("{language}-native")
    };
    if preedit == "inherit" {
        base
    } else {
        format!("{base}:{preedit}")
    }
}

pub const GROUPS: [&str; 6] = [
    "settings",
    "shortcuts",
    "applications",
    "pack_scopes",
    "packs",
    "phrases",
];
pub static REG: LazyLock<V> = LazyLock::new(|| {
    let mut reg: V = serde_json::from_str(include_str!("registry.json")).unwrap();
    #[cfg(not(windows))]
    reg["settings"].as_object_mut().unwrap().remove("preedit");
    reg["settings"]["count"]["maximum"] = json!(themes::panel::MAX_CANDIDATES);
    let spec = &mut reg["settings"]["scheme"];
    spec["default"] = json!(schemes::CATALOG.default);
    spec["enum"] = std::iter::once(json!(""))
        .chain(schemes::CATALOG.profiles.keys().map(|s| json!(s)))
        .collect();
    spec["labels"][""] = json!("直通");
    for provider in schemes::CATALOG.profiles.values() {
        let s = provider;
        spec["labels"][s["id"].as_str().unwrap()] = s["name"].clone();
    }
    #[cfg(windows)]
    let reg = {
        let mut r = reg;
        for group in ["settings", "shortcuts"] {
            if let Some(fields) = r[group].as_object_mut() {
                fields.retain(|key, _| Frontend::Tsf.supports(group, key));
            }
        }
        r
    };
    reg
});
pub static DEFAULT: LazyLock<V> = LazyLock::new(|| {
    let mut d = json!({"settings":{},"shortcuts":{},"applications":{},"pack_scopes":{},"packs":{},"phrases":{}});
    for (k, s) in REG["settings"].as_object().unwrap() {
        d["settings"][k] = s["default"].clone();
    }
    for line in include_str!("../../../app/shortcuts.conf").lines() {
        if let Some((k, v)) = line.split_once('=') {
            #[cfg(windows)]
            if REG["shortcuts"].get(k).is_none() && k != "pending" {
                continue;
            }
            d["shortcuts"][k] = json!(v);
        }
    }
    #[cfg(windows)]
    {
        d["shortcuts"]["switch"] = json!("Control+space");
    }
    d
});
pub fn timestamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
pub fn read(path: &Path, limit: u64) -> Result<String> {
    let meta = path.symlink_metadata()?;
    ensure!(meta.is_file() && meta.len() <= limit, "文件无效或过大");
    Ok(fs::read_to_string(path)?)
}
pub fn put(path: &Path, data: impl AsRef<[u8]>) -> Result<()> {
    let parent = path.parent().context("无效路径")?;
    fs::create_dir_all(parent)?;
    let mut file = NamedTempFile::new_in(parent)?;
    file.write_all(data.as_ref())?;
    file.persist(path)?;
    Ok(())
}
pub fn dump(v: &V) -> String {
    serde_json::to_string_pretty(v).unwrap() + "\n"
}
fn encode(v: &V) -> String {
    match v {
        V::Bool(b) => u8::from(*b).to_string(),
        V::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
fn valid(name: &str, value: &V) -> bool {
    preferences::valid(&REG["settings"][name], name, value)
}
pub use collections::valid_app;
fn wire(values: &V) -> V {
    values
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), json!(encode(v))))
        .collect()
}
fn decode(raw: &V) -> Result<V> {
    preferences::decode(&REG["settings"], raw, "")
        .context(operations::Failure("invalid_settings"))
        .context("preferences.json 配置项或类型无效")
}

#[cfg(not(windows))]
#[link(name = "xkbcommon")]
unsafe extern "C" {
    fn xkb_keysym_to_lower(sym: u32) -> u32;
    fn xkb_keysym_from_name(name: *const std::ffi::c_char, flags: u32) -> u32;
}
fn key_shape(s: &str) -> bool {
    s.len() <= 96
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_+,".contains(&c))
}
pub fn validate_keys(keys: &V) -> Result<()> {
        let mut base = keys.clone();
    for (id, value) in keys.as_object().context("invalid_keys")? {
        if DEFAULT["shortcuts"].get(id).is_none() {
            ensure!(extension_key(id), "未知快捷键 {id}");
            check_bindings(&json!({(id):value}),true).context(operations::Failure("invalid_key"))?;
            base.as_object_mut().unwrap().remove(id);
        }
    }
    validate_bindings(&base).context(operations::Failure("invalid_key"))
}
fn extension_key(id: &str) -> bool {
    !id.starts_with("plugin.") && inkflow_project_data::extension::qualified(id)
}
fn validate_bindings(keys: &V) -> Result<()> {
    check_bindings(keys, false)
}
fn check_bindings(keys: &V, edit: bool) -> Result<()> {
    let mut seen = std::collections::HashMap::new();
    for action in keys.as_object().context("缺少快捷键")?.keys() {
        let value = keys[action].as_str().context("快捷键不完整")?;
        ensure!(key_shape(value), "快捷键格式错误");
        if action == "pending" {
            ensure!(
                matches!(value, "raw" | "finish" | "cancel"),
                "切换时处理方式无效"
            );
            continue;
        }
        if value.is_empty() {
            continue;
        }
        for chord in value.split(',') {
            let mut mods = chord.split('+').collect::<Vec<_>>();
            let key = mods.pop().unwrap();
            let order = ["Control", "Alt", "Super", "Shift"];
            ensure!(
                order
                    .into_iter()
                    .filter(|m| mods.contains(m))
                    .eq(mods.iter().copied()),
                "修饰键顺序为 Control、Alt、Super、Shift"
            );
            #[cfg(windows)]
            let sym = match windows::vk(key) {
                n @ 0x70..=0x87 => n - 0x70 + 0xffbe,
                n => n,
            };
            #[cfg(not(windows))]
            let sym = {
                let c = std::ffi::CString::new(key)?;
                // SAFETY: c is NUL-terminated and lives through the synchronous XKB call.
                unsafe { xkb_keysym_from_name(c.as_ptr(), 0) }
            };
            ensure!(
                sym != 0 && sym != 0xffffff,
                locale::message("无效按键 {}", &[&key])
            );
            if ["Shift_", "Control_", "Alt_", "Super_", "Meta_", "ISO_"]
                .iter()
                .any(|s| key.starts_with(s))
            {
                let allowed = match action.as_str() {
                    "switch" => matches!(key, "Shift_L" | "Shift_R" | "Control_L" | "Control_R"),
                    route if route.starts_with("hold.") || route.starts_with("toggle.") => {
                        matches!(
                            key,
                            "Control_L" | "Control_R" | "Alt_L" | "Alt_R" | "Shift_L" | "Shift_R"
                        )
                    }
                    _ => false,
                };
                ensure!(mods.is_empty() && allowed, "该快捷键不支持单独使用此修饰键");
            } else if mods.is_empty() {
                ensure!(
                    (0xffbe..=0xffe0).contains(&sym)
                        || (edit || routes::composition_action(action))
                            && routes::editing_key(key),
                    "请使用组合键或功能键"
                );
            }
            if let Some(other) = seen.insert(routes::physical(chord)?, action) {
                return Err(routes::conflict(chord,action,other,"","explicit",&V::Null,&V::Null));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Store {
    pub root: PathBuf,
    pub base: PathBuf,
    pub home: PathBuf,
    expected: Option<String>,
    delivery: V,
    clear_epoch: Option<V>,
    notified: std::sync::Arc<std::sync::atomic::AtomicU8>,
}
#[cfg(not(windows))]
impl Store {
    pub fn locate() -> Result<Self> {
        let root = env::current_exe()?
            .parent()
            .and_then(Path::parent)
            .context("程序目录无效")?
            .to_path_buf();
        let data = preferences::data_dir().context("用户目录无效")?;
        Ok(Self {
            root,
            delivery: V::Null,
            clear_epoch: None,
            expected: None,
            notified: Default::default(),
            base: data.join("inkflow"),
            home: data.join(preferences::STUDIO),
        })
    }
    pub fn installed(&self) -> bool {
        updates::installed(&self.base)
    }
    pub fn active_root(&self) -> &Path {
        if self.installed()
            && env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("--preflight"))
        {
            &self.base
        } else {
            &self.root
        }
    }
    pub fn lock(&self) -> Result<File> {
        fs::create_dir_all(&self.home)?;
        let f = File::open(&self.home)?;
        f.lock()?;
        self.recover_publication()?;
        Ok(f)
    }
}
impl Store {
    pub fn notify(&self) {
        let ok = put(&self.home.join("settings.changed"), timestamp().to_string()).is_ok();
        self.notified
            .store(if ok { 1 } else { 2 }, std::sync::atomic::Ordering::Release);
    }
    pub fn prefs(&self) -> Result<V> {
        let mut p = DEFAULT.clone();
        p["settings"] = decode(&self.read_saved("preferences.json")?)?;
        let saved = self.read_saved("bindings.json")?;
        p["shortcuts"] = if saved.is_null() {json!({})} else {
            ensure!(saved.as_object().is_some_and(|m|m.len()==1) && saved["overrides"].is_object(),
                "bindings.json 缺少显式覆盖来源，请用原版本导出快捷键并在新档案中重新声明需要保留的覆盖");
            saved["overrides"].clone()
        };
        validate_keys(&p["shortcuts"])?;
        let rules = self.read_saved("applications.json")?;
        if let Some(map) = rules.as_object() {
            ensure!(
                map.iter()
                    .all(|(k, v)| v.as_str().is_some_and(|policy| valid_rule(k, policy))),
                "applications.json 格式无效"
            );
            p["applications"] = rules;
        }
        self.collections(&mut p)?;
        Ok(p)
    }
    fn work_path(&self) -> PathBuf {
        if cfg!(windows) {
            self.base.join("work")
        } else {
            self.base.clone()
        }
    }
    pub fn initialize(&self) -> Result<()> {
        ensure!(self.installed(), "请使用完整的 InkFlow 程序目录");
        let _guard = self.lock()?;
        #[cfg(windows)]
        self.preflight()?;
        if let Ok(expected) = env::var("INKFLOW_INSTALL_REVISION") {
            ensure!(
                self.preflight()? == expected,
                "预检后配置已有变化，请重新安装"
            );
        }
        let p = self.prefs()?;
        self.commit(false, |tx| {
            self.publish_runtime(tx, &p, &json!({"settings":{},"shortcuts":{}}))
        })
    }
    fn publish(&self, tx: &mut Publication, p: &V, fields: &V) -> Result<()> {
        collections::validate(p)?;
        for (group, file) in [
            ("pack_scopes", "pack-scopes.json"),
            ("packs", "packs.json"),

            ("applications", "applications.json"),
        ] {
            if fields.get(group).is_some() {
                tx.json(file, &p[group]);
            }
        }
        if fields.get("shortcuts").is_some() {
            tx.json("bindings.json",&json!({"overrides":p["shortcuts"]}));
        }
        if fields.get("phrases").is_some() {
            tx.text("vocabulary.txt", lexicon::words(&p["phrases"]));
        }
        if fields.get("settings").is_some() {
            tx.json("preferences.json", &wire(&p["settings"]));
        }
        self.publish_runtime(tx, p, fields)
    }
    fn publish_bindings(
        &self,
        tx: &mut Publication,
        p: &V,
        publication: Option<(&V, &V, &V)>,
    ) -> Result<()> {
        let mut keys = p["shortcuts"].clone();
        let frontend = self.frontend();
        keys.as_object_mut()
            .unwrap()
            .retain(|k, _| frontend.supports("shortcuts", k));
        let (entry, book) = match publication {
            Some((book, entry, activation)) => {
                let mut book = book.clone();
                book["activation"] = activation.clone();
                (entry.clone(), book)
            }
            None => {
                let entry = inkflow_project_data::snapshot_index(&self.home, None)
                    .map_err(anyhow::Error::msg)?
                    .map(|(_, e, _)| e);
                ensure!(
                    entry.is_some()
                        || ![
                            "objects",
                            "settings.changed",
                            "programs.json",
                            "bindings.json"
                        ]
                        .iter()
                        .any(|f| self.home.join(f).exists()),
                    "运行配置缺失，请先恢复 runtime.conf"
                );
                let entry = entry.unwrap_or(V::Null);
                let book = self.book_from_entry(&entry)?;
                (entry, book)
            }
        };
        self.routes(
            &Self::input_text(p, &tx.programs()?.unwrap_or(self.book()?)),
            &book,
            &keys,
        )?;
        // Private and uninitialized sessions receive only native shortcuts.
        keys = routes::native_only(&keys)?;
        keys.as_object_mut().unwrap().retain(|k,_| frontend.supports("shortcuts",k));
        #[cfg(windows)]
        let map = windows::keymap(&keys)?;
        #[cfg(not(windows))]
        let map = lines(&keys);
        let s = &p["settings"];
        let language = locale::resolve(s["ui_language"].as_str().context("无效界面语言")?);
        let mut conf = format!("ui_language={language}\n");
        for (k, v) in s.as_object().unwrap() {
            if REG["settings"][k]["application"] == true && frontend.supports("settings", k) {
                conf += &format!("{k}={}\n", encode(v));
            }
        }
        #[cfg(windows)]
        let mut window_id = 0u32;
        for (app, rule) in p["applications"].as_object().unwrap() {
            let value = rule.as_str().context("应用规则无效")?;
            #[cfg(windows)]
            if app.contains('|') {
                window_id += 1;
                conf += &format!("window.{window_id}={app}|{value}\n");
                continue;
            }
            #[cfg(windows)]
            let value = if let Some((base, mode)) = value.split_once(':') {
                conf += &format!("preedit.{app}={mode}\n");
                base
            } else {
                value
            };
            let value = if !frontend.rune_panel() {
                language_policy(value)
            } else {
                value
            };
            conf += &format!("rule.{app}={value}\n");
        }
        let mut body = format!("catalog={entry}\n{conf}");
        for line in map.lines() {
            body += &format!("key.{line}\n");
        }
        body += "complete=1\n";
        let revision = inkflow_project_data::resources::digest(body.as_bytes());
        let snapshot = format!("revision={revision}\n{body}");
        ensure!(
            snapshot.len() <= inkflow_project_data::PROJECT_LIMIT as usize,
            "运行配置过大"
        );
        tx.text(inkflow_project_data::CATALOG, snapshot);
        Ok(())
    }
    fn publish_runtime(&self, tx: &mut Publication, p: &V, fields: &V) -> Result<()> {
        let extended = collections::GROUPS.iter().any(|g| fields.get(*g).is_some());
        if ["shortcuts", "applications", "settings"]
            .iter()
            .any(|k| fields.get(*k).is_some())
        {
            self.publish_bindings(tx, p, None)?;
        }
        if fields.get("settings").is_some() || extended {
            Self::publish_input(tx, p, &self.book()?);
        }
        Ok(())
    }
    fn publish_input(tx: &mut Publication, p: &V, book: &V) {
        tx.text("input", Self::input_text(p, book));
    }
    fn input_text(p: &V, book: &V) -> String {
        let mut lines = input_settings(&p["settings"]);
        lines += &format!("vocabulary={}\n", p["phrases"]);
        lines += &format!("pack_scopes={}\npacks={}\n", p["pack_scopes"], p["packs"]);
        if book.get("items").is_some() {
            lines += &Self::program_lines(book, p["settings"]["scheme"].as_str().unwrap());
        }
        lines
    }
    pub fn history(&self) -> Result<Vec<V>> {
        match self.read_saved("history.json")? {
            V::Null => Ok(Vec::new()),
            V::Array(rows) => Ok(rows),
            _ => bail!("撤销记录格式无效"),
        }
    }
    fn record(&self, tx: &mut Publication, mut item: V) -> Result<()> {
        self.release_record(tx,&mut item)?;
        let mut history = self.history()?;
        history.push(item);
        history.drain(..history.len().saturating_sub(20));
        while history.len() > 1 && dump(&json!(history)).len() > 8_000_000 {
            history.remove(0);
        }
        ensure!(
            dump(&json!(history)).len() <= 8_000_000,
            "修改过大，请分批操作"
        );
        tx.json("history.json", &json!(history));
        Ok(())
    }
    pub fn change(
        &self,
        patch: V,
        remote: bool,
        preview: bool,
        revision: Option<&str>,
    ) -> Result<V> {
        let guard = self.lock()?;
        if remote {
            self.access(&patch)?;
        }
        let current = self.prefs()?;
        let version = Self::scope_revision(&patch, &current);
        if (!preview && remote && version.is_some()) || revision.is_some() {
            ensure!(
                revision == version.as_deref(),
                operations::Failure("conflict")
            );
        }
        let previous = current["pack_scopes"].clone();
        // IBus only exposes language. Preserve the renderer preference in
        // storage, including in the before/after values of an undo record.
        let mut patch = patch;
        let language_only = remote && !self.frontend().rune_panel();
        if language_only
            && let Some(rules) = patch.get_mut("applications").and_then(V::as_object_mut)
        {
            for (app, value) in rules {
                if let Some(lang) = value.as_str() {
                    ensure!(language_policy(lang) == lang, "当前输入框架不支持此项");
                    let native = current["applications"][app.as_str()]
                        .as_str()
                        .is_some_and(|p| p.ends_with("native"));
                    *value = json!(application_policy(lang, native, "inherit"));
                }
            }
        }
        let mut result = self.patch_from(current, &patch, remote, preview, false)?;
        if language_only
            && let Some(rules) = result["changes"]
                .get_mut("applications")
                .and_then(V::as_object_mut)
        {
            for value in rules.values_mut() {
                if let Some(policy) = value.as_str() {
                    *value = json!(language_policy(policy));
                }
            }
        }
        if preview && version.is_some() {
            result["revision"] = json!(version);
        }
        if preview && result["changes"].get("pack_scopes").is_some() {
            let mut old = json!({});
            if let Some(changes) = result["changes"]["pack_scopes"].as_object() {
                for name in changes.keys() {
                    old[name] = previous[name].clone();
                }
            }
            result["previous_scopes"] = old;
        }
        drop(guard);
        if result["applied"] == true && !result["changes"]["settings"]["renderer"].is_null() {
            result["reloaded"] = json!(health::command("ReloadDisplay").is_ok());
        }
        Ok(result)
    }

    fn access(&self, patch: &V) -> Result<()> {
        let frontend = self.frontend();
        for (group, row) in patch.as_object().context("无效修改")? {
            if matches!(group.as_str(), "settings" | "shortcuts") {
                for k in row.as_object().context("设置格式错误")?.keys() {
                    let field = operations::Issue::key(group, k);
                    ensure!(
                        REG[group].get(k).is_some()
                            || group == "shortcuts"
                                && (DEFAULT["shortcuts"].get(k).is_some() || extension_key(k)),
                        operations::Issue::new(
                            "unknown_field",
                            field.clone(),
                            "Use an action or setting listed by config describe."
                        )
                    );
                    ensure!(
                        frontend.supports(group, k),
                        operations::Issue::new(
                            "unsupported",
                            field,
                            "Choose an action or setting supported by this frontend in config describe."
                        )
                    );
                }
            }
        }
        Ok(())
    }
    fn prepare_patch(&self, old: &V, patch: &V, remote: bool) -> Result<(V, V)> {
        collections::validate_scopes(old)?;
        let mut new = old.clone();
        ensure!(
            !empty(patch),
            operations::Issue::new(
                "empty_patch",
                "$",
                "Supply at least one configuration group with changes."
            )
        );
        if remote {
            self.access(patch)?;
        }
        for (group, row) in patch.as_object().context("无效修改")? {
            ensure!(GROUPS.contains(&group.as_str()), "未知配置组");
            let row = row.as_object().context("设置必须是对象")?;
            ensure!(
                !row.is_empty() && row.len() <= 10000,
                operations::Issue::new(
                    "invalid_count",
                    group,
                    "Supply between 1 and 10000 entries."
                )
            );
            for (k, v) in row {
                match group.as_str() {
                    "settings" if k == "scheme" => {
                        let name = v.as_str().context(operations::Issue::new(
                            "invalid_setting",
                            "settings.scheme",
                            "Use a string ID from project list.",
                        ))?;
                        ensure!(
                            name.is_empty()
                                || schemes::CATALOG.profiles.contains_key(name)
                                || self.book()?["items"][name].is_object(),
                            operations::Issue::new(
                                "missing_scheme",
                                "settings.scheme",
                                "Choose an installed ID from project list."
                            )
                        );
                    }
                    "settings" => {
                        ensure!(
                            valid(k, v),
                            operations::Issue::new(
                                "invalid_setting",
                                operations::Issue::key(group, k),
                                "Use the type, range or enum declared by config describe."
                            )
                            .expected(REG["settings"][k].clone(), v)
                        )
                    }
                    "shortcuts" if v.is_null() => {
                        ensure!(
                            DEFAULT["shortcuts"].get(k).is_some() || extension_key(k),
                            operations::Failure("invalid_key")
                        );
                        new[group].as_object_mut().unwrap().remove(k);
                        continue;
                    }
                    "shortcuts" if extension_key(k) => {
                        let actions = self.action_directory()?;
                        let action = actions
                            .get(k)
                            .context(operations::Failure("unknown_action"))?;
                        check_bindings(&json!({(k):v}), action["edit"] == true)
                            .context(operations::Failure("invalid_key"))?;
                    }
                    "shortcuts" => {
                        ensure!(DEFAULT["shortcuts"].get(k).is_some(), "未知快捷键");
                        validate_bindings(&json!({(k):v})).context(operations::Issue::new("invalid_key",operations::Issue::key(group,k),"Use config describe for actions and modifiers in Control+Alt+Super+Shift order."))?;
                    }
                    "pack_scopes" if v.is_null() => {
                        ensure!(
                            old["packs"].get(k).is_some() || patch["packs"].get(k).is_some(),
                            "词库不存在"
                        );
                        new[group].as_object_mut().unwrap().remove(k);
                        continue;
                    }
                    "pack_scopes" => {
                        new[group][k] = collections::scope(v)?;
                        continue;
                    }
                    "packs" | "phrases" => {
                        if v.is_null() {
                            if group == "packs" {
                                ensure!(patch["pack_scopes"][k].is_null(), "无效的词库使用范围");
                                new["pack_scopes"].as_object_mut().unwrap().remove(k);
                            }
                            new[group].as_object_mut().unwrap().remove(k);
                        } else {
                            new[group][k] = v.clone();
                        }
                        continue;
                    }
                    _ => {
                        ensure!(
                            valid_rule_key(k),
                            operations::Issue::new(
                                "invalid_app",
                                "applications.*",
                                "Check config describe.window_rule for supported application keys."
                            )
                        );
                        if v.is_null() {
                            new[group].as_object_mut().unwrap().remove(k);
                            continue;
                        }
                        ensure!(
                            v.as_str().is_some_and(|policy| valid_rule(k, policy)),
                            operations::Issue::new(
                                "invalid_policy",
                                "applications.*",
                                "Use an application mode supported by config describe."
                            )
                        );
                    }
                }
                new[group][k] = v.clone();
            }
        }
        if patch.get("shortcuts").is_some() {
            validate_keys(&new["shortcuts"])?;
        }
        collections::validate(&new)?;
        let delta = diff(old, &new);
        if remote {
            self.access(&delta)?;
        }
        #[cfg(not(windows))]
        if delta.get("shortcuts").is_some()
            && self
                .base
                .parent()
                .is_some_and(|data| data.join("fcitx5/addon/inkflow.conf").is_file())
        {
            health::check_shortcuts(&delta["shortcuts"])?;
        }
        Ok((new, delta))
    }

    fn patch_from(&self, old: V, patch: &V, remote: bool, preview: bool, undo: bool) -> Result<V> {
        let (new, delta) = self.prepare_patch(&old, patch, remote)?;
        if preview
            && ["shortcuts", "applications", "settings"]
                .iter()
                .any(|k| delta.get(*k).is_some())
        {
            self.publish_bindings(&mut Publication::default(), &new, None)?;
        }
        let apply = !preview && !empty(&delta);
        let mut result = json!({"changes":delta,"applied":apply});
        if preview
            && (patch.get("shortcuts").is_some() || patch["settings"].get("scheme").is_some())
        {
            let plugins = self.locked_plugins()?;
            result["routing"] = self.preview_routes(&new, &self.book()?, &plugins)?;
        }
        if ["scheme", "mixed", "learning", "output_script"]
            .iter()
            .any(|&k| patch["settings"].get(k).is_some())
        {
            let book = self.book()?;
            let caps = Self::capabilities(&book, &new["settings"]);
            result["personal_scheme_active"] =
                json!(book["items"][new["settings"]["scheme"].as_str().unwrap()].is_object());
            for key in ["mixed", "learning", "output_script"] {
                if patch["settings"].get(key).is_some() {
                    result["supported_by_scheme"][key] = caps[key].clone();
                }
            }
        }
        if apply {
            self.commit(undo, |tx| {
                self.publish(tx, &new, &delta)?;
                if remote && !undo {
                    let mut entry = json!({"before":diff(&new,&old),"after":delta});
                    if let Some(revision) = Self::scope_revision(&entry["before"], &new) {
                        entry["scope_revision"] = json!(revision);
                    }
                    self.record(tx, entry)?;
                }
                Ok(())
            })?;
        }
        Ok(result)
    }
    pub fn undo(&self, remote: bool, preview: bool) -> Result<V> {
        let guard = self.lock()?;
        let mut history = self.history()?;
        let action = history.pop().context("没有可撤销的 AI 修改")?;
        let (before, after) = (&action["before"], &action["after"]);
        if action["preset"] == true {
            return self.restore_preset(
                before,
                after,
                &action["added"],
                &action["removed"],
                &action["replaced"],
                preview,
            );
        }
        if action["ui_remove"] == true {
            let key = before["id"].as_str().context("invalid_history")?;
            ensure!(
                themes::id(key) && key.starts_with("studio-"),
                "invalid_history"
            );
            let files = self.expand_ui(before["files"].clone())?;
            ensure!(
                !self.theme_dir(key).try_exists()?
                    && !self.home.join("themes").join(key).try_exists()?,
                operations::Failure("conflict")
            );
            if preview {
                return Ok(V::Null);
            }
            return self.commit(true, |tx| {
                self.stage_theme(tx, true, key, &files)?;
                self.stage_theme(tx, false, key, &files)?;
                Ok(themes::revision(key, &files))
            });
        }
        if action["ui_create"] == true {
            let key = after["id"].as_str().context("invalid_history")?;
            if preview {
                self.removable_ui(
                    None,
                    key,
                    after["revision"].as_str().context("invalid_history")?,
                )?;
                return Ok(V::Null);
            }
            return self.commit(true, |tx| {
                self.detach_ui(
                    tx,
                    key,
                    after["revision"].as_str().context("invalid_history")?,
                )?;
                Ok(json!({"removed":key}))
            });
        }
        if action["priority"] == true {
            ensure!(
                self.input_order()?["priorities"] == *after,
                "revision_conflict"
            );
            if preview {
                return Ok(V::Null);
            }
            self.commit(true, |tx| {
                tx.text("priorities", before.to_string());
                Ok(())
            })?;
            return self.input_order();
        }
        if action["plugin"] == true {
            drop(guard);
            return self.undo_plugin(&action, remote, preview);
        }

        if action["program"] == true {
            return self.undo_program(before, after, remote, &action["linked"], preview);
        }
        let result = if action["theme_edit"] == true {
            if preview {
                self.check_update(
                    after["id"].as_str().context("invalid_history")?,
                    after["revision"].as_str().context("invalid_history")?,
                )?;
                self.expand_ui(before["files"].clone())?;
                return Ok(V::Null);
            }
            self.commit(true, |tx| self.restore_theme(tx, before, after))?
        } else if action["theme"] == true {
            if preview {
                return self.undo_theme(None, before, after);
            }
            self.commit(true, |tx| self.undo_theme(Some(tx), before, after))?
        } else {
            if remote {
                self.access(before)?;
            }
            let now = self.prefs()?;
            if let Some(revision) = action["scope_revision"].as_str() {
                ensure!(
                    Self::scope_revision(before, &now).as_deref() == Some(revision),
                    "已手动修改，未覆盖当前设置"
                );
            }
            for (group, row) in after.as_object().context("记录已损坏")? {
                for (k, v) in row.as_object().context("记录已损坏")? {
                    ensure!(now[group][k] == *v, "已手动修改，未覆盖当前设置");
                }
            }
            self.patch_from(now, before, remote, preview, true)?
        };
        drop(guard);
        if !preview && before["settings"].get("renderer").is_some() {
            let _ = health::command("ReloadDisplay");
        }
        Ok(result)
    }
    pub fn profile(&self) -> Result<V> {
        let _guard = self.lock()?;
        Ok(profile(self.prefs()?))
    }
    pub fn import_profile(&self, raw: &V, preview: bool) -> Result<V> {
        ensure!(
            raw["format"] == PROFILE_FORMAT,
            operations::Issue::new(
                "invalid_profile",
                "profile.format",
                "Use the format from config export."
            )
        );
        ensure!(
            raw.as_object()
                .is_some_and(|obj| obj.len() == GROUPS.len() + 1)
                && GROUPS.iter().all(|&key| raw[key].is_object()),
            operations::Issue::new(
                "invalid_profile",
                "profile",
                "Include all six config export groups, even empty ones."
            )
        );
        let values = decode(&raw["settings"]).context(operations::Issue::new(
            "invalid_settings",
            "profile.settings",
            "Use settings from config export without changing the storage format.",
        ))?;
        ensure!(
            wire(&values) == raw["settings"],
            operations::Failure("invalid_request")
        );
        validate_keys(&raw["shortcuts"])?;
        let guard = self.lock()?;
        let prev = self.prefs()?;
        // An export contains all defaults, including settings unavailable on
        // this frontend. Only actual changes require frontend support.
        let mut patch =
            json!({"settings":group_diff(&prev["settings"],&values),"shortcuts":raw["shortcuts"]});
        for k in prev["shortcuts"]
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| raw["shortcuts"].get(*k).is_none())
        {
            patch["shortcuts"][k] = V::Null;
        }
        // A complete backup replaces each group. Only construct removals after
        // checking that every group is present, including empty dictionaries.
        for group in ["applications", "packs", "pack_scopes", "phrases"] {
            let mut entries = raw[group].as_object().unwrap().clone();
            ensure!(!entries.values().any(V::is_null), "设置不完整或冲突");
            for key in prev[group].as_object().unwrap().keys() {
                entries.entry(key.clone()).or_insert(V::Null);
            }
            if !entries.is_empty() {
                patch[group] = V::Object(entries);
            }
        }
        patch.as_object_mut().unwrap().retain(|_, v| !empty(v));
        if empty(&patch) {
            return Ok(json!({"changes":{},"applied":false}));
        }
        let result = self.patch_from(prev, &patch, true, preview, false)?;
        drop(guard);
        if !preview
            && result["applied"] == true
            && !result["changes"]["settings"]["renderer"].is_null()
        {
            let _ = health::command("ReloadDisplay");
        }
        Ok(result)
    }
}
fn profile(mut p: V) -> V {
    p["format"] = json!(PROFILE_FORMAT);
    p["settings"] = wire(&p["settings"]);
    p
}
fn empty(v: &V) -> bool {
    v.as_object().is_none_or(|o| o.is_empty())
}
fn input_settings(settings: &V) -> String {
    settings
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, _)| {
            matches!(
                k.as_str(),
                "count"
                    | "scheme"
                    | "chinese"
                    | "mixed"
                    | "output_script"
                    | "split"
                    | "learning"
                    | "inline"
            )
        })
        .map(|(k, v)| format!("{k}={}\n", encode(v)))
        .collect()
}

fn lines(v: &V) -> String {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| format!("{k}={}\n", encode(v)))
        .collect()
}
// Omitted entries in a full draft are deletions in a sparse patch.
fn group_diff(a: &V, b: &V) -> V {
    let mut out = json!({});
    for k in a.as_object().unwrap().keys() {
        if b.get(k).is_none() {
            out[k] = V::Null;
        }
    }
    for (k, v) in b.as_object().unwrap() {
        if a[k] != *v {
            out[k] = v.clone();
        }
    }
    out
}

fn diff(a: &V, b: &V) -> V {
    let mut out = json!({});
    for g in GROUPS {
        let delta = group_diff(&a[g], &b[g]);
        if !empty(&delta) {
            out[g] = delta;
        }
    }
    out
}
