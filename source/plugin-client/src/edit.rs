//! A ticket is the only authority to control one private edit. The input
//! thread never owns a process, waits for startup or writes to an OS pipe.
use super::*;
use std::{collections::HashMap, fs::File, io::Read, process::Child, sync::atomic::AtomicBool};

type Target = Arc<Mutex<(u64, String)>>;
pub(super) struct Slot {
    live: Arc<AtomicBool>,
    ids: HashMap<String, String>,
    checked: HashMap<String, String>,
    claims: HashMap<String, File>,
    #[cfg(windows)]
    grants: HashMap<String, Grant>,
    offer: mpsc::SyncSender<Request>,
}
#[cfg(windows)]
struct Grant {
    cell: project::admission::Cell,
    connection: u64,
    token: u64,
    issued: Instant,
}
#[cfg(windows)]
impl Grant {
    fn claimed(&self) -> bool {
        self.token != 0 && self.cell.value() & !2 == self.token | 1
    }
    fn revoke(&mut self) {
        if self.token != 0 {
            self.cell.revoke(self.token);
            self.token = 0;
        }
    }
}
#[cfg(windows)]
impl Drop for Grant {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[cfg(windows)]
impl Slot {
    pub(super) fn revoke(&mut self) {
        for grant in self.grants.values_mut() {
            grant.revoke();
        }
    }
    pub(super) fn disconnect(&mut self, connection: u64) {
        for grant in self
            .grants
            .values_mut()
            .filter(|g| g.connection == connection)
        {
            grant.revoke();
        }
    }
    pub(super) fn retire(&self) -> bool {
        self.grants
            .values()
            .all(|g| g.token == 0 || g.cell.retire(g.token))
    }
    pub(super) fn expire(&mut self) {
        for grant in self.grants.values_mut() {
            if grant.issued.elapsed() >= Duration::from_millis(1500) {
                grant.revoke();
            }
        }
    }
    // Only one plugin connection may consume this preflighted worker.
    pub(super) fn offers(&mut self, connection: u64, keys: Vec<(String, u8)>, out: &mut String) {
        self.expire();
        if self
            .grants
            .values()
            .any(|g| g.token != 0 && g.connection != connection)
        {
            return;
        }
        for (key, caps) in keys {
            let Some(g) = self.grants.get_mut(&key) else {
                continue;
            };
            if g.claimed() {
                continue;
            }
            if g.token == 0
                || g.cell.value() != g.token
                || g.issued.elapsed() >= Duration::from_millis(750)
            {
                let Some(token) = g.cell.issue(&self.claims[&key]) else {
                    continue;
                };
                g.connection = connection;
                g.token = token;
                g.issued = Instant::now();
            }
            out.push_str(&format!("\n{caps}{key} {} {}", g.cell.name, g.token));
        }
    }
    pub(super) fn submitted(&self, connection: u64, token: u64) -> Option<(&str, bool)> {
        self.grants.iter().find_map(|(key, g)| {
            if g.connection != connection
                || g.token != token
                || token == 0
                || g.issued.elapsed() >= Duration::from_millis(1500)
            {
                return None;
            }
            let value = g.cell.value();
            (value & !2 == token | 1).then_some((key.as_str(), value & 2 != 0))
        })
    }
}
impl Slot {
    pub(super) fn supports(&self, key: &str, r: &Ready) -> bool {
        let Some(id) = key.split('.').nth(1) else {
            return false;
        };
        self.live.load(Ordering::Acquire)
            && self.claims.contains_key(key)
            && self
                .ids
                .get(id)
                .is_some_and(|g| r.generations.get(id) == Some(g))
    }
    pub(super) fn compatible(&self, r: &Ready) -> bool {
        r.edits.keys().all(|key| {
            let Some(id) = key.split('.').nth(1) else {
                return false;
            };
            self.checked.get(id) == r.generations.get(id) && self.claims.contains_key(key)
        })
    }
}

// A preview can be replaced but can never displace a draft or terminal outcome.
#[derive(Default)]
struct Updates {
    preview: Option<Vec<u8>>,
    draft: Option<Vec<u8>>,
    outcome: Option<Vec<u8>>,
    waiting: Option<Instant>,
    finished: Option<Instant>,
}
struct Request {
    source: u64,
    spec: String,
    lease: Arc<()>,
    client: std::sync::Weak<()>,
    process: u64,
    generation: String,
    id: String,
    signals: mpsc::Receiver<u8>,
    updates: Arc<Mutex<Updates>>,
    _claim: File,
    #[cfg(windows)]
    grant: Grant,
}
impl Request {
    fn publish(&self, frame: Vec<u8>) -> Option<()> {
        let mut u = self.updates.lock().ok()?;
        match frame[0] {
            1 => u.preview = Some(frame),
            2 => {
                u.preview = None;
                u.draft = Some(frame);
            }
            _ => {
                u.preview = None;
                u.finished = Some(Instant::now());
                u.outcome = Some(frame);
            }
        }
        Some(())
    }
}
pub struct Edit {
    _client: Arc<()>,
    lease: std::sync::Weak<()>,
    source: u64,
    target: Target,
    ready: Arc<Mutex<Ready>>,
    catalog: PathBuf,
    process: u64,
    id: String,
    generation: String,
    signals: mpsc::SyncSender<u8>,
    updates: Arc<Mutex<Updates>>,
    permission: Mutex<Option<Instant>>,
    hold: bool,
    released: AtomicBool,
    reviewing: AtomicBool,
}
// Read only the fixed header at the write boundary, never project data.
pub(super) fn published(path: &std::path::Path, revision: &str) -> bool {
    let mut header = [0; 74];
    File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_ok()
        && header.starts_with(b"revision=")
        && header[73] == b'\n'
        && header[9..73] == *revision.as_bytes()
}
impl Edit {
    fn current(&self) -> bool {
        self.target.lock().is_ok_and(|t| t.0 == self.source)
    }
    pub fn signal(&self, byte: u8) -> bool {
        if !self.current() {
            return false;
        }
        let byte = match byte {
            b'U' if self.hold => b'S',
            b'U' => return true,
            other => other,
        };
        match byte {
            b'S' if self.released.swap(true, Ordering::AcqRel) => return true,
            b'C' if !self.reviewing.swap(false, Ordering::AcqRel) => return false,
            b'S' | b'C' => self.signals.try_send(byte).is_ok(),
            _ => false,
        }
    }
    fn revision(&self) -> Option<String> {
        let r = self.ready.lock().ok()?;
        (r.heartbeat
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
            && r.permits(&r.active_key)
            && r.active.ptr_eq(&self.lease)
            && r.process == self.process
            && r.source == self.source
            && !r.eof
            && r.generations.get(&self.id) == Some(&self.generation))
        .then(|| r.revision.clone())
    }
    // Permit renewal for a delayed platform write. While a new publication
    // propagates, the old permit cannot match its header. A changed generation
    // permanently revokes the ticket even if the switch was turned on again.
    pub fn delivery_revision(&self) -> Option<String> {
        if !self.current()
            || self.permission.lock().ok()?.as_ref()?.elapsed() >= Duration::from_secs(30)
        {
            return None;
        }
        self.revision()
    }
    pub fn authorize(&self) -> bool {
        self.delivery_revision()
            .is_some_and(|rev| published(&self.catalog, &rev))
            && self
                .permission
                .lock()
                .is_ok_and(|mut grant| grant.take().is_some())
    }
    pub fn poll(&self) -> Option<Vec<u8>> {
        if !self.current() {
            return None;
        }
        let Some(rev) = self.revision() else {
            return Some(Display::default().frame(4));
        };
        let mut u = self.updates.lock().ok()?;
        if let Some(frame) = u.outcome.as_ref() {
            if frame[0] == 3 {
                let finished = u.finished?;
                if finished.elapsed() >= Duration::from_secs(30) {
                    return None;
                }
                if !published(&self.catalog, &rev) {
                    let since = u.waiting.get_or_insert_with(Instant::now);
                    return (since.elapsed() < Duration::from_secs(5)).then(Vec::new);
                }
                *self.permission.lock().ok()? = Some(finished);
            }
            return u.outcome.take();
        }
        if self.lease.strong_count() == 0 {
            return None;
        }
        if let Some(frame) = u.draft.take() {
            self.reviewing.store(true, Ordering::Release);
            return Some(frame);
        }
        Some(u.preview.take().unwrap_or_default())
    }
}
pub(super) fn available<'a>(r: &Ready, spec: &'a str) -> Option<&'a str> {
    if spec.len() > 512 || spec.chars().any(char::is_control) {
        return None;
    }
    let (flags, route) = spec.split_once(' ')?;
    let (view, bits) = flags.split_at_checked(flags.len().checked_sub(2)?)?;
    if !matches!(view, "rune" | "auxiliary") || !bits.bytes().all(|b| matches!(b, b'0' | b'1')) {
        return None;
    }
    let caps = (view == "rune") as u8 | ((bits.starts_with('1') as u8) << 1);
    let key = route.split_once('/')?.0;
    if !r.permits(key) {
        return None;
    }
    let needs = *r.edits.get(key)?;
    (r.active.strong_count() == 0 && caps & needs == needs && r.slot.as_ref()?.supports(key, r))
        .then_some(key)
}
pub(super) fn assign(events: &Events, r: &mut Ready, spec: &str, source: u64) -> Option<Edit> {
    let key = available(r, spec)?;
    let id = key.split('.').nth(1)?;
    let generation = r.generations.get(id)?.clone();
    // On Windows the submission word already excludes programmatic starts.
    #[cfg(not(windows))]
    r.slot.as_ref()?.claims.get(key)?.try_lock().ok()?;
    let mut slot = r.slot.take()?;
    let claim = slot.claims.remove(key)?;
    let (signals, rx) = mpsc::sync_channel(2);
    let updates = Arc::new(Mutex::new(Updates::default()));
    let client = Arc::new(());
    let lease = Arc::new(());
    let serial = Arc::downgrade(&lease);
    slot.offer
        .try_send(Request {
            source,
            spec: spec.into(),
            lease,
            client: Arc::downgrade(&client),
            process: r.process,
            generation: generation.clone(),
            id: id.to_owned(),
            signals: rx,
            updates: updates.clone(),
            _claim: claim,
            #[cfg(windows)]
            grant: slot.grants.remove(key)?,
        })
        .ok()?;
    r.active_key = key.to_owned();
    r.active = serial.clone();
    Some(Edit {
        _client: client,
        lease: serial,
        source,
        target: events.target.clone(),
        ready: events.ready.clone(),
        catalog: events.catalog.clone(),
        process: r.process,
        id: id.to_owned(),
        generation,
        signals,
        updates,
        permission: Mutex::new(None),
        hold: key.starts_with("hold."),
        released: AtomicBool::new(key.starts_with("press.")),
        reviewing: AtomicBool::new(false),
    })
}
// The frontend receives a display snapshot, never the private process protocol.
// Fields are UTF-8, NUL-separated. Only Draft transfers ownership of the text.
#[derive(Default)]
struct Display {
    level: u8,
    alternatives: Vec<String>,
    view: String,
    hint: String,
    preedit: String,
    text: String,
}
impl Display {
    fn frame(&self, kind: u8) -> Vec<u8> {
        let mut bytes = vec![kind, self.level];
        for field in [&self.view, &self.hint, &self.preedit, &self.text] {
            bytes.extend(field.as_bytes());
            bytes.push(0);
        }
        if kind == 2 {
            for item in &self.alternatives {
                bytes.extend(item.as_bytes());
                bytes.push(0);
            }
        }
        bytes
    }
}
struct Private(Child);
impl Drop for Private {
    fn drop(&mut self) {
        self.0.stdin.take();
        // EOF lets the host release device leases and write diagnostics.
        for _ in 0..60 {
            if matches!(self.0.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
pub(super) fn prepare(
    exe: &std::path::Path,
    home: PathBuf,
    replacing: bool,
    revision: String,
    state: Arc<Mutex<Ready>>,
    target: Target,
) -> Option<thread::JoinHandle<()>> {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    thread::Builder::new()
        .name("plugin-edit".into())
        .spawn(move || {
            let _ = serve(&mut cmd, home, replacing, revision, state, target);
        })
        .ok()
}
fn serve(
    cmd: &mut Command,
    home: PathBuf,
    replacing: bool,
    revision: String,
    state: Arc<Mutex<Ready>>,
    target: Target,
) -> Option<()> {
    let (app, edits, generations) = {
        let r = state.lock().ok()?;
        if r.revision != revision || r.edits.is_empty() || r.source == 0 {
            return None;
        }
        (
            r.application.clone(),
            r.edits.clone(),
            r.generations.clone(),
        )
    };
    let candidates: HashMap<_, _> = edits
        .keys()
        .filter_map(|k| {
            let id = k.split('.').nth(1)?;
            Some((id, generations.get(id)?))
        })
        .collect();
    let hello = serde_json::json!({"application":app,"candidates":candidates});
    let mut worker = Private(
        cmd.arg("--edit")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?,
    );
    #[cfg(unix)]
    if !protect_writer() {
        return None;
    }
    writeln!(worker.0.stdin.as_mut()?, "{hello}").ok()?;
    let mut output = BufReader::new(worker.0.stdout.take()?);
    let (tx, lines) = mpsc::sync_channel(64);
    let live = Arc::new(AtomicBool::new(true));
    let on_exit = live.clone();
    #[cfg(windows)]
    let on_close = state.clone();
    thread::Builder::new()
        .spawn(move || {
            let mut limit = project::PROJECT_LIMIT;
            loop {
                let mut buf = Vec::new();
                if Read::by_ref(&mut output)
                    .take(limit)
                    .read_until(b'\n', &mut buf)
                    .is_err()
                    || buf.last() != Some(&b'\n')
                    || tx.send(buf).is_err()
                {
                    break;
                }
                limit = 8195;
            }
            on_exit.store(false, Ordering::Release);
            #[cfg(windows)]
            if let Ok(mut ready) = on_close.lock()
                && let Some(slot) = &mut ready.slot
                && Arc::ptr_eq(&on_exit, &slot.live)
            {
                slot.revoke();
            }
        })
        .ok()?;
    let ids = serde_json::from_slice(&lines.recv_timeout(Duration::from_secs(10)).ok()?).ok()?;
    let mut claims = HashMap::new();
    for key in edits.keys() {
        let mut fields = key.split('.');
        let id = fields.nth(1)?;
        let name = fields.next()?;
        if let Some(f) = project::action_claim(&home, id, name) {
            claims.insert(key.clone(), f);
        }
    }
    #[cfg(windows)]
    let grants = claims
        .keys()
        .filter_map(|key| {
            let mut parts = key.split('.');
            let cell = project::admission::Cell::open(&home, parts.nth(1)?, parts.next()?)?;
            Some((
                key.clone(),
                Grant {
                    cell,
                    connection: 0,
                    token: 0,
                    issued: Instant::now(),
                },
            ))
        })
        .collect();
    let (offer, rx) = mpsc::sync_channel(1);
    {
        let mut r = state.lock().ok()?;
        // A concurrent key may already have taken the old slot. Never
        // publish a second worker alongside an assigned task.
        if r.slot.is_some() != replacing
            || r.edits != edits
            || r.generations != generations
            || r.eof
            || r.source == 0
            || worker.0.try_wait().ok()?.is_some()
        {
            return None;
        }
        #[cfg(windows)]
        if r.slot.as_ref().is_some_and(|s| !s.retire()) {
            return None;
        }
        r.slot = Some(Slot {
            live,
            ids,
            checked: generations,
            claims,
            #[cfg(windows)]
            grants,
            offer,
        });
    }
    let req = loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(req) => break req,
            Err(mpsc::RecvTimeoutError::Timeout) if worker.0.try_wait().ok()?.is_none() => continue,
            _ => return None,
        }
    };
    // Keep admission until the process has been reaped, even on cancellation.
    let mut worker = worker;
    // A live UI ticket is only a cancellation handle. The worker alone owns
    // admission, including while the child is being reaped.
    let valid = || {
        req.client.strong_count() != 0
            && target.lock().is_ok_and(|t| t.0 == req.source)
            && state.lock().is_ok_and(|r| {
                r.process == req.process
                    && !r.eof
                    && r.source == req.source
                    && std::ptr::eq(r.active.as_ptr(), Arc::as_ptr(&req.lease))
                    && r.generations.get(&req.id) == Some(&req.generation)
            })
    };
    #[cfg(windows)]
    {
        // A losing caller or diagnostic reader may still be closing its file.
        // Convert the *already exclusive* submission to the long-lived file
        // lock on this worker. Never wait while holding Ready or on TSF.
        while let Err(error) = req._claim.try_lock() {
            if !matches!(error, std::fs::TryLockError::WouldBlock)
                || !valid()
                || !req.grant.claimed()
                || req.grant.issued.elapsed() >= Duration::from_millis(1500)
            {
                return None;
            }
            thread::sleep(Duration::from_millis(1));
        }
        if !req.grant.claimed() || req.grant.issued.elapsed() >= Duration::from_millis(1500) {
            return None;
        }
        req.grant.cell.revoke(req.grant.token);
    }
    let input = worker.0.stdin.as_mut()?;
    if !valid() {
        return None;
    }
    writeln!(input, "{}", req.spec).ok()?;
    enum Phase {
        Active,
        Released,
        Review,
        Confirmed,
    }
    use Phase::*;
    let mut display = Display::default();
    let press = req.spec.split_once(' ')?.1.starts_with("press.");
    if press {
        input.write_all(b"S").ok()?;
    }
    let mut phase = if press { Released } else { Active };
    let mut deadline = Instant::now() + Duration::from_secs(if press { 25 } else { 120 });
    while Instant::now() < deadline {
        let signal = req.signals.recv_timeout(Duration::from_millis(5));
        if !valid() {
            return None;
        }
        match signal {
            Ok(b'S') if matches!(phase, Active) => {
                input.write_all(b"S").ok()?;
                phase = Released;
                deadline = Instant::now() + Duration::from_secs(25);
            }
            Ok(b'C') if matches!(phase, Review) => {
                input.write_all(b"C").ok()?;
                phase = Confirmed;
                deadline = Instant::now() + Duration::from_secs(2);
            }
            Ok(b'S') => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            _ => return None,
        }
        for _ in 0..64 {
            let line = match lines.try_recv() {
                Ok(line) if (2..=8194).contains(&line.len()) => line,
                Err(mpsc::TryRecvError::Empty) => break,
                _ => return None,
            };
            let text = std::str::from_utf8(&line[1..line.len() - 1]).ok()?;
            if text.chars().any(char::is_control) {
                return None;
            }
            let kind = match line[0] {
                b'K' if matches!(phase, Released)
                    && display.alternatives.len() < 8
                    && !text.is_empty() =>
                {
                    display.alternatives.push(text.to_owned());
                    continue;
                }
                b'V' if matches!(phase, Released) => {
                    if text.len()
                        + display
                            .alternatives
                            .iter()
                            .map(|s| s.len() + 1)
                            .sum::<usize>()
                        > 8192
                    {
                        return None;
                    }
                    phase = Review;
                    deadline = Instant::now() + Duration::from_secs(300);
                    display.level = 0;
                    display.preedit.clear();
                    display.text = text.into();
                    2
                }
                b'D' if matches!(phase, Released | Confirmed) => {
                    display.text = text.into();
                    return req.publish(display.frame(3));
                }
                b'X' => return req.publish(display.frame(4)),
                b'A' => {
                    display.view = text.into();
                    1
                }
                b'I' => {
                    display.hint = text.into();
                    1
                }
                b'L' => {
                    display.level = text.parse::<u8>().ok().filter(|v| *v <= 100)?;
                    1
                }
                b'O' => {
                    display.text = text.into();
                    1
                }
                b'P' => {
                    display.preedit = text.into();
                    1
                }
                _ => return None,
            };
            req.publish(display.frame(kind))?;
        }
    }
    None
}
