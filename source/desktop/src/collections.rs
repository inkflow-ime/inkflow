//! Only explicit phrase and pack definitions are shared. Learned words
//! and remembered languages stay in the engine and Fcitx respectively.
use super::*;
use inkflow_project_data::pack;
pub use pack::valid_app;
use pack::valid_entry;
pub(crate) use pack::{MAX_ENTRIES, MAX_PHRASES, valid_phrase};
use std::collections::HashSet;

pub const GROUPS: [&str; 3] = ["packs", "phrases", "pack_scopes"];

pub enum PackMode {
    New,
    Append(String),
    Replace(String),
}
impl PackMode {
    pub fn target(&self) -> Option<&str> {
        match self {
            Self::New => None,
            Self::Append(name) | Self::Replace(name) => Some(name),
        }
    }
}

struct PackUsage {
    dictionaries: usize,
    entries: usize,
    bytes: usize,
}

impl PackUsage {
    fn measure(packs: &V) -> Result<Self> {
        let items = packs.as_object().context("词库格式无效")?;
        Ok(Self {
            dictionaries: items.len(),
            entries: items
                .values()
                .filter_map(|p| p["entries"].as_array())
                .map(Vec::len)
                .sum(),
            bytes: dump(packs).len(),
        })
    }

    fn check(&self, extra_bytes: usize) -> Result<()> {
        ensure!(self.dictionaries <= 32, "最多保存 32 个独立词库");
        ensure!(self.entries <= MAX_ENTRIES, "所有独立词库合计最多 10000 条");
        ensure!(
            self.bytes + extra_bytes <= 900_000,
            "独立词库总大小不能超过 900000 字节"
        );
        Ok(())
    }
}

pub struct PackPreview {
    pub mode: PackMode,
    before: Vec<V>,
    entries: Vec<V>,
    added: usize,
    pub duplicates: usize,
    pub invalid: usize,
    usage: PackUsage,
}
impl PackPreview {
    pub fn count(&self) -> usize {
        self.added
    }
    pub fn check_limits(&self, name: &str) -> Result<()> {
        // New names cannot contain JSON escapes. Count their UTF-8 bytes as
        // the user types without serializing the entire dictionary on each frame.
        let extra = if self.mode.target().is_none() {
            name.trim().len()
        } else {
            0
        };
        self.usage.check(extra)
    }
    pub fn previous(&self) -> usize {
        self.before.len()
    }
    pub fn total(&self) -> usize {
        self.entries.len()
    }
}

impl Store {
    pub fn preview_pack(&self, mode: PackMode, path: &Path) -> Result<PackPreview> {
        let rows = lexicon::import_rows(path)?;
        let mut packs = {
            let _guard = self.lock()?;
            self.prefs()?["packs"].take()
        };
        let before = match mode.target() {
            Some(name) => std::mem::take(
                packs[name]["entries"]
                    .as_array_mut()
                    .context("词库不存在")?,
            ),
            None => Vec::new(),
        };
        // Match the final pack representation. Kind, weight and syllable
        // separators do not distinguish entries in independent dictionaries.
        let mut seen = HashSet::new();
        if let PackMode::Append(_) = mode {
            for pair in &before {
                seen.insert((
                    pair[0].as_str().context("词库格式无效")?.to_owned(),
                    pair[1].as_str().context("词库格式无效")?,
                ));
            }
        }
        let mut incoming = Vec::new();
        let mut duplicates = 0;
        let mut invalid = 0;
        for row in &rows {
            let key = if row["kind"] == "pack" {
                row["key"].as_str().unwrap_or_default().to_owned()
            } else {
                row["key"]
                    .as_str()
                    .unwrap_or("")
                    .to_lowercase()
                    .replace([' ', '\''], "")
            };
            let val = row["value"].as_str().unwrap_or("").trim();
            if (row["kind"] != "pack" && !lexicon::supported(row)) || !valid_entry(&key, val) {
                invalid += 1;
            } else if !seen.insert((key.clone(), val)) {
                duplicates += 1;
            } else {
                incoming.push(json!([key, val]));
            }
        }
        let name = mode.target().unwrap_or("");
        let mut entries = if matches!(mode, PackMode::Append(_)) {
            before.clone()
        } else {
            Vec::new()
        };
        let added = incoming.len();
        entries.extend(incoming);
        let enabled = packs[name]["enabled"].as_bool().unwrap_or(true);
        let target = packs[name].get("scheme").cloned();
        packs[name] = json!({"enabled":enabled,"entries":entries});
        if let Some(id) = target {
            packs[name]["scheme"] = id;
        }
        Ok(PackPreview {
            mode,
            before,
            entries,
            added,
            duplicates,
            invalid,
            usage: PackUsage::measure(&packs)?,
        })
    }

    pub fn save_pack(&self, preview: &PackPreview, new_name: &str) -> Result<()> {
        ensure!(preview.count() > 0, "没有可导入的新词条");
        let name = preview.mode.target().unwrap_or(new_name.trim());
        let _guard = self.lock()?;
        let current = self.prefs()?;
        let pack = &current["packs"][name];
        // Only the entries affect preview counts. Keep a concurrent toggle,
        // but never overwrite additions or recreate a deleted dictionary.
        match preview.mode {
            PackMode::New => ensure!(pack.is_null(), "词库名称已存在"),
            _ => ensure!(
                pack["entries"].as_array() == Some(&preview.before),
                "词库已变更，请重新选择文件并预览"
            ),
        }
        let enabled = pack["enabled"].as_bool().unwrap_or(true);
        let mut updated = json!({"enabled":enabled,"entries":preview.entries});
        if let Some(id) = pack.get("scheme") {
            updated["scheme"] = id.clone();
        }
        self.patch_from(
            current,
            &json!({"packs":{(name):updated}}),
            true,
            false,
            false,
        )?;
        Ok(())
    }
}

use pack::valid_name;
fn fields(v: &V, allowed: &[&str]) -> Result<()> {
    ensure!(
        v.as_object()
            .is_some_and(|obj| obj.keys().all(|k| allowed.contains(&k.as_str()))),
        "存在无效字段"
    );
    Ok(())
}
fn list<'a>(v: &'a V, k: &str) -> Result<&'a [V]> {
    if v.get(k).is_none() {
        return Ok(&[]);
    }
    Ok(v[k].as_array().context("需要列表")?)
}
pub fn scope(v: &V) -> Result<V> {
    let apps = pack::applications(v).context("请填写有效的应用标识")?;
    Ok(json!({"applications":apps}))
}

pub fn validate_scopes(p: &V) -> Result<()> {
    for (name, value) in p["pack_scopes"].as_object().context("无效的词库使用范围")? {
        ensure!(
            p["packs"].get(name).is_some() && scope(value)? == *value,
            "无效的词库使用范围"
        );
    }
    Ok(())
}

pub fn validate(p: &V) -> Result<()> {
    validate_scopes(p)?;
    PackUsage::measure(&p["packs"])?.check(0)?;
    let packs = p["packs"].as_object().unwrap();
    for (name, pack) in packs {
        ensure!(
            valid_name(name),
            "词库名仅支持汉字、字母、数字、短横线和下划线，最多 48 字节"
        );
        fields(pack, &["entries", "enabled", "scheme"])?;
        ensure!(
            pack.get("scheme")
                .is_none_or(|v| v.as_str().is_some_and(inkflow_project_data::valid_id)),
            "词库方案标识无效"
        );
        ensure!(pack["enabled"].is_boolean(), "请指定词库开关");
        let entries = list(pack, "entries")?;
        ensure!(!entries.is_empty(), "词库不能为空");
        let mut unique = HashSet::new();
        for e in entries {
            let k = e[0].as_str().unwrap_or("");
            let v = e[1].as_str().unwrap_or("");
            ensure!(
                e.as_array().is_some_and(|a| a.len() == 2)
                    && valid_entry(k, v)
                    && unique.insert((k, v)),
                "无效或重复词条，编码须为 1–64 字节且不含空白和控制字符"
            );
        }
    }
    for (k, v) in p["phrases"].as_object().context("短语格式无效")? {
        ensure!(
            valid_phrase(k, v.as_str().unwrap_or("")),
            "无效的短语编码或内容"
        );
    }
    ensure!(
        p["phrases"].as_object().unwrap().len() <= MAX_PHRASES,
        "快捷短语过多"
    );
    Ok(())
}

impl Store {
    pub(super) fn collections(&self, p: &mut V) -> Result<()> {
        for (key, file) in [("packs", "packs.json"), ("pack_scopes", "pack-scopes.json")] {
            let value = self.read_saved(file)?;
            if !value.is_null() {
                p[key] = value;
            }
        }
        p["phrases"] = self.vocabulary()?;
        validate(p)
    }
}
