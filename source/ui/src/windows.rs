// The registry belongs to one Rune application. Only declared surfaces are addressable.
use crate::assets::windows::{WindowSpec, anchor, backdrop, scheme, title_valid};
use rune::{WindowHandle, WindowOptions};
use rune_psychoscript::{DirectArgs, HostCtx, Val};
use rune_window::window::{Fullscreen, ResizeDirection};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[cfg(target_os = "linux")]
#[path = "window_wayland.rs"]
mod wayland;

pub fn points((w, h): (u32, u32)) -> (f32, f32) {
    (w as f32, h as f32)
}

pub fn options(w: &WindowSpec) -> WindowOptions {
    let mut opts = WindowOptions::default()
        .transparent(w.transparent.unwrap_or_default())
        .borderless(w.borderless.unwrap_or_default())
        .click_through(w.click_through.unwrap_or_default())
        .always_on_top(w.always_on_top.unwrap_or_default())
        .resizable(w.resizable.unwrap_or(true))
        .visible(w.visible.unwrap_or(true))
        .linux(|l| l.skip_taskbar(w.skip_taskbar.unwrap_or_default()))
        .windows(|mut win| {
            if let Some(on) = w.no_activate {
                win = win.no_activate(on);
            }
            if let Some(on) = w.skip_taskbar {
                win = win.skip_taskbar(on);
            }
            if let Some(on) = w.tool_window {
                win = win.tool_window(on);
            }
            if let Some(on) = w.undecorated_shadow {
                win = win.undecorated_shadow(on);
            }
            win
        });
    opts.min_size = w.min_size.map(points);
    opts.max_size = w.max_size.map(points);
    opts.physical_size = w.physical_size;
    opts
}

fn edge(name: &str) -> Result<(rune::ResizeEdge, ResizeDirection), String> {
    use ResizeDirection as D;
    use rune::ResizeEdge as E;
    Ok(match name {
        "n" => (E::North, D::North),
        "s" => (E::South, D::South),
        "w" => (E::West, D::West),
        "e" => (E::East, D::East),
        "nw" => (E::NorthWest, D::NorthWest),
        "ne" => (E::NorthEast, D::NorthEast),
        "sw" => (E::SouthWest, D::SouthWest),
        "se" => (E::SouthEast, D::SouthEast),
        _ => return Err("invalid resize edge".into()),
    })
}

// Declarative regions let Rune handle the actual press, before Wayland's
// interactive serial expires. No script-side simulation of dragging.
pub fn region() -> rune_psychoscript::HostNode {
    rune_psychoscript::HostNode::new("imeWindowRegion", |a| {
        let el = crate::container(a, rune::el());
        Ok(match a.string("mode").unwrap_or("drag") {
            "drag" => el.window_drag_only(),
            "titlebar" => el.window_drag(),
            "threshold" => el.window_drag_thresholded(),
            "client" => el.no_window_drag(),
            side => el.window_resize(edge(side)?.0),
        })
    })
    .props(|key| key == "mode")
}

#[derive(Clone, Default)]
pub struct Windows(Rc<RefCell<Registry>>);
#[derive(Default)]
struct Registry {
    slots: HashMap<String, Slot>,
    // A hidden Wayland primary has no native handle until first show.
    launch: Option<(String, Box<dyn Fn()>)>,
}
struct Slot {
    handle: WindowHandle,
    policy: Policy,
}

#[derive(Clone, Default)]
pub struct Policy {
    #[cfg(target_os = "linux")]
    wayland: wayland::Policy,
    inactive: bool,
}
impl Policy {
    pub fn new(w: &WindowSpec) -> Self {
        Self {
            #[cfg(target_os = "linux")]
            wayland: wayland::Policy::new(w),
            inactive: w.no_activate == Some(true),
        }
    }
    pub fn ready(&self, handle: &WindowHandle) {
        #[cfg(target_os = "linux")]
        self.wayland.ready(handle);
        #[cfg(not(target_os = "linux"))]
        let _ = handle;
    }
}

impl Windows {
    // Rune applies native opacity on Windows. On Linux apply it once to the
    // whole Rune content layer, not to individual overlapping child nodes.
    #[cfg(target_os = "linux")]
    pub fn content_alpha(&self, name: &str) -> Option<f32> {
        let alpha = self.0.borrow().slots.get(name)?.handle.opacity();
        (alpha < 1.).then_some(alpha)
    }

    pub fn gpu_bytes(&self) -> Option<u64> {
        self.0
            .borrow()
            .slots
            .values()
            .filter_map(|s| s.handle.gpu_resource_usage())
            .map(|u| u.total().bytes)
            .reduce(u64::saturating_add)
    }
    pub fn launcher(&self, name: String, f: impl Fn() + 'static) {
        self.0.borrow_mut().launch = Some((name, Box::new(f)));
    }
    pub fn register(&self, name: String, handle: WindowHandle, policy: Policy) {
        self.0
            .borrow_mut()
            .slots
            .insert(name, Slot { handle, policy });
    }
    pub fn run(&self, ctx: &mut HostCtx<'_>, args: DirectArgs<'_>) -> Result<Value, String> {
        let name = ctx.as_str(args.get(0)).ok_or("expected surface name")?;
        let action = ctx.as_str(args.get(1)).ok_or("expected window operation")?;
        let registry = self.0.borrow();
        let Some(slot) = registry.slots.get(&name) else {
            if let Some((primary, show)) = &registry.launch
                && primary == &name
                && matches!(action.as_str(), "open" | "show")
            {
                show();
                return Ok(Value::Null);
            }
            return Err("unknown or uncreated native window".into());
        };
        let h = &slot.handle;
        let arg = args.get(2);
        let flag = || arg.as_bool().ok_or("expected boolean");
        let number = |v: Val| {
            v.as_f64()
                .filter(|v| v.is_finite())
                .ok_or("expected finite number")
        };
        let size = |i| -> Result<(f32, f32), String> {
            let (a, b) = (number(args.get(i))?, number(args.get(i + 1))?);
            if a <= 0. || b <= 0. || a > u32::MAX as f64 || b > u32::MAX as f64 {
                return Err("invalid window size".into());
            }
            Ok((a as f32, b as f32))
        };
        match action.as_str() {
            "displays" => {
                let values = rune::displays().into_iter().map(|d| {
                    json!({"position":d.position,"size":d.size,"scale":d.scale,"primary":d.primary})
                });
                return Ok(Value::Array(values.collect()));
            }
            "state" => return Ok(slot.snapshot()),
            "open" => h.open(),
            "show" => h.show(),
            "hide" => h.hide(),
            "close" => h.close(),
            "focus" if !slot.policy.inactive => h.focus(),
            "focus" => return Err("window declares noActivate".into()),
            "resize" => h.resize(size(2)?),
            "resizeInstant" => h.resize_instant(size(2)?),
            "sizeLimits" => {
                let min = if arg.is_nullish() {
                    None
                } else {
                    Some(size(2)?)
                };
                let max = if args.get(4).is_nullish() {
                    None
                } else {
                    Some(size(4)?)
                };
                if min.zip(max).is_some_and(|((x, y), (a, b))| x > a || y > b) {
                    return Err("invalid size limits".into());
                }
                h.set_size_limits(min, max);
            }
            "aspectRatio" => h.set_aspect_ratio(if arg.is_nullish() {
                None
            } else {
                Some(size(2)?)
            }),
            "position" => {
                let pos = (integer(arg)?, integer(args.get(3))?);
                #[cfg(target_os = "linux")]
                if slot.policy.wayland.position(h, pos)? {
                    return Ok(Value::Null);
                }
                h.set_logical_position((pos.0.into(), pos.1.into()));
            }
            "center" => {
                #[cfg(target_os = "linux")]
                if slot.policy.wayland.center(h)? {
                    return Ok(Value::Null);
                }
                h.center()
            }
            "alwaysOnTop" => {
                let on = flag()?;
                #[cfg(target_os = "linux")]
                if slot.policy.wayland.level(h, on)? {
                    return Ok(Value::Null);
                }
                h.set_always_on_top(on);
            }
            "clickThrough" => {
                h.set_click_through(flag()?)?;
                #[cfg(target_os = "linux")]
                slot.policy.wayland.clear_regions(h);
            }
            #[cfg(target_os = "linux")]
            "inputRegions" => slot.policy.wayland.regions(h, read_regions(ctx, arg)?)?,
            #[cfg(not(target_os = "linux"))]
            "inputRegions" => return Err("inputRegions requires Wayland".into()),
            "transparent" => h.set_transparent(flag()?),
            "opacity" => {
                let alpha = number(arg)?;
                if !(0.0..=1.0).contains(&alpha) {
                    return Err("opacity must be 0..1".into());
                }
                h.set_opacity(alpha as f32, None);
                #[cfg(target_os = "linux")]
                if let Some(w) = h.native_window() {
                    w.request_redraw();
                }
            }
            "backdrop" => h.set_window_backdrop(
                ctx.as_str(arg)
                    .as_deref()
                    .and_then(backdrop)
                    .ok_or("invalid backdrop")?,
            ),
            "colorScheme" => h.set_color_scheme(
                ctx.as_str(arg)
                    .as_deref()
                    .and_then(scheme)
                    .ok_or("invalid color scheme")?,
            ),
            "resizeAnchor" => h.set_resize_anchor(
                ctx.as_str(arg)
                    .as_deref()
                    .and_then(anchor)
                    .ok_or("invalid anchor")?,
            ),
            "title" => h.window()?.set_title(
                &ctx.as_str(arg)
                    .filter(|s| title_valid(s))
                    .ok_or("invalid title")?,
            ),
            "borderless" => h.window()?.set_decorations(!flag()?),
            "resizable" => h.window()?.set_resizable(flag()?),
            "minimized" => h.window()?.set_minimized(flag()?),
            "maximized" => h.window()?.set_maximized(flag()?),
            "fullscreen" => h
                .window()?
                .set_fullscreen(flag()?.then_some(Fullscreen::Borderless(None))),
            "drag" => h.window()?.drag_window().map_err(|e| e.to_string())?,
            "dragResize" => {
                let side = ctx.as_str(arg).ok_or("expected resize edge")?;
                h.window()?
                    .drag_resize_window(edge(&side)?.1)
                    .map_err(|e| e.to_string())?;
            }
            _ => return Err("unknown window operation".into()),
        }
        Ok(Value::Null)
    }
}

fn integer(v: Val) -> Result<i32, String> {
    v.as_f64()
        .filter(|n| *n as i32 as f64 == *n)
        .map(|n| n as i32)
        .ok_or_else(|| "expected signed 32-bit integer".into())
}

#[cfg(target_os = "linux")]
fn read_regions(ctx: &HostCtx<'_>, arg: Val) -> Result<Option<Vec<[i32; 4]>>, String> {
    if arg.is_null() {
        return Ok(None);
    }
    let mut rects = Vec::new();
    for i in 0..ctx.array_len(arg).ok_or("expected rectangles")? {
        let rect = ctx.array_get(arg, i).ok_or("missing rectangle")?;
        if ctx.array_len(rect) != Some(4) {
            return Err("expected [x,y,width,height]".into());
        }
        let mut r = [0; 4];
        for (j, c) in r.iter_mut().enumerate() {
            *c = integer(ctx.array_get(rect, j).ok_or("invalid rectangle")?)?;
        }
        if !crate::assets::windows::valid_region(&r) {
            return Err("invalid rectangle".into());
        }
        rects.push(r);
    }
    Ok(Some(rects))
}

impl Slot {
    fn snapshot(&self) -> Value {
        let h = &self.handle;
        let native = h.native_window();
        let w = native.as_deref();
        let size = w.map(|w| {
            let s = w.inner_size().to_logical::<f64>(w.scale_factor());
            [s.width, s.height]
        });
        let position = w.and_then(|w| {
            let p = w.outer_position().ok()?.to_logical::<f64>(w.scale_factor());
            Some([p.x, p.y])
        });
        let mut state = json!({
            "ready":h.is_ready(),"closed":h.is_closed(),"scale":h.scale(),
            "opacity":h.opacity(),"minimized":h.is_minimized(),"focused":w.map(|w|w.has_focus()),
            "visible":w.and_then(|w|w.is_visible()),"maximized":w.map(|w|w.is_maximized()),
            "fullscreen":w.map(|w|w.fullscreen().is_some()),
            "resizable":w.map(|w|w.is_resizable()),"borderless":w.map(|w|!w.is_decorated()),
            "size":size,"position":position,"backend":std::env::consts::OS,"desktop":null
        });
        #[cfg(target_os = "linux")]
        self.policy.wayland.describe(&mut state);
        state
    }
}
