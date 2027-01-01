//! Local, explicitly authorized native component. No network or installer scripts.
use super::*;
use crate::operations::Failure;
use inkflow_project_data::voice;
use std::io::Read;

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoiceInstall {
    path: PathBuf,
    /// Expected SHA-256 obtained independently from the trusted platform release.
    sha256: String,
    /// The administrator has verified the publisher and accepts native execution.
    #[serde(default)]
    trust_native: bool,
}

fn paths() -> Vec<String> {
    let mut names = voice::names();
    names.push("voice.json".into());
    names
}
fn safe(root: &Path, name: &str) -> Result<PathBuf> {
    let mut p = root.to_owned();
    for part in name.split('/') {
        p.push(part);
        if let Ok(m) = p.symlink_metadata() {
            ensure!(!m.is_symlink(), Failure("unsafe_component_path"));
        }
    }
    Ok(p)
}
fn unpack(req: &VoiceInstall, dest: &Path) -> Result<u64> {
    use sha2::{Digest, Sha256};
    let m = req.path.symlink_metadata()?;
    ensure!(
        m.is_file() && m.len() <= 1 << 30,
        Failure("invalid_package")
    );
    let bytes = fs::read(&req.path)?;
    ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == req.sha256,
        Failure("resource_integrity")
    );
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    ensure!(zip.len() == paths().len(), Failure("invalid_package"));
    let mut size = 0;
    for name in paths() {
        let entry = zip.by_name(&name)?;
        ensure!(
            entry.is_file() && entry.size() > 0 && entry.size() <= (1 << 30) - size,
            Failure("invalid_package")
        );
        let n = entry.size();
        size += n;
        let target = dest.join(&name);
        fs::create_dir_all(target.parent().unwrap())?;
        let mut out = File::create_new(target)?;
        ensure!(
            std::io::copy(&mut entry.take(n + 1), &mut out)? == n,
            Failure("invalid_package")
        );
        #[cfg(unix)]
        if name.starts_with("lib/workers/inkflow-") {
            use std::os::unix::fs::PermissionsExt;
            out.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        out.sync_all()?;
    }
    ensure!(
        voice::ready(dest, true),
        Failure("voice_incompatible_or_damaged")
    );
    Ok(size)
}

// Before the marker is removed, an interruption always restores the previous set.
fn managed_files(root: &Path) -> Result<Vec<String>> {
    let previous = voice::manifest(root);
    let mut old = vec![];
    for name in paths() {
        let target = safe(root, &name)?;
        if target.try_exists()? {
            ensure!(
                target.is_file()
                    && previous
                        .as_ref()
                        .is_some_and(|v| name == "voice.json" || v["files"].get(&name).is_some()),
                Failure("unmanaged_component_file")
            );
            old.push(name);
        }
    }
    Ok(old)
}

fn recover(root: &Path, tx: &Path) -> Result<()> {
    if !tx.try_exists()? {
        return Ok(());
    }
    ensure!(
        read(&tx.join("owner"), 64).is_ok_and(|s| s == "InkFlow voice"),
        Failure("unmanaged_component_file")
    );
    if tx.join("pending").is_file() {
        let old: Vec<String> = serde_json::from_str(&read(&tx.join("pending"), 32768)?)?;
        for name in paths() {
            let target = safe(root, &name)?;
            let backup = safe(tx, &format!("old/{name}"))?;
            if backup.is_file() {
                if target.is_file() {
                    fs::remove_file(&target)?;
                }
                fs::rename(backup, target)?;
            } else if !old.contains(&name) && target.is_file() {
                fs::remove_file(target)?;
            }
        }
        fs::remove_file(tx.join("pending"))?;
    }
    fs::remove_dir_all(tx)?;
    Ok(())
}
impl Store {
    pub(crate) fn voice_change(&self, req: Option<VoiceInstall>, preview: bool) -> Result<V> {
        ensure!(
            req.as_ref().is_none_or(|r| r.trust_native),
            Failure("native_trust_required")
        );
        let root = self.active_root();
        // Decompression, validation and hashing must not hold the profile lock.
        let temp = tempfile::tempdir_in(&self.home)?;
        let size = if let Some(r) = &req {
            unpack(r, temp.path())?
        } else {
            0
        };
        let status = voice::status(root, true);
        let _guard = self.lock()?;
        self.verify_expected()?;
        let tx = safe(root, ".voice-update")?;
        let book = inkflow_plugins::project::directory(&self.home, self.plugin_index()?)
            .map_err(anyhow::Error::msg)?;
        let users: Vec<_> = book["items"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, p)| voice::uses(p) && voice::selected(&book, id))
            .map(|(id, _)| id)
            .collect();

        let report = json!({"download_bytes":req.as_ref().and_then(|r|r.path.metadata().ok().map(|m|m.len())),"before":status,"installed_bytes":size,"users":users,"recovery":tx.exists(),"signature":"unverified","native":true,"microphone_granted":false});
        ensure!(req.is_some() || users.is_empty(), Failure("voice_in_use"));
        if preview {
            if !tx.try_exists()? {
                managed_files(root)?;
            }
            return Ok(report);
        }
        let work = if cfg!(windows) {
            self.home.with_file_name("work")
        } else {
            root.into()
        };
        fs::create_dir_all(&work)?;
        let mic = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(work.join("microphone.lock"))?;
        mic.try_lock().map_err(|_| Failure("voice_busy"))?;
        recover(root, &tx)?;
        let old = managed_files(root)?;
        fs::create_dir(&tx).map_err(|_| Failure("administrator_required"))?;
        put(&tx.join("owner"), "InkFlow voice")?;
        let result = (|| -> Result<()> {
            put(&tx.join("pending"), serde_json::to_vec(&old)?)?;
            for name in &old {
                let backup = tx.join("old").join(name);
                fs::create_dir_all(backup.parent().unwrap())?;
                fs::rename(root.join(name), backup)?;
            }
            if req.is_some() {
                for name in paths() {
                    let target = root.join(&name);
                    fs::create_dir_all(target.parent().unwrap())?;
                    fs::copy(temp.path().join(name), target)?;
                }
                ensure!(voice::ready(root, true), Failure("resource_integrity"));
            }
            fs::remove_file(tx.join("pending"))?;
            Ok(())
        })();
        recover(root, &tx)?;
        result?;
        Ok(json!({"applied":true,"voice":voice::status(root,false)}))
    }
}
