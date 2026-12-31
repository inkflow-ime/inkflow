// Read-only observers own no editor. One thread per live project pins its
// LiveSession and bounds its inbox independently of other subscribers.
use super::*;
use inkflow_sound::{Event, Player};
use std::{
    collections::HashMap,
    io::BufRead,
    process::Child,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
// Preserve FIFO order while keeping room for commands and replies.
#[derive(Clone, Default)]
pub(super) struct Feedback {
    queued: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
    source: Arc<AtomicU64>,
    application: Arc<std::sync::Mutex<String>>,
}
impl Feedback {
    pub(super) fn send(&self, tx: &mpsc::SyncSender<V>, mut event: V) -> bool {
        if self.queued.fetch_add(1, Ordering::Relaxed) < 96 {
            event["$feedback"] = true.into();
            match tx.try_send(event) {
                Ok(()) => return true,
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.queued.fetch_sub(1, Ordering::Relaxed);
                    return false;
                }
                Err(_) => {}
            }
        }
        self.queued.fetch_sub(1, Ordering::Relaxed);
        self.dropped.fetch_add(1, Ordering::Relaxed);
        true
    }
}
struct Window {
    child: Child,
    generation: u64,
    reload: Option<String>,
    send: mpsc::SyncSender<String>,
}
impl Window {
    fn open(key: &str, inbox: &mpsc::SyncSender<V>, feedback: Feedback) -> Option<Self> {
        let mut child = command(if cfg!(windows) {
            "InkFlow-Panel.exe"
        } else {
            "inkflow-panel"
        })?
        .args(["--app", key])
        .spawn()
        .ok()?;
        let mut input = child.stdin.take()?;
        let output = child.stdout.take()?;
        let (send, rx) = mpsc::sync_channel::<String>(32);
        let tx = inbox.clone();
        let pid = child.id();
        thread::spawn(move || {
            while let Ok(line) = rx.recv() {
                if writeln!(input, "{line}").is_err() {
                    break;
                }
            }
        });
        thread::spawn(move || {
            for line in std::io::BufReader::new(output)
                .lines()
                .map_while(Result::ok)
            {
                if let Ok(mut msg) = serde_json::from_str::<V>(&line)
                    && matches!(
                        msg["type"].as_str(),
                        Some("window.message" | "window.loaded" | "window.failed")
                    )
                {
                    // Match the non-blocking event path, and discard replies
                    // from a replaced window before they reach the new view.
                    msg["$window"] = pid.into();
                    if msg["type"] == "window.message" {
                        if !feedback.send(&tx, msg) {
                            break;
                        }
                    } else if tx.send(msg).is_err() {
                        break;
                    }
                }
            }
        });
        Some(Self {
            child,
            send,
            generation: 0,
            reload: None,
        })
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub(super) fn load_player(home: &std::path::Path, resources: &V) -> Option<Player> {
    let mut player = Player::default();
    for (id, r) in resources.as_object().into_iter().flatten() {
        if r["type"] == "sound_bank"
            && !player.insert(id, project::resources::read(home, r, 100_000).ok()?)
        {
            return None;
        }
    }
    Some(player)
}
pub(super) fn play(player: &mut Player, cue: &V) -> Option<()> {
    let sample = match cue["sample"].as_str()? {
        "typing" => Event::Typing,
        "delete" => Event::Delete,
        "select" => Event::Select,
        "commit" => Event::Commit,
        "english" => Event::English,
        "chinese" => Event::Chinese,
        "enter" => Event::Enter,
        "enter_commit" => Event::EnterCommit,
        _ => return None,
    };
    if !player.contains(cue["pack"].as_str()?) {
        return None;
    }
    player.sample(
        cue["pack"].as_str()?,
        sample,
        u8::try_from(cue["volume"].as_u64()?).ok()?,
    );
    Some(())
}
fn serve(
    paths: Arc<Paths>,
    vm: &mut Instance,
    app: String,
    rx: mpsc::Receiver<V>,
    inbox: mpsc::SyncSender<V>,
    port: Option<channels::Port>,
    feedback: Feedback,
    live: Arc<std::sync::atomic::AtomicBool>,
) -> Option<()> {
    let mut window = None::<Window>;
    let mut snapshot = V::Null;
    let mut closed = false;
    #[derive(Default)]
    struct Origin {
        request: Option<u64>,
        source: Option<u64>,
        view: Option<(u32, u64)>,
    }
    let mut pending = None::<(String, Job, Origin)>;
    let mut player = load_player(&paths.home,&vm.source["resources"])?;
    let mut next = Some(json!({"type":"activate","application":app}));
    let mut saved = Instant::now();
    let mut idle_since = None::<Instant>;
    while live.load(std::sync::atomic::Ordering::Acquire) {
        if let Some(w) = &mut window
            && let Some(line) = w.reload.take()
            && let Err(mpsc::TrySendError::Full(line)) = w.send.try_send(line)
        {
            w.reload = Some(line);
        }
        if !vm.providers.is_empty() {
            let current = feedback.application.lock().ok()?.clone();
            vm.set_application(&paths, &current);
        }
        if saved.elapsed() >= Duration::from_millis(500) || pending.is_some() {
            vm.refresh_providers(&paths, false);
        }
        if saved.elapsed() >= Duration::from_millis(500) {
            vm.report.queue(feedback.dropped.load(Ordering::Relaxed));
            vm.report.surfaces(vm.native.frame_status());
            vm.save()?;
            saved = Instant::now();
            if next.is_none()
                && let Some(w) = &mut window
                && let Ok(Some(status)) = w.child.try_wait()
            {
                next =
                    Some(json!({"type":if status.success(){"window.closed"}else{"window.failed"}}));
                window = None;
                closed = true;
            }
        }
        let valid = |origin: &Origin| {
            origin
                .source
                .is_none_or(|id| feedback.source.load(Ordering::Acquire) == id)
                && origin
                    .request
                    .is_none_or(|id| port.as_ref().is_some_and(|p| p.active_request(id)))
                && origin.view.is_none_or(|view| {
                    window
                        .as_ref()
                        .is_some_and(|w| (w.child.id(), w.generation) == view)
                })
        };
        if pending
            .as_ref()
            .is_some_and(|(_, _, origin)| !valid(origin))
        {
            pending = None;
        }
        let mut origin = Origin::default();
        if next.is_none()
            && let Some((name, task, _)) = &pending
            && let Some(r) = task.take()
        {
            next = Some(match r {
                Ok(body) => json!({"type":"job.done","name":name,"body":body}),
                Err(reason) => json!({"type":"job.failed","name":name,"reason":reason}),
            });
            origin = pending.take()?.2;
        }
        if next.is_none() && vm.socket.is_some() {
            next = rx.try_recv().ok()
        }
        if next.is_none() {
            next = vm.incoming()
        }
        let mut e = if let Some(e) = next.take() {
            e
        } else {
            match rx.recv_timeout(Duration::from_millis(
                if pending.is_some() || vm.socket.is_some() || vm.failure.is_some() {
                    10
                } else {
                    100
                },
            )) {
                Ok(e) => e,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if pending.is_none()
                        && vm.socket.is_none()
                        && idle_since.is_some_and(|t| t.elapsed() >= Duration::from_secs(30))
                    {
                        vm.vm.trim_idle();
                        vm.report.memory(vm.vm.allocated_bytes().total());
                        psychoscript::trim_thread_caches();
                        idle_since = None;
                    }
                    continue;
                }
                Err(_) => break,
            }
        };
        if let Some(obj) = e.as_object_mut() {
            if obj.remove("$feedback").is_some() {
                feedback.queued.fetch_sub(1, Ordering::Relaxed);
            }
            if let Some(id) = obj.remove("$source") {
                origin.source = id.as_u64();
            }
        }
        if let Some(pid) = e.as_object_mut().and_then(|o| o.remove("$window")) {
            let generation = e.as_object_mut()?.remove("generation")?;
            let Some(w) = &window else {
                continue;
            };
            if pid != w.child.id() || generation != w.generation {
                continue;
            }
            origin.view = Some((w.child.id(), w.generation));
        }
        idle_since = Some(Instant::now());
        if e.is_null() || !live.load(std::sync::atomic::Ordering::Acquire) {
            break;
        }
        if e["type"] == "action.call" {
            origin.request = Some(e["request"].as_u64()?);
        }
        if !valid(&origin) {
            continue;
        }
        if e["type"] == "update" {
            let new = &e["source"];
            let old = &vm.source["views"]["window"];
            let view = &new["views"]["window"];
            if old != view
                && !closed
                && !snapshot.is_null()
                && window
                    .as_mut()
                    .is_none_or(|w| matches!(w.child.try_wait(), Ok(None)))
            {
                let key = vm.native.view(project::view_id(new, "window"));
                // Rune can swap a script VM. Native window specifications,
                // decoded textures and shader bindings belong to the host.
                if !view.is_object() {
                    window.take();
                } else if let Some(w) = &mut window
                    && ["manifest", "shaders", "assets"]
                        .iter()
                        .all(|k| old[*k] == view[*k])
                {
                    w.generation += 1;
                    w.reload = Some(json!({"reload":key,"generation":w.generation}).to_string());
                } else {
                    window = Window::open(&key, &inbox, feedback.clone());
                    closed = false;
                    if let Some(w) = &window {
                        let _ = w.send.try_send(json!({"frame":snapshot}).to_string());
                    } else {
                        vm.report.error("view_failed", "window");
                    }
                }
            }
            vm.source = new.clone();
            vm.report.update(new);
            continue;
        }
        if matches!(
            e["type"].as_str(),
            Some("window.loaded" | "window.failed" | "window.closed")
        ) {
            if e["type"] == "window.failed" || e["type"] == "window.closed" {
                // A failed reload cannot keep a window connected to the old VM.
                window.take();
                closed = true;
            }
            vm.report.event(&e);
            continue;
        }
        let activating = e["type"] == "activate";
        let requested = e["type"] == "action.call";
        let result = vm.event(e)?;
        if !valid(&origin) {
            continue;
        }
        if activating && let Some(port) = &port {
            port.mark_ready();
        }
        if !live.load(std::sync::atomic::Ordering::Acquire) {
            break;
        }
        if let Some(msg) = channels::output(&result) {
            if let Some(port) = &port {
                port.send(&msg, origin.source, origin.request)
            } else {
                vm.report.error("undeclared_channel", "channels")
            }
        }
        vm.dispatch_socket(&paths.work, &result, &mut None);
        if let Some(sound) = result.get("play") {
            let _ = play(&mut player, sound);
        }
        if let Some(job) = result.get("job") {
            // A replied command may launch detached work. An outstanding
            // command owns its job slot until completion or cancellation.
            origin.request = origin
                .request
                .filter(|id| port.as_ref().is_some_and(|p| p.active_request(*id)));
            if pending
                .as_ref()
                .is_some_and(|(_, _, owner)| owner.request.is_some())
            {
                if let Some(ticket) = origin.request {
                    port.as_ref()?.reject_busy(ticket);
                }
                vm.report.error("action_busy", "job");
            } else {
                let app = feedback.application.lock().ok()?.clone();
                vm.set_application(&paths, &app);
                pending = Some((
                    job["name"].as_str()?.to_owned(),
                    vm.start(&paths, job, None)?,
                    origin,
                ));
            }
        }
        if let Some(msg) = result.get("window") {
            if requested {
                closed = false;
            }
            snapshot = msg.clone();
            if msg.is_null() {
                closed = false;
                window.take();
                continue;
            }
            if closed || !vm.source["views"]["window"].is_object() {
                continue;
            }
            if window.is_none() {
                let key = vm.native.view(project::view_id(&vm.source, "window"));
                window = Window::open(&key, &inbox, feedback.clone());
            }
            if let Some(w) = &window {
                if w.send.try_send(json!({"frame":msg}).to_string()).is_err() {
                    vm.report.error("backpressure", "window");
                }
            } else {
                vm.report.error("view_failed", "window");
                closed = true;
            }
        }
    }
    vm.event(json!({"type":"deactivate"}))?;
    vm.save()
}
enum Exit {
    Stopped,
    Busy,
    Failed,
}
struct Subscriber {
    feedback: Feedback,
    worker: thread::JoinHandle<Exit>,
    tx: mpsc::SyncSender<V>,
    live: Arc<std::sync::atomic::AtomicBool>,
    peer: Option<u64>,
    disconnected: bool,
    pending_view: Option<V>,
}
impl Subscriber {
    fn detach(&mut self, bus: &channels::Bus) {
        self.disconnected = true;
        if let Some(key) = self.peer.take() {
            bus.lock().unwrap().leave(key);
        }
    }
    fn stop(&mut self, bus: &channels::Bus) {
        self.detach(bus);
        self.live.store(false, std::sync::atomic::Ordering::Release);
        let _ = self.tx.try_send(V::Null);
    }
    fn running(&self) -> bool {
        self.live.load(std::sync::atomic::Ordering::Acquire)
    }
}

// The observer never competes with a real action for its lock.
fn action_available(home: &Path, id: &str, name: &str) -> bool {
    let scope = format!("action-{name}");
    inkflow_plugins::diagnostics::read_state(
        &home.join("state").join(id).join(format!("{scope}.json")),
    )
    .is_ok()
}

// Track immutable files by modification time. Rehash changed objects only,
// off the input thread. A removed dependency revokes only its consumers.
#[derive(Default)]
struct Files(HashMap<PathBuf, (std::time::SystemTime, bool)>);
impl Files {
    fn present(&mut self, home: &Path, object: &V) -> bool {
        let Ok(path) = project::resources::locate(home, object) else {
            return false;
        };
        let Ok(stamp) = path.metadata().and_then(|m| m.modified()) else {
            return false;
        };
        if let Some((old, ok)) = self.0.get(&path)
            && *old == stamp
        {
            return *ok;
        }
        let ok = project::resources::verify_file(&path, object).is_ok();
        self.0.insert(path, (stamp, ok));
        ok
    }
    fn available(&mut self, home: &Path, b: &V, id: &str) -> bool {
        catalog::required(b, id).all(|key| {
            let p = &b["items"][key];
            let entry = &p["$object"];
            self.present(home, &entry["source"])
                && entry["assets"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .all(|(_, v)| self.present(home, v))
                && p["resources"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .all(|(_, v)| project::resources::locate(home, v).is_ok())
                && inkflow_plugins::native::describe(p)["items"]
                    .as_object()
                    .is_some_and(|items| items.values().all(|w| w["error"].is_null()))
        })
    }
}
pub(super) fn run(paths: Paths) -> Option<()> {
    let paths = Arc::new(paths);
    let mut source = std::env::var("INKFLOW_SOURCE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0u64);
    let (tx, rx) = mpsc::sync_channel(128);
    thread::spawn(move || {
        for s in io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(s).is_err() {
                break;
            }
        }
    });
    let mut app = std::env::var("INKFLOW_INITIAL_APP").unwrap_or_default();
    // Only the lease owner may start subscribers or advertise routes. A
    // standby tracks focus only. Never replay commands on takeover.
    let mut heartbeat = Instant::now();
    let mut coverage = loop {
        if let Some(lease) = inkflow_plugins::diagnostics::Coverage::open(&paths.home) {
            break lease;
        }
        let until = Instant::now() + Duration::from_millis(500);
        while Instant::now() < until {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(line) => {
                    let e = serde_json::from_str::<V>(&line).ok()?;
                    if e["type"] == "focus.changed" {
                        app = e["application"].as_str()?.to_owned();
                        source = e["$source"].as_u64()?;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(_) => return Some(()),
            }
        }
        writeln!(io::stdout(), "{}", json!({"heartbeat":true})).ok()?;
    };
    let mut stamp = paths.catalog_stamp();
    let (mut revision, mut reference, _) = project::snapshot(&paths.home, None).ok()??;
    let mut b = Arc::new(project::load_revision(&paths.home, Some(&revision)).ok()?);
    let mut directory = project::revision(&b);
    let mut files = Files::default();
    let mut last_ready = V::Null;
    let mut report_ready = true;
    let (reply_tx, reply_rx) = mpsc::sync_channel::<V>(64);
    let mut active = HashMap::<String, Subscriber>::new();
    // A retiring handle keeps its slot until it has actually released its lease.
    let mut retry = HashMap::<String, (u8, Instant)>::new();
    let mut failures = json!({});
    let mut upstream = 0;
    let mut checked = Instant::now();
    let bus = channels::Hub::new(paths.clone(), b.clone(), app.clone(), source);
    let mut listening = false;
    let mut dirty = true;
    loop {
        let mut new_target = false;
        let mut event = match rx.recv_timeout(if dirty {
            Duration::ZERO
        } else {
            Duration::from_millis(200)
        }) {
            Ok(line) => Some(serde_json::from_str::<V>(&line).ok()?),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(_) => break,
        };
        if let Some(e) = &event
            && e["type"] == "observer.dropped"
        {
            upstream = e["count"].as_u64().unwrap_or_default();
            coverage.publish(&b, &app, upstream, &failures);
        }
        if heartbeat.elapsed() >= Duration::from_secs(1) {
            writeln!(io::stdout(), "{}", json!({"heartbeat":true})).ok()?;
            heartbeat = Instant::now();
        }
        if dirty || checked.elapsed() >= Duration::from_millis(200) {
            checked = Instant::now();
            bus.lock().unwrap().expire();
            if !listening
                && project::has_subscribers(&b)
                && b["items"]
                    .as_object()?
                    .values()
                    .any(|p| p["channels"].is_object())
            {
                listening = local::listen(paths.clone(), bus.clone()).is_ok();
            }
            let next = paths.catalog_stamp();
            report_ready = true;
            if stamp == next && project::resources::locate(&paths.home, &reference).is_err() {
                break;
            }
            if stamp != next {
                let Some((rev, entry, _)) = project::snapshot(&paths.home, None).ok().flatten()
                else {
                    break;
                };
                let Ok(updated) = project::load_revision(&paths.home, Some(&rev)) else {
                    break;
                };
                if revision == rev {
                    // Explicit recheck of the same publication after repairing files.
                    failures = json!({});
                    retry.clear();
                }
                files.0.clear();
                revision = rev;
                reference = entry;
                directory = project::revision(&updated);
                for (k, sub) in &mut active {
                    if catalog::changed(&b, &updated, k, &app) {
                        sub.stop(&bus);
                    } else if updated["items"][k]["views"]["window"]
                        != b["items"][k]["views"]["window"]
                    {
                        sub.pending_view =
                            Some(json!({"type":"update","source":updated["items"][k]}));
                    }
                }
                let unchanged = |id: &str| {
                    b["items"][id] == updated["items"][id]
                        && !catalog::changed(&b, &updated, id, &app)
                };
                failures.as_object_mut()?.retain(|k, _| unchanged(k));
                retry.retain(|k, _| unchanged(k));
                stamp = next;
                b = Arc::new(updated);
                dirty = true;
            }
            for sub in active.values_mut() {
                if let Some(v) = sub.pending_view.take()
                    && let Err(mpsc::TrySendError::Full(msg)) = sub.tx.try_send(v)
                {
                    sub.pending_view = Some(msg);
                }
            }
            let ended = active
                .iter()
                .filter(|(_, s)| s.worker.is_finished())
                .map(|(k, _)| k.clone())
                .collect::<Vec<_>>();
            for id in ended {
                let sub = active.remove(&id)?;
                let expected = !sub.running();
                if expected {
                    retry.remove(&id);
                }
                let reason = sub.worker.join();
                if !expected {
                    let code = match reason {
                        Ok(Exit::Busy) => {
                            let attempt = retry.entry(id.clone()).or_insert((0, checked));
                            attempt.0 += 1;
                            if attempt.0 <= 3 {
                                attempt.1 = checked + Duration::from_millis(250 << attempt.0);
                                continue;
                            }
                            "instance_unavailable"
                        }
                        Err(_) => "worker_panic",
                        _ => "worker_failed",
                    };
                    failures[&id] =
                        json!({"reason":code,"version":catalog::version(&b["items"][&id])});
                }
                dirty = true;
            }
            dirty |= retry.iter().any(|(id, (_, due))| {
                !active.contains_key(id) && failures.get(id).is_none() && checked >= *due
            });
        }
        if let Some(msg) = event.as_mut()
            && msg["type"] != "observer.dropped"
        {
            let incoming = msg.as_object_mut()?.remove("$source")?.as_u64()?;
            if msg["type"] == "focus.changed" {
                new_target = source != incoming;
                source = incoming;
            } else if source != incoming && msg["type"] != "user.command" {
                continue;
            }
            if msg["type"] == "user.command" {
                let result = if source != incoming
                    || incoming == 0
                    || msg["application"] != app
                    || msg["snapshot"] != revision
                    || stamp != paths.catalog_stamp()
                {
                    Err("stale_target")
                } else {
                    msg["revision"] = directory.as_str().into();
                    channels::Hub::user_call(&bus, msg, reply_tx.clone())
                };
                if let Err(reason) = result {
                    writeln!(
                        io::stdout(),
                        "{}",
                        json!({"finished":msg["request"],"ok":false})
                    )
                    .ok()?;
                    let mut errors = failures.clone();
                    errors[msg["plugin"].as_str()?] = json!({"reason":reason,"version":catalog::version(&b["items"][msg["plugin"].as_str()?])});
                    coverage.publish(&b, &app, upstream, &errors);
                }
                event = None;
            }
        }
        while let Ok(result) = reply_rx.try_recv() {
            let ticket = result["id"]
                .as_str()?
                .strip_prefix("key_")?
                .parse::<u64>()
                .ok()?;
            writeln!(
                io::stdout(),
                "{}",
                json!({"finished":ticket,"ok":result["type"]=="action.done"})
            )
            .ok()?;
            if result["type"] == "action.failed" {
                let id = result["from"].as_str()?;
                {
                    let mut errors = failures.clone();
                    errors[id] = json!({"reason":result["reason"],"version":catalog::version(&b["items"][id])});
                    coverage.publish(&b, &app, upstream, &errors);
                }
            }
        }
        if let Some(id) = event
            .as_ref()
            .filter(|e| e["type"] == "focus.changed")
            .and_then(|e| e["application"].as_str())
            && (new_target || id != app)
        {
            // Update ownership alongside the call table. A full event inbox
            // must never disconnect a still-authorized independent tool.
            let mut hub = bus.lock().unwrap();
            hub.refresh(b.clone(), id, source);
            for sub in active.values() {
                *sub.feedback.application.lock().ok()? = id.to_owned();
                sub.feedback.source.store(source, Ordering::Release);
            }
            drop(hub);
            new_target = true;
            for (key, sub) in &mut active {
                if !project::enabled(&b, key, id) {
                    sub.stop(&bus);
                }
            }
            app = id.to_owned();
            dirty = true;
        }
        if dirty {
            dirty = false;
            report_ready = true;
            if !new_target {
                bus.lock().unwrap().refresh(b.clone(), &app, source);
            }
            coverage.publish(&b, &app, upstream, &failures);
            retry.retain(|id, _| project::enabled(&b, id, &app));
            // Register all receivers before the first activate callback can publish.
            let mut launching = Vec::new();
            for (id, p) in b["items"].as_object()? {
                if !project::enabled(&b, id, &app)
                    || failures.get(id).is_some()
                    || retry.get(id).is_some_and(|(_, due)| Instant::now() < *due)
                    || active.contains_key(id)
                    || !project::observes(p)
                {
                    continue;
                }
                let (tx, rx) = mpsc::sync_channel(192);
                let feedback = Feedback::default();
                *feedback.application.lock().ok()? = app.clone();
                feedback.source.store(source, Ordering::Release);
                let port = if p["channels"].is_object() {
                    channels::Hub::join(
                        &bus,
                        id,
                        "events",
                        &app,
                        p,
                        tx.clone(),
                        channels::Owner::Observer(feedback.clone()),
                    )
                } else {
                    None
                };
                launching.push((id.clone(), tx, rx, port, feedback));
            }
            for (id, tx, rx, port, feedback) in launching {
                let live = Arc::new(std::sync::atomic::AtomicBool::new(true));
                let flag = live.clone();
                let (paths, book) = (paths.clone(), b.clone());
                let key = id.clone();
                let scope = app.clone();
                let counter = feedback.clone();
                let inbox = tx.clone();
                let peer = port.as_ref().map(channels::Port::key);
                let worker = thread::Builder::new()
                    .name(format!("observer-{key}"))
                    .spawn(move || {
                        let Some(report) =
                            Report::begin(&paths.home, &book["items"][&id], "events")
                        else {
                            return Exit::Busy;
                        };
                        let Some(mut vm) =
                            Instance::load(&paths, &book, &id, "events", &scope, report)
                        else {
                            return Exit::Failed;
                        };
                        drop(book);
                        if serve(paths, &mut vm, scope, rx, inbox, port, counter, live).is_none() {
                            if !vm.report.failed() {
                                vm.report.fail("event_failed", "entry");
                            }
                            return Exit::Failed;
                        }
                        Exit::Stopped
                    });
                let Ok(worker) = worker else {
                    failures[&key] = json!({"reason":"instance_unavailable","version":catalog::version(&b["items"][&key])});
                    coverage.publish(&b, &app, upstream, &failures);
                    continue;
                };
                active.insert(
                    key,
                    Subscriber {
                        feedback,
                        tx,
                        live: flag,
                        worker,
                        peer,
                        disconnected: false,
                        pending_view: None,
                    },
                );
            }
        }
        if report_ready {
            report_ready = false;
            let mut routes = Vec::new();
            let mut edits = json!({});
            let mut generations = json!({});
            for (id, p) in b["items"].as_object()? {
                if !project::enabled(&b, id, &app) {
                    continue;
                }
                if p["actions"].as_object().is_some_and(|a| !a.is_empty()) {
                    // Keep active tickets verifiable even while their own action is busy
                    // or its shortcut has been rebound.
                    generations[id] = catalog::generation(&b, id, &app).into();
                }
                if let Some(actions) = p["actions"].as_object()
                    && !actions.is_empty()
                    && files.available(&paths.home, &b, id)
                {
                    for (name, a) in actions {
                        if let Some(trigger) = a["trigger"].as_str()
                            && b["keys"][id]
                                .get(name)
                                .unwrap_or(&a["key"])
                                .as_str()
                                .is_some_and(|key| !key.is_empty())
                            && action_available(&paths.home, &inkflow_project_data::view::installation(p), name)
                        {
                            let needs = p["requires"].as_array();
                            let required = |key: &str| {
                                needs.is_some_and(|list| list.iter().any(|r| r == key)) as u8
                            };
                            edits[format!("{trigger}.{id}.{name}")] =
                                (required("task_view") | (required("preedit") << 1)).into();
                        }
                    }
                }
                if active.get(id).is_some_and(|s| {
                    s.running()
                        && s.peer.is_some_and(|id| bus.lock().unwrap().ready(id))
                        && !s.worker.is_finished()
                }) {
                    for name in p["channels"]["commands"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(V::as_str)
                    {
                        if b["keys"][id]
                            .get(name)
                            .unwrap_or(&p["extension"]["commands"][name]["key"])
                            .as_str()
                            .is_some_and(|v| !v.is_empty())
                        {
                            routes.push(format!("command.{id}.{name}"));
                        }
                    }
                }
            }
            let standalone = !project::has_subscribers(&b);
            let ready = json!({
                "revision": revision, "application": app, "source": source,
                "routes": routes, "standalone": standalone,
                "edits": edits, "generations": generations
            });
            if ready != last_ready {
                let mut out = io::stdout().lock();
                writeln!(out, "{ready}").ok()?;
                out.flush().ok()?;
                last_ready = ready;
            }
            if standalone {
                break;
            }
        }
        if let Some(e) = event
            && e["application"] == app
        {
            for (name, sub) in &mut active {
                if !sub.disconnected
                    && sub.running()
                    && b["items"][name]["events"]
                        .as_array()
                        .is_some_and(|l| l.contains(&e["type"]))
                {
                    let mut msg = e.clone();
                    msg["$source"] = source.into();
                    if !sub.feedback.send(&sub.tx, msg) {
                        sub.detach(&bus);
                    }
                }
            }
        }
    }
    bus.lock().unwrap().shutdown();
    for sub in active.values_mut() {
        sub.stop(&bus);
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    while active.values().any(|s| !s.worker.is_finished()) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    Some(())
}
