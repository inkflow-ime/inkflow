use super::*;
fn revision_of(book: &V, settings: &V) -> String {
    hash(&json!([
        book["installs"],
        book["sharing"],
        book["items"],
        book["bindings"],
        settings["scheme"]
    ]))
}

fn known(items: &V, id: &str) -> bool {
    id.is_empty() || schemes::find(id).is_some() || items.get(id).is_some()
}

pub(super) use inkflow_project_data::digest_json as hash;
pub(super) use inkflow_project_data::valid_id as key;
pub(super) fn validate_jobs(jobs: &V) -> Result<()> {
    ensure!(
        jobs.to_string().len() <= 65536,
        "服务配置和脚本合计超过 64 KiB"
    );
    let services = jobs["services"]
        .as_object()
        .context("services 需要按 ID 命名")?;
    let scripts = jobs["scripts"]
        .as_object()
        .context("scripts 需要按 ID 命名")?;
    for (id, service) in services {
        let url = service["url"].as_str().context("服务缺少 url")?;
        ensure!(
            key(id)
                && (url.starts_with("https://") || url.starts_with("http://"))
                && service
                    .as_object()
                    .is_some_and(|o| o.keys().all(|k| matches!(
                        k.as_str(),
                        "url" | "method" | "timeout_ms" | "content_type" | "requiresConnection"
                    )))
                && matches!(
                    service.get("method").map(V::as_str),
                    None | Some(Some("GET" | "POST" | "PUT" | "PATCH"))
                )
                && service
                    .get("timeout_ms")
                    .is_none_or(|v| v.as_u64().is_some_and(|n| (100..=15000).contains(&n)))
                && service.get("content_type").is_none_or(V::is_string)
                && service.get("requiresConnection").is_none_or(V::is_boolean),
            "服务 {id} 参数无效"
        );
    }
    for (id, code) in scripts {
        ensure!(
            key(id)
                && !services.contains_key(id)
                && code.as_str().is_some_and(|v| !v.trim().is_empty()),
            "脚本 {id} 无效或与服务同名"
        );
    }
    Ok(())
}
fn version(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn semantics(book: &V, id: &str) -> Result<V> {
    let item = inkflow_project_data::schemes::CATALOG
        .profiles
        .get(id)
        .unwrap_or(&book["items"][id]);
    ensure!(
        item["personal"] == true && item["preference"]["scope"] != "application",
        "incompatible_learning"
    );
    let mut parts = vec![
        item["base"].clone(),
        item["learning_version"].clone(),
        item["word_code"].clone(),
        item["create_words"].clone(),
        item["layout"].clone(),
        item["groups"].clone(),
        item["index"]["sha256"].clone(),
        item["phonetic"]["sha256"].clone(),
        item["table"].clone(),
        item["readings"].clone(),
    ];
    // Mappings that change canonical code interpretation join the shared
    // learning identity; pure cost tuning does not split records. Schemes
    // without the new fields keep their previous semantics digest.
    if let Some(sp) = item.get("spelling") {
        let rules = sp["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                json!({"code":r["code"],"kind":r["kind"],"readings":r["readings"],"option":r.get("option")})
            })
            .collect::<Vec<_>>();
        parts.push(json!({
            "rules": rules,
            "completion": sp["completion"] == true,
            "correction": sp["correction"] == true,
            "neighbors": sp["neighbors"].as_array().cloned().unwrap_or_default(),
        }));
    }
    Ok(json!(parts))
}
pub(super) fn check_publication(book: &V) -> Result<()> {
    ensure!(
        book.to_string().len() <= 1_000_000,
        operations::Issue::new(
            "catalog_limit",
            "scheme",
            "Reduce the scheme catalog to 1000000 bytes."
        )
    );
    check_book(book)
}
pub(super) fn check_book(book: &V) -> Result<()> {
    let items = book["items"].as_object().context("个人方案目录无效")?;
    let active = book["selected"].as_str().context("个人方案选择无效")?;
    ensure!(
        items.len() <= 64 && known(&book["items"], active),
        "个人方案最多保存 64 套，当前方案必须已部署"
    );
    for (app, binding) in book["bindings"].as_object().context("缺少应用绑定目录")? {
        ensure!(
            valid_app(app)
                && (binding["theme"].is_null()
                    || binding["theme"].as_str().is_some_and(themes::id))
                && (binding["scheme"].is_null()
                    || binding["scheme"]
                        .as_str()
                        .is_some_and(|id| known(&book["items"], id))),
            "应用 {app} 的方案或主题无效，请先解除绑定"
        );
        if let Some(v) = binding.get("values") {
            let id = binding["scheme"].as_str().context("应用选项缺少方案")?;
            inkflow_project_data::schemes::effective_values(&book["items"][id], v)
                .map_err(anyhow::Error::msg)
                .with_context(|| format!("请先重置 {app} 的无效方案参数"))?;
        }
    }
    if let Some(groups) = book["sharing"].as_object() {
        for (id, v) in groups {
            ensure!(
                v["group"].as_str().is_some_and(version)
                    && v["semantics"] == hash(&semantics(book, id)?)
                    && v["install"] == book["installs"][id],
                operations::Failure("conflict")
            );
        }
    }
    for (id, item) in items {
        ensure!(
            book["installs"][id]
                .as_str()
                .is_some_and(inkflow_project_data::digest_id),
            "missing_install_identity 请先导出原有方案"
        );
        let mut source = item.clone();
        source
            .as_object_mut()
            .context("invalid_scheme")?
            .remove("version");
        inkflow_project_data::schemes::validate(&source).map_err(anyhow::Error::msg)?;
        ensure!(
            key(id)
                && schemes::find(id).is_none()
                && id == source["id"].as_str().unwrap()
                && item["version"] == hash(&source)
                && item["name"].as_str().is_some_and(|s| !s.trim().is_empty()
                    && s.len() <= 96
                    && !s.chars().any(char::is_control)),
            "个人方案标识或名称无效"
        );
    }
    Ok(())
}

impl Store {
    pub(super) fn share(
        &self,
        ids: &[String],
        join: bool,
        revision: &str,
        preview: bool,
    ) -> Result<V> {
        let _guard = self.lock()?;
        let before = self.book()?;
        ensure!(
            revision == revision_of(&before, &self.program_settings()?),
            operations::Failure("conflict")
        );
        let unique = ids.iter().collect::<std::collections::BTreeSet<_>>();
        ensure!(
            ids.len() == unique.len() && ids.len() >= (if join { 2 } else { 1 }) && ids.len() <= 64,
            operations::Issue::new(
                "invalid_request",
                "ids",
                "Use distinct installed scheme IDs, 2–64 to join or 1–64 to leave."
            )
        );
        let mut next = before.clone();
        let group = hash(&json!([ids, timestamp().to_string()]));
        let key = hash(&semantics(&before, &ids[0])?);
        for id in ids {
            let digest = hash(&semantics(&before, id)?);
            if join {
                ensure!(digest == key, operations::Failure("incompatible_learning"));
                next["sharing"][id] =
                    json!({"group":group,"semantics":key,"install":before["installs"][id]});
            } else if let Some(m) = next["sharing"].as_object_mut() {
                m.remove(id);
            }
        }
        check_publication(&next)?;
        if preview {
            return Ok(json!({"members":ids,"join":join,"merge_history":false}));
        }
        self.publish_program(&before, &next, true, false, &V::Null)
    }
    pub(super) fn book(&self) -> Result<V> {
        let path = self.home.join("programs.json");
        // The selection exists only in preferences.json. Join it here for the
        // conflict checks and history entry of one atomic project transaction.
        let mut book: V = if path.try_exists()? {
            let data: V = serde_json::from_str(&read(&path, 2_000_000)?)?;
            ensure!(
                data.as_object().is_some_and(|m| m
                    .keys()
                    .all(|k| matches!(k.as_str(), "items" | "bindings" | "installs" | "sharing"))),
                "旧版个人方案目录，请先用原版本导出"
            );
            data
        } else {
            json!({"items":{},"bindings":{},"installs":{}})
        };
        book["selected"] = self.program_settings()?["scheme"].clone();
        check_book(&book).context("programs.json 个人方案目录无效")?;
        Ok(book)
    }
    fn program_settings(&self) -> Result<V> {
        decode(&self.read_saved("preferences.json")?)
    }

    pub fn programs(&self) -> Result<V> {
        let _guard = self.lock()?;
        let mut summary = self.program_summary(&self.program_settings()?)?;
        summary.as_object_mut().unwrap().remove("bindings");
        Ok(summary)
    }

    pub(super) fn program_summary(&self, settings: &V) -> Result<V> {
        let mut book = self.book()?;
        book["revision"] = json!(revision_of(&book, settings));
        let catalog = &*schemes::CATALOG;
        book["actions"] = self.action_directory()?;
        book["templates"] = catalog.profiles.keys().map(|k| json!(k)).collect();

        book["effective"] = settings["scheme"].clone();
        book["capabilities"] = Self::capabilities(&book, settings);
        let history = self.history()?;
        for (id, item) in book["items"].as_object_mut().unwrap().iter_mut() {
            let mut versions = Vec::new();
            for row in history.iter().rev().filter(|v| v["program"] == true) {
                let previous = &row["before"]["items"][id];
                if previous["version"].is_string()
                    && previous["version"] != item["version"]
                    && !versions.contains(&previous["version"])
                {
                    versions.push(previous["version"].clone());
                }
            }
            item["work_version"] = json!(hash(item));
            item["history"] = V::Array(versions);
            item["effective_values"] =
                inkflow_project_data::schemes::option_values(item).map_err(anyhow::Error::msg)?;
            item["executable"] = json!(item.get("module").is_some());
            item.as_object_mut().unwrap().remove("module");
            item.as_object_mut().unwrap().remove("table");
            item.as_object_mut().unwrap().remove("readings");
            if item.get("spelling").is_some() {
                let summary = inkflow_project_data::schemes::spelling_summary(item);
                item.as_object_mut().unwrap().insert("spelling".into(), summary);
            }
            item["capabilities"] =
                inkflow_project_data::schemes::capabilities(item["base"].as_str().unwrap(), item);
        }
        let items = book["items"].clone();
        for binding in book["bindings"].as_object_mut().unwrap().values_mut() {
            if let Some(item) = binding["scheme"].as_str().and_then(|id| items.get(id)) {
                let mut effective = item["effective_values"].clone();
                let mut origins = json!({});
                for (key, v) in effective.as_object_mut().into_iter().flatten() {
                    origins[key] = if let Some(value) = binding["values"].get(key) {
                        *v = value.clone();
                        json!("app")
                    } else if item["values"].get(key).is_some() {
                        json!("user")
                    } else {
                        json!("default")
                    };
                }
                binding["effective_values"] = effective;
                binding["origins"] = origins;
            }
        }
        Ok(book)
    }
    pub fn program_read(&self, id: &str, requested: Option<&str>) -> Result<V> {
        let _guard = self.lock()?;
        let book = self.book()?;
        let revision = revision_of(&book, &self.program_settings()?);
        let catalog = &*schemes::CATALOG;
        if let Some(provider) = catalog.profiles.get(id) {
            ensure!(requested.is_none(), "内置模板没有个人版本");
            return Ok(json!({"revision":revision,"profile":provider,"source":provider}));
        }
        let mut versions = Vec::new();
        let mut selected = None;
        let history = self.history()?;
        for item in std::iter::once(&book["items"][id]).chain(
            history
                .iter()
                .rev()
                .filter(|entry| entry["program"] == true)
                .map(|entry| &entry["before"]["items"][id]),
        ) {
            if !item["version"].as_str().is_some_and(version) {
                continue;
            }
            let stamp = hash(item);
            if selected.is_none() && requested.is_none_or(|r| r == stamp) {
                selected = Some(item);
            }
            if !versions.contains(&stamp) {
                versions.push(stamp);
            }
        }
        let item = selected.context("当前目录和撤销历史中找不到该方案版本")?;
        ensure!(
            book["installs"][id]
                .as_str()
                .is_some_and(inkflow_project_data::digest_id),
            "missing_install_identity 请先导出原有方案"
        );
        let mut source = item.clone();
        source.as_object_mut().unwrap().remove("version");
        Ok(json!({"revision":revision,"source":source,"versions":versions,"version":hash(item)}))
    }
    pub(super) fn capabilities(book: &V, settings: &V) -> V {
        let id = settings["scheme"].as_str().unwrap_or_default();
        let item = schemes::find(id).unwrap_or(&book["items"][id]);
        let layout = item["base"]
            .as_str()
            .or_else(|| settings["scheme"].as_str())
            .unwrap_or("");
        inkflow_project_data::schemes::capabilities(layout, item)
    }
    pub(super) fn profiles<'a>(
        book: &'a V,
        active: &'a str,
        refs: impl Iterator<Item = &'a str>,
    ) -> V {
        let mut items = json!({});
        let assigned = book["bindings"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .filter_map(|b| b["scheme"].as_str());
        for id in std::iter::once(active).chain(assigned).chain(refs) {
            if let Some(item) = book["items"].get(id) {
                items[id] = item.clone();
            }
        }
        json!({"bindings":book["bindings"],"items":items,"installs":book["installs"],"sharing":book["sharing"]})
    }
    pub(super) fn program_lines(book: &V, active: &str) -> String {
        if active.is_empty() && empty(&book["bindings"]) {
            return String::new();
        }
        format!(
            "profiles={}\n",
            Self::profiles(book, active, std::iter::empty())
        )
    }

    pub fn bind_program(
        &self,
        app: &str,
        scheme: Option<&str>,
        theme: Option<&str>,
        revision: &str,
        preview: bool,
    ) -> Result<V> {
        let _guard = self.lock()?;
        ensure!(valid_app(app), "无效应用标识");
        let before = self.book()?;
        ensure!(
            revision_of(&before, &self.program_settings()?) == revision,
            "方案已变化，请重新读取"
        );
        if let Some(id) = scheme {
            ensure!(known(&before["items"], id), "未知方案");
        }
        let mut after = before.clone();
        if let Some(id) = theme {
            self.files(id)?;
            ensure!(
                !self.installed() || self.theme_dir(id).is_dir(),
                "主题尚未发布"
            );
        }
        if theme.is_none() && scheme.is_none() {
            after["bindings"].as_object_mut().unwrap().remove(app);
        } else {
            after["bindings"][app] = json!({"theme":theme,"scheme":scheme});
            if scheme.is_some()
                && scheme == before["bindings"][app]["scheme"].as_str()
                && let Some(v) = before["bindings"][app].get("values")
            {
                after["bindings"][app]["values"] = v.clone();
            }
        }
        if preview {
            return self.preview_selection(&after, &self.locked_plugins()?);
        }
        self.publish_program(&before, &after, true, false, &V::Null)
    }

    // Stage related works under the same lock, history entry and publication journal.
    pub(super) fn linked_shortcuts(&self, link: &V, undo: bool, remote: bool) -> Result<(V, V)> {
        let old = self.prefs()?;
        let Some(patch) = link.get("patch") else {
            return Ok((old, json!({})));
        };
        if undo {
            for (key, value) in link["expected"]["shortcuts"]
                .as_object()
                .context("快捷键记录无效")?
            {
                ensure!(old["shortcuts"][key] == *value, "快捷键已被修改");
            }
        }
        let (new, delta) = self.prepare_patch(&old, patch, remote)?;
        let inverse = if empty(&delta) {
            json!({})
        } else {
            json!({"patch":diff(&new,&old),"expected":delta})
        };
        Ok((new, inverse))
    }
    fn linked_works(&self, tx: &mut Publication, link: &V, undo: bool, remote: bool) -> Result<V> {
        let mut inverse = json!({});
        if link.get("patch").is_some() {
            let (new, changes) = self.linked_shortcuts(link, undo, remote)?;
            if let Some(delta) = changes.get("expected") {
                self.publish(tx, &new, delta)?;
                inverse = changes;
            }
        }
        if let Some(theme) = link.get("theme") {
            let active = self.current()?;
            let old = self.files(&active)?;
            if undo {
                ensure!(
                    themes::revision(&active, &old) == theme["after"],
                    "当前主题已变化"
                );
                if theme["previous"].is_object() {
                    let files = self.expand_ui(theme["previous"].clone())?;
                    self.replace_theme(tx, &active, &old, &files)?;
                }
                let id = theme["before"]["id"].as_str().context("主题记录无效")?;
                if id != active {
                    let files = self.files(id)?;
                    ensure!(
                        themes::revision(id, &files) == theme["before"],
                        "原主题已变化"
                    );
                    self.select(tx, id, &files)?;
                }
            } else {
                let files = &theme["files"];
                let key = theme["id"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("studio-{:016x}", timestamp() as u64));
                let previous = if theme["id"].is_string() {
                    let previous = self.files(&key)?;
                    ensure!(
                        themes::revision(&key, &previous)["revision"] == theme["revision"],
                        "主题版本已变化"
                    );
                    self.replace_theme(tx, &key, &previous, files)?;
                    self.ui_snapshot(previous)?
                } else {
                    ensure!(
                        !self.theme_dir(&key).try_exists()?
                            && !self.home.join("themes").join(&key).try_exists()?,
                        "主题已存在"
                    );
                    self.stage_theme(tx, true, &key, files)?;
                    V::Null
                };
                self.select(tx, &key, files)?;
                inverse["theme"] = json!({"before":themes::revision(&active,&old),"after":themes::revision(&key,files),"previous":previous});
            }
        }
        Ok(inverse)
    }

    fn publish_program(
        &self,
        before: &V,
        after: &V,
        remote: bool,
        undo: bool,
        linked: &V,
    ) -> Result<V> {
        check_publication(after)?;
        let mut settings = self.program_settings()?;
        let id = after["selected"].as_str().unwrap();
        let selection_changed = before["selected"] != after["selected"];
        settings["scheme"] = json!(id);
        let mut result = json!({
            "capabilities": Self::capabilities( after,&settings),
            "applied": before != after, "effective": id,
            "revision": revision_of(after, &settings)
        });
        let changed = selection_changed
            || before["sharing"] != after["sharing"]
            || before["items"] != after["items"]
            || before["bindings"] != after["bindings"];
        if before == after && empty(linked) {
            return Ok(result);
        }
        if changed {
            result["takes_effect"] = json!("next_composition");
        }
        self.commit(undo, |tx| {
            let inverse = self.linked_works(tx, linked, undo, remote)?;
            if let Some(theme) = inverse.get("theme") {
                result["theme"] = theme["after"].clone();
            }
            result["applied"] = json!(before != after || !empty(&inverse));
            tx.json(
                "programs.json",
                &json!({"items":after["items"],"bindings":after["bindings"],"installs":after["installs"],"sharing":after["sharing"]}),
            );
            if selection_changed {
                tx.json("preferences.json", &wire(&settings));
            }
            if !undo && result["applied"] == true {
                self.record(
                    tx,
                    json!({"program":true,"local":!remote,"linked":inverse,"before":before,"after":after}),
                )?;
            }
            if changed {
                let mut prefs = self.prefs()?;
                prefs["settings"] = settings.clone();
                Self::publish_input(tx, &prefs, after);
            }
            Ok(())
        })?;
        Ok(result)
    }
    pub(super) fn undo_program(
        &self,
        before: &V,
        after: &V,
        remote: bool,
        linked: &V,
        preview: bool,
    ) -> Result<V> {
        check_book(before)?;
        check_publication(after)?;
        let current = self.book()?;
        let mut next = current.clone();
        if before["selected"] != after["selected"] {
            ensure!(current["selected"] == after["selected"], "当前选择已变化");
            for book in [before, after] {
                let id = book["selected"].as_str().unwrap();
                ensure!(
                    current["items"][id] == after["items"][id],
                    "选择关联的方案已经变化"
                );
            }
            next["selected"] = before["selected"].clone();
        }
        if before["bindings"] != after["bindings"] {
            ensure!(current["bindings"] == after["bindings"], "应用绑定已变化");
            next["bindings"] = before["bindings"].clone();
        }
        ensure!(
            current["installs"] == after["installs"],
            "installation_conflict"
        );
        next["installs"] = before["installs"].clone();
        ensure!(
            current["sharing"] == after["sharing"],
            operations::Failure("conflict")
        );
        next["sharing"] = before["sharing"].clone();
        let items = next["items"].as_object_mut().unwrap();
        for id in before["items"]
            .as_object()
            .context("记录已损坏")?
            .keys()
            .chain(after["items"].as_object().context("记录已损坏")?.keys())
        {
            if before["items"][id] == after["items"][id] {
                continue;
            }
            ensure!(
                current["items"][id] == after["items"][id],
                "个人方案已变化，未覆盖后续修改"
            );
            if before["items"][id].is_null() {
                items.remove(id);
            } else {
                let mut restored = before["items"][id].clone();
                restored
                    .as_object_mut()
                    .context("无效历史方案")?
                    .remove("version");
                self.validate_manifest(&restored)?;
                self.validate_scheme_runtime(&restored, preview)?;
                items.insert(id.clone(), before["items"][id].clone());
            }
        }
        if preview {
            check_publication(&next)?;
            let (mut prefs, _) = self.linked_shortcuts(linked, true, remote)?;
            prefs["settings"]["scheme"] = next["selected"].clone();
            if let Some(theme) = linked.get("theme") {
                let active = self.current()?;
                ensure!(
                    themes::revision(&active, &self.files(&active)?) == theme["after"],
                    operations::Failure("conflict")
                );
            }
            return self.preview_routes(&prefs, &next, &self.locked_plugins()?);
        }
        self.publish_program(&current, &next, remote, true, linked)
    }
    pub(super) fn program_selection(&self, book: &V, id: &str, remove: bool) -> Result<V> {
        ensure!(
            (!remove && known(&book["items"], id)) || book["items"].get(id).is_some(),
            "个人方案不存在"
        );
        let mut next = book.clone();
        if remove {
            next["items"].as_object_mut().unwrap().remove(id);
            next["installs"].as_object_mut().unwrap().remove(id);
            if let Some(m) = next["sharing"].as_object_mut() {
                m.remove(id);
            }
            ensure!(next["selected"] != id, "请先切换当前方案");
            for binding in book["bindings"].as_object().unwrap().values() {
                ensure!(binding["scheme"] != id, "scheme_bound");
            }
            for pack in self.prefs()?["packs"].as_object().unwrap().values() {
                ensure!(pack["scheme"] != id, "scheme_pack_in_use");
            }
        } else {
            next["selected"] = json!(id);
        }
        Ok(next)
    }
    pub fn select_program(
        &self,
        id: &str,
        revision: &str,
        remove: bool,
        preview: bool,
    ) -> Result<V> {
        let _guard = self.lock()?;
        let book = self.book()?;
        ensure!(
            revision == revision_of(&book, &self.program_settings()?),
            "方案已变化，请重新读取"
        );
        let next = self.program_selection(&book, id, remove)?;
        if preview {
            return self.preview_selection(&next, &self.locked_plugins()?);
        }
        self.publish_program(&book, &next, true, false, &V::Null)
    }

    // Build without holding the preferences lock. Only publish if the
    // authorization, catalog and bundled resources still match the request.
    pub fn apply_program(
        &self,
        source: V,
        activate: bool,
        revision: &str,
        linked: &V,
    ) -> Result<V> {
        self.deploy_scheme(source, activate, revision, linked, true)
    }
    pub fn configure_scheme(
        &self,
        revision: &str,
        patch: &V,
        preview: bool,
        remote: bool,
    ) -> Result<V> {
        let _guard = self.lock()?;
        let before = self.book()?;
        ensure!(
            revision_of(&before, &self.program_settings()?) == revision,
            "方案已变化，请重新读取"
        );
        let id = patch["id"].as_str().context(operations::Issue::new(
            "missing_field",
            "scheme.id",
            "Use an installed scheme ID.",
        ))?;
        let mut next = before.clone();
        ensure!(
            patch.as_object().is_some_and(|m| m
                .keys()
                .all(|k| matches!(k.as_str(), "id" | "values" | "app"))),
            "未知设置字段"
        );
        let old = &before["items"][id];
        ensure!(old.is_object(), "未安装该方案");
        let app = patch
            .get("app")
            .map(|a| a.as_str().context("无效应用"))
            .transpose()?;
        let target = if let Some(app) = app {
            ensure!(before["bindings"][app]["scheme"] == id, "请先绑定该应用");
            &mut next["bindings"][app]
        } else {
            &mut next["items"][id]
        };
        if target.get("values").is_none() {
            target["values"] = json!({});
        }
        for (k, v) in patch["values"].as_object().context(operations::Issue::new(
            "missing_field",
            "scheme.values",
            "Provide an object of option values from project read.",
        ))? {
            ensure!(
                old["options"].get(k).is_some(),
                operations::Issue::new(
                    "unknown_field",
                    operations::Issue::key("scheme.values", k),
                    "Choose an option from project read."
                )
            );
            if v.is_null() {
                target["values"].as_object_mut().unwrap().remove(k);
            } else {
                target["values"][k] = v.clone();
            }
        }
        let values = if app.is_some() {
            inkflow_project_data::schemes::effective_values(old, &target["values"])
        } else {
            inkflow_project_data::schemes::option_values(target)
        }
        .map_err(anyhow::Error::msg)?;
        if empty(&target["values"]) {
            target.as_object_mut().unwrap().remove("values");
        }
        if app.is_none() {
            target.as_object_mut().unwrap().remove("version");
            target["version"] = json!(hash(target));
        }
        check_publication(&next)?;
        if preview {
            let plugins = plugin_source::directory(&self.home, self.plugin_index()?)
                .map_err(anyhow::Error::msg)?;
            let routes = self.preview_selection(&next, &plugins)?;
            return Ok(
                json!({"revision":revision,"values":values,"applied":false,"routing":routes}),
            );
        }
        self.publish_program(&before, &next, remote, false, &V::Null)
    }
    pub(super) fn prepare_scheme(&self, source: &mut V, previous: &V) -> Result<()> {
        let id = source["id"].as_str().context(operations::Issue::new(
            "missing_field",
            "scheme.id",
            "Provide a unique scheme identifier.",
        ))?;
        ensure!(
            key(id) && schemes::find(id).is_none(),
            operations::Issue::new(
                "invalid_scheme",
                "scheme.id",
                "Choose a valid personal ID distinct from all bundled schemes."
            )
        );
        if let Some(v) = previous.get("values") {
            source["values"] = v.clone();
            inkflow_project_data::schemes::option_values(&source)
                .map_err(|_| operations::Failure("incompatible_options"))?;
        }
        ensure!(
            source["license"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()),
            "请声明方案许可"
        );
        ensure!(
            serde_json::to_vec(&source)?.len() <= 512000,
            "个人方案超过 512 KB"
        );
        self.validate_manifest(source)
    }

    pub(super) fn with_scheme(before: &V, source: V, activate: bool) -> Result<V> {
        let id = source["id"].as_str().context("missing_id")?;
        let mut next = before.clone();
        if before["items"][id].is_null() {
            next["installs"][id] = json!(hash(&json!([id, timestamp().to_string()])));
        }
        next["items"][id] = source.clone();
        next["items"][id]["version"] = json!(hash(&source));
        if activate {
            next["selected"] = json!(id)
        }
        Ok(next)
    }
    pub(super) fn deploy_scheme(
        &self,
        mut source: V,
        activate: bool,
        revision: &str,
        linked: &V,
        remote: bool,
    ) -> Result<V> {
        let before = {
            let _guard = self.lock()?;
            let book = self.book()?;
            ensure!(
                revision_of(&book, &self.program_settings()?) == revision,
                "方案已变化，请重新读取"
            );
            book
        };
        let name = source["id"]
            .as_str()
            .context("缺少个人方案标识")?
            .to_owned();
        let id = name.as_str();
        let previous = &before["items"][id];
        self.prepare_scheme(&mut source, previous)?;
        self.validate_scheme_runtime(&source, false)?;
        let next = Self::with_scheme(&before, source, activate)?;
        let _guard = self.lock()?;
        ensure!(
            revision_of(&self.book()?, &self.program_settings()?) == revision,
            "方案已变化，请重新读取"
        );
        self.publish_program(&before, &next, remote, false, linked)
    }
}
