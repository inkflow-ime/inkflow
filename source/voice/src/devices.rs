// Store stable device IDs because hot-plugging changes device indices.
use super::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::process::{Child, Command, Stdio};

pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

#[cfg(not(windows))]
fn pulse_list(what: &str) -> Option<Vec<Value>> {
    let out = command("pactl")
        .args(["-f", "json", "list", what])
        .stdout(Stdio::piped())
        .output()
        .ok()?;
    serde_json::from_slice(&out.stdout).ok()
}

enum Source {
    Native(cpal::Device),
    #[cfg(not(windows))]
    Pulse(String),
}

fn devices() -> Vec<(String, String, Source)> {
    let hash = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()));
    #[cfg(not(windows))]
    if let Some(rows) = pulse_list("sources") {
        return rows
            .iter()
            .filter_map(|s| {
                let name = s["name"].as_str()?;
                if name.ends_with(".monitor") {
                    return None;
                }
                Some((
                    hash(name),
                    s["description"].as_str().unwrap_or(name).into(),
                    Source::Pulse(name.into()),
                ))
            })
            .collect();
    }
    cpal::default_host()
        .input_devices()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            Some((
                hash(&id),
                d.description().ok()?.name().to_string(),
                Source::Native(d),
            ))
        })
        .collect()
}

pub fn list() {
    let rows: Vec<_> = devices()
        .into_iter()
        .map(|(key, name, _)| (key, name))
        .collect();
    println!("{}", serde_json::json!(rows));
}

pub enum Capture {
    Native {
        _stream: Stream,
    },
    #[cfg(not(windows))]
    Pulse(Child, Arc<AtomicBool>),
}
impl Drop for Capture {
    fn drop(&mut self) {
        #[cfg(not(windows))]
        if let Self::Pulse(child, stopping) = self {
            stopping.store(true, Ordering::Release);
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn open(device_id: &str) -> Option<(Capture, Audio)> {
    let device = match device_id {
        "auto" => cpal::default_host().default_input_device()?,
        id => match devices().into_iter().find(|(key, _, _)| key == id)?.2 {
            Source::Native(d) => d,
            #[cfg(not(windows))]
            Source::Pulse(name) => return pulse_input(name),
        },
    };
    let (stream, audio) = microphone(device)?;
    Some((Capture::Native { _stream: stream }, audio))
}

// Route only this recording. Changing the system default would affect other apps.
#[cfg(not(windows))]
fn pulse_input(name: String) -> Option<(Capture, Audio)> {
    let mut child = command("parec")
        .args([
            "--raw",
            "--format=s16le",
            "--rate=16000",
            "--channels=1",
            "--latency-msec=25",
            "--client-name=InkFlow",
            "--device",
            &name,
        ])
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut input = child.stdout.take()?;
    let (tx, packets) = mpsc::sync_channel(1024);
    let failed = Arc::new(AtomicBool::new(false));
    let error = failed.clone();
    let (first, ready) = mpsc::sync_channel(1);
    let stopping = Arc::new(AtomicBool::new(false));
    let stopped = stopping.clone();
    std::thread::spawn(move || {
        let mut buf = [0; 640];
        while input.read_exact(&mut buf).is_ok() {
            let pcm = buf
                .as_chunks::<2>()
                .0
                .iter()
                .map(|v| i16::from_le_bytes(*v) as f32 / 32768.)
                .collect();
            if tx.try_send(pcm).is_err() {
                error.store(true, Ordering::Release);
                break;
            }
            let _ = first.try_send(());
        }
        // Losing the device during speech must never submit a partial recording.
        if !stopped.load(Ordering::Acquire) {
            error.store(true, Ordering::Release);
        }
    });
    let capture = Capture::Pulse(child, stopping);
    ready.recv_timeout(Duration::from_secs(3)).ok()?;
    Some((
        capture,
        Audio {
            rate: 16000,
            packets,
            failed,
        },
    ))
}

pub fn cue(start: bool) {
    std::thread::spawn(move || {
        #[cfg(windows)]
        unsafe {
            unsafe extern "system" {
                fn Beep(hz: u32, ms: u32) -> i32;
            }
            Beep(if start { 880 } else { 660 }, 70);
        }
        #[cfg(not(windows))]
        if let Ok(mut p) = command("paplay")
            .args([
                "--raw",
                "--format=s16le",
                "--rate=16000",
                "--channels=1",
                "--latency-msec=20",
            ])
            .stdin(Stdio::piped())
            .spawn()
        {
            let hz = if start { 880. } else { 660. };
            let mut buf = Vec::new();
            for i in 0..1120 {
                let t = i as f32 / 16000.;
                let a = (std::f32::consts::PI * i as f32 / 1120.).sin();
                buf.extend_from_slice(
                    &((3500. * a * a * (std::f32::consts::TAU * hz * t).sin()) as i16)
                        .to_le_bytes(),
                );
            }
            if let Some(mut w) = p.stdin.take() {
                let _ = w.write_all(&buf);
            }
            let _ = p.wait();
        }
    });
}

// A separate helper owns restoration, including when the recognizer is killed
// on Escape, focus loss or a model failure. Its only lifeline is this pipe.
pub struct Quiet(Child);
impl Quiet {
    pub fn start() -> Option<Self> {
        let child = command(std::env::current_exe().ok()?)
            .arg("--quiet")
            .stdin(Stdio::piped())
            .spawn()
            .ok()?;
        Some(Self(child))
    }
}
impl Drop for Quiet {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}
#[cfg(not(windows))]
pub fn quiet() {
    let mute = |id: &str, value: &str| {
        command("pactl")
            .args(["set-sink-input-mute", id, value])
            .status()
            .is_ok_and(|s| s.success())
    };
    let mut changed = vec![];
    for input in pulse_list("sink-inputs").unwrap_or_default() {
        if input["mute"] == false
            && let Some(i) = input["index"].as_u64()
        {
            let id = i.to_string();
            if mute(&id, "1") {
                changed.push(id);
            }
        }
    }
    let _ = io::stdin().read_exact(&mut [0]);
    for id in changed {
        mute(&id, "0");
    }
}
#[cfg(windows)]
pub fn quiet() {
    unsafe extern "C" {
        fn quiet_sessions();
    }
    unsafe {
        quiet_sessions();
    }
}
