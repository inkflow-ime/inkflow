//! Call under the Store lock. The journal contains only allowlisted files.
use super::*;

// Stage the exact bytes first. The journal, writes and rollback all use
// these same target names, never paths supplied by a caller or a journal.
#[derive(Default)]
pub(super) struct Publication {
    files: std::collections::BTreeMap<&'static str, String>,
    themes: Vec<(tempfile::TempDir, ThemeTarget)>,
}

// A journal never supplies a path. A random marker identifies the exact
// directory created by this transaction, even across an interrupted rename.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeTarget {
    studio: bool,
    key: String,
    marker: String,
    replace: bool,
    remove: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    before: V,
    runtime_digest: Option<String>,
    themes: Vec<ThemeTarget>,
}

impl ThemeTarget {
    fn dir(&self, store: &Store) -> Result<PathBuf> {
        ensure!(
            themes::id(&self.key)
                && self
                    .marker
                    .strip_prefix(".publish-")
                    .is_some_and(themes::id),
            "主题发布记录无效"
        );
        let root = if self.studio {
            &store.home
        } else {
            &store.base
        };
        let parent = root.join("themes");
        ensure!(parent.symlink_metadata()?.is_dir(), "主题目录无效");
        Ok(parent.join(&self.key))
    }

    fn finish(&self, store: &Store) {
        if let Ok(dest) = self.dir(store) {
            let _ = fs::remove_file(dest.join(".publication"));
            if self.replace {
                let _ =
                    fs::remove_dir_all(dest.with_file_name(format!("{}.previous", self.marker)));
            }
        }
    }

    fn rollback(&self, store: &Store) -> Result<()> {
        let dir = self.dir(store)?;
        let previous = dir.with_file_name(format!("{}.previous", self.marker));
        if self.replace && previous.try_exists()? {
            if dir.try_exists()? {
                ensure!(
                    dir.symlink_metadata()?.is_dir()
                        && read(&dir.join(".publication"), 64)? == self.marker,
                    "主题恢复冲突"
                );
                fs::rename(&dir, dir.with_file_name(&self.marker))?;
            }
            fs::rename(previous, dir)?;
            return Ok(());
        }
        if !dir.try_exists()? || !dir.symlink_metadata()?.is_dir() {
            return Ok(());
        }
        let marker = dir.join(".publication");
        if !marker.try_exists()? || read(&marker, 64)? != self.marker {
            return Ok(());
        }
        // Return only our new directory to its hidden staging location.
        // A live transaction owns that TempDir. After a crash preserve the
        // displaced contents outside the list rather than deleting user edits.
        let stage = dir.with_file_name(&self.marker);
        ensure!(
            !stage.try_exists()? && !stage.is_symlink(),
            "主题暂存目录冲突"
        );
        fs::rename(dir, stage)?;
        Ok(())
    }
}

impl Publication {
    pub(super) fn programs(&self) -> Result<Option<V>> {
        Ok(self
            .files
            .get("programs.json")
            .map(|s| serde_json::from_str(s))
            .transpose()?)
    }
    pub(super) fn text(&mut self, name: &'static str, text: String) {
        self.files.insert(name, text);
    }
    pub(super) fn theme(
        &mut self,
        studio: bool,
        key: &str,
        staging: tempfile::TempDir,
        replace: bool,
    ) -> Result<()> {
        let marker = staging
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .context("无效主题暂存目录")?
            .to_owned();
        put(&staging.path().join(".publication"), &marker)?;
        self.themes.push((
            staging,
            ThemeTarget {
                studio,
                key: key.to_owned(),
                marker,
                replace,
                remove: false,
            },
        ));
        Ok(())
    }
    pub(super) fn remove_theme(&mut self, studio: bool, key: &str, parent: &Path) -> Result<()> {
        let dir = tempfile::Builder::new()
            .prefix(".publish-")
            .tempdir_in(parent)?;
        self.theme(studio, key, dir, true)?;
        self.themes.last_mut().unwrap().1.remove = true;
        Ok(())
    }
    pub(super) fn json(&mut self, name: &'static str, value: &V) {
        self.text(name, dump(value));
    }
}

impl Store {
    pub fn open() -> Result<Self> {
        let store = Self::locate()?;
        if store.home.join("store-publication.json").try_exists()? {
            drop(store.lock()?);
        }
        ensure!(
            !store.home.join("input.conf").try_exists()?,
            "旧格式资料已保留，请先单独备份和整理"
        );
        Ok(store)
    }

    // Only absence allows defaults. A failed read must abort the edit.
    pub(super) fn read_saved(&self, name: &str) -> Result<V> {
        let path = self.home.join(name);
        if !path.try_exists()? {
            return Ok(V::Null);
        }
        let limit = match name {
            "history.json" => 8_000_000,
            _ => 1_200_000,
        };
        let text = read(&path, limit).with_context(|| format!("无法读取 {name}"))?;
        let v: V = serde_json::from_str(&text).with_context(|| format!("{name} 格式无效"))?;
        let valid = match name {
            "history.json" => v.as_array().is_some_and(|rows| {
                rows.iter()
                    .all(|row| row["before"].is_object() && row["after"].is_object())
            }),
            "selection.json" => v.as_str().is_some_and(themes::id),
            _ => v.is_object(),
        };
        ensure!(valid, "{name} 格式无效");
        Ok(v)
    }

    fn target(&self, name: &str) -> Result<PathBuf> {
        Ok(match name {
            "programs.json"
            | "presets.json"
            | "packs.json"
            | "pack-scopes.json"
            | "selection.json"
            | "preferences.json"
            | "bindings.json"
            | "vocabulary.txt"
            | "applications.json"
            | inkflow_project_data::CATALOG
            | "origins.json" | "imports.json" | "history.json" => self.home.join(name),
            "active" => self.base.join("active"),
            _ => bail!("发布目标无效"),
        })
    }

    fn write_publication(&self, files: &V) -> Result<()> {
        let files = files.as_object().context("发布记录无效")?;
        // Validate the whole record before touching any file. Publish the
        // atomic bindings snapshot last, including during crash recovery.
        let mut writes = Vec::new();
        for (name, value) in files {
            ensure!(value.is_string() || value.is_null(), "发布内容无效");
            writes.push((
                match name.as_str() {
                    inkflow_project_data::CATALOG => 2,
                    _ => 0,
                },
                self.target(name)?,
                value,
            ));
        }
        writes.sort_by_key(|entry| entry.0);
        for (_, path, value) in writes {
            if let Some(text) = value.as_str() {
                put(&path, text)?;
            } else if path.try_exists()? {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    pub(super) fn recover_publication(&self) -> Result<()> {
        let journal = self.home.join("store-publication.json");
        if journal.try_exists()? {
            let record: Journal = serde_json::from_str(&read(&journal, 48_000_000)?)
                .context("store-publication.json 格式无效")?;
            // runtime.conf is always written last. Once visible it commits the
            // entire journal, even if cleanup was interrupted.
            if let Some(expected) = record.runtime_digest {
                let path = self.home.join(inkflow_project_data::CATALOG);
                let current = if path.try_exists()? {
                    V::String(read(&path, 8_000_000)?)
                } else {
                    V::Null
                };
                if current.as_str().is_some_and(|v| {
                    inkflow_project_data::resources::digest(v.as_bytes()) == expected
                }) {
                    for theme in &record.themes {
                        theme.finish(self);
                    }
                    fs::remove_file(journal)?;
                    self.notify();
                    return Ok(());
                }
                ensure!(
                    current == record.before[inkflow_project_data::CATALOG],
                    "运行配置恢复冲突"
                );
            }
            self.write_publication(&record.before)?;
            for theme in record.themes.iter().rev() {
                theme.rollback(self)?;
            }
            fs::remove_file(journal)?;
            // A rolled-back first publication never established a runtime.
            // Do not create the change marker used to detect lost snapshots.
            if record.before.get(inkflow_project_data::CATALOG) != Some(&V::Null) {
                self.notify();
            }
        }
        Ok(())
    }

    pub(super) fn order_pipeline(pipeline: &mut V, priorities: &V) -> Result<()> {
        for (app, set) in pipeline.as_object_mut().context("invalid_pipeline")? {
            for (id, source) in set.as_object_mut().context("invalid_scope")? {
                source["priority"] = priorities.get(id).cloned().unwrap_or(json!(0));
            }
            let rows = inkflow_project_data::pipeline::compile(set).map_err(anyhow::Error::msg)?;
            for (i, r) in rows.iter().enumerate() {
                if !r.key_rule() {
                    continue;
                }
                for other in &rows[..i] {
                    if other.key_rule()
                        && r.order == other.order
                        && r.overlaps_key(other)
                        && inkflow_project_data::extension::overlaps(
                            &r.scope,
                            &format!("plugin.{}", r.owner),
                            &other.scope,
                            &format!("plugin.{}", other.owner),
                        )
                        && r.condition.overlaps(&other.condition)
                        && (r.code.is_empty() || other.code.is_empty() || r.code == other.code)
                    {
                        let conflict = if r.from.is_empty() {
                            other.from.chars().next()
                        } else {
                            r.from
                                .chars()
                                .find(|&c| other.from.is_empty() || other.from.contains(c))
                        };
                        let scope = if app.is_empty() {
                            "全局"
                        } else {
                            app.as_str()
                        };
                        bail!(
                            "key_conflict {} {} [{} · {}]",
                            other.owner,
                            r.owner,
                            scope,
                            conflict.unwrap_or('*')
                        );
                    }
                }
            }
        }
        Ok(())
    }
    fn stage_runtime(&self, tx: &mut Publication, preview: bool) -> Result<()> {
        // Bind the immutable input object to the same revision as keys, projects and rules.
        let catalog = inkflow_project_data::CATALOG;
        if tx.files.contains_key(catalog)
            || tx.files.contains_key("input")
            || tx.files.contains_key("priorities")
        {
            let previous = inkflow_project_data::snapshot_index(&self.home, None)
                .map_err(anyhow::Error::msg)?;
            let raw = tx.files.remove(catalog);
            let base = raw
                .as_deref()
                .and_then(|s| s.split_once('\n').map(|(_, b)| b))
                .or_else(|| previous.as_ref().map(|p| p.2.as_str()))
                .context("请先初始化运行配置")?;
            let retained = previous
                .as_ref()
                .and_then(|p| p.2.lines().find_map(|l| l.strip_prefix("input=")));
            let staged = tx.files.remove("input");
            if preview && let Some((_, _, body)) = &previous {
                inkflow_project_data::pipeline::read_input(&self.home, body)
                    .map_err(anyhow::Error::msg)?;
            }
            let mut text = match staged {
                Some(text) => text,
                None => inkflow_project_data::pipeline::read_input(
                    &self.home,
                    &format!("input={}", retained.context("missing_input_reference")?),
                )
                .map_err(anyhow::Error::msg)?,
            };
            // Project order is local policy. A package cannot grant itself priority.
            let order = tx
                .files
                .remove("priorities")
                .or_else(|| {
                    previous.as_ref().and_then(|p| {
                        p.2.lines()
                            .find_map(|l| l.strip_prefix("priorities=").map(str::to_owned))
                    })
                })
                .unwrap_or_else(|| "{}".into());
            let mut priorities: V = serde_json::from_str(&order)?;
            ensure!(
                priorities
                    .as_object()
                    .is_some_and(|m| m.iter().all(|(k, v)| inkflow_project_data::valid_id(k)
                        && v.as_i64().is_some_and(|n| (-1000..=1000).contains(&n)))),
                "invalid_priorities"
            );
            let mut catalog_ref: V = serde_json::from_str(
                base.lines()
                    .next()
                    .and_then(|s| s.strip_prefix("catalog="))
                    .context("missing_catalog")?,
            )?;
            let book = self.book_from_entry(&catalog_ref)?;
            priorities
                .as_object_mut()
                .unwrap()
                .retain(|id, _| book["items"].get(id).is_some());
            let order = priorities.to_string();
            let keys = if let Some(value) = tx.files.get("bindings.json") {
                serde_json::from_str::<V>(value)?["overrides"].take()
            } else {
                self.prefs()?["shortcuts"].take()
            };
            // Include only referenced programs. Re-evaluate references when a
            // plugin alone changes, using the same transaction's scheme directory.
            let programs: V = if let Some(source) = tx.files.get("programs.json") {
                serde_json::from_str(source)?
            } else {
                self.book()?
            };
            let active = text
                .lines()
                .find_map(|l| l.strip_prefix("scheme="))
                .unwrap_or_default();
            let deps = book["items"]
                .as_object()
                .into_iter()
                .flatten()
                .flat_map(|(_, p)| {
                    p["input"].as_array().into_iter().flatten().chain(
                        p["extension"]["actions"]
                            .as_object()
                            .into_iter()
                            .flat_map(|o| o.values()),
                    )
                })
                .filter_map(|r| r["lookup"]["scheme"].as_str());
            let mut profiles = Self::profiles(&programs, active, deps);
            text = text
                .lines()
                .filter(|l| !l.starts_with("profiles=") && !l.starts_with("scheme_objects="))
                .map(|l| format!("{l}\n"))
                .collect();
            let mut stored = text.clone();
            if !empty(&profiles["bindings"])
                || !empty(&profiles["items"])
                || profiles["sharing"]
                    .as_object()
                    .is_some_and(|o| !o.is_empty())
            {
                text += &format!("profiles={profiles}\n");
                for item in profiles["items"].as_object_mut().unwrap().values_mut() {
                    let bytes = serde_json::to_vec(item)?;
                    ensure!(bytes.len() <= 1_000_000, "方案对象过大");
                    let object = if preview {
                        json!({"size":bytes.len(),"sha256":inkflow_project_data::resources::digest(&bytes)})
                    } else {
                        packages::stage(&self.home, bytes.as_slice())?
                    };
                    *item = inkflow_project_data::schemes::descriptor(item, object);
                }
                stored += &format!("scheme_objects={profiles}\n");
            }
            let entry = if preview {
                json!({"size":stored.len(),"sha256":inkflow_project_data::resources::digest(stored.as_bytes())})
            } else {
                packages::stage(&self.home, stored.as_bytes())?
            };
            let (mut pipeline, extensions) = self.routes(&text, &book, &keys)?;
            Self::order_pipeline(&mut pipeline, &priorities)?;
            if !catalog_ref.is_null(){
                catalog_ref["subscribers"]=json!(inkflow_plugins::project::has_subscribers(&book));
            }
            let body = base
                .lines().skip(1)
                .filter(|l| {
                    !l.starts_with("pipeline=")
                        && !l.starts_with("priorities=")
                        && !l.starts_with("extensions=")
                        && !l.starts_with("input_api=")
                        && !l.starts_with("input=")
                        && *l != "complete=1"
                })
                .collect::<Vec<_>>()
                .join("\n");
            let body = format!(
                "catalog={catalog_ref}\n{body}\npriorities={order}\npipeline={pipeline}\nextensions={extensions}\ninput_api=1\ninput={entry}\ncomplete=1\n"
            );
            let digest = inkflow_project_data::resources::digest(body.as_bytes());
            let snapshot = format!("revision={digest}\n{body}");
            inkflow_project_data::parse_snapshot(&snapshot, None).map_err(anyhow::Error::msg)?;
            tx.text(catalog, snapshot);
        }
        Ok(())
    }
    pub fn preflight(&self) -> Result<String> {
        // Keep an upgrade from stranding active bindings. A new archive has no
        // voice workers, so verify the retained component in the installed root.
        if let Some(index) = inkflow_plugins::project::index(&self.home, None)
            .map_err(anyhow::Error::msg)?
        {
            let book = inkflow_plugins::project::verified_directory(&self.home, index)
                .map_err(anyhow::Error::msg)?;
            let mut voice = Vec::new();
            for (id, source) in book["items"].as_object().context("invalid_catalog")? {
                ensure!(source.get("$error").is_none(), "project_unavailable {id}");
                if inkflow_project_data::voice::uses(source)
                    && inkflow_project_data::voice::selected(&book, id)
                {
                    voice.push(id);
                }
            }
            #[cfg(windows)]
            let location = std::env::var_os("INKFLOW_RETAINED_ROOT").filter(|_| std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--preflight"))).map(std::path::PathBuf::from);
            #[cfg(windows)]
            let retained = location.as_deref().unwrap_or(self.active_root());
            #[cfg(not(windows))]
            let retained = &self.base;
            ensure!(voice.is_empty() || inkflow_project_data::voice::ready(retained, true),
                "voice_required {voice:?} 请先停用依赖语音的作品，安装匹配的语音包后再启用");
        }
        let path=self.home.join("programs.json");
        if path.try_exists()? {
            let saved:V=serde_json::from_str(&read(&path,2_000_000)?)?;
            for (id,item) in saved["items"].as_object().into_iter().flatten(){
                ensure!(item["api"]==2,"方案 {id} 需要用源码重建为 API 2，请先在原版本导出");
                for role in inkflow_project_data::schemes::TABLES{
                    if let Some(meta)=item.get(role){
                        let file=inkflow_project_data::resources::locate(&self.home,meta).map_err(anyhow::Error::msg)?;
                        if matches!(role, "bigram" | "trigram") {
                            crate::scheme_package::check_file(std::fs::File::open(file)?,meta)?;
                        } else {
                            inkflow_lexicon::Index::open(std::fs::File::open(file)?,meta).map_err(|_|anyhow::anyhow!("invalid_lexicon {id} {role}"))?;
                        }
                    }
                }
            }
        }
        let book = self.book()?;
        let mut dict = None;
        for item in crate::schemes::CATALOG.profiles.values().chain(
            book["items"]
                .as_object()
                .context("invalid_scheme_book")?
                .values(),
        ) {
            if inkflow_project_data::schemes::needs_lexicon(
                item["base"].as_str().unwrap_or_default(),
            ) {
                if dict.is_none() {
                    dict = Some(
                        std::sync::Arc::new(
                            inkflow_engine::Verified::inspect(
                                &self.active_root().join("resources/lexicon"),
                            )
                            .context("missing_lexicon")?,
                        )
                        .map()?,
                    );
                }
                let d = dict.as_ref().unwrap();
                d.check(item)
                    .with_context(|| format!("missing_layout_or_table {}", item["id"]))?;
                ensure!(
                    item.get("lexicon").is_none_or(|v| item.get("phonetic").map_or(v == d.digest(),|m|v==&m["sha256"])),
                    "project_dependency_conflict {} lexicon expected {} actual {}. Update the scheme or provide its pinned dictionary.", item["id"], item["lexicon"], d.digest()
                );
            }
        }
        ensure!(
            !self.home.join("input.conf").try_exists()?
                && !self.home.join("store-publication.json").try_exists()?,
            "请用原版本完成未结束的写入或整理旧格式设置"
        );
        let mut tx = Publication::default();
        let prefs = self.prefs()?;
        self.publish_runtime(&mut tx, &prefs, &json!({"settings":{},"shortcuts":{}}))?;
        self.stage_runtime(&mut tx, true)?;
        Ok(inkflow_project_data::resources::digest(
            tx.files[inkflow_project_data::CATALOG].as_bytes(),
        ))
    }

    pub(super) fn commit<T>(
        &self,
        undo: bool,
        stage: impl FnOnce(&mut Publication) -> Result<T>,
    ) -> Result<T> {
        let mut tx = Publication::default();
        self.verify_expected()?;
        let result = stage(&mut tx)?;
        self.stage_runtime(&mut tx, false)?;
        if undo {
            let mut history = self.history()?;
            self.undo_origin(&mut tx,&history.pop().context("没有可撤销的 AI 修改")?)?;
            tx.json("history.json", &json!(history));
        }
        let mut before = json!({});
        let mut after = json!({});
        for (name, text) in tx.files {
            let path = self.target(name)?;
            let previous = if path.try_exists()? {
                V::String(read(&path, 8_000_000)?)
            } else {
                V::Null
            };
            if previous == text {
                continue;
            }
            before[name] = previous;
            after[name] = V::String(text);
        }
        if empty(&after) && tx.themes.is_empty() {
            return Ok(result);
        }
        let journal = self.home.join("store-publication.json");
        let (staged, themes): (Vec<_>, Vec<_>) = tx.themes.into_iter().unzip();
        let runtime_digest = after[inkflow_project_data::CATALOG]
            .as_str()
            .map(|s| inkflow_project_data::resources::digest(s.as_bytes()));
        let record = Journal {
            before,
            themes,
            runtime_digest,
        };
        let snapshot = serde_json::to_string(&record)?;
        ensure!(snapshot.len() <= 48_000_000, "发布恢复记录过大");
        put(&journal, snapshot)?;
        let publish = || -> Result<()> {
            for (stage, target) in staged.iter().zip(&record.themes) {
                let dest = target.dir(self)?;
                if target.replace {
                    ensure!(
                        target.key.starts_with("studio-") && dest.symlink_metadata()?.is_dir(),
                        "个人主题目录已变化"
                    );
                    let previous = dest.with_file_name(format!("{}.previous", target.marker));
                    ensure!(
                        !previous.try_exists()? && !previous.is_symlink(),
                        "主题暂存路径冲突"
                    );
                    fs::rename(&dest, previous)?;
                }
                ensure!(!dest.try_exists()? && !dest.is_symlink(), "主题已存在");
                if !target.remove {
                    fs::rename(stage.path(), dest)?;
                }
            }
            self.write_publication(&after)?;
            if let Err(e) = fs::remove_file(&journal)
                && record.runtime_digest.is_none()
            {
                return Err(e.into());
            }
            Ok(())
        };
        if let Err(err) = publish() {
            self.recover_publication()?;
            return Err(err);
        }
        for theme in &record.themes {
            theme.finish(self);
        }
        self.notify();
        Ok(result)
    }
}
