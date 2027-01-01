use super::*;
use std::collections::HashMap;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedValue;

// The running controller includes Fcitx defaults omitted from its config file.
// Match the global key lists checked by Shortcuts::reserved in the plugin.
fn global_shortcuts() -> Result<Vec<String>> {
    type Map = HashMap<String, OwnedValue>;
    type ConfigType = (String, Vec<(String, String, String, OwnedValue, Map)>);
    let conn = bus()?;
    let proxy = Proxy::new(
        &conn,
        "org.fcitx.Fcitx5",
        "/controller",
        "org.fcitx.Fcitx.Controller1",
    )?;
    let (root, _): (OwnedValue, Vec<ConfigType>) =
        proxy.call("GetConfig", &("fcitx://config/global",))?;
    let mut config = Map::try_from(root)?;
    let mut hotkeys = Map::try_from(config.remove("Hotkey").context("Hotkey")?)?;
    let mut keys = Vec::new();
    for name in [
        "TriggerKeys",
        "AltTriggerKeys",
        "ActivateKeys",
        "DeactivateKeys",
        "EnumerateForwardKeys",
        "EnumerateBackwardKeys",
        "EnumerateGroupForwardKeys",
        "EnumerateGroupBackwardKeys",
        "TogglePreedit",
    ] {
        if let Some(value) = hotkeys.remove(name)
            && let Ok(list) = Map::try_from(value)
        {
            keys.extend(list.into_values().filter_map(|v| String::try_from(v).ok()));
        }
    }
    Ok(keys)
}

fn normalized_chord(chord: &str) -> String {
    // Fcitx serializes Shift before Super. InkFlow uses the opposite order.
    let lower = chord.to_ascii_lowercase();
    let mut parts: Vec<_> = lower.split('+').collect();
    parts.sort_unstable();
    parts.join("+")
}

fn check_bindings(changes: &V, reserved: &[String]) -> Result<()> {
    let reserved: Vec<_> = reserved.iter().map(|s| normalized_chord(s)).collect();
    for (action, value) in changes.as_object().context("快捷键不完整")? {
        if value.is_null() { continue; }
        let binding = value.as_str().context("快捷键不完整")?;
        if action == "pending" || binding.is_empty() {
            continue;
        }
        // The default language switch works when either Shift key is free.
        if binding
            .split(',')
            .all(|chord| reserved.contains(&normalized_chord(chord)))
        {
            bail!(locale::message(
                "Fcitx5 已占用 {}，请换一个按键或先修改 Fcitx5 全局快捷键",
                &[&binding],
            ));
        }
    }
    Ok(())
}

pub(super) fn check_shortcuts(changes: &V) -> Result<()> {
    // The settings center is also usable outside a running Fcitx session.
    if let Ok(reserved) = global_shortcuts() {
        check_bindings(changes, &reserved)?;
    }
    Ok(())
}

fn bus() -> Result<Connection> {
    let path = format!("/run/user/{}/bus", unsafe { libc::getuid() });
    if env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none()
        && env::var_os("XDG_RUNTIME_DIR").is_none()
        && Path::new(&path).exists()
    {
        return Ok(zbus::blocking::connection::Builder::address(
            format!("unix:path={path}").as_str(),
        )?
        .method_timeout(std::time::Duration::from_millis(950))
        .build()?);
    }
    Ok(zbus::blocking::connection::Builder::session()?
        .method_timeout(std::time::Duration::from_millis(950))
        .build()?)
}
fn pss(pid: &V) -> String {
    let Some(pid) = pid.as_u64() else {
        return "—".into();
    };
    let data = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).unwrap_or_default();
    data.lines()
        .find_map(|l| {
            l.strip_prefix("Pss:")?
                .split_whitespace()
                .next()?
                .parse::<f64>()
                .ok()
        })
        .map(|n| format!("{:.1} MiB", n / 1024.))
        .unwrap_or_else(|| "—".into())
}
pub fn application(frontend: Frontend) -> Result<(String, String)> {
    let conn = bus()?;
    let service = if frontend == Frontend::IBus { "org.inkflow.IBus" } else { "org.fcitx.Fcitx5" };
    let proxy = Proxy::new(&conn, service, "/org/fcitx/Fcitx5/InkFlow", "org.inkflow.Diagnostics")?;
    Ok(proxy.call("Application", &())?)
}

pub fn command(cmd: &str) -> Result<V> {
    let conn = bus()?;
    let proxy = Proxy::new(
        &conn,
        "org.fcitx.Fcitx5",
        "/org/fcitx/Fcitx5/InkFlow",
        "org.inkflow.Diagnostics",
    )?;
    match cmd {
        "ReloadDisplay" => {
            let _: () = proxy.call(cmd, &())?;
            Ok(V::Null)
        }
        "RestartPanel" => {
            let ok: bool = proxy.call(cmd, &())?;
            ensure!(ok, "候选窗还未连接");
            Ok(json!(true))
        }
        "Status" => {
            let raw: String = proxy.call(cmd, &()).context("请先切换到 InkFlow")?;
            let mut data: V = serde_json::from_str(&raw)?;
            data["panel_memory"] = json!(pss(&data["panel"]));
            data["fcitx_memory"] = json!(pss(&data["host"]));
            Ok(data)
        }
        _ => bail!("未知命令"),
    }
}
pub fn summary() -> Result<V> {
    let v = command("Status")?;
    Ok([
        "renderer",
        "backend",
        "ready",
        "bound",
        "recovering",
        "fallback",
        "failures",
        "errors",
        "panel_memory",
        "fcitx_memory",
        "keys",
        "frames",
    ]
    .into_iter()
    .map(|k| (k.to_string(), v[k].clone()))
    .collect())
}
