//! A compiled, stateless algorithm. Each call receives only a bounded snapshot.
//! No std modules, plugin process, editor handle, path, clock or host RPC.
use psychoscript::{DisabledRandom, FixedClock, HostFunction, HostValue, Limits, Runtime};
use serde::Deserialize;
use serde_json::Value;

use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, SyncSender},
};
use std::time::{Duration, Instant};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const BUDGET: Duration = Duration::from_millis(6);
pub struct Module {
    // Keep the scheme's script semantics (including learning and auto-commit
    // restrictions) even when this composition has no working process.
    runner: Option<Arc<Runner>>,
}
struct Request {
    data: Value,
    raw: String,
    start: usize,
    table: Arc<crate::config::Table>,
    index: Option<Arc<crate::index::Index>>,
    deadline: Instant,
    reply: SyncSender<Option<Output>>,
}
impl Request {
    fn prepare(&mut self) -> Option<()> {
        self.data["matches"] = Value::Array(self.matches(self.raw.get(self.start..)?, 16));
        let mut slices = Vec::new();
        if self.index.is_some() || !self.table.is_empty() {
            // Reserve eight lookups and sixteen hits for script-directed spans.
            for (start, _) in self.raw.char_indices().rev().take(24) {
                if start < self.start || self.raw.len() - start > 64 {
                    break;
                }
                if Instant::now() >= self.deadline {
                    return None;
                }
                let matches = self.matches(&self.raw[start..], 2);
                if !matches.is_empty() {
                    slices.push(
                        serde_json::json!({"start":start,"end":self.raw.len(),"matches":matches}),
                    );
                    if slices.len() == 8 {
                        break;
                    }
                }
            }
        }
        self.data["slices"] = Value::Array(slices);
        Some(())
    }
    fn response(&self, input: &mut impl Write, output: &mut impl Read) -> Option<Value> {
        let mut hits = 16;
        for n in 0..=8 {
            let bytes = read_packet(output).ok()?;
            if Instant::now() >= self.deadline || bytes.len() > 24576 {
                return None;
            }
            if !bytes.starts_with(b"?") {
                return serde_json::from_slice(&bytes).ok();
            }
            let [b'?', a, b, c, d] = bytes[..] else {
                return None;
            };
            let start = u16::from_le_bytes([a, b]) as usize;
            let end = u16::from_le_bytes([c, d]) as usize;
            if n == 8
                || hits == 0
                || start < self.start
                || start >= end
                || end - start > 64
                || !boundary(&self.raw, start)
                || !boundary(&self.raw, end)
            {
                return None;
            }
            let rows = self.matches(&self.raw[start..end], hits.min(4));
            if Instant::now() >= self.deadline {
                return None;
            }
            hits -= rows.len();
            write_packet(input, &serde_json::to_vec(&rows).ok()?).ok()?;
        }
        None
    }
    fn matches(&self, query: &str, limit: usize) -> Vec<Value> {
        let mut found = Vec::new();
        if query.len() <= 64 && !query.is_empty() {
            for (text, score) in self.table.get(query).into_iter().flatten().take(limit) {
                found.push(serde_json::json!({"text":text,"score":score}));
            }
            if let Some(index) = &self.index
                && Instant::now() < self.deadline
            {
                index.ranked_until(
                    query,
                    limit - found.len(),
                    Some(self.deadline),
                    |text, score| found.push(serde_json::json!({"text":text,"score":score})),
                );
            }
        }
        found
    }
}

#[derive(Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Output {
    pub native: bool,
    pub delegate: Option<String>,
    pub accept: Option<Vec<bool>>,
    pub tokens: Option<Vec<Segment>>,
    pub token_mode: Option<String>,
    pub paths: Option<Vec<Vec<usize>>>,
    // A restored edit snapshot must resolve edge ids on its original graph.
    #[serde(skip)]
    pub frozen: Option<std::sync::Arc<Vec<Vec<crate::Lexeme>>>>,
    pub transitions: Vec<(usize, usize, f64)>,
    pub edges: Vec<Edge>,
    pub weights: std::collections::BTreeMap<String, f64>,
    pub state: Value,
    pub composing: Option<bool>,
    pub raw: Option<String>,
    pub caret: Option<usize>,
    pub order: Option<Vec<usize>>,
    pub stops: Option<Vec<usize>>,
    pub reject: bool,
    pub display: Option<String>,
    pub cursor: Option<usize>,
    pub anchor: Option<usize>,
    pub alignment: Option<Vec<[usize; 2]>>,
    pub continuation: String,
    pub commit: Option<String>,
    pub items: Option<Vec<Item>>,
    pub status: String,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Item {
    pub tag: Option<String>,
    pub text: String,
    pub end: Option<usize>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub score: f64,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Segment {
    pub start: usize,
    pub end: usize,
    pub reading: String,
    #[serde(default)]
    pub cost: f64,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edge {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub score: f64,
}
static WORKERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct Permit;
impl Drop for Permit {
    fn drop(&mut self) {
        WORKERS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}
fn sandbox(ms: u64) -> Runtime {
    Runtime::make()
        .clock(FixedClock::utc(0.))
        .random(DisabledRandom::new("unavailable"))
        .limits(Limits {
            timeout_ms: Some(ms),
            max_steps: Some(25_000),
            max_source_bytes: Some(32768),
            max_output_bytes: Some(32768),
            max_result_bytes: Some(24576),
            max_value_depth: Some(12),
            max_heap_bytes: Some(2 << 20),
            ..Default::default()
        })
}
const BOOT: Duration = Duration::from_secs(2);
const PACKET: usize = 65536;

fn write_packet(w: &mut impl Write, data: &[u8]) -> io::Result<()> {
    if data.len() > PACKET {
        return Err(io::ErrorKind::InvalidData.into());
    }
    w.write_all(&(data.len() as u32).to_le_bytes())?;
    w.write_all(data)?;
    w.flush()
}
fn read_packet(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    r.read_exact(&mut length)?;
    let n = u32::from_le_bytes(length) as usize;
    if n > PACKET {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; n];
    r.read_exact(&mut data)?;
    Ok(data)
}

fn check_source(code: &str) -> Result<(), &'static str> {
    if code.is_empty() || code.len() > 32768 {
        return Err("module_size");
    }
    if code
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$')
        .any(|token| matches!(token, "import" | "require"))
    {
        return Err("module_import_forbidden");
    }
    Ok(())
}

// Private stdin/stdout protocol of the installed dictionary executable. No paths,
// project permissions or plugin services are passed to the interpreter.
fn lookup(args: &[HostValue]) -> HostValue {
    let offset = |v: f64| {
        if (0.0..=512.0).contains(&v) && v.fract() == 0.0 {
            v as u16
        } else {
            u16::MAX
        }
    };
    let (start, end) = match args {
        [HostValue::Number(a), HostValue::Number(b)] => (offset(*a), offset(*b)),
        _ => (u16::MAX, u16::MAX),
    };
    let [a, b] = start.to_le_bytes();
    let [c, d] = end.to_le_bytes();
    // Invalid or over-budget queries close the whole event, even if the
    // script tries to catch an error and return a different result.
    let response = write_packet(&mut io::stdout(), &[b'?', a, b, c, d])
        .and_then(|_| read_packet(&mut io::stdin()));
    match response
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    {
        Some(rows) => HostValue::from_json(&rows),
        None => HostValue::Undefined,
    }
}
pub fn worker() -> io::Result<()> {
    let (mut reader, mut writer) = (io::stdin(), io::stdout());
    let source =
        String::from_utf8(read_packet(&mut reader)?).map_err(|_| io::ErrorKind::InvalidData)?;
    check_source(&source).map_err(|_| io::ErrorKind::InvalidData)?;
    let compiled = sandbox(4)
        .compile(&source)
        .map_err(|_| io::ErrorKind::InvalidData)?;
    write_packet(&mut writer, b"ready")?;
    while let Ok(packet) = read_packet(&mut reader) {
        let (&ms, data) = packet.split_first().ok_or(io::ErrorKind::InvalidData)?;
        if !(1..=4).contains(&ms) {
            break;
        }
        let input = String::from_utf8(data.to_owned()).map_err(|_| io::ErrorKind::InvalidData)?;
        let Ok(value) = sandbox(ms.into())
            .globals(move |_| {
                vec![
                    ("input", HostValue::from(input.clone())),
                    (
                        "lookup",
                        HostValue::Function(HostFunction::new(|args, _| lookup(&args))),
                    ),
                ]
            })
            .execute(&compiled)
            .json()
        else {
            // A VM trap is complete; reuse bytecode, never script state.
            write_packet(&mut writer, b"null")?;
            continue;
        };
        let output = serde_json::to_vec(&value)?;
        if output.len() > 24576 {
            break;
        }
        write_packet(&mut writer, &output)?;
    }
    Ok(())
}

type Process = Arc<Mutex<std::process::Child>>;
struct Runner {
    child: Process,
    requests: SyncSender<Request>,
    stopped: Arc<AtomicBool>,
}
impl Runner {
    fn stop(&self) {
        if !self.stopped.swap(true, Ordering::AcqRel) {
            // The pipe owner reaps the process. Never join a blocked read on the input thread.
            let _ = self.child.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
    }
    fn launch(resources: &Path, code: String, permit: Permit) -> Result<Self, i32> {
        check_source(&code).map_err(|_| 2)?;
        let root = resources.parent().filter(|p| p.is_absolute()).ok_or(2)?;
        #[cfg(windows)]
        let mut command = {
            use std::os::windows::process::CommandExt;
            let mut command = Command::new(root.join("InkFlow-Dict.exe"));
            command.creation_flags(0x08000000);
            command
        };
        #[cfg(not(windows))]
        let mut command = Command::new(root.join("lib/inkflow-dict"));
        let mut child = command
            .arg("--scheme-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| 2)?;
        let mut input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap();
        let (send, recv) = mpsc::sync_channel::<Request>(1);
        let (started, ready) = mpsc::sync_channel(1);
        let runner = Self {
            child: Arc::new(Mutex::new(child)),
            requests: send,
            stopped: Default::default(),
        };
        let process = runner.child.clone();
        let dead = runner.stopped.clone();
        let io = std::thread::Builder::new()
            .name("scheme-io".into())
            .spawn(move || {
                let _permit = permit;
                let mut serve = || -> Option<()> {
                    write_packet(&mut input, code.as_bytes()).ok()?;
                    if read_packet(&mut output).ok()? != b"ready" {
                        return None;
                    }
                    started.try_send(()).ok()?;
                    while let Ok(mut r) = recv.recv() {
                        if dead.load(Ordering::Acquire) || Instant::now() >= r.deadline {
                            break;
                        }
                        r.prepare()?;
                        let mut packet = vec![0];
                        serde_json::to_writer(&mut packet, &r.data).ok()?;
                        let ms = r
                            .deadline
                            .checked_duration_since(Instant::now())?
                            .as_millis()
                            .min(4);
                        if ms == 0 || dead.load(Ordering::Acquire) {
                            break;
                        }
                        packet[0] = ms as u8;
                        write_packet(&mut input, &packet).ok()?;
                        let answer = r.response(&mut input, &mut output)?;
                        let result = Module::validate(answer, &r.data, &r.raw, r.start);
                        r.reply.try_send(result).ok()?;
                    }
                    Some(())
                };
                let _ = serve();
                dead.store(true, Ordering::Release);
                let mut child = process.lock().unwrap_or_else(|e| e.into_inner());
                let _ = child.kill();
                let _ = child.wait();
            });
        if io.is_err() {
            runner.stop();
            let _ = runner.child.lock().unwrap().wait();
            return Err(2);
        }
        ready.recv_timeout(BOOT).map_err(|_| 2)?;
        Ok(runner)
    }
}
impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Permit {
    fn acquire() -> Result<Self, i32> {
        WORKERS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 8).then_some(n + 1)
            })
            .map_err(|_| 2)?;
        Ok(Self)
    }
}
pub fn compile_source(code: &str) -> Result<(), &'static str> {
    check_source(code)?;
    sandbox(4)
        .compile(code)
        .map(|_| ())
        .map_err(|_| "invalid_module")
}
pub fn validate_source(resources: &Path, code: &str) -> Result<(), &'static str> {
    check_source(code)?;
    let permit = Permit::acquire().map_err(|_| "module_busy")?;
    Runner::launch(resources, code.to_owned(), permit)
        .map(|_| ())
        .map_err(|_| "invalid_module")
}

const START_GRACE: Duration = Duration::from_millis(32);
const RETRY_DELAY: Duration = Duration::from_secs(1);

struct Slot {
    started: Instant,
    ready: OnceLock<Result<Arc<Runner>, Instant>>,
}
pub(crate) struct Cache {
    folder: PathBuf,
    entries: std::cell::RefCell<std::collections::HashMap<String, Arc<Slot>>>,
}
impl Cache {
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.into(),
            entries: Default::default(),
        }
    }
    pub fn idle(&self) {
        self.entries.borrow_mut().retain(|_, slot| {
            match slot.ready.get() {
                None => true,
                Some(Ok(p)) => Arc::strong_count(p) > 1,
                Some(Err(at)) => at.elapsed() < RETRY_DELAY,
            }
        });
    }
    pub fn get(&self, code: &str, live: bool) -> Result<Module, i32> {
        match self.acquire(code, live) {
            Ok(runner) => Ok(Module {
                runner: Some(runner),
            }),
            // Only live input may proceed without the requested worker.
            // Validation and offline trials must still report launch errors.
            Err(2) if live => Ok(Module { runner: None }),
            Err(error) => Err(error),
        }
    }
    fn acquire(&self, code: &str, live: bool) -> Result<Arc<Runner>, i32> {
        let id = inkflow_project_data::resources::digest(code.as_bytes());
        if self.entries.borrow().len() >= 8 && !self.entries.borrow().contains_key(&id) {
            self.idle();
        }
        let mut entries = self.entries.borrow_mut();
        if entries
            .get(&id)
            .and_then(|slot| slot.ready.get())
            .is_some_and(|r| match r {
                Ok(p) => p.stopped.load(Ordering::Acquire),
                Err(at) => at.elapsed() >= RETRY_DELAY,
            })
        {
            entries.remove(&id);
        }
        if !entries.contains_key(&id) {
            if entries.len() >= 8 {
                return Err(2);
            }
            let permit = Permit::acquire()?;
            let slot = Arc::new(Slot {
                started: Instant::now(),
                ready: OnceLock::new(),
            });
            let pending = slot.clone();
            let src = code.to_owned();
            let folder = self.folder.clone();
            let launch = move || {
                let result = Runner::launch(&folder, src, permit).map(Arc::new);
                let _ = pending.ready.set(result.map_err(|_| Instant::now()));
            };
            if live {
                if std::thread::Builder::new()
                    .name("scheme-start".into())
                    .spawn(launch)
                    .is_err()
                {
                    let _ = slot.ready.set(Err(Instant::now()));
                }
            } else {
                launch();
            }
            entries.insert(id.clone(), slot);
        }
        let slot = &entries[&id];
        // Let a healthy cold start handle the first key, but never hold
        // ordinary editing for the full worker handshake timeout.
        match slot.ready.get() {
            Some(Ok(runner)) => Ok(runner.clone()),
            None if slot.started.elapsed() < START_GRACE => Err(crate::config::PREPARING),
            _ => Err(2),
        }
    }
}
impl Module {
    pub(crate) fn stopped(&self) -> bool {
        self.runner
            .as_ref()
            .is_none_or(|p| p.stopped.load(Ordering::Acquire))
    }
    pub(crate) fn run(
        &self,
        data: Value,
        editor: &crate::Composition,
        began: Instant,
    ) -> Option<Output> {
        let deadline = began + BUDGET;
        if self.stopped() || Instant::now() >= deadline {
            return None;
        }
        let (reply, recv) = mpsc::sync_channel(1);
        let runner = self.runner.as_ref()?;
        runner
            .requests
            .try_send(Request {
                raw: data["raw"].as_str()?.to_owned(),
                data,
                start: editor.start(),
                table: editor.project_table.clone(),
                index: editor.index.clone(),
                deadline,
                reply,
            })
            .ok()?;
        match recv.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(result) if Instant::now() <= deadline => result,
            _ => {
                runner.stop();
                None
            }
        }
    }
    fn validate(mut answer: Value, data: &Value, raw: &str, start: usize) -> Option<Output> {
        let count = data["items"].as_array()?.len();
        if !answer.is_object() {
            return None;
        }
        if data["event"] == "feedback" {
            if answer.as_object()?.len() != 1 || answer["accept"].as_array()?.len() != count {
                return None;
            }
            return serde_json::from_value(answer).ok();
        }
        if answer.get("accept").is_some() {
            return None;
        }
        if let Some(delegate) = answer.get("delegate") {
            if data["deciding"] != true
                || !answer
                    .as_object()?
                    .keys()
                    .all(|k| matches!(k.as_str(), "delegate" | "state"))
                || !matches!(
                    (data["event"].as_str(), delegate.as_str()),
                    (
                        Some("action"),
                        Some(
                            "syllable_left"
                                | "syllable_right"
                                | "left"
                                | "right"
                                | "home"
                                | "end"
                                | "erase_syllable"
                        )
                    ) | (Some("key"), Some("native"))
                )
            {
                return None;
            }
        }
        if answer["native"] == true && answer.as_object()?.len() != 1 {
            return None;
        }
        if answer.get("paths").is_some() || answer.get("transitions").is_some() {
            if answer.as_object()?.len() != 2 || data["deciding"] == true {
                return None;
            }
            let graph_id = data["graph_id"].as_str().filter(|id| !id.is_empty())?;
            if answer["graph_id"].as_str() != Some(graph_id) {
                return None;
            }
            let graph = data["graph"].as_array()?;
            if let Some(paths) = answer.get("paths") {
                let paths = paths.as_array()?;
                if paths.len() > 64 {
                    return None;
                }
                for path in paths {
                    let ids = path.as_array()?;
                    if ids.is_empty() || ids.len() > 32 {
                        return None;
                    }
                    let mut end = start;
                    let mut bytes = 0;
                    for id in ids {
                        let edge = graph.get(usize::try_from(id.as_u64()?).ok()?)?;
                        if edge["start"] != end {
                            return None;
                        }
                        end = edge["end"].as_u64()? as usize;
                        bytes += edge["text"].as_str()?.len() + 1;
                        if bytes > 512 || !boundary(raw, end) {
                            return None;
                        }
                    }
                }
            }
            if let Some(transitions) = answer.get("transitions") {
                let transitions = transitions.as_array()?;
                if transitions.len() > 64 {
                    return None;
                }
                let mut seen = std::collections::BTreeSet::new();
                for transition in transitions {
                    let [from, to, gain] = transition.as_array()?.as_slice() else {
                        return None;
                    };
                    let from = usize::try_from(from.as_u64()?).ok()?;
                    let to = usize::try_from(to.as_u64()?).ok()?;
                    let gain = gain.as_f64()?;
                    if !gain.is_finite() || gain.abs() > 100. || !seen.insert((from, to)) {
                        return None;
                    }
                    let prev = graph.get(from)?;
                    let next = graph.get(to)?;
                    if prev["end"] != next["start"] {
                        return None;
                    }
                }
            }
            // The round tag is checked above; Output carries only the payload.
            answer.as_object_mut()?.remove("graph_id");
        }
        let mut result: Output = serde_json::from_value(answer).ok()?;
        let clean = |s: &str, n| s.len() <= n && !s.chars().any(char::is_control);
        let next = result.raw.as_deref().unwrap_or(raw);
        let caret = result.caret.unwrap_or(if result.raw.is_some() {
            next.len()
        } else {
            data["caret"].as_u64()? as usize
        });
        if !result.valid_positions(next, caret, start) {
            return None;
        }
        let valid = |a: usize, b: usize| {
            a >= start
                && a < b
                && boundary(next, a)
                && boundary(next, b)
                && result
                    .alignment
                    .as_ref()
                    .is_none_or(|map| [a, b].iter().all(|i| map.iter().any(|p| p[0] == *i)))
        };
        if result
            .token_mode
            .as_deref()
            .is_some_and(|m| !matches!(m, "replace" | "augment") || result.tokens.is_none())
            || result.tokens.as_ref().is_some_and(|ts| {
                ts.len() > 128
                    || ts.iter().any(|t| {
                        !valid(t.start, t.end)
                            || !t.cost.is_finite()
                            || t.cost.abs() > 100.
                            || t.reading.is_empty()
                            || t.reading.len() > 32
                            || t.reading
                                .chars()
                                .any(|c| c.is_control() || c.is_whitespace())
                    })
            })
            || result.edges.len() > 64
            || result.edges.iter().any(|e| {
                !valid(e.start, e.end)
                    || !clean(&e.text, 160)
                    || e.text.is_empty()
                    || !e.score.is_finite()
                    || e.score.abs() > 100.
            })
            || result.weights.len() > 64
            || result
                .weights
                .iter()
                .any(|(k, w)| !clean(k, 160) || k.is_empty() || !w.is_finite() || w.abs() > 100.)
            || (result.tokens.is_some() || !result.edges.is_empty() || !result.weights.is_empty())
                && (result.items.is_some() || result.order.is_some())
            || result.commit.is_some()
                && result.composing == Some(true)
                && (result.raw.is_none() || result.order.is_some() || start != 0)
            || result.raw.is_some() && (start != 0 || !clean(next, 512))
            || result.caret.is_some_and(|pos| !next.is_char_boundary(pos))
            || result.stops.as_ref().is_some_and(|stops| {
                stops.len() > 128
                    || stops.windows(2).any(|s| s[0] >= s[1])
                    || stops.iter().any(|i| *i <= start || !boundary(next, *i))
            })
            || result.order.as_ref().is_some_and(|ids| {
                result.items.is_some()
                    || result.raw.is_some()
                    || ids.len() > count
                    || ids
                        .iter()
                        .enumerate()
                        .any(|(i, id)| *id >= count || ids[..i].contains(id))
            })
            || result.reject && (result.commit.is_some() || result.composing == Some(true))
            || result.state.to_string().len() > 4096
            || !clean(&result.status, 256)
            || !clean(&result.continuation, 256)
            || result
                .commit
                .as_ref()
                .is_some_and(|s| s.is_empty() || !clean(s, 1024))
            || result.display.as_ref().is_some_and(|s| !clean(s, 2048))
        {
            return None;
        }
        let aligned = result.alignment.as_ref();
        if let Some(items) = &mut result.items {
            if items.len() > 64
                || items.iter().any(|x| {
                    x.text.is_empty()
                        || !clean(&x.text, 256)
                        || !clean(&x.note, 128)
                        || x.tag
                            .as_ref()
                            .is_some_and(|s| s.is_empty() || !clean(s, 64))
                        || !x.score.is_finite()
                        || x.end.is_some_and(|end| {
                            end <= start
                                || !boundary(next, end)
                                || aligned.is_some_and(|v| !v.iter().any(|p| p[0] == end))
                        })
                })
            {
                return None;
            }
            items.sort_by(|a, b| b.score.total_cmp(&a.score));
        }
        Some(result)
    }
}

pub(crate) fn boundary(text: &str, i: usize) -> bool {
    use unicode_segmentation::UnicodeSegmentation;
    i == text.len()
        || text.is_char_boundary(i)
            && (text.is_ascii() || text.grapheme_indices(true).any(|(b, _)| b == i))
}
impl Output {
    pub(crate) fn display_at(&self, raw: usize) -> Option<usize> {
        self.alignment
            .as_ref()?
            .iter()
            .find(|p| p[0] == raw)
            .map(|p| p[1])
    }
    fn valid_positions(&self, raw: &str, caret: usize, start: usize) -> bool {
        if !boundary(raw, caret) {
            return false;
        }
        let Some(display) = self.display.as_deref() else {
            return self.anchor.is_none() && self.alignment.is_none() && self.cursor.is_none();
        };
        if self.cursor.is_some_and(|i| !boundary(display, i)) {
            return false;
        }
        let Some(points) = &self.alignment else {
            return self.anchor.is_none();
        };
        if points.len() > 129
            || points.first() != Some(&[0, 0])
            || points.last() != Some(&[raw.len(), display.len()])
            || points
                .windows(2)
                .any(|p| p[0][0] >= p[1][0] || p[0][1] >= p[1][1])
            || points
                .iter()
                .any(|&[a, b]| !boundary(raw, a) || !boundary(display, b))
            || self
                .stops
                .as_ref()
                .is_some_and(|v| v.iter().any(|&i| self.display_at(i).is_none()))
            || self.display_at(start).is_none()
            || self
                .anchor
                .is_some_and(|i| i < start || caret < start || self.display_at(i).is_none())
        {
            return false;
        }
        self.display_at(caret)
            .is_some_and(|v| self.cursor.is_none_or(|i| i == v))
    }
}
