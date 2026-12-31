use inkflow_panel::{surface, theme};
mod watch;
use inkflow_panel::join::{Activity, COMMIT_BYTES, Page, SLOT, SLOTS};
use std::{
    fs::File,
    io::ErrorKind,
    os::{fd::FromRawFd, unix::net::UnixDatagram},
    time::{Duration, Instant},
};
use surface::Painter;
use theme::{Bundle, Live};

fn main() {
    let exe = std::env::current_exe().unwrap();
    let root = exe.parent().unwrap().parent().unwrap();
    let args: Vec<_> = std::env::args().collect();
    if let [_, mode, id] = args.as_slice()
        && mode == "--app"
    {
        if let Err(reason) = inkflow_panel::application::launch(root, root, id) {
            eprintln!("{reason}");
            std::process::exit(1);
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--thumbnail") && args.len() == 3 {
        if let Err(e) = Bundle::load(root, &args[2]).and_then(|b| surface::thumbnail(&b)) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--check") {
        for name in &args[2..] {
            let bundle = Bundle::load(root, name).and_then(|b| b.compile(None));
            match bundle {
                Ok(mut panel) => {
                    if let Err(e) = theme::verify(&mut panel) {
                        eprintln!("{name} {e}");
                        std::process::exit(1)
                    }
                    println!("{name} OK");
                }
                Err(e) => {
                    eprintln!("{name} {e}");
                    std::process::exit(1);
                }
            }
        }
        return;
    }
    if args.get(1).map(String::as_str) != Some("--fcitx-child") {
        return;
    }
    let sock = unsafe { UnixDatagram::from_raw_fd(3) };
    let f = unsafe { File::from_raw_fd(4) };
    assert_eq!(f.metadata().unwrap().len() as usize, SLOT * SLOTS);
    let mut pool = unsafe { memmap2::MmapMut::map_mut(&f).unwrap() };
    drop(f);
    let mode = args.get(2).map(String::as_str).unwrap_or("");
    let staged = matches!(mode, "--prepare-cpu" | "--prepare-gpu");
    let auto = staged || mode == "--auto";
    let cpu = matches!(mode, "--static" | "--auto" | "--prepare-cpu");
    let mut live = Live::new(cpu, staged);
    let mut watch = watch::Watch::new(root, None);
    let mut bound_theme = String::new();
    if !live.check(root, None, &watch.id) && staged {
        // A failed hot edit cannot replace the working renderer.
        return;
    }
    let mut painter = if cpu {
        Painter::cpu()
    } else {
        match Painter::try_gpu() {
            Ok(painter) => painter,
            Err(error) => {
                eprintln!("InkFlow GPU initialization failed: {error}");
                return;
            }
        }
    };
    let warm = live.panel.present(&Page::sample(), 0.).unwrap();
    let painted = painter.draw(
        &mut live.panel,
        warm.width,
        &mut pool[..warm.width * warm.height * 4],
    );
    live.panel.clear();
    let mut want_gpu = live.prefers_gpu() || !painted;
    if staged && (!painted || (cpu && want_gpu)) {
        return;
    }
    if sock.send(b"READY").is_err() {
        return;
    }
    // The static worker answers immediately while a GPU worker warms up.
    // An explicit manual mode never requests a switch.
    if auto && !staged && want_gpu {
        let _ = sock.send(b"PREFER gpu");
    }
    let mut activity = Activity::default();
    let mut last: Option<Page> = None;
    let mut packet = [0u8; 65536];

    let mut tick = Instant::now();
    let mut anim_waiting = false;
    loop {
        let now = Instant::now();
        if watch.due.is_some_and(|deadline| now >= deadline) {
            let bound = (!bound_theme.is_empty()).then_some(bound_theme.as_str());
            watch = watch::Watch::new(root, bound);
            let id = bound.unwrap_or(&watch.id);
            if live.check(root, last.as_ref(), id) {
                painter.reset();
                activity = Activity::default();
                if auto {
                    want_gpu = live.prefers_gpu();
                    let _ = sock.send(if want_gpu {
                        b"PREFER gpu"
                    } else {
                        b"PREFER cpu"
                    });
                }
                let visible = last.take().is_some();
                anim_waiting = false;
                if visible && sock.send(b"D").is_err() {
                    break;
                }
            }
        }
        let schedule = live.panel.next_draw();
        let mut due = watch.due;
        if last.is_none()
            && let Some(retire) = painter.poll_hidden(&mut live.panel, now)
        {
            due = Some(due.map_or(retire, |d| d.min(retire)));
        }
        if schedule.is_some()
            && !anim_waiting
            && let Some(page) = &last
        {
            if now >= tick {
                if sock.send(format!("T {}", page.seq).as_bytes()).is_err() {
                    break;
                }
                anim_waiting = true;
            } else {
                due = Some(due.map_or(tick, |d| d.min(tick)))
            }
        }
        match watch.wait(&sock, due) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(_) => break,
        }
        let size = match sock.recv(&mut packet) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => break,
        };
        let Ok(s) = std::str::from_utf8(&packet[..size]) else {
            break;
        };
        if s == "LIVE" {
            live.activate(root);
            continue;
        }
        if s == "H" {
            activity = Activity::default();
            last = None;
            anim_waiting = false;
            live.panel.clear();
            continue;
        }
        let v: Vec<_> = s.split('\t').collect();
        if v.len() < 4 {
            break;
        }
        let seq: u32 = v[1].parse().unwrap();
        if v[0] == "E" {
            if last.as_ref().is_some_and(|p| p.seq == seq) && v.len() == 7 {
                let (Ok(kind), Ok(x), Ok(y), Ok(dx), Ok(dy)) = (
                    v[2].parse(),
                    v[3].parse(),
                    v[4].parse(),
                    v[5].parse(),
                    v[6].parse(),
                ) else {
                    continue;
                };
                if let Some(command) = live.panel.pointer(kind, x, y, dx, dy) {
                    let _ = sock.send(format!("U {seq} {command}").as_bytes());
                } else if !anim_waiting {
                    let _ = sock.send(format!("T {seq}").as_bytes());
                    anim_waiting = true;
                }
            }
            continue;
        }
        if v[0] != "P" || v.len() != 6 {
            break;
        }
        let n: usize = v[2].parse().unwrap();
        if n >= SLOTS {
            break;
        }
        let Ok((details, words, annotations)) =
            serde_json::from_str::<(serde_json::Value, Vec<String>, Vec<String>)>(v[5])
        else {
            break;
        };
        let Some(raw) = details["raw"].as_str().map(str::to_owned) else {
            break;
        };
        if words.len() != annotations.len() {
            break;
        }
        let mut page = Page {
            activity: "idle",
            seq,
            raw,
            details,
            annotations,
            selected: v[3].parse().unwrap(),
            page: v[4].parse().unwrap(),
            words,
        };
        let now = Instant::now();
        let bound = page.details["theme"].as_str().filter(|s| !s.is_empty());
        if bound.unwrap_or_default() != bound_theme {
            bound_theme = bound.unwrap_or_default().into();
            watch = watch::Watch::new(root, bound);
        }
        let id = bound.unwrap_or(&watch.id);
        if live.requested != id && live.check(root, Some(&page), id) {
            if auto && live.prefers_gpu() != want_gpu {
                want_gpu = live.prefers_gpu();
                let _ = sock.send(if want_gpu {
                    b"PREFER gpu"
                } else {
                    b"PREFER cpu"
                });
            }
            painter.reset();
            activity = Activity::default();
        }
        let seconds = if cpu {
            0.
        } else {
            now.duration_since(live.started).as_secs_f64()
        };
        if !cpu {
            page.activity = activity.observe(&page, seconds);
        }
        if last.as_ref().is_some_and(|old| old.seq != seq) {
            live.panel.pointer(7, 0., 0., 0., 0.);
        }
        live.panel.connect(root);
        let ret = live.panel.present(&page, seconds).or_else(|e| {
            painter.reset();
            live.recover(root, &page, &e);
            live.panel.present(&page, 0.)
        });
        let Ok(map) = ret else {
            let _ = sock.send(format!("E {seq}").as_bytes());
            continue;
        };
        let (width, height) = (map.width, map.height);
        let offset = n * SLOT;
        let tail = offset + height * width * 4;
        if !painter.draw(&mut live.panel, width, &mut pool[offset..tail]) {
            // A theme can request a GPU-only effect on just one page.
            // Promote once for this revision; never retry on every key.
            if auto && cpu && !want_gpu {
                want_gpu = true;
                let _ = sock.send(b"PREFER gpu");
            }
            let _ = sock.send(format!("E {seq}").as_bytes());
            last = None;
            continue;
        }
        pool[tail..tail + 4].copy_from_slice(&seq.to_le_bytes());
        let mut body =
            serde_json::json!({"h":height,"center":live.panel.cfg.center,"bands":map.bands});
        let frames = &live.panel.commit_frames;
        if !cpu && !frames.is_empty() && tail + 4 + frames.len() <= offset + SLOT {
            pool[tail + 4..tail + 4 + frames.len()].copy_from_slice(frames);
            body["finish"] = serde_json::json!([live.generation, frames.len() / COMMIT_BYTES]);
        }
        last = Some(page);
        anim_waiting = false;
        tick = now + live.panel.next_draw().unwrap_or(Duration::ZERO);
        if sock
            .send(format!("R {seq} {n} {width} {body}").as_bytes())
            .is_err()
        {
            break;
        }
    }
}
