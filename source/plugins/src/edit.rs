// The native caller owns focus, the editor and the last write. This worker can
// only reply on that caller's private channel. EOF cancels all child work.
use super::*;
use std::{
    io::{BufRead, BufReader, Read},
    sync::{
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
enum Packet {
    Frame(V),
    Block(Audio),
    Failed,
}
fn write_editor(kind: char, text: &str) -> Option<()> {
    if text.len() > 8192 || text.chars().any(char::is_control) {
        return None;
    }
    let mut w = io::stdout().lock();
    writeln!(w, "{kind}{text}").ok()?;
    w.flush().ok()
}
// The client may destroy this process as soon as it reads a terminal
// reply. Persist the last status before acknowledging, never from a late Drop.
fn finish(vm: &mut Instance, kind: char, text: &str) -> Option<(char, String)> {
    vm.providers.clear();
    vm.native.clear();
    vm.save()?;
    vm.report.phase("stopped");
    Some((kind, text.into()))
}
fn read_audio(mut r: impl BufRead, tx: &mpsc::SyncSender<Packet>) -> Option<()> {
    loop {
        let mut header = String::new();
        r.read_line(&mut header).ok()?;
        let (kind, data) = header.split_at_checked(1)?;
        let v: V = serde_json::from_str(data).ok()?;
        match kind {
            "P" | "D" => {
                tx.send(Packet::Frame(v)).ok()?;
                if kind == "D" {
                    return Some(());
                }
            }
            "A" => {
                let size = usize::try_from(v["size"].as_u64()?).ok()?;
                if size > 48 << 20 {
                    return None;
                }
                let mut bytes = vec![0; size];
                r.read_exact(&mut bytes).ok()?;
                let format = match v["format"].as_str()? {
                    "wav" => "wav",
                    "pcm16" => "pcm16",
                    "float32" => "float32",
                    _ => return None,
                };
                tx.send(Packet::Block(Audio {
                    format,
                    bytes,
                    index: v["index"].as_u64()? as u32,
                    sample_rate: v["rate"].as_u64()? as u32,
                    samples: v["samples"].as_u64()? as usize,
                }))
                .ok()?;
            }
            _ => return None,
        }
    }
}
struct Device(std::process::Child, #[allow(dead_code)] std::fs::File);
impl Drop for Device {
    fn drop(&mut self) {
        self.0.stdin.take();
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if matches!(self.0.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn open(
    paths: &Paths,
    report: &mut Report,
    plan: &V,
    tx: mpsc::SyncSender<Packet>,
) -> Option<Device> {
    let workers=std::env::current_exe().ok()?.with_file_name("workers");
    if !inkflow_project_data::voice::available_at(&workers){
        report.error("voice_required","device");
        return None;
    }
    std::fs::create_dir_all(&paths.work).ok()?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(paths.work.join("microphone.lock"))
        .ok()?;
    lock.try_lock().ok().or_else(|| {
        report.error("device_busy", "microphone");
        report.phase("failed");
        None
    })?;
    report.phase("opening_device");
    let mut device = Device(
        command(if cfg!(windows) {
            "workers\\InkFlow-Voice.exe"
        } else {
            "workers/inkflow-voice"
        })?
        .spawn()
        .ok()?,
        lock,
    );
    let out = device.0.stdout.take()?;
    writeln!(device.0.stdin.as_mut()?, "{plan}").ok()?;
    thread::spawn(move || {
        if read_audio(BufReader::new(out), &tx).is_none() {
            let _ = tx.send(Packet::Failed);
        }
    });
    report.phase("capturing");
    Some(device)
}
pub(super) fn run(paths: Paths) -> Option<()> {
    // Preflight before granting a ticket. No lease, microphone or editor until assignment.
    let mut hello = String::new();
    io::stdin().read_line(&mut hello).ok()?;
    let request: V = serde_json::from_str(&hello).ok()?;
    let application = request["application"].as_str()?;
    let mut ready = std::collections::HashMap::new();
    for (id, generation) in request["candidates"].as_object()? {
        let Some(book) = project::target(&paths.home, None, id) else {
            continue;
        };
        if catalog::generation(&book, id, application) != *generation {
            continue;
        }
        let p = &book["items"][id];
        if project::enabled(&book, id, application)
            && let Ok(program) = project::source(&paths.home, p)
            && inkflow_plugins::prepare(&program).is_ok()
            && inkflow_services::jobs(&program).is_some()
        {
            ready.insert(id.as_str(), generation.as_str()?);
        }
    }
    writeln!(io::stdout(), "{}", json!(ready)).ok()?;
    io::stdout().flush().ok()?;
    let mut route = String::new();
    if io::stdin().read_line(&mut route).ok()? == 0 {
        return Some(());
    }
    let (flags, binding) = route.trim_end().split_once(' ')?;
    let (view, bits) = flags.split_at_checked(flags.len().checked_sub(2)?)?;
    if !matches!(view, "rune" | "auxiliary") || !bits.bytes().all(|b| matches!(b, b'0' | b'1')) {
        return None;
    }
    let target = json!({
        "view":view, "preedit":bits.starts_with('1'),
        "position":if bits.ends_with('1') {"verified"} else {"unknown"}
    });
    let (key, target_scope) = binding.split_once('/')?;
    let (app, revision) = target_scope.split_once('/')?;
    let mut parts = key.split('.');
    let (trigger, id, name) = (parts.next()?, parts.next()?, parts.next()?);
    if !project::digest_id(revision)
        || !ready.contains_key(id)
        || parts.next().is_some()
        || !project::valid_id(name)
    {
        return None;
    }
    let (kind, text) = execute(
        &paths,
        id,
        name,
        trigger,
        app,
        target,
        None,
        ready.get(id).copied(),
    )?;
    write_editor(kind, &text)
}

// A programmatic action borrows neither a key nor an editor. It runs the same
// capture, job and socket loop, but its terminal value goes to the caller.
#[derive(Clone, Default)]
pub(super) struct Control(Arc<AtomicU8>);
impl Control {
    pub fn finish(&self) {
        let _ = self
            .0
            .compare_exchange(0, b'S', Ordering::Release, Ordering::Relaxed);
    }
    pub fn cancel(&self) {
        self.0.store(b'X', Ordering::Release);
    }
}
struct Call {
    bus: channels::Bus,
    control: Control,
    input: V,
    book: Arc<V>,
}
pub(super) fn invoke(
    paths: Arc<Paths>,
    book: Arc<V>,
    app: String,
    id: String,
    input: V,
    bus: channels::Bus,
) -> Option<Control> {
    let control = Control::default();
    let call = Call {
        bus: bus.clone(),
        control: control.clone(),
        input: input.clone(),
        book: book.clone(),
    };
    let ticket = input["request"].as_u64()?;
    let name = input["name"].as_str()?.to_owned();
    let claim = project::action_claim(&paths.home, &id, &name)?;
    claim.try_lock().ok()?;
    #[cfg(windows)]
    project::admission::Cell::open(&paths.home, &id, &name)?.withdraw_idle()?;
    let trigger = book["items"][&id]["actions"][&name]["trigger"]
        .as_str()?
        .to_owned();
    if trigger == "press" {
        control.finish()
    }
    thread::Builder::new()
        .name("plugin-action".into())
        .spawn(move || {
            let result = match execute(
                &paths,
                &id,
                &name,
                &trigger,
                &app,
                V::Null,
                Some(call),
                None,
            ) {
                Some(('D' | 'V', value)) => Ok(V::String(value)),
                Some(('X', _)) => Err("cancelled"),
                _ => Err("action_failed"),
            };
            drop(claim);
            bus.lock().unwrap().complete(ticket, result);
        })
        .ok()?;
    Some(control)
}
fn execute(
    paths: &Paths,
    id: &str,
    name: &str,
    trigger: &str,
    app: &str,
    target: V,
    call: Option<Call>,
    generation: Option<&str>,
) -> Option<(char, String)> {
    let mut seen = paths.catalog_stamp();
    let book = project::target(&paths.home, None, id)?;
    let source = &book["items"][id];
    if !project::enabled(&book, id, app)
        || generation.is_some_and(|g| g != catalog::generation(&book, id, app))
        || source["actions"][name]["trigger"] != trigger
        || call.as_ref().is_some_and(|c| {
            source["actions"][name].get("scope").is_some()
                || source["actions"][name]["callable"] != true
                || catalog::changed(&c.book, &book, id, app)
                || c.control.0.load(Ordering::Acquire) == b'X'
        })
    {
        return None;
    }
    let scope = format!("action-{name}");
    let mut instance = Instance::new(paths, &book, id, &scope, app)?;
    let rune = target["view"] == "rune";
    if call.is_none() {
        for required in source["requires"].as_array().into_iter().flatten() {
            let missing = match required.as_str()? {
                "task_view" => !rune,
                "preedit" => target["preedit"] != true,
                _ => false,
            };
            if missing {
                instance
                    .report
                    .error("target_unavailable", required.as_str()?);
                return finish(&mut instance, 'X', "");
            }
        }
    }
    let (tx, rx) = mpsc::sync_channel(32);
    // A full capture queue must never delay key-up or cancellation.
    let control = call.as_ref().map(|c| c.control.clone()).unwrap_or_default();
    let (confirm_tx, confirm_rx) = mpsc::sync_channel(1);
    let (send, messages) = mpsc::sync_channel(128);
    let mut local_port = None;
    let mut remote = None;
    if let Some(c) = &call {
        local_port = Some(channels::Hub::join(
            &c.bus,
            id,
            &scope,
            app,
            source,
            send,
            channels::Owner::Task(c.input["request"].as_u64()?),
        )?);
    } else {
        if source["channels"].is_object() {
            remote = local::Remote::connect(paths, source, name, app, send);
            if remote.is_none() {
                instance.failure =
                    Some(json!({"type":"channel.failed","reason":"peer_unavailable"}));
            }
        }
        let keys = control.clone();
        thread::spawn(move || {
            for c in io::stdin().lock().bytes() {
                match c {
                    Ok(b'S') => keys.finish(),
                    Ok(b'C') => {
                        let _ = confirm_tx.try_send(());
                    }
                    _ => break,
                }
            }
            keys.cancel();
        });
    }
    let line = |kind, text: &str| {
        if call.is_some() {
            Some(())
        } else {
            write_editor(kind, text)
        }
    };
    let valid = || {
        project::target(&paths.home, None, id)
            .is_some_and(|b| !catalog::changed(&book, &b, id, app))
    };
    let mut showing = false;
    let mut checked = Instant::now();
    let mut device = None::<Device>;
    let mut audio = None;
    let mut job = None::<(Job, String, Option<u32>)>;
    let mut event = Some(
        json!({"type":"action","edge":"press","name":name,"trigger":trigger,"application":app,"target":target}),
    );
    if let Some(c) = &call {
        let e = event.as_mut()?;
        e["from"] = c.input["from"].clone();
        e["input"] = c.input["input"].clone();
    }
    let mut stopped = false;
    let mut ended = false;
    let mut confirm = false;
    let mut waiting = None::<V>;
    let mut last_was_socket = false;
    let mut delayed = None;
    loop {
        let signal = control.0.load(Ordering::Acquire);
        if signal == b'X' {
            return None;
        }
        if signal == b'S' && !stopped && event.as_ref().is_none_or(|e| e["edge"] != "press") {
            stopped = true;
            if let Some(d) = &mut device {
                d.0.stdin.as_mut()?.write_all(b"S").ok()?;
            }
        }
        if stopped && !ended && event.is_none() && job.is_none() && delayed.is_none() {
            ended = true;
            if waiting.is_none() {
                event = Some(
                    json!({"type":"action","edge":"release","name":name,"trigger":trigger,"target":target}),
                );
            }
        }
        if checked.elapsed() >= Duration::from_millis(200) {
            if let Some(port) = &local_port {
                instance.set_application(paths, &port.application());
            }
            instance.report.surfaces(instance.native.frame_status());
            let current = paths.catalog_stamp();
            if current != seen {
                instance.refresh_providers(paths, false);
                let b = project::target(&paths.home, None, id)?;
                if catalog::changed(&book, &b, id, app) {
                    instance.report.error("stale_target", name);
                    return finish(&mut instance, 'X', "");
                }
                let source = &b["items"][id];
                if instance.source["views"]["task"] != source["views"]["task"] {
                    instance.source = source.clone();
                    instance.report.update(source);
                    if showing {
                        let key = if source["views"]["task"].is_object() {
                            instance.native.view(project::view_id(source, "task"))
                        } else {
                            String::new()
                        };
                        line('A', &key)?;
                    }
                }
            }
            seen = current;
            checked = Instant::now();
        }
        if let Some(e) = event.take() {
            let r = instance.event(e)?;
            if let Some(msg) = channels::output(&r) {
                if let Some(port) = &local_port {
                    port.send(&msg, None, None)
                } else if let Some(link) = &mut remote {
                    if link.send(&msg).is_err() {
                        instance.report.error("peer_unavailable", "channels");
                    }
                } else {
                    instance.report.error("peer_unavailable", "channels");
                }
            }
            instance.dispatch_socket(&paths.work, &r, &mut audio);
            if rune && r["view"] == "task" && instance.source["views"]["task"].is_object() {
                showing = true;
                line(
                    'A',
                    &instance
                        .native
                        .view(project::view_id(&instance.source, "task")),
                )?;
            }
            // Intermediate output has two independent destinations. In particular,
            // the terminal edit's text must never briefly become a preedit.
            for (field, tag) in [("overlay", 'O'), ("preedit", 'P')] {
                if let Some(value) = r.get(field) {
                    if tag == 'P' && call.is_none() && target["preedit"] != true && value != "" {
                        instance.report.error("target_unavailable", field);
                        return finish(&mut instance, 'X', "");
                    }
                    line(tag, value.as_str()?)?;
                }
            }
            if let Some(level) = r["level"].as_u64() {
                line('L', &level.min(100).to_string())?;
            }
            if let Some(plan) = r.get("capture") {
                if device.is_some() || stopped {
                    return None;
                }
                device = Some(open(paths, &mut instance.report, plan, tx.clone()).or_else(
                    || {
                        instance.report.device_failure();
                        None
                    },
                )?);
            }
            if let Some(request) = r.get("job") {
                if job.is_some() {
                    return None;
                }
                if let Some(port) = &local_port {
                    instance.set_application(paths, &port.application());
                }
                let index = audio.as_ref().map(|a: &Audio| a.index);
                job = Some((
                    instance.start(paths, request, audio.take())?,
                    request["name"].as_str()?.to_owned(),
                    index,
                ));
            }
            if r["edit"] == "cancel" {
                return finish(&mut instance, 'X', "");
            }
            if r.get("edit").is_some() {
                waiting = Some(r);
            }
        }
        if ended && let Some(r) = waiting.take() {
            if !valid() || control.0.load(Ordering::Acquire) == b'X' {
                return finish(&mut instance, 'X', "");
            }
            match r["edit"].as_str()? {
                "commit" => return finish(&mut instance, 'D', r["text"].as_str()?),
                "review" if call.is_some() => {
                    return finish(&mut instance, 'V', r["text"].as_str()?);
                }
                "review" => {
                    line('I', r["hint"].as_str().unwrap_or_default())?;
                    let text = r["text"].as_str()?;
                    if let Some(options) = r.get("alternatives") {
                        let rows = options.as_array().filter(|v| v.len() <= 8)?;
                        let mut size = text.len();
                        for row in rows {
                            let proposal = row.as_str().filter(|v| !v.is_empty())?;
                            size = size.checked_add(proposal.len() + 1)?;
                            if size > 8192 {
                                return None;
                            }
                            line('K', proposal)?;
                        }
                    }
                    line('V', text)?;
                    instance.report.phase("review");
                    confirm = true;
                }
                _ => return None,
            }
        }
        if confirm {
            if confirm_rx.recv_timeout(Duration::from_millis(50)).is_ok()
                && valid()
                && control.0.load(Ordering::Acquire) != b'X'
            {
                return finish(&mut instance, 'D', "");
            }
            continue;
        }
        if let Some((pending, name, index)) = &job {
            instance.refresh_providers(paths, false);
            if let Some(res) = pending.take() {
                event = Some(match res {
                    Ok(body) => json!({"type":"job.done","name":name,"index":index,"body":body}),
                    Err(reason) => {
                        json!({"type":"job.failed","name":name,"index":index,"reason":reason})
                    }
                });
                job = None;
                continue;
            }
            if let Some(body) = pending.progress() {
                event = Some(json!({"type":"job.progress","name":name,"index":index,"body":body}));
                continue;
            }
        }
        if !last_was_socket
            && let Some(e) = messages.try_recv().ok().or_else(|| instance.incoming())
        {
            last_was_socket = true;
            event = Some(e);
            continue;
        }
        last_was_socket = false;
        if job.is_some() && delayed.is_some() {
            thread::sleep(Duration::from_millis(8));
            continue;
        }
        let packet = if let Some(v) = delayed.take() {
            v
        } else {
            match rx.recv_timeout(Duration::from_millis(12)) {
                Ok(v) => v,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return None,
            }
        };
        match packet {
            Packet::Failed => {
                instance.report.error("capture_failed", "device");
                instance.report.phase("failed");
                return None;
            }
            Packet::Frame(v) if v["type"] == "audio.end" && job.is_some() => {
                delayed = Some(Packet::Frame(v))
            }
            Packet::Frame(v) => {
                if v["type"] == "audio.end" {
                    device.take();
                    instance.report.phase("running");
                }
                event = Some(v);
            }
            Packet::Block(a) if job.is_some() => delayed = Some(Packet::Block(a)),
            Packet::Block(a) => {
                event = Some(
                    json!({"type":"audio.block","format":a.format,"index":a.index,"samples":a.samples,"sampleRate":a.sample_rate}),
                );
                audio = Some(a);
            }
        }
    }
}
