//! Only installed targets can run. No path, shell command or environment supplied by a job.
use inkflow_project_data::resources;
use psychoscript::{HostFunction, HostValue};
use serde_json::{Value as V, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, oneshot},
    time::timeout,
};
type Result<T> = std::result::Result<T, &'static str>;
const MAX: usize = 1 << 20;
pub fn target() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}
fn id(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
fn relative(s: &str) -> bool {
    s.len() <= 512
        && s.split('/').all(|p| {
            let name = p.split('.').next().unwrap_or("").to_ascii_lowercase();
            !p.is_empty()
                && p != "."
                && !p.ends_with('.')
                && !matches!(name.as_str(), "con" | "prn" | "aux" | "nul")
                && !(name.len() == 4
                    && (name.starts_with("com") || name.starts_with("lpt"))
                    && name.as_bytes()[3].is_ascii_digit())
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        })
}
pub fn validate(p: &V) -> Result<()> {
    for (key, w) in p["workers"].as_object().into_iter().flatten() {
        if !w.as_object().is_some_and(|m| {
            m.keys()
                .all(|k| matches!(k.as_str(), "mode" | "bundled" | "targets"))
        }) || !id(key)
            || !matches!(w["mode"].as_str(), Some("exec" | "session"))
        {
            return Err("invalid_worker");
        }
        if let Some(b) = w.get("bundled") {
            if !b.as_str().is_some_and(id) || w.get("targets").is_some() {
                return Err("invalid_bundle");
            }
            continue;
        }
        for (platform, t) in w["targets"]
            .as_object()
            .filter(|m| !m.is_empty())
            .ok_or("worker_targets")?
        {
            let entry = t["entry"].as_str().ok_or("worker_entry")?;
            let files = t["files"].as_object().ok_or("worker_files")?;
            if !t.as_object().is_some_and(|m| m.len() == 2)
                || !relative(platform)
                || platform.contains('/')
                || !files.contains_key(entry)
            {
                return Err("worker_entry");
            }
            if platform.starts_with("windows-") && !entry.to_ascii_lowercase().ends_with(".exe") {
                return Err("worker_executable");
            }
            let mut names = HashSet::new();
            for (path, value) in files {
                if !relative(path)
                    || !names.insert(path.to_ascii_lowercase())
                    || !value
                        .as_str()
                        .is_some_and(|s| p["resources"][s].is_object())
                {
                    return Err("worker_path");
                }
            }
            for path in &names {
                if path
                    .match_indices('/')
                    .any(|(i, _)| names.contains(&path[..i]))
                {
                    return Err("worker_path_conflict");
                }
            }
        }
    }
    Ok(())
}
fn bundled(name: &str, home: Option<&Path>) -> Result<PathBuf> {
    if !id(name) {
        return Err("invalid_bundle");
    }
    let file = if cfg!(windows) {
        format!("InkFlow-Worker-{name}.exe")
    } else {
        format!("inkflow-worker-{name}")
    };
    // On Linux the input library runs inside Fcitx5, not an InkFlow executable.
    let directory = match home {
        Some(studio) if cfg!(target_os = "linux") => studio.with_file_name("inkflow").join("lib/workers"),
        _ => std::env::current_exe().map_err(|_| "bundle_missing")?.with_file_name("workers"),
    };
    if name=="asr" && !inkflow_project_data::voice::available_at(&directory) {return Err("voice_required");}
    let path = directory.join(file);
    path.is_file().then_some(path).ok_or("bundle_missing")
}
pub fn describe(p: &V) -> V {
    let platform = target();
    let mut items = json!({});
    for (key, w) in p["workers"].as_object().into_iter().flatten() {
        let program = &w["targets"][&platform];
        let reason = if let Some(b) = w["bundled"].as_str() {
            bundled(b, None).err()
        } else if !program.is_object() {
            Some("worker_platform")
        } else {
            None
        };
        items[key] = json!({"mode":w["mode"],"entry":program["entry"],"error":reason,
            "surfaceKey":frame_key(p["id"].as_str().unwrap_or_default(),key)});
    }
    json!({"target":platform,"items":items})
}
struct Launch {
    cmd: Command,
    _files: Option<tempfile::TempDir>,
}
fn prepare(home: &Path, p: &V, name: &str) -> Result<Launch> {
    validate(p)?;
    let w = &p["workers"][name];
    let (path, dir) = if let Some(b) = w["bundled"].as_str() {
        (bundled(b, Some(home))?, None)
    } else {
        let t = &w["targets"][target()];
        let entry = t["entry"].as_str().ok_or("worker_platform")?;
        let root = home.join("workers");
        fs::create_dir_all(&root).map_err(|_| "worker_directory")?;
        let dir = tempfile::tempdir_in(root).map_err(|_| "worker_directory")?;
        for (path, value) in t["files"].as_object().ok_or("worker_files")? {
            let r = &p["resources"][value.as_str().ok_or("worker_files")?];
            let output = dir.path().join(path);
            let source = resources::locate(home, r)?;
            fs::create_dir_all(output.parent().unwrap()).map_err(|_| "worker_directory")?;
            fs::copy(source, &output).map_err(|_| "worker_copy")?;
            resources::verify_file(&output, r)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(
                    output,
                    fs::Permissions::from_mode(if entry == path { 0o500 } else { 0o400 }),
                )
                .map_err(|_| "worker_permissions")?;
            }
        }
        (dir.path().join(entry), Some(dir))
    };
    let mut cmd = Command::new(&path);
    cmd.current_dir(
        dir.as_ref()
            .map(|d| d.path())
            .unwrap_or(path.parent().unwrap()),
    )
    .env_clear()
    .kill_on_drop(true)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    for key in [
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "LANG",
        "XDG_RUNTIME_DIR",
        "DISPLAY",
        "WAYLAND_DISPLAY",
    ] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        cmd.as_std_mut().process_group(0);
        let parent = std::process::id();
        // SAFETY: only async-signal-safe operations between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
                    || libc::getppid() as u32 != parent
                {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    Ok(Launch { cmd, _files: dir })
}
struct Running {
    child: Option<Child>,
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
    _launch: Launch,
    #[cfg(target_os = "linux")]
    pgid: u32,
}
impl Drop for Running {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        if self.pgid > 1 {
            // SAFETY: the child was spawned as its own process group.
            unsafe {
                libc::kill(-(self.pgid as i32), libc::SIGKILL);
            }
        }
        // Aborting an RPC also drops its wait future. A long-lived IME cannot
        // rely on a later process spawn to reap this child.
        if let Some(mut child) = self.child.take()
            && child.id().is_some()
        {
            let _ = child.start_kill();
            if let Some(pool) = super::POOL.as_ref() {
                pool.spawn(async move {
                    let _ = child.wait().await;
                });
            }
        }
    }
}
async fn start(
    home: PathBuf,
    jobs: Arc<V>,
    key: String,
    args: Vec<String>,
    output: Option<&Path>,
    exec: bool,
) -> Result<Running> {
    let mut launch = tokio::task::spawn_blocking(move || prepare(&home, &jobs, &key))
        .await
        .map_err(|_| "worker_prepare")??;
    if let Some(dir) = output {
        launch.cmd.env("INKFLOW_SURFACES", dir);
    }
    if exec {
        launch.cmd.stderr(Stdio::piped());
    }
    let child = launch.cmd.args(args).spawn().map_err(|_| "worker_launch")?;
    Ok(Running {
        #[cfg(windows)]
        _job: crate::worker_job::attach(&child)?,
        #[cfg(target_os = "linux")]
        pgid: child.id().unwrap_or(0),
        child: Some(child),
        _launch: launch,
    })
}

struct Request {
    method: String,
    params: V,
    data: Vec<u8>,
    reply: oneshot::Sender<Result<V>>,
}
type Events = std::sync::mpsc::SyncSender<V>;
struct Session {
    tx: mpsc::Sender<Request>,
    task: tokio::task::JoinHandle<()>,
}
impl Session {
    async fn stop(self) {
        drop(self.tx);
        let mut task = self.task;
        if timeout(Duration::from_millis(350), &mut task)
            .await
            .is_err()
        {
            task.abort();
            let _ = task.await;
        }
    }
}
#[derive(Clone)]
pub struct Workers {
    drain_cancelled: bool,
    sessions: Arc<Mutex<HashMap<(String, String), Session>>>,
    closed: Arc<std::sync::atomic::AtomicBool>,
    owner: String,
    events: Events,
    frames: Option<Arc<tempfile::TempDir>>,
}
impl Workers {
    pub fn view(&self, base: String) -> String {
        match &self.frames {
            Some(d) => format!(
                "{base}-{}",
                d.path()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .trim_start_matches("ink-")
            ),
            None => base,
        }
    }
    pub fn new(owner: &str, visual: bool) -> (Self, std::sync::mpsc::Receiver<V>) {
        let frames = visual
            .then(|| {
                tempfile::Builder::new()
                    .prefix("ink-")
                    .rand_bytes(12)
                    .tempdir_in(frame_root())
                    .ok()
                    .map(Arc::new)
            })
            .flatten();
        let (events, rx) = std::sync::mpsc::sync_channel(32);
        (
            Self {
                drain_cancelled: false,
                owner: owner.into(),
                sessions: Default::default(),
                closed: Default::default(),
                events,
                frames,
            },
            rx,
        )
    }
    // Called only on an instance thread. Do not block the input thread or the async pool.
    pub fn closed(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn clear(&mut self) {
        self.closed.store(true, std::sync::atomic::Ordering::Release);
        let sessions = std::mem::take(&mut *self.sessions.lock().unwrap());
        if !sessions.is_empty()
            && let Some(pool) = super::POOL.as_ref()
        {
            pool.block_on(futures_util::future::join_all(
                sessions.into_values().map(Session::stop),
            ));
        }
        self.frames.take();
    }
    pub fn frame_status(&self) -> V {
        let mut info = json!({});
        if let Some(frames) = &self.frames
            && let Ok(dirs) = fs::read_dir(frames.path())
        {
            for dir in dirs.flatten() {
                let dir = dir.path();
                let Ok(token) = fs::read_to_string(dir.join("current")) else {
                    continue;
                };
                if token.len() != 12 || !token.bytes().all(|c| c.is_ascii_alphanumeric()) {
                    continue;
                }
                let Ok(files) = fs::read_dir(dir.join(token)) else {
                    continue;
                };
                for item in files.flatten().take(128) {
                    let path = item.path();
                    if path.extension().is_some_and(|e| e == "status")
                        && path
                            .symlink_metadata()
                            .is_ok_and(|m| m.is_file() && m.len() <= 32)
                        && let Some(key) =
                            path.file_stem().and_then(|v| v.to_str()).filter(|v| id(v))
                        && let Ok(value) = fs::read_to_string(&path)
                        && matches!(
                            value.as_str(),
                            "bound"
                                | "received"
                                | "drawn"
                                | "import_failed"
                                | "frame_import"
                                | "frame_size"
                                | "frame_length"
                                | "frame_header"
                                | "dmabuf_format"
                                | "dmabuf_import"
                        )
                    {
                        info[dir.file_name().unwrap().to_string_lossy().as_ref()][key] =
                            json!(value)
                    }
                }
            }
        }
        info
    }
    async fn request(
        &self,
        home: PathBuf,
        jobs: Arc<V>,
        name: String,
        method: String,
        params: V,
        data: Vec<u8>,
    ) -> Result<V> {
        let key = (
            jobs["owner"].as_str().ok_or("worker_owner")?.to_owned(),
            name.clone(),
        );
        if method == "$close" {
            let old = self.sessions.lock().unwrap().remove(&key);
            if let Some(old) = old {
                old.stop().await
            }
            return Ok(V::Null);
        }
        let (reply, rx) = oneshot::channel();
        let tx = {
            let mut sessions = self.sessions.lock().unwrap();
            // An in-flight job must not recreate a session after revocation.
            if self.closed() { return Err("worker_closed"); }
            let create = || {
                channel(
                    &home,
                    &jobs,
                    &name,
                    &self.events,
                    self.frames.clone(),
                    self.owner == key.0,
                    self.drain_cancelled,
                )
            };
            let active = sessions.entry(key.clone()).or_insert_with(create);
            if active.tx.is_closed() {
                *active = create()
            }
            active.tx.clone()
        };
        let request = Request { method, params, data, reply };
        if self.drain_cancelled {
            // A slow initialization can fill the queue with obsolete keys.
            // Only the current job should wait for space, never the input thread.
            tx.send(request).await.map_err(|_| "worker_closed")?;
        } else {
            tx.try_send(request).map_err(|_| "worker_busy")?;
        }
        drop(tx);
        rx.await.map_err(|_| "worker_closed")?
    }
    pub(super) fn api(&self, home: PathBuf, jobs: Arc<V>, failed: Arc<super::Calls>) -> HostValue {
        let workers = self.clone();
        let call = HostFunction::new_async(move |args, _| {
            let workers = workers.clone();
            let home = home.clone();
            let jobs = jobs.clone();
            let failed = failed.clone();
            async move {
                let result = workers.invoke(home, jobs, &args).await;
                result.map_err(|reason| {
                    *failed.failure.lock().unwrap() = Some(reason);
                    HostValue::from(reason)
                })
            }
        });
        HostValue::object([("invoke", HostValue::from(call))])
    }
    async fn invoke(&self, home: PathBuf, jobs: Arc<V>, args: &[HostValue]) -> Result<HostValue> {
        if self.closed() { return Err("worker_closed"); }
        let key = args
            .first()
            .and_then(HostValue::as_str)
            .ok_or("worker_id")?
            .to_owned();
        let method = args
            .get(1)
            .and_then(HostValue::as_str)
            .ok_or("worker_method")?
            .to_owned();
        let params = args.get(2).and_then(HostValue::to_json).unwrap_or(V::Null);
        let bytes = match args.get(3) {
            Some(HostValue::Bytes(v) | HostValue::Buffer(v)) => v.clone(),
            Some(HostValue::TypedArray(v)) => v.with_bytes(|v| v.to_vec()),
            None | Some(HostValue::Undefined | HostValue::Null) => Vec::new(),
            _ => return Err("worker_bytes"),
        };
        if method.is_empty()
            || method.len() > 256
            || bytes.len() > 64 << 20
            || params.to_string().len() > MAX
        {
            return Err("worker_limit");
        }
        if method == "$path" && jobs["workers"].is_object() {
            let r = jobs["resources"][&key].clone();
            let path = tokio::task::spawn_blocking(move || resources::verify(&home, &r))
                .await
                .map_err(|_| "resource_read")??;
            return Ok(HostValue::from(path.to_string_lossy().into_owned()));
        }
        match jobs["workers"][&key]["mode"].as_str() {
            Some("exec") if method == "$exec" => {
                let argv = params
                    .as_array()
                    .ok_or("worker_args")?
                    .iter()
                    .map(|a| a.as_str().map(String::from).ok_or("worker_args"))
                    .collect::<Result<Vec<_>>>()?;
                let jobs_owner_local = jobs["owner"] == self.owner;
                let worker_name = key.clone();
                let mut run = start(home, jobs, key, argv, None, true).await?;
                let child = run.child.as_mut().unwrap();
                let mut input = child.stdin.take().unwrap();
                let output = child.stdout.take().unwrap();
                let errors = child.stderr.take().unwrap();
                let mut stderr = Vec::new();
                let mut buffer = Vec::new();
                let write = async move {
                    input.write_all(&bytes).await?;
                    input.shutdown().await
                };
                let read = async {
                    output
                        .take(4 * MAX as u64 + 1)
                        .read_to_end(&mut buffer)
                        .await
                };
                let err = async {
                    errors
                        .take(4 * MAX as u64 + 1)
                        .read_to_end(&mut stderr)
                        .await
                };
                let (_, _, _, status) = tokio::try_join!(write, read, err, child.wait())
                    .map_err(|_| "worker_io")?;
                if jobs_owner_local {
                    let _ = self
                        .events
                        .try_send(json!({"type":"native.called","name":worker_name}));
                }
                if buffer.len().max(stderr.len()) > 4 * MAX {
                    return Err("worker_output_limit");
                }
                Ok(HostValue::object([
                    ("code", (status.code().unwrap_or(-1) as f64).into()),
                    ("stdout", HostValue::Bytes(buffer)),
                    ("stderr", HostValue::Bytes(stderr)),
                ]))
            }
            Some("session") if method != "$exec" => self
                .request(home, jobs, key, method, params, bytes)
                .await
                .map(|v| HostValue::from_json(&v)),
            _ => Err("worker_missing"),
        }
    }
}

fn channel(
    home: &Path,
    jobs: &Arc<V>,
    name: &str,
    events: &Events,
    frames: Option<Arc<tempfile::TempDir>>,
    local: bool,
    drain_cancelled: bool,
) -> Session {
    let (tx, rx) = mpsc::channel(8);
    let (home, jobs, name, events) = (
        home.to_owned(),
        jobs.clone(),
        name.to_owned(),
        events.clone(),
    );
    let task = tokio::spawn(async move {
        let mut rx = rx;
        // Imported jobs may return a result, never stream provider events into the caller.
        let events = if local {
            events
        } else {
            std::sync::mpsc::sync_channel(1).0
        };
        if let Err(reason) = session(home, jobs, &name, &mut rx, &events, frames, drain_cancelled).await {
            rx.close();
            while let Some(req) = rx.recv().await {
                let _ = req.reply.send(Err(reason));
            }
            let _ = events.try_send(json!({"type":"native.failed","name":name,"reason":reason}));
        }
    });
    Session { tx, task }
}
// Owned by one active input configuration, never shared across focus changes.
// Only the controller can revoke the workers. Jobs receive a short-lived clone.
#[derive(Default)]
pub struct CandidateWorkers(HashMap<String, Workers>);
impl CandidateWorkers {
    pub(super) fn for_project(&mut self, id: &str) -> Workers {
        self.0.entry(id.to_owned()).or_insert_with(|| {
            let mut workers = Workers::new(id, false).0;
            workers.drain_cancelled = true;
            workers
        }).clone()
    }
}
impl Drop for CandidateWorkers {
    fn drop(&mut self) {
        for workers in self.0.values() {
            workers.closed.store(true, std::sync::atomic::Ordering::Release);
            // clear() waits for graceful exit and may not run on the key path.
            for (_, session) in workers.sessions.lock().unwrap().drain() {
                session.task.abort();
            }
        }
    }
}

type Reader = BufReader<tokio::process::ChildStdout>;
async fn message(reader: &mut Reader, partial: &mut Vec<u8>) -> Result<V> {
    loop {
        let buf = reader.fill_buf().await.map_err(|_| "worker_io")?;
        if buf.is_empty() {
            return Err("worker_exit");
        }
        let n = buf
            .iter()
            .position(|b| *b == b'\n')
            .map_or(buf.len(), |n| n + 1);
        if partial.len() + n > MAX {
            return Err("worker_limit");
        }
        partial.extend_from_slice(&buf[..n]);
        reader.consume(n);
        if partial.last() == Some(&b'\n') {
            let v: V = serde_json::from_slice(partial).map_err(|_| "worker_protocol")?;
            partial.clear();
            if v["jsonrpc"] != "2.0" {
                return Err("worker_protocol");
            }
            return Ok(v);
        }
    }
}
fn notify(events: &Events, name: &str, msg: V) -> Result<()> {
    if msg.get("id").is_some() || !msg["method"].is_string() {
        return Err("worker_protocol");
    }
    match events.try_send(
        json!({"type":"native.event","name":name,"method":msg["method"],"params":msg["params"]}),
    ) {
        Err(std::sync::mpsc::TrySendError::Full(_)) => Err("worker_overload"),
        _ => Ok(()),
    }
}
async fn session(
    home: PathBuf,
    jobs: Arc<V>,
    name: &str,
    rx: &mut mpsc::Receiver<Request>,
    events: &Events,
    frames: Option<Arc<tempfile::TempDir>>,
    drain_cancelled: bool,
) -> Result<()> {
    let output = if let Some(root) = &frames {
        let base = root.path().join(frame_key(
            jobs["owner"].as_str().ok_or("worker_owner")?,
            name,
        ));
        fs::create_dir_all(&base).map_err(|_| "worker_directory")?;
        let dir = tempfile::Builder::new()
            .prefix("")
            .rand_bytes(12)
            .tempdir_in(&base)
            .map_err(|_| "worker_directory")?;
        let mut marker = tempfile::NamedTempFile::new_in(&base).map_err(|_| "worker_directory")?;
        std::io::Write::write_all(
            &mut marker,
            dir.path().file_name().unwrap().as_encoded_bytes(),
        )
        .map_err(|_| "worker_directory")?;
        marker
            .persist(base.join("current"))
            .map_err(|_| "worker_directory")?;
        Some(dir)
    } else {
        None
    };
    let mut run = start(
        home,
        jobs,
        name.to_owned(),
        vec![],
        output.as_ref().map(|d| d.path()),
        false,
    )
    .await?;
    let child = run.child.as_mut().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut partial = vec![];
    let mut seq = 0u64;
    let mut req = None::<Request>;
    loop {
        let (method, params, data) = match req.as_mut() {
            Some(r) => (
                r.method.as_str(),
                r.params.clone(),
                std::mem::take(&mut r.data),
            ),
            None => ("initialize", json!({"protocol":1}), Vec::new()),
        };
        let query =
            json!({"jsonrpc":"2.0","id":seq,"method":method,"params":params,"bytes":data.len()});
        let exchange = async {
            input
                .write_all(format!("{query}\n").as_bytes())
                .await
                .map_err(|_| "worker_io")?;
            input.write_all(&data).await.map_err(|_| "worker_io")?;
            loop {
                let msg = message(&mut reader, &mut partial).await?;
                if msg.get("id").is_none() {
                    notify(events, name, msg)?;
                    continue;
                }
                if msg["id"] != seq {
                    return Err("worker_protocol");
                }
                if msg.get("error").is_some() {
                    return Err("worker_error");
                }
                return msg.get("result").cloned().ok_or("worker_protocol");
            }
        };
        let cancelled = async {
            if let Some(r) = req.as_mut() {
                r.reply.closed().await
            } else {
                std::future::pending::<()>().await
            }
        };
        let result = tokio::select! {
            // A new key supersedes the result, not the loaded program. Drain
            // the outstanding RPC to preserve framing, then skip stale queued calls.
            _=cancelled, if !drain_cancelled =>return Ok(()),
            res=timeout(Duration::from_secs(12),exchange)=>res.unwrap_or(Err("worker_timeout"))
        };
        if let Some(r) = req.take() {
            let _ = r.reply.send(result.clone());
            if result.is_ok() && seq == 1 {
                let _ = events.try_send(json!({"type":"native.called","name":name}));
            }
            if !matches!(result, Err("worker_error")) {
                result?;
            }
        } else {
            if result?["protocol"] != 1 {
                return Err("worker_protocol");
            }
            let _ = events.try_send(json!({"type":"native.ready","name":name}));
        }
        seq += 1;
        loop {
            tokio::select! {
                call=rx.recv()=>{
                    let Some(r)=call else{
                        drop(input);
                        let _=timeout(Duration::from_millis(250),child.wait()).await;
                        return Ok(())
                    };
                    if r.reply.is_closed(){continue}
                    if r.method=="$open"{let _=r.reply.send(Ok(V::Null));continue}
                    req=Some(r);break
                },
                msg=message(&mut reader,&mut partial)=>notify(events,name,msg?)?
            }
        }
    }
}

/// Same temporary root for the renderer and plugin process. Only the opaque
/// instance suffix is carried by the existing view route.
pub fn frame_root() -> PathBuf {
    #[cfg(target_os = "linux")]
    if Path::new("/dev/shm").is_dir() {
        return "/dev/shm".into();
    }
    std::env::temp_dir()
}
pub fn frame_path(key: &str, owner: &str, worker: &str) -> Option<PathBuf> {
    let (_, token) = key.rsplit_once('-')?;
    if !key.starts_with("plugin-")
        || token.len() != 12
        || !token.bytes().all(|c| c.is_ascii_alphanumeric())
        || !id(owner)
        || !id(worker)
    {
        return None;
    }
    Some(
        frame_root()
            .join(format!("ink-{token}"))
            .join(frame_key(owner, worker)),
    )
}
fn frame_key(owner: &str, worker: &str) -> String {
    resources::digest(format!("{owner}/{worker}").as_bytes())[..16].into()
}
