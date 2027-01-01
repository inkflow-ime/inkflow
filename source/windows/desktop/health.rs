//! Only check the current Windows session's endpoints. Never request input data.
#[allow(dead_code)]
#[path = "../../bindings/generated/pipe.rs"]
mod pipe;
use super::*;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
    fn WaitNamedPipeW(name: *const u16, timeout: u32) -> i32;
}
#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    fn GetPropW(window: isize, key: *const u16) -> usize;
    fn GetForegroundWindow() -> isize;
    fn GetWindowThreadProcessId(window: isize, pid: *mut u32) -> u32;
}

fn samples() -> V {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let tray = unsafe { FindWindowW(wide(pipe::TRAY_CLASS).as_ptr(), std::ptr::null()) };
    if tray == 0 { return V::Null; }
    let get = |key: &str| unsafe {
        GetPropW(tray, wide(&format!("InkFlow.{key}")).as_ptr()) as u32
    };
    let focused = unsafe { GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut()) };
    let tip = get("Tip");
    let target = if focused != 0 && focused == get("Focus") && tip != 0 {
        json!({
            "bits": (tip & 3)*32,
            "anchor": (["hidden","waiting","text","composition","imm","system","unknown","unknown"][((tip>>2)&7) as usize]),
            "owner": if tip >> 31 != 0 { "hidden" } else { ["rune","native","application","uiOnly"][((tip>>5)&3) as usize] },
            "lastError": (["none","request","write","finish","stale","transport","unknown","unknown"][((tip>>7)&7) as usize]),
            "windowRule":(tip>>10)&0x1fffff
        })
    } else { V::Null };
    let recovery = get("Recovery");
    let pid = get("Panel");
    let backend = get("Backend");
    let frame = get("Frame");
    let current = pid != 0 && pid == get("Panel") && frame != 0;
    json!({
        "target":target, "panelPid":pid,
        "backend":if current {match backend {1|3=>"cpu",2=>"gpu",_=>"unknown"}} else {"unknown"},
        "gpuInitFailed":current && backend == 3,
        "frameTickMs":if current {Some(frame)} else {None},
        "recovery":(["none","spawn","gpu","stableExit","earlyExit","wait","unknown","unknown"][(recovery&7) as usize]),
        "failures": recovery>>8, "stopped":recovery>>8 >= 5 || recovery == 5,
        "queueRejected":get("Queue"), "timeouts":get("Timeout"),
        "feedback":{"dropped":get("Dropped"),"merged":get("Merged"),"disconnected":get("Disconnected")}
    })
}

pub fn command(cmd: &str) -> Result<V> {
    if cmd == "ReloadDisplay" {
        return Ok(V::Null);
    }
    ensure!(cmd == "Status", "未知命令");
    let mut session = 0;
    ensure!(
        unsafe { ProcessIdToSessionId(std::process::id(), &mut session) } != 0,
        "无法读取会话"
    );
    let online = |kind: &str| {
        let name: Vec<u16> = format!(r"\\.\pipe\InkFlow-{kind}-{session}")
            .encode_utf16()
            .chain([0])
            .collect();
        if unsafe { WaitNamedPipeW(name.as_ptr(), 50) } != 0 {
            "available"
        } else {
            match std::io::Error::last_os_error().raw_os_error() {
                Some(121 | 231) => "busy",
                Some(2) => "offline",
                Some(5) => "denied",
                _ => "unknown",
            }
        }
    };
    let store = Store::open()?;
    let p = store.prefs()?;
    let host = online(pipe::PIPE_VERSION);
    let panel = online(pipe::PANEL_VERSION);
    let subscriptions = plugin_source::directory(&store.home, store.plugin_index()?).map(|book| {
        if book["items"].as_object().is_some_and(|items| items.values().any(|p|p.get("$error").is_some())) { "degraded" }
        else if plugin_source::has_subscribers(&book) { "subscribed" }
        else if book["items"].as_object().is_some_and(|items| items.values().any(plugin_source::observes)) {
            "disabled"
        } else { "none" }
    });
    Ok(json!({"feedbackSubscriptions":subscriptions,"host":host=="available","ready":panel=="available","renderer":p["settings"]["renderer"],
              "inputPipe":host,"panelPipe":panel,"runtime":samples()}))
}
pub fn summary() -> Result<V> {
    command("Status")
}

pub fn application(_: Frontend) -> Result<(String, String)> {
    unsafe extern "C" {
        fn inkflow_application(tray: isize, output: *mut u8) -> u32;
    }
    let class: Vec<_> = pipe::TRAY_CLASS.encode_utf16().chain([0]).collect();
    let tray = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    ensure!(tray != 0, "tray unavailable");
    let mut bytes = [0u8; 128];
    let len = unsafe { inkflow_application(tray, bytes.as_mut_ptr()) } as usize;
    let app = std::str::from_utf8(&bytes[..len])?;
    Ok((app.into(), if app.is_empty() { "inactive" } else { "process" }.into()))
}
