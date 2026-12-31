// Only keyboard actions run outside the observer. Their private editor pipe
// remains owned by the background client. This link carries JSON plugin messages only.
use super::*;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    sync::mpsc,
    thread,
    time::Duration,
};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

fn address(paths: &Paths) -> PathBuf {
    paths.home.join("status").join("links.sock")
}

fn read(r: &mut BufReader<UnixStream>) -> Option<V> {
    let mut buf = Vec::new();
    r.take(131073).read_until(b'\n', &mut buf).ok()?;
    if buf.last() != Some(&b'\n') {
        return None;
    }
    serde_json::from_slice(&buf).ok()
}

fn accept(stream: UnixStream, bus: channels::Bus, paths: Arc<Paths>) -> Option<()> {
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    let mut reader = BufReader::new(stream);
    let hello = read(&mut reader)?;
    let id = hello["id"].as_str()?;
    let action = hello["action"].as_str()?;
    let b = project::target(&paths.home, None, id)?;
    let p = &b["items"][id];
    if !p["channels"].is_object()
        || !p["actions"][action].is_object()
        || hello["version"] != p["$logic"]
    {
        return None;
    }
    let (tx, rx) = mpsc::sync_channel(128);
    let port = channels::Hub::join(
        &bus,
        id,
        &format!("action-{action}"),
        hello["app"].as_str()?,
        p,
        tx,
        channels::Owner::Editor,
    )?;
    reader.get_ref().set_read_timeout(None).ok()?;
    let mut out = reader.get_ref().try_clone().ok()?;
    out.set_write_timeout(Some(Duration::from_millis(100)))
        .ok()?;
    thread::spawn(move || {
        while let Ok(v) = rx.recv() {
            if writeln!(out, "{v}").is_err() {
                break;
            }
        }
        let _ = out.shutdown(std::net::Shutdown::Both);
    });
    while let Some(msg) = read(&mut reader) {
        port.send(&msg, None, None)
    }
    Some(())
}

pub fn listen(paths: Arc<Paths>, bus: channels::Bus) -> io::Result<()> {
    // The caller holds Coverage's exclusive scope lock for this user.
    let path = address(&paths);
    if path.try_exists()? {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileTypeExt;
            if !path.symlink_metadata()?.file_type().is_socket() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
        }
        fs::remove_file(&path)?;
    }
    let server = UnixListener::bind(&path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    thread::spawn(move || {
        let clients = Arc::new(());
        for conn in server.incoming() {
            let Ok(conn) = conn else {
                thread::sleep(Duration::from_millis(100));
                continue;
            };
            if Arc::strong_count(&clients) > 64 {
                continue;
            }
            let guard = clients.clone();
            let (bus, paths) = (bus.clone(), paths.clone());
            thread::spawn(move || {
                let _guard = guard;
                let _ = accept(conn, bus, paths);
            });
        }
    });
    Ok(())
}

pub struct Remote(UnixStream);
impl Remote {
    pub fn connect(
        paths: &Paths,
        p: &V,
        name: &str,
        app: &str,
        tx: mpsc::SyncSender<V>,
    ) -> Option<Self> {
        let path = address(paths);
        let mut stream = UnixStream::connect(path).ok()?;
        stream
            .set_write_timeout(Some(Duration::from_millis(100)))
            .ok()?;
        let hello = json!({"id":p["id"],"action":name,"app":app,"version":p["$logic"]});
        writeln!(stream, "{hello}").ok()?;
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        thread::spawn(move || {
            while let Some(msg) = read(&mut reader) {
                if tx.send(msg).is_err() {
                    return;
                }
            }
            let _ = tx.send(json!({"type":"channel.failed","reason":"peer_unavailable"}));
        });
        Some(Self(stream))
    }
    pub fn send(&mut self, v: &V) -> io::Result<()> {
        writeln!(self.0, "{v}")
    }
}
impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}
