// Non-blocking handoff. Process discovery, JSON and pipe writes stay off
// the input thread. No editor text, physical key or candidate is copied.
mod edit;
pub use edit::Edit;
use inkflow_project_data as project;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
pub use project::Event;
// The current target outlives a full feedback queue. Only the input thread
// changes it. The worker never holds this lock while writing to the observer.
#[derive(Default)]
struct Ready {
    gate_source: u64,
    gate_revision: String,
    gate_stamp: u64,
    allowed: std::collections::HashSet<String>,
    active_key: String,
    process: u64,
    heartbeat: Option<Instant>,
    eof: bool,
    source: u64,
    application: String,
    revision: String,
    routes: std::collections::HashSet<String>,
    standalone: bool,
    generations: std::collections::HashMap<String, String>,
    edits: std::collections::HashMap<String, u8>,
    slot: Option<edit::Slot>,
    active: std::sync::Weak<()>,
    pending: std::collections::HashSet<u64>,
}
impl Ready {
    fn read(state: Arc<Mutex<Self>>, process: u64, output: std::process::ChildStdout) {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
                break;
            };
            if v["heartbeat"] == true {
                let mut r = state.lock().unwrap();
                if r.process != process {
                    return;
                }
                r.heartbeat = Some(Instant::now());
                continue;
            }
            if let Some(id) = v["finished"].as_u64() {
                let mut r = state.lock().unwrap();
                if r.process != process {
                    return;
                }
                if r.pending.remove(&id) && v["ok"] != true {
                    eprintln!("InkFlow: plugin command failed");
                }
                continue;
            }
            let Some(routes) = v["routes"].as_array() else {
                break;
            };
            let mut next = Ready {
                process,
                heartbeat: Some(Instant::now()),
                source: v["source"].as_u64().unwrap_or(0),
                application: v["application"].as_str().unwrap_or_default().to_owned(),
                revision: v["revision"].as_str().unwrap_or_default().to_owned(),
                standalone: v["standalone"] == true,
                generations: serde_json::from_value(v["generations"].clone()).unwrap_or_default(),
                edits: serde_json::from_value(v["edits"].clone()).unwrap_or_default(),
                ..Default::default()
            };
            next.routes
                .extend(routes.iter().filter_map(|v| v.as_str().map(str::to_owned)));
            let mut r = state.lock().unwrap();
            if r.process != process {
                return;
            }
            #[cfg(windows)]
            if (next.source != r.source
                || next.revision != r.revision
                || next.edits != r.edits
                || next.generations != r.generations)
                && let Some(slot) = &mut r.slot
            {
                slot.revoke();
            }
            if next.source != 0 && !next.edits.is_empty() {
                next.slot = r.slot.take();
            }
            next.active_key = std::mem::take(&mut r.active_key);
            next.gate_source = r.gate_source;
            next.gate_stamp = r.gate_stamp;
            next.gate_revision = std::mem::take(&mut r.gate_revision);
            next.allowed = std::mem::take(&mut r.allowed);
            next.active = r.active.clone();
            next.pending = std::mem::take(&mut r.pending);
            *r = next;
        }
        let mut r = state.lock().unwrap();
        if r.process == process {
            r.eof = true;
            r.disconnected();
        }
    }
    fn permits(&self, key: &str) -> bool {
        self.gate_source == self.source
            && self.gate_revision == self.revision
            && self.allowed.contains(key)
    }
    fn revoke(&mut self) {
        self.routes.clear();
        self.edits.clear();
        self.slot = None;
        self.generations.clear();
    }
    fn disconnected(&mut self) {
        self.revoke();
        if !self.pending.is_empty() {
            eprintln!(
                "InkFlow: {} plugin command results unknown",
                self.pending.len()
            );
            self.pending.clear();
        }
    }
}

// A native IME process may keep the default SIGPIPE disposition. Block
// it only on our dedicated writers, after spawning the child. Broken pipes
// then return EPIPE without changing the application's signal handlers.
#[cfg(unix)]
fn protect_writer() -> bool {
    let mut mask = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    unsafe {
        libc::sigemptyset(mask.as_mut_ptr()) == 0
            && libc::sigaddset(mask.as_mut_ptr(), libc::SIGPIPE) == 0
            && libc::pthread_sigmask(libc::SIG_BLOCK, mask.as_ptr(), std::ptr::null_mut()) == 0
    }
}

// Only the writer may block on a full OS pipe. The event loop can still
// revoke readiness, reap the worker and close a wedged transport.
struct Observer {
    child: std::process::Child,
    writer: Option<mpsc::SyncSender<String>>,
    queued: Arc<AtomicU64>,
    started: Instant,
}
impl Observer {
    fn connect(mut child: std::process::Child, state: Arc<Mutex<Ready>>, process: u64) -> Self {
        let mut input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel::<String>(72);
        let queued = Arc::new(AtomicU64::new(0));
        let count = queued.clone();
        thread::spawn(move || {
            #[cfg(unix)]
            if !protect_writer() {
                return;
            }
            for line in rx {
                count.fetch_sub(1, Ordering::Relaxed);
                if writeln!(input, "{line}").is_err() {
                    break;
                }
            }
        });
        thread::spawn(move || Ready::read(state, process, output));
        Self {
            child,
            queued,
            writer: Some(tx),
            started: Instant::now(),
        }
    }
    fn enqueue(&self, value: serde_json::Value) -> bool {
        // Leave room for accepted commands and focus transitions.
        if !matches!(
            value["type"].as_str(),
            Some("user.command" | "focus.changed")
        ) && self.queued.load(Ordering::Relaxed) >= 32
        {
            return false;
        }
        self.queued.fetch_add(1, Ordering::Relaxed);
        if self
            .writer
            .as_ref()
            .is_some_and(|tx| tx.try_send(value.to_string()).is_ok())
        {
            return true;
        }
        self.queued.fetch_sub(1, Ordering::Relaxed);
        false
    }
    fn expired(&self, ready: &Ready) -> bool {
        match ready.heartbeat {
            Some(last) => last.elapsed() > Duration::from_secs(5),
            None => self.started.elapsed() > Duration::from_secs(15),
        }
    }
    fn terminate(&mut self) {
        self.writer.take();
        let _ = self.child.kill();
    }
    fn stop(mut self) -> bool {
        self.writer.take();
        let deadline = Instant::now() + Duration::from_millis(1200);
        while Instant::now() < deadline {
            if let Ok(Some(status)) = self.child.try_wait() {
                return status.success();
            }
            thread::sleep(Duration::from_millis(10));
        }
        self.terminate();
        thread::spawn(move || self.child.wait());
        false
    }
}

struct UserCommand {
    process: u64,
    source: u64,
    ticket: u64,
    route: String,
}
pub struct Events {
    catalog: PathBuf,
    serial: AtomicU64,
    ready: Arc<Mutex<Ready>>,
    commands: mpsc::SyncSender<UserCommand>,
    dropped: Arc<AtomicU64>,
    target: Arc<Mutex<(u64, String)>>,
    tx: mpsc::SyncSender<(u64, Event)>,
}
impl Events {
    pub fn start(root: PathBuf, work: PathBuf) -> Option<Self> {
        let catalog = project::resources::home(&work).join(project::CATALOG);
        let (tx, rx) = mpsc::sync_channel(256);
        let (commands, requests) = mpsc::sync_channel::<UserCommand>(32);
        let ready = Arc::new(Mutex::new(Ready::default()));
        let status = ready.clone();
        let target = Arc::new(Mutex::new((0u64, String::new())));
        let current = target.clone();
        let dropped = Arc::new(AtomicU64::new(0));
        let lost = dropped.clone();
        thread::Builder::new()
            .name("input-events".into())
            .spawn(move || Self::run(root, work, rx, requests, status, current, lost))
            .ok()?;
        Some(Self {
            catalog,
            serial: AtomicU64::new(1),
            ready,
            commands,
            target,
            tx,
            dropped,
        })
    }
    fn run(
        root: PathBuf,
        work: PathBuf,
        rx: mpsc::Receiver<(u64, Event)>,
        requests: mpsc::Receiver<UserCommand>,
        status: Arc<Mutex<Ready>>,
        current: Arc<Mutex<(u64, String)>>,
        lost: Arc<AtomicU64>,
    ) {
        let exe = root.with_file_name(if cfg!(windows) {
            "InkFlow-Plugins.exe"
        } else {
            "lib/inkflow-plugins"
        });
        let home = project::resources::home(&work);
        let catalog = home.join(project::CATALOG);
        let mut source = 0u64;
        let mut focused = String::new();
        let mut child = None::<Observer>;
        let mut stamp = None;
        let mut reported = 0;
        let mut last_catalog_unread = true;
        let mut last = None::<Instant>;
        let mut enabled = false;
        let mut sequence = 0u64;
        let mut process = 0u64;
        let mut retry = 0;
        let mut restart = Instant::now();
        let mut published = String::new();
        let mut workers = Vec::<thread::JoinHandle<()>>::new();
        let mut warm = Instant::now();
        loop {
            let msg = match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(msg) => Some(msg),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => break,
            };
            let changed = {
                let state = current.lock().unwrap_or_else(|e| e.into_inner());
                let changed = state.0 != source || state.1 != focused;
                if changed {
                    source = state.0;
                    focused.clone_from(&state.1);
                }
                changed
            };
            if last_catalog_unread || last.is_none_or(|t| t.elapsed() >= Duration::from_millis(200))
            {
                last = Some(Instant::now());
                let next = std::fs::metadata(&catalog).and_then(|m| m.modified()).ok();
                if last_catalog_unread || next != stamp {
                    last_catalog_unread = false;
                    let next_changed = stamp != next;
                    stamp = next;
                    let snapshot = project::snapshot(&home, None).ok().flatten();
                    published = snapshot
                        .as_ref()
                        .map(|(r, _, _)| r.clone())
                        .unwrap_or_default();
                    enabled = snapshot
                        .as_ref()
                        .is_some_and(|(_,entry,_)|entry["subscribers"]==true);
                    if next_changed {
                        retry = 0;
                        restart = Instant::now();
                    }
                    let mut r = status.lock().unwrap();
                    if !enabled {
                        r.disconnected();
                    }
                }
                if let Some(c) = &mut child {
                    let mut r = status.lock().unwrap();
                    if c.expired(&r) || !enabled {
                        r.standalone = false;
                        r.disconnected();
                        r.process = 0;
                        r.eof = true;
                        if enabled {
                            c.terminate();
                        }
                    }
                    if r.eof {
                        let standalone = enabled
                            && r.standalone
                            && r.source == source
                            && r.application == focused
                            && published == r.revision;
                        let finished = child.take().unwrap();
                        drop(r);
                        let started = finished.started;
                        let clean = finished.stop();
                        if clean && standalone {
                            let mut r = status.lock().unwrap();
                            r.revoke();
                            r.process = 0;
                            enabled = false;
                        } else {
                            let mut r = status.lock().unwrap();
                            r.revoke();
                            if enabled && (!clean || !r.standalone) {
                                if started.elapsed() >= Duration::from_secs(60) {
                                    retry = 0;
                                }
                                retry += 1;
                                restart = Instant::now() + Duration::from_millis(500);
                            }
                            r.standalone = false;
                        }
                    }
                }
                if enabled && child.is_none() && retry < 4 && Instant::now() >= restart {
                    let mut cmd = Command::new(&exe);
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        cmd.creation_flags(0x08000000);
                    }
                    reported = 0;
                    process += 1;
                    *status.lock().unwrap() = Ready {
                        process,
                        ..Default::default()
                    };
                    match cmd
                        .arg("--observe")
                        .env("INKFLOW_INITIAL_APP", &focused)
                        .env("INKFLOW_SOURCE", source.to_string())
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()
                    {
                        Ok(c) => {
                            child = Some(Observer::connect(c, status.clone(), process));
                        }
                        Err(_) => {
                            retry += 1;
                            restart = Instant::now() + Duration::from_secs(1);
                        }
                    }
                }
            }
            #[cfg(windows)]
            if let Some(slot) = &mut status.lock().unwrap().slot {
                slot.expire();
            }
            workers.retain(|w| !w.is_finished());
            if workers.is_empty() {
                status.lock().unwrap().slot = None;
            }
            if workers.len() < 2 && Instant::now() >= warm {
                let r = status.lock().unwrap();
                // A changed project may need a fresh preflight. Keep serving
                // all unaffected routes from the old slot until handoff.
                let replacing = r.slot.as_ref().is_some_and(|s| !s.compatible(&r));
                if (workers.is_empty() || replacing)
                    && !r.edits.is_empty()
                    && r.source == source
                    && source != 0
                    && r.revision == published
                {
                    warm = Instant::now() + Duration::from_millis(500);
                    drop(r);
                    if let Some(worker) = edit::prepare(
                        &exe,
                        home.clone(),
                        replacing,
                        published.clone(),
                        status.clone(),
                        current.clone(),
                    ) {
                        workers.push(worker);
                    }
                }
            }
            let Some(c) = &mut child else {
                while requests.try_recv().is_ok() {}
                continue;
            };
            if changed {
                sequence += 1;
                let event = serde_json::json!({"type":"focus.changed","application":focused,
                    "sequence":sequence,"$source":source});
                if !c.enqueue(event) {
                    let mut r = status.lock().unwrap();
                    r.standalone = false;
                    r.disconnected();
                    r.process = 0;
                    r.eof = true;
                    c.terminate();
                    continue;
                }
            }
            {
                for UserCommand {
                    process: epoch,
                    source: origin,
                    ticket,
                    route,
                } in requests.try_iter().take(32)
                {
                    if epoch != process {
                        continue;
                    }
                    if origin != source {
                        status.lock().unwrap().pending.remove(&ticket);
                        eprintln!("InkFlow: discarded stale plugin command");
                        continue;
                    }
                    let Some((key, scope)) = route.split_once('/') else {
                        continue;
                    };
                    if !status.lock().is_ok_and(|r| r.permits(key)) {
                        status.lock().unwrap().pending.remove(&ticket);
                        continue;
                    }
                    let Some((app, revision)) = scope.split_once('/') else {
                        continue;
                    };
                    let Some((id, name)) =
                        key.strip_prefix("command.").and_then(|k| k.split_once('.'))
                    else {
                        continue;
                    };
                    let msg = serde_json::json!({"type":"user.command","request":ticket,"application":app,"snapshot":revision,
                                "$source":origin,"plugin":id,"action":name});
                    if !c.enqueue(msg) {
                        status.lock().unwrap().pending.remove(&ticket);
                        eprintln!("InkFlow: plugin command queue full");
                    }
                }
            }
            let total = lost.load(Ordering::Relaxed);
            if total != reported
                && c.enqueue(serde_json::json!({"type":"observer.dropped","count":total}))
            {
                reported = total;
            }
            if let Some((id, event)) = msg
                && id == source
                && !matches!(event, Event::Focus)
            {
                sequence += 1;
                let mut v = event.data();
                v["application"] = focused.as_str().into();
                v["sequence"] = sequence.into();
                v["$source"] = source.into();
                if !c.enqueue(v) {
                    lost.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        current.lock().unwrap().0 = 0;
        status.lock().unwrap().revoke();
        if let Some(c) = child {
            c.stop();
        }
    }
    fn ready(
        &self,
        source: u64,
        route: &str,
        accepting: bool,
    ) -> Option<std::sync::MutexGuard<'_, Ready>> {
        let (_, rest) = route.split_once('/')?;
        let (app, revision) = rest.split_once('/')?;
        if accepting && !edit::published(&self.catalog, revision) {
            return None;
        }
        // Linux calls from the key path. Windows admits on its dedicated
        // control connection and can wait for an in-progress snapshot swap.
        #[cfg(not(windows))]
        let (target, r) = (self.target.try_lock().ok()?, self.ready.try_lock().ok()?);
        #[cfg(windows)]
        let (target, r) = (self.target.lock().ok()?, self.ready.lock().ok()?);
        (source != 0
            && target.0 == source
            && target.1 == app
            && !r.eof
            && !r.standalone
            && r.heartbeat
                .is_some_and(|t| t.elapsed() <= Duration::from_secs(5))
            && r.source == source
            && r.application == app
            && r.revision == revision)
            .then_some(r)
    }
    // Project only keyboard bindings. No raw configuration, editor or project
    // data is shared with a remote input adapter.
    #[cfg(windows)]
    pub fn offers(&self, source: u64, app: &str, connection: u64) -> Option<String> {
        let target = self.target.lock().ok()?;
        if source == 0 || source != target.0 || app != target.1 {
            return None;
        }
        let mut r = self.ready.lock().ok()?;
        drop(target);
        if source != r.source
            || app != r.application
            || r.eof
            || r.standalone
            || !r
                .heartbeat
                .is_some_and(|v| v.elapsed() <= Duration::from_secs(5))
        {
            return None;
        }
        let mut snapshot = r.revision.clone();
        if r.pending.len() < 32 {
            for key in r.routes.iter().filter(|k| r.permits(k)) {
                snapshot.push_str("\n0");
                snapshot.push_str(key);
            }
        }
        if r.active.strong_count() == 0
            && let Some(slot) = &r.slot
        {
            let keys = r
                .edits
                .iter()
                .filter(|(key, _)| r.permits(key) && slot.supports(key, &r))
                .map(|(key, caps)| (key.clone(), *caps))
                .collect();
            r.slot.as_mut()?.offers(connection, keys, &mut snapshot);
        }
        Some(snapshot)
    }
    #[cfg(windows)]
    pub fn disconnect(&self, connection: u64) {
        if let Ok(mut r) = self.ready.lock()
            && let Some(slot) = &mut r.slot
        {
            slot.disconnect(connection);
        }
    }
    #[cfg(windows)]
    pub fn attach(&self, source: u64, app: &str, connection: u64, token: u64) -> Option<Edit> {
        let mut r = self.ready.lock().ok()?;
        if source != r.source || app != r.application || r.eof {
            return None;
        }
        // The pipe carries no action or editor description. The Host already
        // owns the submitted action, capabilities and binding revision.
        let (key, rune) = r.slot.as_ref()?.submitted(connection, token)?;
        let view = if rune { "rune" } else { "auxiliary" };
        let spec = format!("{view}11 {key}/{app}/{}", r.revision);
        edit::assign(self, &mut r, &spec, source)
    }
    #[cfg(not(windows))]
    pub fn begin_edit(&self, source: u64, spec: &str) -> Option<Edit> {
        let (_, route) = spec.split_once(' ')?;
        let mut r = self.ready(source, route, true)?;
        edit::assign(self, &mut r, spec, source)
    }
    pub fn route(&self, source: u64, route: &str, invoke: bool) -> bool {
        if !invoke && let Some((_, binding)) = route.split_once(' ') {
            return self
                .ready(source, binding, false)
                .is_some_and(|r| edit::available(&r, route).is_some());
        }
        let Some((key, _)) = route.split_once('/') else {
            return false;
        };
        let Some(mut r) = self.ready(source, route, invoke) else {
            return false;
        };
        if !r.permits(key) || !r.routes.contains(key) {
            return false;
        }
        if !invoke {
            return true;
        }
        let ticket = self.serial.fetch_add(1, Ordering::Relaxed);
        if !key.starts_with("command.")
            || r.standalone
            || r.pending.len() >= 32
            || self
                .commands
                .try_send(UserCommand {
                    process: r.process,
                    source,
                    ticket,
                    route: route.to_owned(),
                })
                .is_err()
        {
            return false;
        }
        r.pending.insert(ticket);
        let _ = self.tx.try_send((source, Event::Focus));
        true
    }
    // Only a foreground input session may narrow the observer's advertised routes.
    pub fn bind_routes(
        &self,
        source: u64,
        stamp: u64,
        revision: &str,
        keys: impl FnOnce() -> Vec<String>,
    ) {
        let Ok(target) = self.target.try_lock() else {
            return;
        };
        if source == 0 || target.0 != source {
            return;
        }
        let Ok(mut r) = self.ready.try_lock() else {
            return;
        };
        if (r.gate_source, r.gate_stamp) == (source, stamp) && r.gate_revision == revision {
            return;
        }
        let next: std::collections::HashSet<_> = keys().into_iter().collect();
        if r.gate_source != source || !next.contains(&r.active_key) {
            r.active = Default::default();
        }
        #[cfg(windows)]
        if next != r.allowed
            && let Some(slot) = &mut r.slot
        {
            slot.revoke();
        }
        r.allowed = next;
        r.gate_source = source;
        r.gate_stamp = stamp;
        r.gate_revision = revision.into();
    }
    pub fn focus(&self, source: u64, app: &str) {
        let mut target = self.target.lock().unwrap_or_else(|e| e.into_inner());
        if source == 0 || (target.0 == source && target.1 == app) {
            return;
        }
        #[cfg(windows)]
        if let Some(slot) = &mut self.ready.lock().unwrap().slot {
            slot.revoke();
        }
        *target = (source, app.to_owned());
        let _ = self.tx.try_send((source, Event::Focus));
    }
    pub fn blur(&self, source: u64) {
        let mut target = self.target.lock().unwrap_or_else(|e| e.into_inner());
        if source == 0 || target.0 != source {
            return;
        }
        #[cfg(windows)]
        if let Some(slot) = &mut self.ready.lock().unwrap().slot {
            slot.revoke();
        }
        *target = (0, String::new());
        let _ = self.tx.try_send((0, Event::Focus));
    }
    pub fn publish(&self, source: u64, event: Event) {
        if source != 0 {
            if let Err(mpsc::TrySendError::Full(_)) = self.tx.try_send((source, event)) {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}
