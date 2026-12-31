// Linux panel only. Watch *directories* so atomic replacement of a file or
// theme package cannot leave a watch pointing at the old inode.
use std::{
    ffi::CString,
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::net::UnixDatagram,
    },
    path::Path,
    time::{Duration, Instant},
};

fn active(root: &Path) -> String {
    crate::theme::read(&root.join("active"), 96)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn subscribe(root: &Path, bound: Option<&str>) -> Option<(File, String)> {
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
    if fd < 0 {
        return None;
    }
    let file = unsafe { File::from_raw_fd(fd) };
    let add = |path: &Path| {
        let name = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
        let mask = libc::IN_CLOSE_WRITE
            | libc::IN_MOVED_TO
            | libc::IN_MOVED_FROM
            | libc::IN_CREATE
            | libc::IN_DELETE
            | libc::IN_DELETE_SELF
            | libc::IN_MOVE_SELF
            | libc::IN_ONLYDIR
            | libc::IN_DONT_FOLLOW;
        (unsafe { libc::inotify_add_watch(fd, name.as_ptr(), mask) } >= 0).then_some(())
    };
    add(root)?;
    let themes = root.join("themes");
    add(&themes)?;
    // Watch the parent before reading the selection so a concurrent switch is visible.
    let id = active(root);
    let selected = bound.unwrap_or(&id);
    if crate::theme::safe_name(selected) {
        let theme = themes.join(selected);
        add(&theme)?;
        let assets = theme.join("assets");
        if assets.is_dir() {
            add(&assets)?;
        }
    }
    Some((file, id))
}

pub struct Watch {
    events: Option<File>,
    pub id: String,
    pub due: Option<Instant>,
}
impl Watch {
    pub fn new(root: &Path, bound: Option<&str>) -> Self {
        let (events, id) = match subscribe(root, bound) {
            Some((file, id)) => (Some(file), id),
            None => (None, active(root)),
        };
        // Keep live editing available when the user's inotify quota is full.
        let due = events
            .is_none()
            .then(|| Instant::now() + Duration::from_secs(1));
        Self { events, id, due }
    }
    pub fn wait(&mut self, sock: &UnixDatagram, due: Option<Instant>) -> io::Result<bool> {
        let pollfd = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut fds = [
            pollfd(sock.as_raw_fd()),
            pollfd(self.events.as_ref().map_or(-1, AsRawFd::as_raw_fd)),
        ];
        let timeout = due.map_or(-1, |d| {
            d.saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, i32::MAX as u128) as i32
        });
        // Both descriptors are owned for the duration of poll.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) } < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                return Ok(false);
            }
            return Err(e);
        }
        if fds[1].revents != 0 {
            // Any event, including overflow or a removed directory, invalidates
            // the subscription. Re-subscribe before reading the new bundle.
            self.events.take();
            self.due = Some(Instant::now() + Duration::from_millis(50));
        }
        Ok(fds[0].revents != 0)
    }
}
