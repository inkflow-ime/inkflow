use super::wire as pipe;
use super::{Page, Render, listener};
use inkflow_panel::join::{Activity, MAX_CANDIDATES};
use std::{
    fs::File,
    io::{self, Read, Write},
    sync::mpsc::{SyncSender, sync_channel},
    thread,
    time::{Duration, Instant},
};

fn page(data: &[u8]) -> Option<Page> {
    let mut units = data
        .chunks_exact(2)
        .map(|x| u16::from_le_bytes([x[0], x[1]]));
    let selected = usize::from(units.next()?);
    let count = usize::from(units.next()?);
    let number = usize::from(units.next()?) | (usize::from(units.next()?) << 16);
    if count > MAX_CANDIDATES || selected >= count.max(1) || number == 0 || data.len() % 2 != 0 {
        return None;
    }
    let mut text = || {
        let n = usize::from(units.next()?);
        if n > units.len() {
            return None;
        }
        String::from_utf16(&units.by_ref().take(n).collect::<Vec<_>>()).ok()
    };
    let details = Page::parse_details(&text()?)?;
    if count == 0 && details["task"] != true {return None;}
    let raw = details["raw"].as_str()?.to_owned();
    let mut words = Vec::with_capacity(count);
    let mut annotations = Vec::with_capacity(count);
    for _ in 0..count {
        words.push(text()?);
        annotations.push(text()?);
    }
    (units.len() == 0).then_some(Page {
        details,
        annotations,
        raw,
        words,
        selected,
        page: number,
        seq: 0,
        activity: "idle",
    })
}

type Frame = Option<(u64, Vec<u8>)>;
struct Job {
    page: Page,
    owner: u64,
    token: u64,
    kind: u32,
    point: [f32; 4],
    cached: Option<u64>,
    reply: SyncSender<Frame>,
}

enum Message {
    Draw(Job),
    Closed(u64),
}

fn serve(mut pipe: File, jobs: &SyncSender<Message>, owner: u64) -> io::Result<()> {
    let (tx, rx) = sync_channel(1);
    let mut data = vec![0; pipe::MAX_BYTES + 28];
    let mut len = [0u8; 4];
    let mut last = Vec::new();
    let mut revision = None;
    let start = std::time::Instant::now();
    let mut activity = Activity::default();
    loop {
        pipe.read_exact(&mut len)?;
        let n = u32::from_le_bytes(len) as usize;
        if n < 28 || n > data.len() {
            break;
        }
        pipe.read_exact(&mut data[..n])?;
        let token = u64::from_le_bytes(data[..8].try_into().unwrap());
        let kind = u32::from_le_bytes(data[8..12].try_into().unwrap());
        if kind > 10 {
            break;
        }
        let point = std::array::from_fn(|i| {
            f32::from_le_bytes(data[12 + i * 4..16 + i * 4].try_into().unwrap())
        });
        let Some(mut input) = page(&data[28..n]) else {
            break;
        };
        input.activity = activity.observe(&input, start.elapsed().as_secs_f64());
        // A zero-length reply reuses the last full image on this pipe only.
        let cached = revision.filter(|_| kind == 10 && last == data[..n]);
        if jobs
            .send(Message::Draw(Job {
                page: input,
                owner,
                token,
                kind,
                point,
                cached,
                reply: tx.clone(),
            }))
            .is_err()
        {
            break;
        }
        let Ok(Some((version, output))) = rx.recv() else {
            break;
        };
        pipe.write_all(&(output.len() as u32).to_le_bytes())?;
        pipe.write_all(&output)?;
        if !output.is_empty() {
            last.clear();
            last.extend_from_slice(&data[..n]);
            revision = Some(version);
        }
    }
    Ok(())
}

pub(super) fn run(themes: super::Themes) -> io::Result<()> {
    use std::sync::mpsc::RecvTimeoutError;
    let (tx, rx) = sync_channel::<Message>(8);
    let handle = thread::spawn(move || {
        listener::accept(pipe::PANEL_VERSION, move |file, owner| {
            let _ = serve(file, &tx, owner);
            let _ = tx.send(Message::Closed(owner));
        })
    });
    let mut active = None;
    let mut rest_at: Option<Instant> = None;
    let mut renderer: Option<Render> = None;
    loop {
        // TSF closes the render pipe on hide/commit. A pause while choosing
        // candidates is not a close, even if there's no animation to draw.
        let message = if let Some(due) = rest_at {
            rx.recv_timeout(due.saturating_duration_since(Instant::now()))
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match message {
            Ok(Message::Closed(owner)) => {
                if active.is_some_and(|(id, _)| id == owner) {
                    if let Some(r) = renderer.as_mut() {
                        r.live.panel.clear();
                    }
                    active = None;
                    rest_at = Some(Instant::now() + Duration::from_secs(30));
                }
            }
            Ok(Message::Draw(Job {
                mut page,
                owner,
                token,
                kind,
                point: [x, y, dx, dy],
                cached,
                reply,
            })) => {
                rest_at = None;
                page.seq = token as u32;
                let current = Some((owner, token));
                let same = active == current;
                if active.is_some_and(|(id, _)| id != owner) {
                    renderer = None;
                }
                let renderer = renderer.get_or_insert_with(|| Render::new(themes.clone()));
                if !same {
                    renderer.live.panel.pointer(7, 0., 0., 0., 0.);
                    active = current;
                }
                let command = if same && kind != 10 {
                    renderer.live.panel.pointer(kind, x, y, dx, dy)
                } else {
                    None
                }
                .unwrap_or_default();
                let frame = renderer
                    .frame(&page, if same && kind == 10 { cached } else { None })
                    .ok();
                let _ = reply.send(frame.map(|mut pixels| {
                    if !pixels.is_empty() {
                        pixels.splice(
                            ..0,
                            (command.len() as u16)
                                .to_le_bytes()
                                .into_iter()
                                .chain(command.bytes()),
                        );
                    }
                    (renderer.revision, pixels)
                }));
            }
            Err(RecvTimeoutError::Timeout) => {
                rest_at = None;
                renderer = None;
            }
            Err(_) => break,
        }
    }
    handle
        .join()
        .map_err(|_| io::Error::other("panel listener failed"))?
}
