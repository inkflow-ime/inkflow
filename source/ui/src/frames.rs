//! A view owns the receivers. Only Rune retains or samples GPU resources.
use rune::{
    NativeSurface,
    native_surface::{ByteFrame, ColorInfo, Format, SurfaceFit},
};
use rune_psychoscript::HostNode;
use std::{
    collections::HashMap,
    io::Read,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
type Result<T> = std::result::Result<T, &'static str>;

pub(crate) fn node(port: crate::interaction::Port) -> HostNode {
    HostNode::new("imeSurface", move |a| {
        let worker = a.string("worker").ok_or("E_SURFACE_WORKER")?;
        let output = a.string("output").unwrap_or("main");
        if !valid(output) || !valid(worker) {
            return Err("E_SURFACE_NAME".into());
        }
        let fit = match a.string("fit") {
            None | Some("contain") => SurfaceFit::Fit,
            Some("cover") => SurfaceFit::Fill,
            Some("stretch") => SurfaceFit::Stretch,
            _ => return Err("E_SURFACE_FIT".into()),
        };
        let mut el = rune::el();
        if let Some(surface) = port.frame_source(worker, output) {
            el = el.native_surface(&surface, fit)
        }
        Ok(crate::container(a, el))
    })
    .props(|key| matches!(key, "worker" | "output" | "fit"))
}
fn valid(name: &str) -> bool {
    (1..=48).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
#[derive(Default)]
pub(crate) struct Frames {
    items: HashMap<(PathBuf, String), NativeSurface>,
    dirty: Arc<AtomicBool>,
}
impl Frames {
    pub fn refresh(&self) -> Option<bool> {
        (!self.items.is_empty()).then(|| self.dirty.swap(false, Ordering::AcqRel))
    }
    pub fn source(
        &mut self,
        root: PathBuf,
        name: &str,
        wake: Option<rune::Waker>,
    ) -> Option<NativeSurface> {
        let key = (root.clone(), name.to_owned());
        if let Some(s) = self.items.get(&key) {
            return Some(s.clone());
        }
        let dirty = Arc::downgrade(&self.dirty);
        let surface = NativeSurface::new();
        let receiver = surface.clone();
        let name = name.to_owned();
        std::thread::Builder::new()
            .name("inkflow-frame".into())
            .spawn(move || {
                let mut source = None::<Source>;
                let mut seq = 0;
                while dirty.strong_count() > 0 {
                    let current = std::fs::read_to_string(root.join("current"))
                        .ok()
                        .filter(|t| t.len() == 12 && t.bytes().all(|b| b.is_ascii_alphanumeric()))
                        .map(|t| root.join(t))
                        .filter(|p| p.is_dir());
                    let mut redraw = false;
                    if current.as_ref() != source.as_ref().map(|s| &s.dir) {
                        receiver.clear();
                        source = current.map(|path| Source::new(path, &name, receiver.counts().1));
                        redraw = true;
                    }
                    if let Some(src) = &mut source {
                        match src.poll(&receiver, &mut seq) {
                            Ok(true) => {
                                redraw = true;
                                src.report("received")
                            }
                            Ok(false) => {}
                            Err(code) => src.report(code),
                        }
                        if receiver.last_error().is_some() {
                            src.report("import_failed")
                        } else if receiver.counts().1 > src.completed {
                            src.completed = receiver.counts().1;
                            src.report("drawn")
                        }
                    }
                    if redraw
                        && let Some(mark) = dirty.upgrade()
                        && !mark.swap(true, Ordering::AcqRel)
                        && let Some(wake) = &wake
                    {
                        wake();
                    }
                    std::thread::sleep(Duration::from_millis(if source.is_some() {
                        8
                    } else {
                        60
                    }));
                }
                receiver.clear();
            })
            .ok()?;
        self.items.insert(key, surface.clone());
        Some(surface)
    }
}
struct Source {
    dir: PathBuf,
    name: String,
    last: Option<u64>,
    completed: u64,
    state: &'static str,
    #[cfg(target_os = "linux")]
    socket: Option<std::os::unix::net::UnixDatagram>,
}
impl Source {
    fn new(dir: PathBuf, name: &str, completed: u64) -> Self {
        #[cfg(target_os = "linux")]
        let socket = {
            let addr = dir.join(format!("{name}.sock"));
            // An old view can still be releasing its last frame during reload.
            let _ = std::fs::remove_file(&addr);
            std::os::unix::net::UnixDatagram::bind(&addr)
                .ok()
                .filter(|s| s.set_nonblocking(true).is_ok())
        };
        let mut s = Self {
            dir,
            name: name.into(),
            last: None,
            state: "",
            completed,
            #[cfg(target_os = "linux")]
            socket,
        };
        s.advertise();
        s.report("bound");
        s
    }
    fn advertise(&self) {
        let mut caps = serde_json::json!({"bytes":"bgra8","maxDimension":16384,"maxPixels":32<<20});
        #[cfg(target_os = "linux")]
        if self.socket.is_some()
            && let Some(target) = rune::native_surface::linux::import_target()
        {
            use rune::native_surface::linux::{device_uuid, import_formats};
            caps["dma_buf"] = serde_json::json!({"node":target.render_node,"uuid":device_uuid(),
                "formats":import_formats().into_iter().map(|(fourcc,modifier)|(fourcc,modifier.to_string())).collect::<Vec<_>>()});
        }
        #[cfg(windows)]
        if let Some(luid) = rune::native_surface::windows::adapter_luid() {
            caps["d3d12"] = serde_json::json!({"luid":luid,"format":"bgra8"});
        }
        let _ = std::fs::write(
            self.dir.join(format!("{}.capabilities.json", self.name)),
            caps.to_string(),
        );
    }
    fn report(&mut self, state: &'static str) {
        if self.state != state && !(state == "received" && self.state == "drawn") {
            self.state = state;
            let _ = std::fs::write(self.dir.join(format!("{}.status", self.name)), state);
        }
    }
    fn poll(&mut self, surface: &NativeSurface, seq: &mut u64) -> Result<bool> {
        #[cfg(target_os = "linux")]
        if let Some(socket) = &self.socket
            && dmabuf(socket, surface, *seq + 1)?
        {
            *seq += 1;
            return Ok(true);
        }
        let path = self.dir.join(format!("{}.frame", self.name));
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Ok(false);
        }
        let mut f = std::fs::File::open(path).map_err(|_| "frame_open")?;
        let mut header = [0u8; 16];
        f.read_exact(&mut header).map_err(|_| "frame_header")?;
        let id = u64::from_le_bytes(header[..8].try_into().unwrap());
        if self.last == Some(id) {
            return Ok(false);
        }
        let w = u32::from_le_bytes(header[8..12].try_into().unwrap());
        let h = u32::from_le_bytes(header[12..].try_into().unwrap());
        dimensions(w, h)?;
        let len = f.metadata().map_err(|_| "frame_read")?.len();
        if len == 16 + u64::from(w) * u64::from(h) * 4 {
            let mut plane = vec![0; (len - 16) as usize];
            f.read_exact(&mut plane).map_err(|_| "frame_read")?;
            surface
                .push_bytes(
                    ByteFrame::new(w, h, Format::Bgra, ColorInfo::default(), [plane, vec![]]),
                    *seq + 1,
                )
                .map_err(|_| "frame_import")?;
        } else {
            #[cfg(windows)]
            {
                use rune::native_surface::windows::SharedTexture;
                if len != 16 {
                    return Err("frame_length");
                }
                let prefix = format!(
                    "inkflow-{}-{}",
                    self.dir.file_name().unwrap().to_string_lossy(),
                    self.name
                );
                let texture = SharedTexture::named(format!("{prefix}-{}", id % 3), w, h)
                    .acquire_fence(format!("{prefix}-ready"), id)
                    .release_fence(format!("{prefix}-done"), id);
                surface
                    .push_shared(texture, *seq + 1)
                    .map_err(|_| "frame_import")?;
            }
            #[cfg(not(windows))]
            return Err("frame_length");
        }
        self.last = Some(id);
        *seq += 1;
        Ok(true)
    }
}
fn dimensions(w: u32, h: u32) -> Result<()> {
    if !(1..=16384).contains(&w)
        || !(1..=16384).contains(&h)
        || u64::from(w) * u64::from(h) > 32 << 20
    {
        return Err("frame_size");
    }
    Ok(())
}
#[cfg(target_os = "linux")]
fn dmabuf(
    socket: &std::os::unix::net::UnixDatagram,
    surface: &NativeSurface,
    seq: u64,
) -> Result<bool> {
    use rune::native_surface::linux::{Dmabuf, DmabufBuffer, DmabufPlane};
    use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
    use std::{io::IoSliceMut, mem::MaybeUninit};
    let mut buf = [0u8; 1024];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let msg = match recvmsg(
        socket,
        &mut [IoSliceMut::new(&mut buf)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC | RecvFlags::DONTWAIT,
    ) {
        Ok(msg) => msg,
        Err(rustix::io::Errno::AGAIN) => return Ok(false),
        Err(_) => return Err("dmabuf_receive"),
    };
    let mut descriptors = Vec::new();
    for m in control.drain() {
        if let RecvAncillaryMessage::ScmRights(items) = m {
            descriptors.extend(items)
        }
    }
    let mut fds = descriptors.into_iter();
    let v: serde_json::Value =
        serde_json::from_slice(&buf[..msg.bytes]).map_err(|_| "dmabuf_header")?;
    let n = |k: &str| {
        v[k].as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("dmabuf_field")
    };
    let (w, h) = (n("width")?, n("height")?);
    dimensions(w, h)?;
    let plane = DmabufPlane {
        fd: fds.next().ok_or("dmabuf_fd")?,
        offset: n("offset")?,
        stride: n("stride")?,
        modifier: v["modifier"].as_u64().ok_or("dmabuf_modifier")?,
    };
    let buffer = DmabufBuffer::new(plane, [w, h], n("fourcc")?).map_err(|_| "dmabuf_format")?;
    let mut frame = Dmabuf::new(Arc::new(buffer));
    if let Some(fence) = fds.next() {
        frame = frame.acquire_fence(fence)
    }
    // Dropped (never sampled) frames must also release their slot.
    struct Release(std::os::unix::net::UnixDatagram, PathBuf, u64);
    impl Drop for Release {
        fn drop(&mut self) {
            let _ = self.0.send_to(&self.2.to_le_bytes(), &self.1);
        }
    }
    let endpoint = socket.local_addr().map_err(|_| "dmabuf_address")?;
    let dest = endpoint
        .as_pathname()
        .ok_or("dmabuf_address")?
        .with_extension("release");
    let ack = Release(
        socket.try_clone().map_err(|_| "dmabuf_socket")?,
        dest,
        v["id"].as_u64().ok_or("dmabuf_id")?,
    );
    surface
        .push_dmabuf(frame.on_read(move |_| drop(ack)), seq)
        .map_err(|_| "dmabuf_import")?;
    Ok(true)
}
