//! Theme snapshots hash both source and declared assets.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(not(windows))]
use std::process::{Command, Stdio};
#[allow(dead_code)]
#[path = "../../bindings/generated/panel.rs"]
pub mod panel;

pub static STOCK: LazyLock<Vec<&str>> =
    LazyLock::new(|| include_str!("../../themes.txt").lines().collect());
pub use assets::safe_name as id;

// Both SDKs describe the same Rune host. Support is per backend, not a
// promise that a compositor granted a request or that Shell is enabled.
pub fn window_capabilities() -> V {
    json!({
        "manifest":"manifest.windows[] (NativeWindow), surface selects main or shared window",
        "script":"@inkflow.window, windowEvent, @rune/ui.imeWindowRegion",
        "os":std::env::consts::OS,
        "controls":["state","displays","open","close","show","hide","focus","drag","dragResize",
            "resize","resizeInstant","sizeLimits","aspectRatio","position","center","resizeAnchor",
            "title","resizable","minimized","maximized","fullscreen","transparent","borderless",
            "alwaysOnTop","clickThrough","inputRegions","opacity","colorScheme","backdrop"],
        "wayland":{"inputRegions":"surface-local rectangles, not automatic alpha hit testing",
            "shell":"GNOME extension v7 for position, center, alwaysOnTop and skipTaskbar. Read window(name, 'state').desktop",
            "focus":"openInactive is a request. noActivate cannot prevent compositor focus"},
        "windows":{"noActivate":true,"toolWindow":true,"undecoratedShadow":true},
        "units":"logical except physicalSize and displays (physical pixels)"
    })
}

pub fn native_example() -> V {
    serde_json::from_str(include_str!("../../../sdk/native.json"))
        .expect("bundled Rune window example")
}

fn validate(files: &V) -> Result<assets::Assets> {
    assets::sources(files)
        .map(|(_, images)| images)
        .map_err(anyhow::Error::msg)
}
pub fn manifest(files: &V) -> V {
    serde_json::from_str(files["manifest.json"].as_str().unwrap_or("")).unwrap_or(V::Null)
}
pub fn read_package(path: &Path) -> Result<V> {
    let raw = read(path, assets::PACKAGE_LIMIT)?;
    let mut package = operations::parse(raw.as_bytes())?;
    ensure!(
        package
            .as_object()
            .unwrap()
            .keys()
            .all(|s| matches!(s.as_str(), "files" | "assets" | "manifest")),
        "invalid_ui"
    );
    let fields = package.as_object_mut().context("无效界面包")?;
    let files = fields.remove("files").context("缺少源码")?;
    let images = fields.remove("assets").unwrap_or_default();
    let files = unpack(&package["manifest"], files, images)?;
    validate(&files)?;
    Ok(files)
}
pub fn unpack(manifest: &V, mut files: V, images: V) -> Result<V> {
    ensure!(
        files
            .as_object()
            .is_some_and(|map| map.keys().all(|name| assets::source(name))),
        "无效源码文件"
    );
    assets::attach(&mut files, images).map_err(anyhow::Error::msg)?;
    files["manifest.json"] = V::String(dump(manifest));
    Ok(files)
}
pub fn bundle(mut files: V) -> V {
    let m = manifest(&files);
    let map = files.as_object_mut().unwrap();
    map.remove("manifest.json");
    let mut images = json!({});
    map.retain(|path, data| {
        if let Some(name) = path.strip_prefix(assets::PREFIX) {
            images[name] = data.take();
            return false;
        }
        true
    });
    let mut result = json!({"manifest":m});
    result["files"] = files;
    if images != json!({}) {
        result["assets"] = images;
    }
    result
}
fn write_dir(dir: &Path, files: &V) -> Result<()> {
    write_sources(dir, files, validate(files)?)
}
fn write_sources(dir: &Path, files: &V, images: assets::Assets) -> Result<()> {
    for (name, image) in images {
        put(&dir.join("assets").join(name), &*image.bytes)?;
    }
    for (name, text) in files.as_object().unwrap() {
        if !name.starts_with(assets::PREFIX) {
            put(&dir.join(name), text.as_str().unwrap())?;
        }
    }
    Ok(())
}
pub fn revision(key: &str, files: &V) -> V {
    json!({"id":key,"revision":programs::hash(files)})
}
// Snapshots keep immutable object references outside the bounded undo journal.
// The stamp always identifies the complete portable project, including asset bytes.
pub(super) fn snapshot_revision(files: &V) -> V {
    files
        .get("$revision")
        .cloned()
        .unwrap_or_else(|| json!(programs::hash(files)))
}

impl Store {
    pub(super) fn compact_ui(&self, files: &mut V) -> Result<()> {
        for (key, value) in files.as_object_mut().context("无效主题")? {
            if !key.starts_with(assets::PREFIX) {
                continue;
            }
            if let Some(encoded) = value.as_str() {
                let bytes = STANDARD.decode(encoded)?;
                let meta = json!({"sha256":inkflow_project_data::resources::digest(&bytes),"size":bytes.len()});
                *value = if inkflow_project_data::resources::verify(&self.home, &meta).is_ok() {
                    meta
                } else {
                    packages::stage(&self.home, bytes.as_slice())?
                };
            }
        }
        Ok(())
    }

    pub(super) fn ui_snapshot(&self, mut files: V) -> Result<V> {
        let version = programs::hash(&files);
        self.compact_ui(&mut files)?;
        files["$revision"] = json!(version);
        Ok(files)
    }

    pub(super) fn expand_ui(&self, mut files: V) -> Result<V> {
        let map = files.as_object_mut().context("无效主题")?;
        let stamp = map.remove("$revision");
        let mut fonts = assets::FONT_BYTES as u64;
        let mut images = assets::MAX_BYTES as u64;
        for (path, value) in map {
            let Some(name) = path.strip_prefix(assets::PREFIX) else {
                continue;
            };
            let remaining = if assets::is_font(name) {
                &mut fonts
            } else {
                &mut images
            };
            if value.is_object() {
                let data = inkflow_project_data::resources::read(&self.home, value, *remaining)
                    .map_err(anyhow::Error::msg)?;
                *remaining -= data.len() as u64;
                *value = V::String(STANDARD.encode(data));
            }
        }
        if let Some(version) = stamp {
            ensure!(version == programs::hash(&files), "主题历史资源已变化");
        }
        Ok(files)
    }

    pub fn selection(&self) -> Result<Option<String>> {
        Ok(self
            .read_saved("selection.json")?
            .as_str()
            .map(str::to_owned))
    }
    pub fn current(&self) -> Result<String> {
        let path = self.base.join("active");
        if self.installed() && path.try_exists()? {
            let key = read(&path, 64)?;
            ensure!(id(key.trim()), "当前主题编号无效");
            return Ok(key.trim().into());
        }
        Ok(self.selection()?.unwrap_or_else(|| STOCK[0].into()))
    }
    pub(super) fn theme_dir(&self, key: &str) -> PathBuf {
        #[cfg(windows)]
        {
            let user = self.base.join("themes").join(key);
            if user.is_dir() {
                return user;
            }
        }
        self.active_root().join("themes").join(key)
    }
    fn source_dir(&self, key: &str) -> Result<PathBuf> {
        let live = self.theme_dir(key);
        if key.starts_with("studio-") && !live.try_exists()? {
            return Ok(self.home.join("themes").join(key));
        }
        Ok(live)
    }
    pub fn files(&self, key: &str) -> Result<V> {
        ensure!(id(key), "无效主题编号");
        let dir = self.source_dir(key)?;
        Self::read_ui_dir(&dir)
    }
    pub(super) fn read_ui_dir(dir: &Path) -> Result<V> {
        let (mut files, _, images) =
            assets::directory(&dir, None, None).map_err(anyhow::Error::msg)?;
        for (name, image) in images {
            files[format!("{}{name}", assets::PREFIX)] = V::String(STANDARD.encode(&*image.bytes));
        }
        Ok(files)
    }
    pub fn theme_list(&self) -> Vec<(String, String)> {
        let mut keys = STOCK.iter().map(|&k| k.to_owned()).collect::<Vec<_>>();
        for root in [
            self.active_root().join("themes"),
            #[cfg(windows)]
            self.base.join("themes"),
            self.home.join("themes"),
        ] {
            if let Ok(entries) = fs::read_dir(root) {
                for item in entries.flatten() {
                    let key = item.file_name().to_string_lossy().into_owned();
                    if id(&key) && !keys.contains(&key) {
                        keys.push(key);
                    }
                }
            }
        }
        keys[STOCK.len()..].sort();
        keys.into_iter()
            .filter_map(|k| {
                let dir = self.source_dir(&k).ok()?;
                if !dir.symlink_metadata().ok()?.is_dir() {
                    return None;
                }
                let raw = read(&dir.join("manifest.json"), assets::MANIFEST_BYTES as u64).ok()?;
                let info: V = serde_json::from_str(&raw).ok()?;
                let name = info["name"].as_str()?.chars().take(28).collect();
                Some((k, name))
            })
            .collect()
    }
    // A utility window can be installed without replacing the user's input panel.
    pub(super) fn removable_ui(
        &self,
        mut tx: Option<&mut Publication>,
        key: &str,
        revision: &str,
    ) -> Result<V> {
        ensure!(
            id(key)
                && key.starts_with("studio-")
                && !STOCK.contains(&key)
                && self.current()? != key,
            "protected_theme"
        );
        ensure!(
            !self.book()?["bindings"]
                .as_object()
                .unwrap()
                .values()
                .any(|v| v["theme"] == key),
            "theme_in_use"
        );
        let mut saved = V::Null;
        for (studio, root) in [(true, &self.home), (false, &self.base)] {
            let parent = root.join("themes");
            let path = parent.join(key);
            if !path.try_exists()? {
                continue;
            }
            let files = Self::read_ui_dir(&path)?;
            ensure!(programs::hash(&files) == revision, "revision_conflict");
            saved = files;
            if let Some(tx) = tx.as_deref_mut() {
                tx.remove_theme(studio, key, &parent)?;
            }
        }
        ensure!(!saved.is_null(), "theme_missing");
        Ok(saved)
    }
    pub(super) fn detach_ui(&self, tx: &mut Publication, key: &str, revision: &str) -> Result<V> {
        let saved = self.removable_ui(Some(tx), key, revision)?;
        self.ui_snapshot(saved)
    }
    pub fn remove_ui(&self, key: &str, revision: &str) -> Result<V> {
        let _guard = self.lock()?;
        self.commit(false, |tx| {
            let saved = self.detach_ui(tx, key, revision)?;
            self.record(
                tx,
                json!({"ui_remove":true,"before":{"id":key,"files":saved},"after":{}}),
            )?;
            Ok(json!({"removed":key}))
        })
    }
    pub fn install_ui(&self, files: V) -> Result<V> {
        self.check_theme(&files)?;
        let _guard = self.lock()?;
        let key = format!("studio-{:016x}", timestamp() as u64);
        ensure!(
            !self.theme_dir(&key).try_exists()?
                && !self.home.join("themes").join(&key).try_exists()?,
            "项目已存在"
        );
        self.commit(false, |tx| {
            self.stage_theme(tx, true, &key, &files)?;
            if self.installed() {
                self.stage_theme(tx, false, &key, &files)?;
            }
            self.record(
                tx,
                json!({"ui_create":true,"before":{},"after":revision(&key,&files)}),
            )
        })?;
        let mut result = revision(&key, &files);
        result["applied"] = json!(true);
        Ok(result)
    }
    pub fn launch_ui(&self, id: &str) -> Result<V> {
        let files = self.files(id)?;
        let m = manifest(&files);
        ensure!(
            m["api"] == panel::THEME_API && m["windows"].as_array().is_some_and(|w| !w.is_empty()),
            "项目没有声明独立窗口"
        );
        ensure!(self.theme_dir(id).is_dir(), "请先发布项目");
        let exe = self.active_root().join(if cfg!(windows) {
            "InkFlow-Panel.exe"
        } else {
            "lib/inkflow-panel"
        });
        let mut child = std::process::Command::new(exe)
            .args(["--app", id])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        let pid = child.id();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(json!({"id":id,"pid":pid}))
    }
    pub(super) fn check_view(&self, project: &V, view: &V, assets: &V) -> Result<()> {
        let (files, _, images) =
            assets::plugin_view(&self.home, project, view, assets).map_err(anyhow::Error::msg)?;
        self.draft_output(&files, images, "--check").map(|_| ())
    }
    pub fn check_theme(&self, files: &V) -> Result<()> {
        self.draft_output(files, validate(files)?, "--check")
            .map(|_| ())
    }
    pub fn thumbnail(&self, files: &V) -> Result<(u32, u32, Vec<u8>)> {
        let mut data = self.draft_output(files, validate(files)?, "--thumbnail")?;
        ensure!(data.len() >= 8, "E_THUMBNAIL");
        let w = u32::from_le_bytes(data[..4].try_into()?);
        let h = u32::from_le_bytes(data[4..8].try_into()?);
        ensure!(
            (1..=panel::W as u32).contains(&w)
                && (1..=panel::H as u32).contains(&h)
                && data.len() == 8 + (w * h * 4) as usize,
            "E_THUMBNAIL"
        );
        data.drain(..8);
        Ok((w, h, data))
    }
    #[cfg(windows)]
    fn draft_output(&self, files: &V, images: assets::Assets, action: &str) -> Result<Vec<u8>> {
        let temp = tempfile::tempdir()?;
        write_sources(&temp.path().join("InkFlow/themes/draft"), files, images)?;
        self.validate_draft(temp.path(), action)
    }
    #[cfg(not(windows))]
    fn draft_output(&self, files: &V, images: assets::Assets, action: &str) -> Result<Vec<u8>> {
        let temp = tempfile::tempdir()?;
        write_sources(temp.path(), files, images)?;
        let result = Command::new("/usr/bin/timeout")
            .args([
                "10",
                "/usr/bin/bwrap",
                "--unshare-all",
                "--die-with-parent",
                "--new-session",
                "--clearenv",
                "--setenv",
                "LANG",
                "C.UTF-8",
                "--ro-bind",
                "/usr",
                "/usr",
                "--symlink",
                "usr/lib",
                "/lib",
                "--symlink",
                "usr/lib64",
                "/lib64",
                "--dev",
                "/dev",
                "--proc",
                "/proc",
                "--tmpfs",
                "/tmp",
                "--ro-bind",
                "/etc/fonts",
                "/etc/fonts",
                "--ro-bind-try",
                "/var/cache/fontconfig",
                "/var/cache/fontconfig",
                "--ro-bind",
            ])
            .arg(self.active_root().join("lib/inkflow-panel"))
            .args(["/app/lib/inkflow-panel", "--ro-bind"])
            .arg(temp.path())
            .args([
                "/app/themes/draft",
                "--chdir",
                "/app",
                "/usr/bin/prlimit",
                "--cpu=6",
                "--as=1610612736",
                "--core=0",
                "--",
                "/app/lib/inkflow-panel",
                action,
                "draft",
            ])
            .stdin(Stdio::null())
            .output()?;
        if !result.status.success() {
            let (code, next) = if result.status.code() == Some(124) {
                (
                    "panel_timeout",
                    "Reduce rendering work and retry project preview within 10 seconds.",
                )
            } else if result.stderr.starts_with(b"bwrap:")
                || result.stderr.starts_with(b"/usr/bin/timeout:")
            {
                (
                    "panel_sandbox",
                    "Check bubblewrap, user namespace availability and the panel installation. Retry in a supported environment.",
                )
            } else {
                (
                    "panel_rejected",
                    "Check the UI entry, imports, render function and assets with project check and project preview.",
                )
            };
            bail!(operations::Issue::new(code, "ui", next))
        }
        Ok(result.stdout)
    }
    pub(super) fn stage_theme(
        &self,
        tx: &mut Publication,
        studio: bool,
        key: &str,
        files: &V,
    ) -> Result<()> {
        ensure!(id(key), "无效主题编号");
        let root = if studio { &self.home } else { &self.base };
        let dir = root.join("themes");
        fs::create_dir_all(&dir)?;
        ensure!(dir.symlink_metadata()?.is_dir(), "主题目录无效");
        let staging = tempfile::Builder::new()
            .prefix(".publish-")
            .tempdir_in(&dir)?;
        write_dir(staging.path(), files)?;
        let dest = dir.join(key);
        let replace = dest.try_exists()?;
        ensure!(
            !dest.is_symlink() && (!replace || key.starts_with("studio-")),
            "仅可更新个人主题"
        );
        tx.theme(studio, key, staging, replace)
    }
    pub(super) fn select(&self, tx: &mut Publication, key: &str, files: &V) -> Result<()> {
        ensure!(id(key), "无效主题编号");
        if self.installed() {
            if !self.theme_dir(key).is_dir() {
                self.stage_theme(tx, false, key, files)?;
            }
            tx.text("active", key.to_owned());
        }
        tx.json("selection.json", &json!(key));
        Ok(())
    }
    pub fn theme_preview(&self, files: &V) -> Result<V> {
        let (width, height, rgba) = self.thumbnail(files)?;
        let png = rune_codecs::png::encode_rgba8(width, height, &rgba)
            .map_err(|_| anyhow::anyhow!("E_PNG"))?;
        Ok(
            json!({"width":width,"height":height,"png_base64":STANDARD.encode(png),
            "renderer":"cpu","shader_effects":false}),
        )
    }

    pub(super) fn replace_theme(
        &self,
        tx: &mut Publication,
        key: &str,
        old: &V,
        files: &V,
    ) -> Result<()> {
        self.check_theme_sources(key, old)?;
        self.stage_theme(tx, true, key, files)?;
        if self.installed() {
            self.stage_theme(tx, false, key, files)?;
        }
        Ok(())
    }
    pub(super) fn check_update(&self, key: &str, expected: &str) -> Result<()> {
        ensure!(
            id(key) && key.starts_with("studio-") && !STOCK.contains(&key),
            operations::Issue::new(
                "protected_theme",
                "ui.theme_id",
                "Create a personal copy before updating a bundled theme."
            )
        );
        let old = self.files(key)?;
        ensure!(
            revision(key, &old)["revision"] == expected,
            operations::Issue::new(
                "conflict",
                "ui.revision",
                "Read this theme with project read and preview again with its current revision."
            )
        );
        self.check_theme_sources(key, &old)
    }
    fn check_theme_sources(&self, key: &str, old: &V) -> Result<()> {
        ensure!(
            id(key) && key.starts_with("studio-") && !STOCK.contains(&key),
            "仅可更新个人主题"
        );
        for studio in [true, false] {
            if !studio && !self.installed() {
                continue;
            }
            let dir = if studio { &self.home } else { &self.base }
                .join("themes")
                .join(key);
            if dir.try_exists()? {
                // Never discard extra local source files or unpublished changes.
                ensure!(dir.symlink_metadata()?.is_dir(), "无效主题目录");
                for item in fs::read_dir(&dir)? {
                    let item = item?;
                    let name = item
                        .file_name()
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("无效主题文件名"))?;
                    if name == "assets" && item.file_type()?.is_dir() {
                        for asset in fs::read_dir(item.path())? {
                            let asset = asset?;
                            let path = format!("assets/{}", asset.file_name().to_string_lossy());
                            ensure!(
                                asset.file_type()?.is_file()
                                    && old[&path] == STANDARD.encode(fs::read(asset.path())?),
                                "主题资源已变化"
                            );
                        }
                    } else {
                        ensure!(
                            item.file_type()?.is_file()
                                && old[&name] == read(&item.path(), assets::TOTAL_BYTES as u64)?,
                            "主题有额外文件或本地修改"
                        );
                    }
                }
                for name in old.as_object().context("无效主题快照")?.keys() {
                    ensure!(dir.join(name).is_file(), "主题文件已删除");
                }
            }
        }
        Ok(())
    }
    pub fn update_theme(&self, key: &str, expected: &str, files: V) -> Result<V> {
        self.check_theme(&files)?;
        let _guard = self.lock()?;
        let old = self.files(key)?;
        ensure!(
            revision(key, &old)["revision"] == expected,
            "主题已修改，请重新读取"
        );
        let mut result = revision(key, &files);
        let changed = old != files;
        if changed || !self.delivery.is_null() {
            self.commit(false, |tx| {
                self.replace_theme(tx, key, &old, &files)?;
                self.record(
                    tx,
                    json!({"theme_edit":true,"before":{"files":self.ui_snapshot(old)?},"after":result}),
                )
            })?;
        }
        result["applied"] = json!(changed);
        Ok(result)
    }
    pub(super) fn restore_theme(&self, tx: &mut Publication, before: &V, after: &V) -> Result<V> {
        let key = after["id"].as_str().context("主题记录无效")?;
        let current = self.files(key)?;
        ensure!(
            revision(key, &current) == *after,
            "主题已被修改，未覆盖后续版本"
        );
        let files = self.expand_ui(before["files"].clone())?;
        self.replace_theme(tx, key, &current, &files)?;
        Ok(revision(key, &files))
    }
    pub fn switch_theme(
        &self,
        target: Option<&str>,
        new_files: Option<V>,
        remote: bool,
        preview: bool,
    ) -> Result<V> {
        let snapshot = self.lock()?;
        let current = self.current()?;
        let saved = self.selection()?;
        let old = self.files(&current).ok().map(|f| revision(&current, &f));
        let importing = new_files.is_some();
        let files = match (target, new_files) {
            (Some(k), Some(f)) if !remote && id(k) && self.installed() => f,
            (Some(k), None) => self.files(k)?,
            (None, Some(f)) => f,
            _ => bail!("请选择一个主题"),
        };
        drop(snapshot);
        self.check_theme(&files)?;
        if preview {
            return Ok(json!({"valid":true,"applied":false}));
        }
        let _guard = self.lock()?;
        ensure!(
            self.current()? == current
                && self.selection()? == saved
                && self.files(&current).ok().map(|f| revision(&current, &f)) == old,
            "主题已切换或修改，请重试"
        );
        let key = target
            .map(str::to_owned)
            .unwrap_or_else(|| format!("studio-{:016x}", timestamp() as u64));
        if importing {
            ensure!(
                !self.theme_dir(&key).try_exists()?
                    && !self.home.join("themes").join(&key).try_exists()?,
                "主题已存在"
            );
        } else {
            ensure!(self.files(&key)? == files, "主题已被编辑");
        }
        let mut after = revision(&key, &files);
        let changed = Some(&after) != old.as_ref();
        let needs_selection = saved.as_deref() != Some(key.as_str())
            || (self.installed()
                && (!self.base.join("active").try_exists()? || !self.theme_dir(&key).is_dir()));
        if changed || needs_selection || importing {
            self.commit(false, |tx| {
                if importing && target.is_none() {
                    self.stage_theme(tx, true, &key, &files)?;
                }
                self.select(tx, &key, &files)?;
                if changed
                    && remote
                    && let Some(before) = old
                {
                    self.record(tx, json!({"theme":true,"before":before,"after":after}))?;
                }
                Ok(())
            })?;
        }
        after["applied"] = json!(changed || needs_selection || importing);
        Ok(after)
    }
    pub(super) fn undo_theme(
        &self,
        tx: Option<&mut Publication>,
        before: &V,
        after: &V,
    ) -> Result<V> {
        let key = before["id"].as_str().context("主题记录无效")?;
        let active = self.current()?;
        ensure!(
            self.selection()?.as_deref() == Some(active.as_str()),
            "主题选择记录已变化"
        );
        let files = self.files(key)?;
        ensure!(
            revision(&active, &self.files(&active)?) == *after && revision(key, &files) == *before,
            "主题已被修改，未覆盖手动更改"
        );
        let Some(tx) = tx else {
            return Ok(V::Null);
        };
        if self.installed() && !self.theme_dir(key).is_dir() {
            self.check_theme(&files)?;
        }
        self.select(tx, key, &files)?;
        Ok(json!({"theme":key}))
    }
}
