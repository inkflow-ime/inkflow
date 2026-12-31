//! Dictionary visibility is independent of the dictionary contents. All writes
//! here use the Store lock.
use super::*;
use sha2::{Digest, Sha256};

impl Store {
    pub fn scope_revision(patch: &V, current: &V) -> Option<String> {
        let mut affected = json!({});
        if let Some(scopes) = patch["pack_scopes"].as_object() {
            for name in scopes.keys() {
                affected[name] = json!([current["packs"][name], current["pack_scopes"][name]]);
            }
        }
        if let Some(packs) = patch["packs"].as_object() {
            for (name, value) in packs {
                if value.is_null() && !current["pack_scopes"][name].is_null() {
                    affected[name] = json!([current["packs"][name], current["pack_scopes"][name]]);
                }
            }
        }
        (!empty(&affected)).then(|| {
            format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&(patch, affected)).unwrap())
            )
        })
    }

    // Only the visibility rule crosses into the disposable replay. Neither the
    // dictionary helper nor the CLI response receives the original entries.
    pub fn test_pack_scope(
        &self,
        name: &str,
        proposed: V,
        apps: &[String],
        scheme: Option<&str>,
    ) -> Result<V> {
        ensure!(
            (1..=16).contains(&apps.len()) && apps.iter().all(|s| valid_app(s)),
            "请填写有效的应用标识"
        );
        let patch = json!({"pack_scopes":{(name):proposed}});
        let (enabled, before, revision, builtin, book, target) = {
            let _guard = self.lock()?;
            self.access(&patch)?;
            let p = self.prefs()?;
            collections::validate_scopes(&p)?;
            let enabled = p["packs"][name]["enabled"]
                .as_bool()
                .context("词库不存在")?;
            (
                enabled,
                p["pack_scopes"][name].clone(),
                Self::scope_revision(&patch, &p),
                p["settings"]["scheme"].as_str().unwrap().to_owned(),
                self.book()?,
                p["packs"][name]["scheme"].clone(),
            )
        };
        let mut scopes = json!({});
        for (id, scope) in [("before", before), ("after", proposed)] {
            if !scope.is_null() {
                scopes[id] = collections::scope(&scope)?;
            }
        }
        let default = scheme.unwrap_or(&builtin);
        let mut results = Vec::new();
        let mut groups = std::collections::BTreeMap::<String, Vec<String>>::new();
        for app in apps {
            let id = scheme
                .or_else(|| book["bindings"][app]["scheme"].as_str())
                .unwrap_or(default);
            groups.entry(id.into()).or_default().push(app.clone());
        }
        for (id, targets) in groups {
            let item = schemes::find(&id).unwrap_or(&book["items"][&id]);
            ensure!(
                !id.is_empty() && (item.is_object() || schemes::find(&id).is_some()),
                "直通或未知方案无法试打"
            );
            ensure!(item["use_entries"] != false, "方案 {id} 已停用词包");
            let base = item["base"].as_str().unwrap_or(&id);
            let standalone = !inkflow_project_data::schemes::needs_lexicon(base);
            let sample = if standalone {
                "7a"
            } else {
                item["sample"]
                    .as_str()
                    .or_else(|| schemes::find(base).and_then(|p| p["sample"].as_str()))
                    .context("没有方案试打编码")?
            };
            let raw = standalone || !target.is_null();
            let entry = if raw { sample } else { "beijing" };
            let available = enabled && (target.is_null() || target == id);
            let mut packs = json!({
                "before":{"enabled":available,"entries":[[entry,"范围测试甲"]]},
                "after":{"enabled":available,"entries":[[entry,"范围测试乙"]]},
                "control":{"enabled":true,"entries":[[entry,"范围测试丙"]]}
            });
            if raw {
                for value in packs.as_object_mut().unwrap().values_mut() {
                    value["scheme"] = json!(id);
                }
            }
            let mut catalog = json!({"items":{},"bindings":{}});
            if item.is_object() && schemes::find(&id).is_none() {
                // Scope probes never run user code or copy the user's table.
                let mut def = item.clone();
                def.as_object_mut().unwrap().remove("extension");
                def.as_object_mut().unwrap().remove("version");
                if standalone {
                    def = json!({"id":id,"kind":"scheme","api":2,"base":"table","name":"范围试打","scoring":"frequency","search":"direct","table":[["7a","样本",-4]]});
                } else {
                    def = json!({"id":id,"kind":"scheme","api":2,"base":base,"name":"范围试打","scoring":"frequency","search":"sentence"});
                }
                let hash = inkflow_project_data::digest_json(&def);
                def["version"] = json!(hash);
                catalog["items"][&id] = def;
            }
            let work = tempfile::tempdir()?;
            let mut synthetic = DEFAULT.clone();
            synthetic["settings"]["scheme"] = json!(id);
            synthetic["settings"]["count"] = json!(themes::panel::MAX_CANDIDATES);
            synthetic["pack_scopes"] = scopes.clone();
            synthetic["packs"] = packs;
            put(
                &work.path().join("input.conf"),
                Self::input_text(&synthetic, &catalog),
            )?;
            let rows = self.run_dictionary(
                json!({"action":"scope_test","applications":targets,"sample":sample}),
                work.path(),
            )?;
            for mut row in rows.as_array().context("试打结果错误")?.iter().cloned() {
                row["scheme"] = json!(id);
                results.push(row);
            }
        }
        let _guard = self.lock()?;
        self.access(&patch)?;
        let now = self.prefs()?;
        ensure!(
            builtin == now["settings"]["scheme"]
                && book == self.book()?
                && revision == Self::scope_revision(&patch, &now),
            "词库或使用范围已更改，请重新预览"
        );
        Ok(json!({"enabled":enabled,"scheme":default,"scope_only":true,"results":results}))
    }
}
