//! One-shot release operations. No worker is started by an input session.
use crate::{
    Store,
    operations::{Issue, Operations},
    put, read,
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::blocking::Client;
use semver::Version;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "inkflow-ime/inkflow";
const PLATFORM: &str = if cfg!(windows) { "windows" } else { "linux" };

fn record(root: &Path) -> Result<V> {
    let r: V = serde_json::from_str(&read(&root.join("installation.json"), 65536)?)?;
    ensure!(
        r["product"] == "inkflow-ime" && r["platform"] == PLATFORM && r["version"] == VERSION,
        "invalid installation"
    );
    Ok(r)
}
pub fn installed(root: &Path) -> bool {
    record(root).is_ok()
}
pub fn ibus(base: &Path) -> bool {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--preflight"))
        && let Ok(mode) = std::env::var("INKFLOW_INSTALL_FRONTEND")
    {
        return mode == "ibus";
    }
    record(base).is_ok_and(|r| r["frontend"] == "ibus")
}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    policy: String,
}

fn state(s: &Store) -> PathBuf {
    s.home.with_file_name("inkflow-updates")
}
fn data(path: &Path) -> Result<V> {
    if !path.try_exists()? {
        return Ok(V::Null);
    }
    Ok(serde_json::from_str(&read(path, 131072)?)?)
}
fn settings(s: &Store) -> Result<V> {
    ensure!(
        s.installed() && (cfg!(windows) || s.base.canonicalize()? == s.root),
        "not installed"
    );
    let dir = state(s);
    ensure!(!dir.is_symlink(), "unsafe update state");
    let policy = data(&dir.join("policy.json"))?;
    ensure!(
        matches!(
            policy["policy"].as_str(),
            Some("off" | "notify" | "download" | "auto")
        ),
        "missing update policy"
    );
    Ok(policy)
}
pub fn revision(s: &Store, target: bool) -> Result<V> {
    let mut r = settings(s)?;
    if target {
        r["candidate"] = data(&state(s).join("candidate.json"))?
    }
    Ok(r)
}
pub(crate) fn lease(s: &Store, name: &str) -> Result<File> {
    let p = state(s).join(name);
    ensure!(!p.is_symlink(), "unsafe lock");
    let f = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(p)?;
    f.try_lock().map_err(|_| {
        Issue::new(
            "busy",
            "updates",
            "Retry after the current update finishes.",
        )
    })?;
    Ok(f)
}
fn helper(s: &Store, verb: &str) -> Command {
    #[cfg(not(windows))]
    let mut c = {
        let mut c = Command::new("/usr/bin/python3");
        c.args(["-I", "-B"]).arg(s.root.join("scripts/update.py"));
        c
    };
    #[cfg(windows)]
    let mut c = {
        let mut c = Command::new(
            PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default())
                .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        );
        c.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(s.root.join("Update.ps1"));
        c
    };
    c.arg(verb);
    c
}

fn valid(raw: &str) -> Result<Version> {
    let v = Version::parse(raw)?;
    ensure!(
        v.build.is_empty()
            && [v.major, v.minor, v.patch].iter().all(|n| *n <= 65535)
            && (v.pre.is_empty()
                || v.pre
                    .strip_prefix("beta.")
                    .is_some_and(|n| n.parse::<u16>().is_ok_and(|x| x > 0 && x < 65535))),
        "invalid version"
    );
    Ok(v)
}
fn client() -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .user_agent("InkFlow-Updater")
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(300))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 5
                && attempt.url().scheme() == "https"
                && matches!(
                    attempt.url().host_str(),
                    Some(
                        "github.com"
                            | "api.github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.error("invalid update redirect")
            }
        }))
        .build()?)
}
fn fetch(c: &Client, url: &str, max: u64) -> Result<Vec<u8>> {
    let mut b = vec![];
    c.get(url)
        .timeout(Duration::from_secs(20))
        .send()?
        .error_for_status()?
        .take(max + 1)
        .read_to_end(&mut b)?;
    ensure!(b.len() as u64 <= max, "size limit");
    Ok(b)
}
fn signed(bytes: &[u8], sig: &[u8]) -> Result<V> {
    let key = option_env!("INKFLOW_RELEASE_KEY").context(Issue::new(
        "missing_release_key",
        "updates",
        "Install an official build.",
    ))?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, STANDARD.decode(key)?)
        .verify(bytes, sig)
        .map_err(|_| {
            Issue::new(
                "invalid_signature",
                "release.json",
                "Discard the candidate and check the official release.",
            )
        })?;
    Ok(serde_json::from_slice(bytes)?)
}
fn url(v: &str, name: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/v{v}/{name}")
}
fn asset(m: &V, v: &str) -> Result<V> {
    let version = valid(v)?;
    let channel = if version.pre.is_empty() {
        "latest"
    } else {
        "beta"
    };
    let name = if cfg!(windows) {
        format!("InkFlow-{v}-Windows11-x64-Setup.exe")
    } else {
        format!("InkFlow-{v}-Ubuntu26.04-x86_64.tar.gz")
    };
    let a = &m["assets"][PLATFORM];
    ensure!(
        m["schema"] == 1
            && m["version"] == v
            && m["channel"] == channel
            && a["arch"] == "x86_64"
            && a["file"] == name
            && matches!(a["size"].as_u64(), Some(1..=1073741824)),
        "wrong release"
    );
    Ok(json!({"version":v,"channel":channel,"asset":a}))
}
fn discover(c: &Client) -> Result<V> {
    let current = valid(VERSION)?;
    let mut best = current.clone();
    for page in 1..=10 {
        let list: Vec<V> = serde_json::from_slice(&fetch(
            c,
            &format!("https://api.github.com/repos/{REPO}/releases?per_page=100&page={page}"),
            8 << 20,
        )?)?;
        for release in &list {
            if release["draft"] != false {
                continue;
            }
            if let Some(raw) = release["tag_name"]
                .as_str()
                .and_then(|s| s.strip_prefix('v'))
                && let Ok(v) = valid(raw)
                && v > best
                && current.pre.is_empty() == v.pre.is_empty()
                && release["prerelease"] == !v.pre.is_empty()
            {
                best = v
            }
        }
        if list.len() < 100 {
            break;
        }
        ensure!(page < 10, "incomplete release list");
    }
    if best == current {
        return Ok(V::Null);
    }
    let v = best.to_string();
    let raw = fetch(c, &url(&v, "release.json"), 32768)?;
    let sig = fetch(c, &url(&v, "release.json.sig"), 64)?;
    let mut item = asset(&signed(&raw, &sig)?, &v)?;
    item["manifest"] = json!(STANDARD.encode(raw));
    item["signature"] = json!(STANDARD.encode(sig));
    Ok(item)
}
fn hash(path: &Path, size: u64) -> Result<String> {
    let meta = path.symlink_metadata()?;
    ensure!(meta.is_file() && meta.len() == size, "invalid cached file");
    let mut sha = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut sha)?;
    Ok(format!("{:x}", sha.finalize()))
}
fn download(s: &Store, c: &Client, item: &V, background: bool) -> Result<PathBuf> {
    let a = &item["asset"];
    let dest = state(s).join(a["file"].as_str().context("missing asset")?);
    let size = a["size"].as_u64().context("missing size")?;
    let digest = a["sha256"].as_str().context("missing digest")?;
    if hash(&dest, size).is_ok_and(|h| h == digest) {
        return Ok(dest);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(state(s))?;
    let mut resp = c
        .get(url(
            item["version"].as_str().unwrap(),
            a["file"].as_str().unwrap(),
        ))
        .send()?
        .error_for_status()?
        .take(size + 1);
    let mut buf = [0; 65536];
    let mut total = 0;
    while total <= size {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        tmp.write_all(&buf[..n])?;
        total += n as u64;
        if background {
            std::thread::sleep(Duration::from_millis(12));
        }
    }
    tmp.as_file().sync_all()?;
    ensure!(hash(tmp.path(), size)? == digest, "checksum mismatch");
    tmp.persist(&dest)?;
    Ok(dest)
}

fn remember(s: &Store, item: &V) -> Result<()> {
    let p = state(s).join("candidate.json");
    let old = data(&p)?;
    if old != *item {
        if let Some(file) = old["asset"]["file"].as_str()
            && file.starts_with("InkFlow-")
            && !file.contains(['/', '\\', ':'])
        {
            let _ = fs::remove_file(state(s).join(file));
        }
        put(&p, serde_json::to_vec(item)?)?;
    }
    Ok(())
}
fn info(s: &Store) -> Result<V> {
    let policy = settings(s)?;
    let candidate = data(&state(s).join("candidate.json"))?;
    let progress = data(&state(s).join("result.json"))?;
    let scheduled = helper(s, "status").output()?.status.success();
    Ok(
        json!({"policy":policy["policy"],"scheduled":scheduled,"installed":VERSION,
        "channel":if VERSION.contains("-beta.") {"beta"}else{"latest"},
        "candidate":candidate["version"],"sha256":candidate["asset"]["sha256"],
        "revision":policy["revision"],"result":progress}),
    )
}
fn save(s: &Store, status: &str, target: &V) -> Result<()> {
    let result = json!({"status":status,"version":target["version"],"time":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs()});
    put(&state(s).join("result.json"), result.to_string())
}
fn check(s: &Store, auto: bool) -> Result<V> {
    let before = settings(s)?;
    if auto && before["policy"] == "off" {
        return Ok(V::Null);
    }
    let _job = lease(s, "check.lock")?;
    let c = client()?;
    let item = discover(&c)?;
    let _lock = lease(s, "policy.lock")?;
    ensure!(settings(s)? == before, "policy changed");
    remember(s, &item)?;
    let last = data(&state(s).join("result.json"))?;
    if item.is_null() {
        save(s, "up_to_date", &item)?;
        return Ok(item);
    }
    if !auto {
        if last["version"] != item["version"] {
            save(s, "available", &item)?
        }
        return Ok(item);
    }
    if last["version"] == item["version"] && last["status"] == "installation_failed" {
        return Ok(item);
    }
    let notify = |status: &str| -> Result<()> {
        if last["version"] != item["version"] || last["status"] != status {
            let _ = helper(s, "notify")
                .arg(item["version"].as_str().unwrap())
                .output();
        }
        save(s, status, &item)
    };
    if before["policy"] == "notify" {
        notify("available")?;
        return Ok(item);
    }
    if !helper(s, "network").output()?.status.success() {
        save(s, "metered", &item)?;
        return Ok(item);
    }
    drop(_lock);
    let path = download(s, &c, &item, true)?;
    let _lock = lease(s, "policy.lock")?;
    if settings(s)? != before {
        let _ = fs::remove_file(path);
        bail!("policy changed")
    }
    if before["policy"] == "auto" && (!cfg!(windows) || item["asset"]["publisher"].is_string()) {
        match apply(s, &path, true)? {
            0 => return Ok(item),
            75 => save(s, "deferred", &item)?,
            _ => notify("installation_failed")?,
        }
    } else {
        notify("awaiting_confirmation")?
    }
    Ok(item)
}

fn apply(s: &Store, path: &Path, auto: bool) -> Result<i32> {
    let op = if auto { "auto" } else { "apply" };
    let result = helper(s, op).arg(path).output()?;
    Ok(result.status.code().unwrap_or(1))
}
pub fn tick(s: &Store) -> Result<()> {
    if let Err(e) = check(s, true) {
        if settings(s).is_ok_and(|p| p["policy"] != "off") {
            put(
                &state(s).join("last-error"),
                "Update check incomplete. Retry updates check.",
            )?;
        }
        return Err(e);
    }
    let _ = fs::remove_file(state(s).join("last-error"));
    Ok(())
}

impl Operations {
    pub(crate) fn updates_status(&self) -> Result<V> {
        let mut result = info(&self.0)?;
        result["check_failed"] = json!(state(&self.0).join("last-error").exists());
        Ok(result)
    }
    pub(crate) fn updates_check(&self) -> Result<V> {
        check(&self.0, false).context(Issue::new(
            "update_check_failed",
            "channel",
            "Check network and release signature. Retry updates check.",
        ))?;
        let _ = fs::remove_file(state(&self.0).join("last-error"));
        self.updates_status()
    }
    pub(crate) fn updates_policy(&self, arg: Policy) -> Result<V> {
        let s = &self.0;
        ensure!(
            matches!(arg.policy.as_str(), "off" | "notify" | "download" | "auto"),
            Issue::new(
                "invalid_policy",
                "policy",
                "Choose off, notify, download or auto."
            )
        );
        let _lock = lease(s, "policy.lock")?;
        let old = settings(s)?;
        let mut result = json!({"previous":old["policy"],"policy":arg.policy,"machine_authorization":cfg!(windows)&&arg.policy=="auto"});
        if self.1 {
            return Ok(result);
        }
        s.verify_expected()?;
        ensure!(
            helper(s, "policy")
                .arg(&arg.policy)
                .output()?
                .status
                .success(),
            Issue::new(
                "schedule_failed",
                "policy",
                "Check the desktop scheduler and required permissions. No consent was inferred."
            )
        );
        if arg.policy == "off" || arg.policy == "notify" {
            remember(s, &V::Null)?;
        }
        result["applied"] = json!(true);
        Ok(result)
    }
    pub(crate) fn updates_install(&self) -> Result<V> {
        let s = &self.0;
        let expected = revision(s, true)?;
        let item = &expected["candidate"];
        ensure!(
            !item.is_null(),
            Issue::new(
                "no_candidate",
                "candidate",
                "Run updates check before installation."
            )
        );
        let version = item["version"].as_str().context("invalid candidate")?;
        let manifest = signed(
            &STANDARD.decode(item["manifest"].as_str().context("manifest")?)?,
            &STANDARD.decode(item["signature"].as_str().context("signature")?)?,
        )?;
        let trusted = asset(&manifest, version)?;
        ensure!(
            valid(version)? > valid(VERSION)? && trusted["asset"] == item["asset"],
            "invalid candidate"
        );
        let mut result = json!({"installed":VERSION,"target":version,"asset":trusted["asset"],"can_update":null,"requires_confirmation":true});
        if self.1 {
            return Ok(result);
        }
        let c = client()?;
        ensure!(
            discover(&c)? == *item,
            Issue::new(
                "candidate_changed",
                "candidate",
                "Run updates check and preview again."
            )
        );
        let path = download(s, &c, item, false)?;
        let _lock = lease(s, "policy.lock")?;
        ensure!(revision(s, true)? == expected, "policy changed");
        s.verify_expected()?;
        let code = apply(s, &path, false)?;
        ensure!(
            code == 0,
            Issue::new(
                "installation_incomplete",
                "candidate",
                "Check dependencies, permissions and open applications. Run the full installer for details."
            )
        );
        result["status"] = json!("success");
        Ok(result)
    }
}

/// The privileged task trusts neither the user's cached metadata nor its paths.
#[cfg(windows)]
pub fn verify_machine(dir: &Path) -> Result<()> {
    let item = data(&dir.join("candidate.json"))?;
    let trusted = discover(&client()?)?;
    ensure!(
        !trusted.is_null() && trusted == item && trusted["asset"]["publisher"].is_string(),
        "candidate withdrawn or unsigned"
    );
    let a = &trusted["asset"];
    ensure!(
        hash(
            &dir.join("release.exe"),
            a["size"].as_u64().context("size")?
        )? == a["sha256"],
        "invalid installer"
    );
    Ok(())
}
