// Only a live pointer callback can send a command. Rendering, preview and
// script timers have no authority to edit a new composition.
use crate::join::COMMAND_BYTES;
use rune_psychoscript::{Completer, Data, Host, JsResult, Val};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Default)]
pub(crate) struct Port(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    active: bool,
    window_channel: bool,
    window_generation: u64,
    command: Option<String>,
    surface: String,
    page: Option<u32>,
    work: Option<std::path::PathBuf>,
    version: String,
    task_id: String,
    plugin: Option<std::sync::Arc<serde_json::Value>>,
    task_jobs: Option<(String, std::sync::Arc<serde_json::Value>)>,
    windows: crate::windows::Windows,
    frames: crate::frames::Frames,
    wake: Option<rune::Waker>,
    calls: Vec<(Completer, inkflow_services::Pending)>,
}

impl Port {
    pub(crate) fn bind(&self, host: &mut Host<'_>) -> JsResult<()> {
        let port = self.clone();
        let call = host.async_function("call", move |ctx, args, done| {
            let mut state = port.0.borrow_mut();
            let name = args
                .first()
                .and_then(|v| ctx.as_str(*v))
                .unwrap_or_default();
            let body = args.get(1).and_then(|v| ctx.as_str(*v)).unwrap_or_default();
            let Some(work) = state.work.clone() else {
                done.reject("offline view");
                return Ok(());
            };
            if state.page.is_none()
                || state.plugin.is_none()
                || name.is_empty()
                || name.len() > 48
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                || body.len() > crate::join::SERVICE_BYTES
                || body.contains('\0')
            {
                done.reject("invalid service request or inactive frame");
                return Ok(());
            }
            let request = format!("{name}\n{body}");
            let pending = inkflow_services::Pending::view(
                state.plugin.clone(),
                work,
                request,
                state.wake.clone(),
            );
            state.calls.push((done, pending));
            Ok(())
        })?;
        let port = self.clone();
        let message = host.signal("message")?;
        let input = host.signal("input")?;
        let close = host.signal("close")?;
        let frame = host.signal("frame")?;
        let key = host.signal("key")?;
        let window_event = host.signal("windowEvent")?;
        let ctx = host.ctx();
        let post = ctx.new_local_fn("post", move |ctx, args| {
            use std::io::Write;
            let body = ctx.as_str(args.get(0)).unwrap_or_default();
            if !port.0.borrow().window_channel || body.len() > 65536 {
                return Err(ctx.type_error("inactive plugin window or oversized message"));
            }
            let mut out = std::io::stdout().lock();
            writeln!(
                out,
                "{}",
                serde_json::json!({"type":"window.message","body":body,"generation":port.0.borrow().window_generation})
            )
            .and_then(|_| out.flush())
            .map_err(|_| ctx.type_error("closed plugin window"))?;
            Ok(Val::UNDEFINED)
        });
        let port = self.clone();
        let command = ctx.new_local_fn("command", move |ctx, args| {
            let mut state = port.0.borrow_mut();
            let data = ctx
                .as_str(args.get(0))
                .ok_or_else(|| ctx.type_error("command"))?;
            if !state.active
                || state.command.is_some()
                || data.len() > COMMAND_BYTES
                || data.contains('\0')
            {
                return Err(ctx.type_error("invalid command or inactive frame"));
            }
            state.command = Some(data);
            Ok(Val::UNDEFINED)
        });
        let port = self.clone();
        let surface = ctx.new_local_fn("surface", move |ctx, args| {
            let name = ctx
                .as_str(args.get(0))
                .ok_or_else(|| ctx.type_error("surface"))?;
            if name.is_empty()
                || name.len() > 128
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Err(ctx.type_error("invalid surface name"));
            }
            port.0.borrow_mut().surface = name;
            Ok(Val::UNDEFINED)
        });
        let windows = self.windows();
        let window = ctx.new_local_fn("window", move |ctx, args| {
            let result = windows.run(ctx, args).map_err(|e| ctx.type_error(&e))?;
            if result.is_null() {
                Ok(Val::UNDEFINED)
            } else {
                ctx.parse_json(&result.to_string())
            }
        });
        let module = ctx.new_object(11);
        ctx.obj_set_str(module, "windowEvent", window_event);
        ctx.obj_set_str(module, "post", post);
        ctx.obj_set_str(module, "message", message);
        ctx.obj_set_str(module, "frame", frame);
        ctx.obj_set_str(module, "key", key);
        ctx.obj_set_str(module, "window", window);
        ctx.obj_set_str(module, "input", input);
        ctx.obj_set_str(module, "close", close);
        ctx.obj_set_str(module, "surface", surface);
        ctx.obj_set_str(module, "command", command);
        ctx.obj_set_str(module, "call", call);
        host.register_module("@inkflow", module);
        Ok(())
    }
    pub fn set_waker(&self, wake: rune::Waker) {
        self.0.borrow_mut().wake = Some(wake);
    }
    pub fn bind_task(&self, id: &str, jobs: std::sync::Arc<serde_json::Value>) {
        self.0.borrow_mut().task_jobs = Some((id.to_owned(), jobs));
    }
    pub fn project_window(&self, id: &str, jobs: Option<std::sync::Arc<serde_json::Value>>, generation:u64) {
        let mut state = self.0.borrow_mut();
        state.calls.clear();
        state.window_generation=generation;
        state.page = Some(0);
        state.frames = Default::default();
        state.version = id.to_owned();
        state.window_channel = true;
        state.plugin = jobs;
    }
    pub fn frame_source(&self, worker: &str, output: &str) -> Option<rune::NativeSurface> {
        let mut state = self.0.borrow_mut();
        let jobs = state.plugin.as_ref()?;
        if jobs["workers"][worker]["mode"] != "session" {
            return None;
        }
        let root =
            inkflow_services::native::frame_path(&state.version, jobs["owner"].as_str()?, worker)?;
        let wake = state.wake.clone();
        state.frames.source(root, output, wake)
    }
    pub fn refresh_frames(&self) -> Option<bool> {
        self.0.borrow().frames.refresh()
    }
    pub fn begin(&self) {
        self.0.borrow_mut().active = true;
    }
    pub fn end(&self) -> Option<String> {
        let mut state = self.0.borrow_mut();
        state.active = false;
        state.command.take()
    }
    pub fn surface(&self) -> String {
        let state = self.0.borrow();
        if state.surface.is_empty() {
            "render".into()
        } else {
            state.surface.clone()
        }
    }
    pub fn plugin_id(&self) -> Option<String> {
        let state = self.0.borrow();
        Some(state.plugin.as_ref()?["owner"].as_str()?.to_owned())
    }
    pub fn windows(&self) -> crate::windows::Windows {
        self.0.borrow().windows.clone()
    }
    pub fn connect(&self, work: &std::path::Path) {
        let mut state = self.0.borrow_mut();
        if state.work.is_none() {
            state.work = Some(work.to_owned());
            state.page = None;
        }
    }
    pub fn live(&self) -> bool {
        self.0.borrow().work.is_some()
    }
    pub fn busy(&self) -> bool {
        !self.0.borrow().calls.is_empty()
    }
    pub fn settle(&self, page: Option<u32>, frame: &serde_json::Value) -> bool {
        let mut state = self.0.borrow_mut();
        let task_id = frame["taskId"].as_str().unwrap_or_default();
        let changed = state.page != page || state.task_id != task_id || (frame["task"]==true && state.version!=frame["theme"].as_str().unwrap_or_default());
        let task = frame["task"] == true && page.is_some();
        let view = frame["theme"].as_str().unwrap_or_default();
        let same_task =
            task && state.plugin.is_some() && state.version == view && state.task_id == task_id;
        if changed && !same_task {
            state.frames = Default::default();
            state.task_id = task_id.to_owned();
            state.plugin = if task {
                state
                    .task_jobs
                    .as_ref()
                    .filter(|(key, _)| key == view)
                    .map(|(_, jobs)| jobs.clone())
            } else {
                None
            };
            state.version = if task {view.into()} else {String::new()};
        }
        state.page = page;
        if page.is_none() {
            state.surface.clear();
        }
        let calls = std::mem::take(&mut state.calls);
        for (done, job) in calls {
            if changed && !same_task {
                done.reject("cancelled");
            } else if let Some(result) = job.take() {
                match result {
                    Ok(value) => done.complete(Data::String(value)),
                    Err(reason) => done.reject(reason),
                };
            } else {
                state.calls.push((done, job));
            }
        }
        changed
    }
}
