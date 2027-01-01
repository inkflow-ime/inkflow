//! Byte streams from local files, automation uploads and project archives. Only immutable referenced content enters the object store.
use super::*;
use inkflow_plugins::zip;
use inkflow_project_data::resources;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
const LIMIT: u64 = 1 << 30;

pub(super) fn stage(home: &Path, input: impl Read) -> Result<V> {
    stage_checked(home, input, None)
}
pub(super) fn stage_checked(home: &Path, input: impl Read, expected: Option<&str>) -> Result<V> {
    stage_inner(home, input, expected, false)
}
pub(super) fn stage_owned(home: &Path, input: impl Read) -> Result<V> {
    stage_inner(home, input, None, true)
}
fn stage_inner(
    home: &Path,
    mut input: impl Read,
    expected: Option<&str>,
    owned: bool,
) -> Result<V> {
    let root = home.join("objects");
    std::fs::create_dir_all(&root)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&root)?;
    let mut sha = Sha256::new();
    let mut buf = [0; 65536];
    let mut size = 0u64;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        tmp.write_all(&buf[..n])?;
        sha.update(&buf[..n]);
        size += n as u64;
        ensure!(size <= LIMIT, "resource_limit");
    }
    let digest = format!("{:x}", sha.finalize());
    ensure!(expected.is_none_or(|d| d == digest), "resource_integrity");
    let meta = json!({"size":size,"sha256":digest});
    let target = root.join(&digest);
    let owners = home.join("package-objects");
    if owned {
        fs::create_dir_all(&owners)?;
    }
    if !target.try_exists()? {
        if let Err(error) = tmp.persist_noclobber(&target) {
            if error.error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(error.into());
            }
            resources::verify(home, &meta).map_err(anyhow::Error::msg)?;
        } else if owned {
            crate::put(&owners.join(&digest), size.to_string())?;
        }
    } else if resources::verify(home, &meta).is_err() {
        ensure!(!owned, operations::Failure("resource_integrity"));
        tmp.persist(&target)?;
    }
    Ok(meta)
}
fn entry(name: String, data: Vec<u8>) -> zip::Entry {
    zip::Entry {
        name,
        data,
        mode: 0o100644,
    }
}
pub(super) fn validate(home: &Path, p: &V) -> Result<()> {
    validate_refs(home, p, true)
}
pub(super) fn validate_refs(home: &Path, p: &V, verify: bool) -> Result<()> {
    for (name, r) in p["resources"].as_object().into_iter().flatten() {
        ensure!(
            programs::key(name)
                && r["sha256"].as_str().is_some_and(resources::digest_id)
                && r["size"].as_u64().is_some_and(|n| n <= LIMIT)
                && r["redistribute"].is_boolean()
                && ["type", "version", "source", "license"]
                    .iter()
                    .all(|k| r[*k].as_str().is_some_and(|v| !v.trim().is_empty())),
            "invalid_resource {name}"
        );
        if verify {
            resources::verify(home, r).map_err(|e| anyhow::anyhow!("{e} {name}"))?;
        }
    }
    Ok(())
}
pub(super) fn plugin_package(
    path: &Path,
) -> Result<(V, std::collections::BTreeMap<String, Vec<u8>>)> {
    ensure!(path.metadata()?.len() <= LIMIT, "package_limit");
    let mut files = std::collections::BTreeMap::new();
    for f in zip::read(&std::fs::read(path)?)? {
        ensure!(
            f.name == "project.json"
                || f.name
                    .strip_prefix("objects/")
                    .is_some_and(resources::digest_id),
            "invalid_package_entry"
        );
        ensure!(files.insert(f.name, f.data).is_none(), "duplicate_entry");
    }
    let manifest = files.remove("project.json").context("missing_manifest")?;
    ensure!(manifest.len() <= 4_800_000, "manifest_limit");
    let p = operations::parse(&manifest)?;
    drop(manifest);
    crate::plugins::check_id(&p["id"])?;
    validate_refs(Path::new(""), &p, false)?;
    for (_, r) in p["resources"].as_object().into_iter().flatten() {
        if let Some(data) = files.get(&format!("objects/{}", r["sha256"].as_str().unwrap())) {
            ensure!(
                r["redistribute"] == true && r["size"] == data.len(),
                operations::Failure("invalid_resource")
            );
        }
    }
    for (name, data) in &files {
        let digest = resources::digest(data);
        ensure!(
            *name == format!("objects/{digest}")
                && p["resources"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .any(|(_, r)| r["sha256"] == digest
                        && r["redistribute"] == true
                        && r["size"] == data.len()),
            "invalid_package_object"
        );
    }
    Ok((p, files))
}
impl Store {
    pub(crate) fn fetch(&self, url: &str, digest: &str, size: u64) -> Result<V> {
        ensure!(resources::digest_id(digest), "invalid_digest");
        let meta = json!({"sha256":digest,"size":size});
        if resources::verify(&self.home, &meta).is_ok() {
            return Ok(meta);
        }
        fs::create_dir_all(&self.home)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.home)?;
        inkflow_services::fetch(url, size, tmp.as_file_mut()).map_err(anyhow::Error::msg)?;
        stage_checked(&self.home, tmp.reopen()?, Some(digest))
    }
    pub(crate) fn package(
        &self,
        op: &str,
        name: &str,
        id: Option<&str>,
        revision: Option<&str>,
        activate: bool,
    ) -> Result<V> {
        let path = Path::new(name);
        ensure!(name.ends_with(".zip"), "expected_zip");
        if op == "scheme-export" {
            return self.export_scheme(id.context("missing_id")?, &path);
        }
        if matches!(op, "scheme-import" | "scheme-inspect") {
            let mut missing = Vec::new();
            let package = self.read_scheme(path, &mut missing)?;
            let source = &package.manifest;
            if op == "scheme-inspect" {
                return Ok(
                    json!({"missing":missing,"id":source["id"],"name":source["name"],"license":source["license"],"algorithm":source.get("module").is_some(),"resources":inkflow_project_data::schemes::TABLES.iter().filter_map(|k|source.get(*k).map(|v|(*k,v))).collect::<std::collections::BTreeMap<_,_>>()}),
                );
            }

            ensure!(
                missing.is_empty(),
                operations::Failure("missing_lexicon_resource")
            );
            package.stage(&self.home)?;
            return self.deploy_scheme(
                package.manifest,
                activate,
                revision.context("missing_revision")?,
                &V::Null,
                true,
            );
        }
        if op == "export" {
            let info = self.plugin_read(id, true)?;
            let p = &info["plugin"];
            return self.write_plugin(p, path,None);
        }
        ensure!(matches!(op, "import" | "inspect"), "invalid_operation");
        let (mut p, files) = plugin_package(path)?;
        if op == "inspect" {
            let mut external = json!({});
            for (key, r) in p["resources"].as_object().into_iter().flatten() {
                let id = r["sha256"].as_str().context("invalid_resource")?;
                if !files.contains_key(&format!("objects/{id}")) {
                    external[key] =
                        json!({"reference":r,"missing":resources::verify(&self.home,r).is_err()});
                }
            }
            let entry = Self::split_project(&mut p, &V::Null, |object| {
                let data = serde_json::to_vec(object)?;
                Ok(json!({"size":data.len(),"sha256":resources::digest(&data)}))
            })?;
            let p = plugin_source::summarize(p, entry).map_err(anyhow::Error::msg)?;
            return Ok(
                json!({"id":p["id"],"name":p["name"],"version":programs::hash(&p),
                "external":external,"imports":p["imports"],"objects":files.len()}),
            );
        }
        let rev = revision.context("missing_revision")?;
        {
            let _lock = self.lock()?;
            let b = self.plugin_index()?;
            crate::plugins::check_revision(&plugin_source::digest_json(&b), rev)?;
            ensure!(
                self.delivery["local_id"]==p["id"] || b["items"]
                    .get(p["id"].as_str().context("invalid_id")?)
                    .is_none(),
                "id_conflict"
            );
        }
        for data in files.into_values() {
            stage_owned(&self.home, &data[..])?;
        }
        self.change_plugins(vec![p], activate, None, rev, None)
    }
    pub(super) fn restricted_objects(&self) -> Result<std::collections::HashSet<String>> {
        let mut ids = std::collections::HashSet::new();
        for book in [self.book()?, self.plugin_book()?] {
            for (_, p) in book["items"].as_object().into_iter().flatten() {
                for m in p["resources"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(_, v)| v)
                    .chain(
                        inkflow_project_data::schemes::TABLES
                            .iter()
                            .filter_map(|key| p.get(*key)),
                    )
                {
                    if m["redistribute"] != true
                        && let Some(id) = m["sha256"].as_str()
                    {
                        ids.insert(id.to_owned());
                    }
                }
            }
        }
        Ok(ids)
    }
    pub(super) fn write_plugin(&self, p: &V, path: &Path, external:Option<&[String]>) -> Result<V> {
        if external.is_none(){validate(&self.home,p)?;}
        let mut entries = vec![entry("project.json".into(), serde_json::to_vec(p)?)];
        let global = match external { Some(ids)=>ids.iter().cloned().collect(),None=>self.restricted_objects()? };
        let restricted = p["resources"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, r)| r["redistribute"] != true)
            .filter_map(|(_, r)| r["sha256"].as_str())
            .collect::<std::collections::HashSet<_>>();
        let mut seen = std::collections::HashSet::new();
        let mut remaining = LIMIT - entries[0].data.len() as u64;
        for (_, r) in p["resources"].as_object().into_iter().flatten() {
            let digest = r["sha256"].as_str().unwrap();
            if !global.contains(digest) && !restricted.contains(digest) && seen.insert(digest) {
                let bytes =
                    resources::read(&self.home, r, remaining).map_err(anyhow::Error::msg)?;
                remaining -= bytes.len() as u64;
                entries.push(entry(format!("objects/{digest}"), bytes));
            }
        }
        let data = zip::create(&entries)?;
        ensure!(data.len() as u64 <= LIMIT, "package_limit");
        let mut output = tempfile::NamedTempFile::new_in(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?;
        output.write_all(&data)?;
        output.persist_noclobber(&path)?;
        return Ok(json!({"sha256":resources::digest(&data),"objects":seen.len()}));
    }
}
