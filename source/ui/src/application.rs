//! Native utility windows use Rune's event loop and one shared script state.
//! They never own the focused editor or a candidate command token.
use crate::assets::windows::{anchor, backdrop, scheme};
use crate::{
    interaction::Port,
    join::obj,
    theme::Bundle,
    windows::{self, Policy, points},
};
use rune::{AppSpec, Cx, El, Key, KeyEvent, SharedWindowSpec, Tx};
use rune_psychoscript::{Data, Script};
use serde_json::Value;
use std::{
    path::Path,
    sync::{Arc, OnceLock},
};

struct State {
    script: Script,
    port: Port,
    primary: String,
    startup: Arc<OnceLock<rune::Waker>>,
    last: Option<String>,
    messages: Option<std::sync::mpsc::Receiver<String>>,
    sender: Option<std::sync::mpsc::SyncSender<String>>,
}
fn view(state: &State, cx: &mut Cx<State>) -> El {
    let name = cx.window_key().unwrap_or(&state.primary);
    let view = state.script.surface(cx, name);
    #[cfg(target_os = "linux")]
    if let Some(alpha) = state.port.windows().content_alpha(name) {
        return view.layer_opacity(alpha);
    }
    view
}
fn key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let name = tx.window_key().unwrap_or(&state.primary);
    let key = match &event.key {
        Key::Text(v) => v.clone(),
        other => format!("{other:?}"),
    };
    let mods = event.mods;
    let fired = state.script.fire(
        "key",
        [obj([
            ("window", Data::String(name.to_owned())),
            ("key", Data::String(key)),
            ("shift", Data::Bool(mods.shift)),
            ("ctrl", Data::Bool(mods.ctrl)),
            ("alt", Data::Bool(mods.alt)),
            ("logo", Data::Bool(mods.logo)),
        ])],
    );
    if fired {
        tx.request_poll();
    }
    fired
}
fn window_event(state: &mut State, tx: &mut Tx, kind: &str, value: bool) {
    let name = tx.window_key().unwrap_or(&state.primary);
    if state.script.fire(
        "windowEvent",
        [obj([
            ("window", Data::String(name.into())),
            ("type", Data::String(kind.into())),
            ("value", Data::Bool(value)),
        ])],
    ) {
        tx.request_poll();
    }
}
fn focus(state: &mut State, value: bool, tx: &mut Tx) {
    window_event(state, tx, "focus", value)
}
fn visibility(state: &mut State, value: bool, tx: &mut Tx) {
    window_event(state, tx, "visibility", value)
}

fn rest(state: &mut State, _: &mut Tx) -> bool {
    state.script.trim_idle();
    sample(state, true);
    false
}
fn sample(state: &State, idle: bool) {
    if let Some(id) = state.port.plugin_id() {
        let mut snapshot = if idle {
            crate::memory::script(&state.script)
        } else {
            // Avoid walking the VM's allocation tables on an animation frame.
            serde_json::json!({"scriptLiveBytes":state.script.memory()})
        };
        snapshot["rendererBytes"] = state.port.windows().gpu_bytes().into();
        crate::memory::publish(&format!("window-{id}"), snapshot);
    }
}
fn reply(ok: bool,generation:u64) {
    use std::io::Write;
    let event = if ok { "window.loaded" } else { "window.failed" };
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", serde_json::json!({"type":event,"generation":generation})).and_then(|_| out.flush());
}
fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(messages) = &state.messages {
        for (index, msg) in messages.try_iter().take(16).enumerate() {
            // Several sends can collapse into one wake. Schedule the next
            // batch even if every item in this batch was a reload or invalid.
            if index == 15 {
                tx.request_poll();
            }
            let Ok(packet) = serde_json::from_str::<Value>(&msg) else {
                continue;
            };
            if let Some(key) = packet["reload"].as_str() {
                let Some(generation)=packet["generation"].as_u64() else {continue};
                let ok = Bundle::plugin(key, true).is_ok_and(|b| {
                    if state.script.reload(b.files).is_err() {
                        return false;
                    }
                    state.port.project_window(key, b.jobs, generation);
                    true
                });
                reply(ok,generation);
                if !ok {
                    continue;
                }
                changed = true;
            } else if let Some(value) = packet.get("frame") {
                state.last = Some(value.to_string());
            } else {
                continue;
            }
            if let Some(snapshot) = &state.last {
                changed |= state
                    .script
                    .fire("message", [Data::String(snapshot.clone())]);
            }
        }
    }
    state.port.settle(Some(0), &Value::Null);
    changed |= state.port.refresh_frames().unwrap_or(false);
    changed |= state.script.poll(now, tx);
    changed
}

// App and SharedWindowSpec have separate, consuming Rune builders.
macro_rules! configure {
    ($builder:ident,$w:ident) => {
        if $w.no_activate == Some(true) || $w.open_inactive == Some(true) {
            $builder = $builder.open_inactive();
        }
        if $w.keep_running == Some(true) {
            $builder = $builder.keep_running();
        }
        if $w.centered == Some(true) {
            $builder = $builder.centered();
        }
        if let Some(v) = $w.backdrop.as_deref().and_then(backdrop) {
            $builder = $builder.window_backdrop(v);
        }
        if let Some(v) = $w.color_scheme.as_deref().and_then(scheme) {
            $builder = $builder.color_scheme(v);
        }
        if let Some(v) = $w.resize_anchor.as_deref().and_then(anchor) {
            $builder = $builder.resize_anchor(v);
        }
        if let Some((x, y)) = $w.position {
            $builder = $builder.logical_position((x.into(), y.into()));
        }
        if let Some(ratio) = $w.aspect_ratio {
            $builder = $builder.aspect_ratio(points(ratio));
        }
    };
}

pub fn launch(root: &Path, work: &Path, id: &str) -> Result<(), String> {
    let bundle = Bundle::load(root, id)?;
    if bundle.manifest["api"] != crate::join::THEME_API {
        return Err("E_API".into());
    }
    let windows = crate::assets::windows::parse(&bundle.manifest["windows"])?;
    let (first, others) = windows.split_first().ok_or("E_WINDOWS")?;
    let primary = first.surface.clone();
    let default_title = bundle.manifest["name"].as_str().ok_or("E_NAME")?.to_owned();
    let title = |w: &crate::assets::windows::WindowSpec| {
        w.title.clone().unwrap_or_else(|| default_title.clone())
    };
    let port = Port::default();
    port.connect(work);
    // A module may start a service before Rune installs its event-loop waker.
    // Keep those calls connected, then poll once for already completed ones.
    let startup = Arc::new(OnceLock::<rune::Waker>::new());
    let ready = startup.clone();
    port.set_waker(Arc::new(move || {
        if let Some(wake) = ready.get() {
            wake();
        }
    }));
    let (sender, messages) = if id.starts_with("plugin-") {
        port.project_window(id, bundle.jobs.clone(),0);
        let (tx, rx) = std::sync::mpsc::sync_channel(32);
        (Some(tx), Some(rx))
    } else {
        port.settle(Some(0), &serde_json::Value::Null);
        (None, None)
    };
    let spec = AppSpec {
        setup: Some(|s: &mut State, waker| {
            let _ = s.startup.set(waker.clone());
            s.port.set_waker(waker.clone());
            s.script.set_waker(waker.clone());
            waker();
            if let Some(tx) = s.sender.take() {
                std::thread::spawn(move || {
                    use std::io::BufRead;
                    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                        if tx.send(line).is_err() {
                            return;
                        }
                        waker();
                    }
                    std::process::exit(0);
                });
                reply(true,0);
            }
        }),
        poll: Some(poll),
        on_key: Some(key),
        ..AppSpec::without_init(title(first), points((first.width, first.height)), view)
    };
    // Each native application runs in its own process, including its shared windows.
    let fonts = crate::typography::Typography::load(
        &bundle.manifest,
        bundle.images(),
        rune_text::full_faces::add_sfnt_blob,
    )?;
    let shader = bundle.shader_node(&bundle.pixels()?, false)?;
    // The shader node owns decoded images. Drop the compressed asset bundle
    // before entering the long-lived event loop.
    let files = bundle.into_files();
    let shared = port.clone();
    let mut app = spec.with_init(move || State {
        script: Script::with_options(
            "inkflow-app",
            files,
            crate::options(shared.clone(),fonts).node(shader),
        ),
        port: shared,
        primary,
        startup,
        last: None,
        messages,
        sender,
    });
    let registry = port.windows();
    let control = app.handle();
    registry.launcher(first.surface.clone(), move || control.show());
    let policy = Policy::new(first);
    let primary_policy = policy.clone();
    let primary_registry = registry.clone();
    let name = first.surface.clone();
    let mut opacity = first.opacity;
    app = app
        .on_rest(rest)
        .on_active_trim(|state, _| {
            state.script.with_session(|vm| vm.gc_step());
            sample(state, false);
            false
        })
        .window_key(first.surface.clone())
        .window_options(windows::options(first))
        .on_focus(focus)
        .on_visibility(visibility)
        .on_window(move |h| {
            primary_registry.register(name.clone(), h.clone(), primary_policy.clone());
            if let Some(alpha) = opacity.take() {
                h.set_opacity(alpha, None);
            }
        })
        .on_ready(move |h| policy.ready(h));
    configure!(app, first);
    for item in others {
        let policy = Policy::new(item);
        let ready = policy.clone();
        let mut spec = SharedWindowSpec::new(
            item.surface.clone(),
            title(item),
            points((item.width, item.height)),
            view,
        )
        .options(windows::options(item))
        .on_key(key)
        .on_focus(focus)
        .on_visibility(visibility)
        .on_ready(move |h| ready.ready(h));
        configure!(spec, item);
        if let Some(alpha) = item.opacity {
            spec = spec.on_created(move |h| h.set_opacity(alpha, None));
        }
        registry.register(item.surface.clone(), app.shared_window(spec), policy);
    }
    app.run();
    Ok(())
}
