// Only input pipes own an engine context. Plugin connections carry no editor handles.
use inkflow_core::{config::Runtime, session::Session};
use std::{path::PathBuf, rc::Rc};

#[cfg(windows)]
#[path = "../ipc/sample.rs"]
mod sample;
#[cfg(windows)]
#[path = "../ipc/listener.rs"]
mod listener;
#[cfg(windows)]
mod server;

#[cfg(windows)]
fn supervise_panel(path: PathBuf) {
    use std::os::windows::process::CommandExt;
    use std::{
        process::{Command, Stdio},
        thread,
        time::Duration,
    };
    // Closing the parent end of stdin also stops the worker on abrupt host exit.
    thread::spawn(move || {
        let mut failures = 0;
        let mut cpu = false;
        loop {
            let mut command = Command::new(&path);
            if cpu { command.env("INKFLOW_RENDERER", "cpu"); }
            let reason = match command.arg("--serve").creation_flags(0x08000000)
                .stdin(Stdio::piped()).stdout(Stdio::null()).spawn() {
                Err(_) => 1,
                Ok(mut child) => {
                    sample::send(wire::SAMPLE_PANEL_PID, child.id());
                    let started = std::time::Instant::now();
                    let _lifetime = child.stdin.take();
                    let status = match child.wait() {
                        Ok(status) => status,
                        Err(_) => {
                            let _ = child.kill();
                            if child.wait().is_err() { sample::send(wire::SAMPLE_RECOVERY, 5); return; }
                            sample::send(wire::SAMPLE_PANEL_PID, 0);
                            sample::send(wire::SAMPLE_RECOVERY, 5);
                            return;
                        }
                    };
                    sample::send(wire::SAMPLE_PANEL_PID, 0);
                    if status.success() { sample::send(wire::SAMPLE_RECOVERY, 0); return; }
                    let stable = started.elapsed() >= Duration::from_secs(60);
                    if stable { failures = 0; cpu = false; }
                    if status.code() == Some(72) {
                        cpu = true;
                        2
                    } else if stable { 3 } else { 4 }
                }
            };
            failures += 1;
            sample::send(wire::SAMPLE_RECOVERY, reason | (failures << 8));
            if failures >= 5 { return; }
            thread::sleep(Duration::from_secs(1 << (failures - 1)));
        }
    });
}
#[cfg(windows)]
#[path = "../ipc/wire.rs"]
mod wire;

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(windows)]
    if args.is_empty() {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let work = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("missing LOCALAPPDATA")?)
            .join("InkFlow")
            .join("work");
        let user = work.with_file_name("user");
        let rt = Rc::new(Runtime::new(exe.with_file_name("resources"), work, Some(user))
            .map_err(|e| format!("dictionary initialization failed ({e})"))?);
        supervise_panel(exe.with_file_name("InkFlow-Panel.exe"));
        return server::run(rt).map_err(|e| e.to_string());
    }
    Err("usage: InkFlow-Host".into())
}
