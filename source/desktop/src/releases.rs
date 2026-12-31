//! Source identity is supplied by the installer, never by a downloaded project.
use super::*;
use crate::operations::Failure;
use inkflow_project_data::digest_json;

fn content(kind: &str, v: &V) -> V {
    match kind {
        "ui" | "preset" => v["revision"].clone(),
        "scheme" => {
            let mut source = v.clone();
            if let Some(o) = source.as_object_mut() {
                o.remove("values");
                o.remove("version");
            }
            json!(digest_json(&source))
        }
        _ => json!(digest_json(v)),
    }
}
impl Store {
    fn releases(&self) -> Result<V> {
        let rows = self.read_saved("origins.json")?;
        Ok(if rows.is_null() { json!({}) } else { rows })
    }
    pub(crate) fn installed_source(&self, kind: &str, id: &str) -> Result<V> {
        Ok(match kind {
            "plugin" => self.plugin_index()?["items"][id].clone(),
            "scheme" => self.book()?["items"][id].clone(),
            "preset" => self.read_saved("presets.json")?[id].clone(),
            "ui" => themes::revision(id, &self.files(id)?),
            _ => bail!(Failure("invalid_request")),
        })
    }
    pub(crate) fn origins(&self) -> Result<V> {
        let mut rows = self.releases()?;
        for row in rows.as_object_mut().unwrap().values_mut() {
            let k = row["kind"].as_str().context("invalid_origin")?;
            let id = row["local_id"].as_str().context("invalid_origin")?;
            row["modified"] = json!(
                self.installed_source(k, id)
                    .map_or(true, |v| v.is_null() || content(k, &v) != row["content"])
            );
        }
        Ok(rows)
    }
    pub(crate) fn release_record(&self, tx: &mut Publication, item: &mut V) -> Result<()> {
        let mut row = self.delivery.clone();
        if row.is_null() {
            return Ok(());
        }
        let k = row["kind"].as_str().context("invalid_origin")?.to_owned();
        let after = &item["after"];
        if k == "ui" && row["remove"] != true {
            row["local_id"] = after["id"].clone();
        }
        let id = row["local_id"]
            .as_str()
            .context("invalid_origin")?
            .to_owned();
        let key = format!("{k}/{id}");
        let mut rows = self.releases()?;
        let old = rows[&key].clone();
        if row["remove"] == true {
            if old.is_null() {
                return Ok(());
            }
            rows.as_object_mut().unwrap().remove(&key);
        } else {
            let result = match k.as_str() {
                "ui" => after,
                "preset" => &after["owners"][&id],
                _ => &after["items"][&id],
            };
            row["content"] = if result.is_null() {
                old["content"].clone()
            } else {
                content(&k, result)
            };
            ensure!(row["content"].is_string(), Failure("invalid_origin"));
            rows[&key] = row;
        }
        ensure!(
            serde_json::to_vec(&rows)?.len() <= 1_200_000,
            Failure("request_limit")
        );
        item["origin_undo"] = json!({"key":key,"previous":old});
        tx.json("origins.json", &rows);
        Ok(())
    }
    pub(crate) fn undo_origin(&self, tx: &mut Publication, item: &V) -> Result<()> {
        if let Some(key) = item["origin_undo"]["key"].as_str() {
            let mut rows = self.releases()?;
            let old = &item["origin_undo"]["previous"];
            if old.is_null() {
                rows.as_object_mut().unwrap().remove(key);
            } else {
                rows[key] = old.clone();
            }
            tx.json("origins.json", &rows);
        }
        Ok(())
    }
}
