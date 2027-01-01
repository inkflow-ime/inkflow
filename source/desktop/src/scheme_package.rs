//! Offline scheme exchange. Archive names are identifiers, never output paths.
use super::*;
use inkflow_project_data::{
    resources,
    schemes::{TABLES, resource_kind},
};
use std::io::{Read, Seek, SeekFrom, Write};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const LIMIT: u64 = 1 << 30;
const MANIFEST: &str = "manifest.json";
fn filename(meta: &V) -> Result<String> {
    let id = meta["sha256"]
        .as_str()
        .filter(|s| resources::digest_id(s))
        .context("invalid_digest")?;
    let ext = if matches!(meta["kind"].as_str(), Some("bigram" | "trigram")) {
        "msng"
    } else {
        "lex"
    };
    Ok(format!("data/{id}.{ext}"))
}
pub(crate) fn check_file(file: File, meta: &V) -> Result<()> {
    if matches!(meta["kind"].as_str(), Some("bigram" | "trigram")) {
        let mut data = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut data)?;
        let entries = inkflow_lexicon::bigram::validate(&data)?;
        ensure!(
            data.len() as u64 <= LIMIT
                && meta["format"] == 1
                && meta["entries"] == entries
                && meta["size"] == data.len()
                && meta["sha256"] == resources::digest(&data),
            "invalid_bigram_metadata"
        );
        return Ok(());
    }
    let actual = inkflow_lexicon::inspect(file)?;
    for key in ["kind", "initial", "format", "size", "sha256", "entries"] {
        ensure!(actual[key] == meta[key], "invalid_lexicon_metadata");
    }
    Ok(())
}
const MODULE: &str = "modules/main.js";

// Only single-disk, non-ZIP64 archives. Bound the directory before the ZIP reader allocates.
fn archive(path: &Path) -> Result<ZipArchive<File>> {
    let mut f = File::open(path)?;
    let n = f.metadata()?.len();
    ensure!((22..=LIMIT + 1048576).contains(&n), "package_limit");
    f.seek(SeekFrom::End(-22))?;
    let mut end = [0u8; 22];
    f.read_exact(&mut end)?;
    let count = u16::from_le_bytes([end[10], end[11]]);
    let directory = u32::from_le_bytes(end[12..16].try_into()?) as u64;
    let start = u32::from_le_bytes(end[16..20].try_into()?) as u64;
    ensure!(
        &end[..8] == b"PK\x05\x06\0\0\0\0"
            && end[20..] == [0, 0]
            && end[8..10] == end[10..12]
            && (1..=2 + TABLES.len() as u16).contains(&count)
            && directory <= 65536
            && start + directory + 22 == n,
        "invalid_scheme_zip"
    );
    f.rewind()?;
    let mut zip = ZipArchive::new(f)?;
    ensure!(
        zip.len() == count as usize && !zip.has_overlapping_entries()?,
        "invalid_archive_entries"
    );
    let mut names = std::collections::HashSet::new();
    for i in 0..zip.len() {
        let e = zip.by_index(i)?;
        let name = e.name()?.to_string();
        ensure!(names.insert(name.clone()), "duplicate_scheme_file");
        let max = match name.as_str() {
            MANIFEST => 512000,
            n if n
                .strip_prefix("data/")
                .and_then(|s| s.strip_suffix(".lex").or_else(|| s.strip_suffix(".msng")))
                .is_some_and(resources::digest_id) =>
            {
                LIMIT
            }
            MODULE => 32768,
            _ => anyhow::bail!("unexpected_scheme_file"),
        };
        ensure!(
            e.is_file()
                && e.unix_mode()
                    .is_none_or(|m| matches!(m & 0o170000, 0 | 0o100000))
                && e.size() <= max,
            "invalid_scheme_file"
        );
    }
    Ok(zip)
}
fn text(input: impl Read, n: u64) -> Result<String> {
    let mut s = String::new();
    input.take(n + 1).read_to_string(&mut s)?;
    ensure!(s.len() as u64 <= n, "file_limit");
    Ok(s)
}
pub struct SchemePackage {
    pub manifest: V,
    data: Vec<tempfile::NamedTempFile>,
}
impl SchemePackage {
    pub(super) fn stage(&self, home: &Path) -> Result<()> {
        for tmp in &self.data {
            packages::stage_owned(home, tmp.reopen()?)?;
        }
        Ok(())
    }
}
impl Store {
    pub(super) fn validate_manifest(&self, p: &V) -> Result<()> {
        inkflow_project_data::schemes::validate(p).map_err(|e| operations::Failure(e))?;
        for (id, a) in p["extension"]["actions"].as_object().into_iter().flatten() {
            if let Some(key) = a.get("key") {
                check_bindings(&json!({(format!("extension.{id}")):key}), a["edit"] == true)
                    .context(operations::Failure("invalid_key"))?;
            }
        }
        if let Some(code) = p["module"].as_str() {
            inkflow_engine::module::compile_source(code).map_err(operations::Failure)?;
        }
        if let Some(req) = p["requires"].as_array() {
            for cap in req {
                match cap.as_str() {
                    Some("repeat") => ensure!(
                        self.frontend() != Frontend::IBus,
                        "当前前端无法可靠识别按键重复"
                    ),
                    Some("reselect") => ensure!(
                        self.frontend().supports("settings", "reselect"),
                        "当前前端不支持撤回重选"
                    ),
                    _ => {}
                }
            }
        }
        if let Some(dict) = self.dictionary(p)? {
            dict.check(p)
                .context(operations::Failure("missing_layout_or_table"))?;
            ensure!(
                p.get("lexicon").is_none_or(|v| p
                    .get("phonetic")
                    .map_or(v == dict.digest(), |m| v == &m["sha256"])),
                "主词典版本不匹配"
            );
            if let Some(mapping) = p["layout"].as_object() {
                for v in mapping.values() {
                    ensure!(dict.syllable(v.as_str().unwrap_or("")), "无效的音节映射");
                }
            }
            for rule in p["spelling"]["rules"].as_array().into_iter().flatten() {
                for target in rule["readings"].as_array().into_iter().flatten() {
                    ensure!(
                        dict.syllable(target.as_str().unwrap_or("")),
                        "无效的拼写规则目标"
                    );
                }
            }
        }
        Ok(())
    }
    pub(super) fn validate_scheme_runtime(&self, p: &V, preview: bool) -> Result<()> {
        for key in TABLES {
            if let Some(meta) = p.get(key) {
                let problem = || {
                    operations::Issue::new(
                        "invalid_resource",
                        format!("scheme.{key}"),
                        "Verify the installed table, digest, type and entry count with resource verify and lexicon inspect.",
                    )
                };
                let path = resources::locate(&self.home, meta).map_err(|_| problem())?;
                check_file(File::open(path)?, meta).with_context(problem)?;
            }
        }
        if !preview && let Some(code) = p["module"].as_str() {
            inkflow_engine::module::validate_source(&self.active_root().join("resources"), code)
                .map_err(|_| {
                    operations::Issue::new(
                        "invalid_script",
                        "scheme.module",
                        "Check the module exports and initialization against project sdk.",
                    )
                })?;
        }
        Ok(())
    }
    pub(super) fn source_scheme(&self, path: &Path) -> Result<SchemePackage> {
        self.scheme_inputs(path,None)
    }
    pub(super) fn scheme_inputs(&self,path:&Path,external:Option<&[String]>)->Result<SchemePackage>{
        if !path.is_dir() {
            return self.inspect_scheme(path);
        }
        ensure!(path.symlink_metadata()?.is_dir(), "invalid_source");
        let file = path.join(MANIFEST);
        ensure!(file.symlink_metadata()?.is_file(), "invalid_manifest");
        let mut p = operations::parse(text(File::open(file)?, 512000)?.as_bytes())?;
        ensure!(
            p.is_object()
                && p.get("values").is_none()
                && p["license"].as_str().is_some_and(|v| !v.is_empty()),
            "invalid_source"
        );
        let module = path.join(MODULE);
        if module.try_exists()? {
            ensure!(
                p.get("module").is_none()
                    && module.parent().unwrap().symlink_metadata()?.is_dir()
                    && module.symlink_metadata()?.is_file(),
                "invalid_module"
            );
            p["module"] = json!(text(File::open(module)?, 32768)?);
        }
        let tmp = tempfile::tempdir()?;
        let mut data = Vec::new();
        let mut left = LIMIT;
        let mut included = std::collections::HashSet::new();
        let folder = path.join("data");
        if folder.try_exists()? {
            ensure!(folder.symlink_metadata()?.is_dir(), "invalid_source");
        }
        for role in TABLES {
            let key = if role == "index" { "words" } else { role };
            let src = folder.join(format!("{key}.tsv"));
            if src.try_exists()? {
                ensure!(src.symlink_metadata()?.is_file(), "invalid_source");
                let meta = &p[role];
                let kind = resource_kind(role);
                let ngram = matches!(kind, "bigram" | "trigram");
                ensure!(
                    meta.as_object().is_some_and(|m| m.keys().all(|k| matches!(
                        k.as_str(),
                        "license" | "redistribute"
                    ) || k == "weight"
                        && !ngram
                        && kind != "mapping"
                        && meta[k].is_string()
                        || k == "source" && ngram && meta[k].is_string()))
                        && meta["license"].is_string()
                        && meta["redistribute"].is_boolean()
                        && (!ngram
                            || meta["source"]
                                .as_str()
                                .is_some_and(|s| !s.trim().is_empty())),
                    "ambiguous_source"
                );
                let output = tmp.path().join(role);
                let report = if ngram {
                    let bytes = inkflow_lexicon::bigram::compile(
                        &text(File::open(&src)?, LIMIT)?,
                        kind == "trigram",
                    )?;
                    let entries = inkflow_lexicon::bigram::validate(&bytes)?;
                    std::fs::write(&output, &bytes)?;
                    json!({"resource": {
                        "kind": kind,
                        "format": 1,
                        "entries": entries,
                        "size": bytes.len(),
                        "sha256": resources::digest(&bytes),
                        "license": meta["license"],
                        "redistribute": meta["redistribute"],
                        "source": meta["source"],
                    }})
                } else {
                    inkflow_lexicon::compiler::compile(inkflow_lexicon::compiler::Request {
                        output: output.clone(),
                        kind: kind.into(),
                        sources: vec![inkflow_lexicon::compiler::Source {
                            path: src,
                            format: "tsv".into(),
                            weight: if kind == "mapping" {
                                None
                            } else {
                                Some(meta["weight"].as_str().unwrap_or("score").into())
                            },
                            license: meta["license"].as_str().unwrap().into(),
                            redistribute: meta["redistribute"] == true,
                            derive: false,
                            action: None,
                        }],
                    })?
                };
                p[role] = report["resource"].clone();
                ensure!(
                    !path.join(filename(&p[role])?).try_exists()?,
                    "duplicate_source"
                );
                if included.insert(filename(&p[role])?) {
                    let mut dest = tempfile::NamedTempFile::new()?;
                    left = left
                        .checked_sub(std::io::copy(&mut File::open(output)?, &mut dest)?)
                        .context("source_limit")?;
                    data.push(dest);
                }
            } else if let Some(meta) = p.get(role) {
                let name = filename(meta)?;
                if !included.insert(name.clone()) {
                    continue;
                }
                let file = path.join(name);
                if file.try_exists()? {
                    ensure!(file.symlink_metadata()?.is_file(), "invalid_source");
                    let mut dest = tempfile::NamedTempFile::new()?;
                    left = left
                        .checked_sub(std::io::copy(
                            &mut File::open(file)?.take(left + 1),
                            &mut dest,
                        )?)
                        .context("source_limit")?;
                    check_file(dest.reopen()?, meta)?;
                    data.push(dest);
                } else if let Some(ids)=external {
                    let id=meta["sha256"].as_str().context("invalid_digest")?;
                    if meta["redistribute"]==true && !ids.iter().any(|s|s==id){
                        let file=path.join("objects").join(id);
                        ensure!(file.symlink_metadata().is_ok_and(|m|m.is_file()),operations::Failure("missing_embedded_resource"));
                        check_file(File::open(file)?,meta)?;
                    }
                } else {
                    check_file(
                        File::open(
                            resources::locate(&self.home, meta).map_err(anyhow::Error::msg)?,
                        )?,
                        meta,
                    )?;
                }
            }
        }
        self.validate_manifest(&p)?;
        Ok(SchemePackage { manifest: p, data })
    }
    pub fn inspect_scheme(&self, path: &Path) -> Result<SchemePackage> {
        let mut missing = Vec::new();
        let result = self.read_scheme(path, &mut missing)?;
        ensure!(
            missing.is_empty(),
            operations::Failure("missing_lexicon_resource")
        );
        Ok(result)
    }
    pub(super) fn read_scheme(&self, path: &Path, missing: &mut Vec<V>) -> Result<SchemePackage> {
        let mut data = Vec::new();
        let mut zip = archive(path)?;
        let mut p = operations::parse(text(zip.by_name(MANIFEST)?, 512000)?.as_bytes())?;
        ensure!(
            p["license"].as_str().is_some_and(|v| !v.trim().is_empty())
                && p.get("values").is_none(),
            "方案包须声明许可且不能带用户参数"
        );
        if zip.index_for_name(MODULE).is_some() {
            ensure!(p.get("module").is_none(), "duplicate_module");
            p["module"] = json!(text(zip.by_name(MODULE)?, 32768)?);
        }
        self.validate_manifest(&p)?;
        let mut remaining = LIMIT;
        let mut included = std::collections::HashSet::new();
        let mut count = 1 + usize::from(zip.index_for_name(MODULE).is_some());
        for key in TABLES {
            let Some(meta) = p.get(key) else { continue };
            let name = filename(meta)?;
            if zip.index_for_name(&name).is_some() {
                ensure!(meta["redistribute"] == true, "restricted_resource");
                if !included.insert(name.clone()) {
                    continue;
                }
                let mut entry = zip.by_name(&name)?;
                let mut tmp = tempfile::NamedTempFile::new()?;
                let n = std::io::copy(&mut (&mut entry).take(remaining + 1), &mut tmp)?;
                remaining = remaining.checked_sub(n).context("package_limit")?;
                ensure!(n == entry.size(), "invalid_size");
                check_file(tmp.reopen()?, meta)?;
                data.push(tmp);
                count += 1;
            } else {
                let Ok(path) = resources::locate(&self.home, meta) else {
                    missing.push(json!({"role":key,"sha256":meta["sha256"],"size":meta["size"],"source":meta["source"],"license":meta["license"],"redistribute":meta["redistribute"]}));
                    continue;
                };
                check_file(File::open(path)?, meta)?;
            }
        }
        ensure!(count == zip.len(), "unreferenced_resource");
        Ok(SchemePackage { manifest: p, data })
    }
    fn dictionary(&self, p: &V) -> Result<Option<std::sync::Arc<inkflow_engine::Dictionary>>> {
        let base = p["base"].as_str().context("missing_layout")?;
        if !inkflow_project_data::schemes::needs_lexicon(base) {
            return Ok(None);
        }
        let dir = self.active_root().join("resources/lexicon");
        let verified = std::sync::Arc::new(
            inkflow_engine::Verified::open(&dir).context("缺少或损坏的布局资源")?,
        );
        Ok(Some(std::sync::Arc::new(verified.map()?)))
    }
    pub fn export_scheme(&self, id: &str, path: &Path) -> Result<V> {
        let p = {
            let _lock = self.lock()?;
            schemes::find(id)
                .cloned()
                .or(self.book()?["items"].get(id).cloned())
                .context("未安装该方案")?
        };
        self.write_scheme(p, path, &self.restricted_objects()?)
    }
    pub(super) fn write_scheme(
        &self,
        mut p: V,
        path: &Path,
        restricted: &std::collections::HashSet<String>,
    ) -> Result<V> {
        ensure!(
            p["license"].as_str().is_some_and(|s| !s.trim().is_empty()),
            "未声明方案许可"
        );
        let fields = p.as_object_mut().unwrap();
        fields.remove("version");
        fields.remove("values");
        let code = fields.remove("module");
        let mut out = tempfile::NamedTempFile::new_in(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?;
        let mut zip = ZipWriter::new(out.as_file_mut());
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file(MANIFEST, options)?;
        serde_json::to_writer(&mut zip, &p)?;
        if let Some(code) = code.as_ref().and_then(V::as_str) {
            zip.start_file(MODULE, options)?;
            zip.write_all(code.as_bytes())?;
        }
        let mut external = false;
        let mut included = std::collections::HashSet::new();
        let mut remaining = LIMIT;
        for key in TABLES {
            let Some(meta) = p.get(key) else { continue };
            if restricted.contains(meta["sha256"].as_str().context("invalid_digest")?)
                || TABLES
                    .iter()
                    .any(|k| p[*k]["sha256"] == meta["sha256"] && p[*k]["redistribute"] != true)
            {
                external = true;
                continue;
            }
            let name = filename(meta)?;
            if !included.insert(name.clone()) {
                continue;
            }
            let path = resources::verify(&self.home, meta).map_err(anyhow::Error::msg)?;
            let mut file = File::open(path)?;
            remaining = remaining
                .checked_sub(file.metadata()?.len())
                .context("package_limit")?;
            zip.start_file(name, options)?;
            std::io::copy(&mut file, &mut zip)?;
        }
        zip.finish()?.sync_all()?;
        out.persist_noclobber(path)?;
        Ok(json!({"id":p["id"],"external":external}))
    }
}
