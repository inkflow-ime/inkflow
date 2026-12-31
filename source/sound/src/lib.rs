//! Short, user-provided keyboard recordings. The audio thread never receives keys or text.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Typing,
    Delete,
    Select,
    Commit,
    Chinese,
    English,
    Enter,
    EnterCommit,
}

struct Cue {
    event: Event,
    pcm: Arc<[u8]>,
    bell: bool,
    gain: f32,
}

// One worker per live host, shared by all its input contexts. Device discovery,
// stream startup and recovery stay off the input thread. Drop excess events.
#[derive(Default)]
pub struct Player {
    banks: std::collections::HashMap<String, Arc<[u8]>>,
    worker: Option<(SyncSender<Cue>, std::thread::JoinHandle<()>)>,
    last_select: Option<Instant>,
}
impl Player {
    pub fn insert(&mut self, id: &str, wav: Vec<u8>) -> bool {
        let size = if id.ends_with("_enter") {
            17920
        } else {
            14 * FRAMES
        };
        if self.banks.len() >= 32
            || wav.len() != HEADER + size * 2
            || &wav[..4] != b"RIFF"
            || &wav[8..16] != b"WAVEfmt "
            || wav[16..36]
                != [
                    16, 0, 0, 0, 1, 0, 1, 0, 0, 125, 0, 0, 0, 250, 0, 0, 2, 0, 16, 0,
                ]
            || &wav[36..40] != b"data"
            || wav[40..44] != ((size * 2) as u32).to_le_bytes()
            || wav[4..8] != ((wav.len() - 8) as u32).to_le_bytes()
        {
            return false;
        }
        self.banks.insert(id.into(), wav.into());
        true
    }
    pub fn contains(&self, id: &str) -> bool {
        !id.ends_with("_enter") && self.banks.contains_key(id)
    }

    pub fn sample(&mut self, id: &str, event: Event, volume: u8) {
        if !self.contains(id) {
            return;
        }
        let enter = matches!(event, Event::Enter | Event::EnterCommit)
            .then(|| self.banks.get(&format!("{id}_enter")))
            .flatten();
        if volume == 0 || volume > 100 {
            return;
        }
        let cue = Cue {
            pcm: enter.unwrap_or(&self.banks[id]).clone(),
            bell: enter.is_some(),
            event,
            gain: f32::from(volume) / 100.,
        };
        // Coalesce only fast wheel navigation. Distinct keystrokes, including
        // repeated letters and backspaces, each get their own attack.
        if event == Event::Select {
            let now = Instant::now();
            if self
                .last_select
                .is_some_and(|at| now.duration_since(at) < Duration::from_millis(52))
            {
                return;
            }
            self.last_select = Some(now);
        }
        if self.worker.is_none() {
            let (tx, rx) = mpsc::sync_channel(3);
            let Ok(thread) = std::thread::Builder::new()
                .name("inkflow-sound".into())
                .spawn(move || run(rx))
            else {
                return;
            };
            self.worker = Some((tx, thread));
        }
        if let Some((tx, _)) = &self.worker {
            let _ = tx.try_send(cue);
        }
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        if let Some((sender, thread)) = self.worker.take() {
            drop(sender);
            let _ = thread.join();
        }
    }
}

fn run(rx: Receiver<Cue>) {
    while let Ok(first) = rx.recv() {
        let failed = Arc::new(AtomicBool::new(false));
        let (tx, queue) = mpsc::sync_channel(3);
        let _ = tx.try_send(first);
        let Some(_stream) = open(queue, failed.clone()) else {
            // Do not keep trying to open a missing device for every keystroke.
            let until = Instant::now() + Duration::from_secs(2);
            while let Some(wait) = until.checked_duration_since(Instant::now()) {
                if rx.recv_timeout(wait).is_err() {
                    break;
                }
            }
            continue;
        };
        while let Ok(cue) = rx.recv_timeout(Duration::from_secs(4)) {
            if failed.load(Ordering::Relaxed) {
                break;
            }
            let _ = tx.try_send(cue);
        }
        // Close the device after idle, so it can suspend or change outputs.
    }
}
fn open(rx: Receiver<Cue>, failed: Arc<AtomicBool>) -> Option<Stream> {
    let device = cpal::default_host().default_output_device()?;
    let config = device.default_output_config().ok()?;
    match config.sample_format() {
        SampleFormat::F32 => stream::<f32>(device, config.into(), rx, failed),
        SampleFormat::I16 => stream::<i16>(device, config.into(), rx, failed),
        SampleFormat::I32 => stream::<i32>(device, config.into(), rx, failed),
        SampleFormat::U16 => stream::<u16>(device, config.into(), rx, failed),
        _ => None,
    }
}
fn stream<T: SizedSample + FromSample<f32>>(
    device: cpal::Device,
    config: StreamConfig,
    rx: Receiver<Cue>,
    failed: Arc<AtomicBool>,
) -> Option<Stream> {
    let channels = usize::from(config.channels);
    let rate = config.sample_rate as f32;
    // Request a short period on ALSA. WASAPI uses its shared device period.
    #[cfg(target_os = "linux")]
    let config = StreamConfig {
        buffer_size: cpal::BufferSize::Fixed(512),
        ..config
    };
    // Reserve one voice for the bell so typing the next line won't cut its decay.
    let mut voices = std::array::from_fn::<_, 4, _>(|_| Voice::default());
    let mut serial = 0usize;
    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                // Spread startup bursts across callbacks instead of starting
                // multiple taps on exactly the same sample.
                if let Ok(cue) = rx.try_recv() {
                    let slot = if cue.bell { 3 } else { serial % 3 };
                    voices[slot] = Voice::new(cue, rate, serial);
                    serial = serial.wrapping_add(1);
                }
                for frame in data.chunks_mut(channels) {
                    let x: f32 = voices.iter_mut().map(Voice::sample).sum();
                    frame.fill(T::from_sample(x.clamp(-1., 1.)));
                }
            },
            move |e| {
                if !matches!(
                    e.kind(),
                    cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied
                ) {
                    failed.store(true, Ordering::Relaxed);
                }
            },
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some(stream)
}

// Only  fixed-layout PCM WAV banks are accepted. No decoder,
// filesystem access or allocation on the real-time audio thread.
const HEADER: usize = 44;
const FRAMES: usize = 3072; // 96 ms at 32 kHz, including a silent tail
#[derive(Default)]
struct Voice {
    pcm: Arc<[u8]>,
    range: std::ops::Range<usize>,
    position: f32,
    step: f32,
    gain: f32,
}
impl Voice {
    fn new(cue: Cue, rate: f32, serial: usize) -> Self {
        if cue.bell {
            return Self {
                range: HEADER..cue.pcm.len(),
                pcm: cue.pcm,
                position: 0.,
                step: 32000. / rate,
                gain: cue.gain / 32768.,
            };
        }
        let (slot, level) = match cue.event {
            Event::Typing | Event::Enter => (serial % 8, 0.86),
            Event::Delete => (8 + serial % 2, 0.90),
            Event::Select => (10, 0.63),
            Event::Commit | Event::EnterCommit => (11, 1.0),
            Event::Chinese => (12, 0.88),
            Event::English => (13, 0.88),
        };
        let start = HEADER + slot * FRAMES * 2;
        Self {
            pcm: cue.pcm,
            range: start..start + FRAMES * 2,
            position: 0.,
            step: 32000. / rate,
            gain: cue.gain * level / 32768.,
        }
    }
    fn sample(&mut self) -> f32 {
        let index = self.position as usize;
        let byte = index * 2;
        let Some(pair) = self.pcm[self.range.clone()].get(byte..byte + 4) else {
            return 0.;
        };
        let a = i16::from_le_bytes([pair[0], pair[1]]) as f32;
        let b = i16::from_le_bytes([pair[2], pair[3]]) as f32;
        let frac = self.position - index as f32;
        self.position += self.step;
        (a + (b - a) * frac) * self.gain
    }
}
