//! Per-user Windows adapter for the shared configuration store.
use super::*;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// Return a virtual key for the chord recorder. Function keys use the same
// range as the common validator. The frontend reads the published VK codes.
pub fn vk(key: &str) -> u32 {
    if let Some(n) = key
        .strip_prefix('F')
        .filter(|digits| !digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return 0x6f + n;
    }
    match key {
        "Shift_L" => 0xa0,
        "Shift_R" => 0xa1,
        "Control_L" => 0xa2,
        "Control_R" => 0xa3,
        "Alt_L" => 0xa4,
        "Alt_R" => 0xa5,
        "space" => 32,
        "period" => 0xbe,
        "comma" => 0xbc,
        "minus" => 0xbd,
        "equal" => 0xbb,
        "bracketleft" => 0xdb,
        "bracketright" => 0xdd,
        "semicolon" => 0xba,
        "slash" => 0xbf,
        "apostrophe" => 0xde,
        "backslash" => 0xdc,
        "grave" => 0xc0,
        "Page_Up" => 33,
        "Page_Down" => 34,
        "BackSpace" => 8,
        "Tab" => 9,
        "Return" => 13,
        "End" => 35,
        "Home" => 36,
        "Left" => 37,
        "Up" => 38,
        "Right" => 39,
        "Down" => 40,
        "Insert" => 45,
        "Delete" => 46,
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
            k.as_bytes()[0].to_ascii_uppercase() as u32
        }
        _ => 0,
    }
}
pub fn keymap(keys: &V) -> Result<String> {

    let mut out = format!("pending={}\n", keys["pending"].as_str().unwrap());
    for (action, raw) in keys.as_object().unwrap() {
        if action == "pending" {
            continue;
        }
        for chord in raw.as_str().unwrap().split(',').filter(|c| !c.is_empty()) {
            let mut parts = chord.split('+');
            let code = vk(parts.next_back().unwrap());
            let mods = parts.fold(0, |m, k| {
                m | match k {
                    "Control" => 1,
                    "Alt" => 2,
                    "Super" => 4,
                    "Shift" => 8,
                    _ => 0,
                }
            });
            out.push_str(&format!("{}={action}\n", code | (mods << 8)));
        }
    }
    Ok(out)
}

impl Store {
    pub fn locate() -> Result<Self> {
        let root = env::current_exe()?
            .parent()
            .context("程序目录无效")?
            .to_owned();
        let base = preferences::data_dir().context("用户目录无效")?;
        Ok(Self {
            root,delivery:V::Null,clear_epoch:None,expected:None,notified:Default::default(),
            home: base.join(preferences::STUDIO),
            base,
        })
    }
    pub fn installed(&self) -> bool {
        crate::updates::installed(&self.root) && self.root.join("InkFlow-Panel.exe").is_file()
            && self.root.join("InkFlow-Host.exe").is_file()
    }
    pub fn active_root(&self) -> &Path {
        &self.root
    }
    pub fn lock(&self) -> Result<File> {
        fs::create_dir_all(&self.home)?;
        let f = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.home.join("preferences.lock"))?;
        f.lock()?;
        self.recover_publication()?;
        Ok(f)
    }
    // The shared checker compiles TSX and exercises hit maps against sample input.
    // Give it an isolated draft directory and never pass live composition data.
    pub(crate) fn validate_draft(&self, root: &Path, action: &str) -> Result<Vec<u8>> {
        // A frame exceeds pipe capacity. Keep the timeout independent of the reader.
        let frame = root.join("frame");
        let stdout = File::create(&frame)?;
        let mut child = Command::new(self.root.join("InkFlow-Panel.exe"))
            .creation_flags(0x08000000)
            .env("LOCALAPPDATA", root)
            .args([action, "draft"])
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(Stdio::piped())
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait()?.is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                bail!(operations::Issue::new(
                    "panel_timeout",
                    "ui",
                    "Reduce rendering work and retry within 10 seconds."
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let output = child.wait_with_output()?;
        ensure!(
            output.status.success(),
            operations::Issue::new(
                "panel_rejected",
                "ui",
                "Check the UI entry, imports, render function and assets with project check and project preview."
            )
        );
        Ok(fs::read(frame)?)
    }
}
