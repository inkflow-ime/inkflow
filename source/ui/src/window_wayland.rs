// xdg_toplevel has no global positioning or stacking request. Let the Shell
// resolve only the caller's own surface. Never wait for D-Bus in a Rune callback.
use crate::assets::windows::WindowSpec;
use rune::WindowHandle;
use rune_window::platform::wayland::WindowExtWayland;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Default)]
pub struct Policy(Arc<Mutex<Desktop>>);
#[derive(Default)]
struct Desktop {
    wayland: bool,
    target: Option<String>,
    position: Option<(i32, i32)>,
    regions: Option<Vec<[i32; 4]>>,
    regions_applied: Option<bool>,
    center: bool,
    above: Option<bool>,
    skip_taskbar: Option<bool>,
    pending: Option<(String, Value)>,
    running: bool,
    result: Value,
}

impl Policy {
    pub fn new(w: &WindowSpec) -> Self {
        Self(Arc::new(Mutex::new(Desktop {
            center: w.centered.unwrap_or_default(),
            regions: w.input_regions.clone(),
            position: w.position,
            above: w.always_on_top,
            skip_taskbar: w.skip_taskbar,
            ..Default::default()
        })))
    }

    pub fn ready(&self, h: &WindowHandle) {
        let Some(window) = h.native_window() else {
            return;
        };
        let mut d = self.0.lock().unwrap();
        d.wayland = window.is_wayland();
        d.target = None;
        d.pending = None;
        d.result = Value::Null;
        if !d.wayland {
            return;
        }
        d.regions_applied = d
            .regions
            .as_deref()
            .map(|rects| input_region(&window, Some(rects)).is_ok());
        if d.position.is_some() || d.center || d.above.is_some() || d.skip_taskbar.is_some() {
            let _ = self.submit(h, &mut d, true, true);
        }
    }

    pub fn describe(&self, state: &mut Value) {
        let d = self.0.lock().unwrap();
        state["backend"] = json!(if d.wayland { "wayland" } else { "x11" });
        state["desktop"] = d.result.clone();
        state["regionsApplied"] = json!(d.regions_applied);
    }
    pub fn clear_regions(&self, h: &WindowHandle) {
        if let Some(w) = h.native_window()
            && let Some(surface) = w.wayland_surface()
        {
            surface.commit();
            if let Some(c) = w.wayland_connection() {
                let _ = c.flush();
            }
        }
        let mut d = self.0.lock().unwrap();
        d.regions = None;
        d.regions_applied = None;
    }
    pub fn regions(&self, h: &WindowHandle, rects: Option<Vec<[i32; 4]>>) -> Result<(), String> {
        let native = h.window()?;
        if !native.is_wayland() {
            return Err("inputRegions requires Wayland".into());
        }
        h.set_click_through(false)?;
        input_region(&native, rects.as_deref())?;
        let mut d = self.0.lock().unwrap();
        d.regions = rects;
        d.regions_applied = Some(true);
        Ok(())
    }
    pub fn position(&self, h: &WindowHandle, pos: (i32, i32)) -> Result<bool, String> {
        let mut d = self.0.lock().unwrap();
        d.position = Some(pos);
        d.center = false;
        self.submit(h, &mut d, true, false)
    }
    pub fn center(&self, h: &WindowHandle) -> Result<bool, String> {
        let mut d = self.0.lock().unwrap();
        d.position = None;
        d.center = true;
        self.submit(h, &mut d, true, false)
    }
    pub fn level(&self, h: &WindowHandle, on: bool) -> Result<bool, String> {
        let mut d = self.0.lock().unwrap();
        d.above = Some(on);
        self.submit(h, &mut d, false, true)
    }

    fn submit(
        &self,
        h: &WindowHandle,
        d: &mut Desktop,
        move_window: bool,
        level: bool,
    ) -> Result<bool, String> {
        if !d.wayland {
            return Ok(false);
        }
        // Ordinary windows keep Rune's app id. Only mark windows requesting
        // Shell operations. A new surface gets a new identity, even with the
        // same title and PID. The Shell independently verifies the sender PID.
        if d.target.is_none() {
            static SERIAL: AtomicU64 = AtomicU64::new(1);
            let window = h.window()?;
            let top = window
                .wayland_toplevel()
                .ok_or("missing Wayland toplevel")?;
            let id = format!(
                "org.inkflow.Panel.w{}",
                SERIAL.fetch_add(1, Ordering::Relaxed)
            );
            top.set_app_id(id.clone());
            if let Some(c) = window.wayland_connection() {
                let _ = c.flush();
            }
            d.target = Some(id);
        }
        let target = d.target.clone().unwrap();
        // Changing the layer alone must not undo a later user drag.
        let mut request = d.pending.take().map(|(_, v)| v).unwrap_or_else(
            || json!({"position":null,"center":false,"above":null,"skipTaskbar":null}),
        );
        if move_window {
            request["position"] = json!(d.position);
            request["center"] = json!(d.center);
        }
        if level {
            request["above"] = json!(d.above);
        }
        if move_window && level {
            request["skipTaskbar"] = json!(d.skip_taskbar);
        }
        d.pending = Some((target, request));
        d.result = json!({"status":"pending"});
        if !d.running {
            let policy = self.clone();
            std::thread::Builder::new()
                .name("inkflow-placement".into())
                .spawn(move || policy.drain())
                .map_err(|e| {
                    d.result = json!({"status":"unavailable"});
                    e.to_string()
                })?;
            d.running = true;
        }
        Ok(true)
    }

    // One outstanding request and one replaceable desired state per window.
    fn drain(&self) {
        const TIMEOUT: Duration = Duration::from_secs(2);
        let bus = rune_dbus::Connection::session_timeout(TIMEOUT);
        loop {
            let (target, request) = {
                let mut d = self.0.lock().unwrap();
                let Some(next) = d.pending.take() else {
                    d.running = false;
                    return;
                };
                next
            };
            let reply: Option<String> = bus.as_ref().ok().and_then(|b| {
                b.call(
                    Some("org.gnome.Shell"),
                    "/org/gnome/Shell/Extensions/InkFlow",
                    Some("org.gnome.Shell.Extensions.InkFlow"),
                    "ConfigureWindow",
                    &(target.as_str(), request.to_string()),
                    TIMEOUT,
                )
                .ok()
            });
            let mut d = self.0.lock().unwrap();
            if d.target.as_ref() == Some(&target) && d.pending.is_none() {
                d.result = reply
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_else(|| json!({"status":"unavailable"}));
            }
        }
    }
}

// Use Rune's actual wl_surface and connection, never a second Wayland client.
// wl_compositor has no events. Bind once on this Rune event-loop thread.
use rune_wayland::{
    Connection, Dispatch, EventQueue, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_compositor::WlCompositor,
        wl_region::WlRegion,
        wl_registry::{self, WlRegistry},
    },
};

struct Regions;
rune_wayland::delegate_noop!(Regions: WlCompositor);
rune_wayland::delegate_noop!(Regions: WlRegion);
impl Dispatch<WlRegistry, GlobalListContents> for Regions {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

fn input_region(
    window: &rune_window::window::Window,
    rects: Option<&[[i32; 4]]>,
) -> Result<(), String> {
    let surface = window.wayland_surface().ok_or("missing Wayland surface")?;
    let conn = window
        .wayland_connection()
        .ok_or("missing Wayland connection")?;
    if let Some(rects) = rects {
        thread_local! {
            static BINDING:std::cell::OnceCell<(WlCompositor,EventQueue<Regions>)>=const{std::cell::OnceCell::new()};
        }
        BINDING.with(|binding| -> Result<(), String> {
            if binding.get().is_none() {
                let (globals, queue) =
                    registry_queue_init::<Regions>(&conn).map_err(|e| e.to_string())?;
                let compositor = globals
                    .bind::<WlCompositor, _, _>(&queue.handle(), 1..=1, ())
                    .map_err(|e| e.to_string())?;
                globals.destroy();
                let _ = binding.set((compositor, queue));
            }
            let (c, q) = binding.get().unwrap();
            let region = c.create_region(&q.handle(), ());
            for &[x, y, w, h] in rects {
                region.add(x, y, w, h);
            }
            surface.set_input_region(Some(&region));
            region.destroy();
            Ok(())
        })?;
    } else {
        surface.set_input_region(None);
    }
    surface.commit();
    conn.flush().map_err(|e| e.to_string())
}
