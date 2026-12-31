//! Audio device worker. One line of capture options in, framed sample blocks out.
//! Never expose audio, recognized text or device names in diagnostic output.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};
use std::io::{self, BufRead, Read, Write};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
};
use std::time::Duration;

mod devices;
use serde_json::{Value, json};

mod recording;
mod signal;
use recording::Recording;

struct Audio {
    rate: u32,
    packets: Receiver<Vec<f32>>,
    failed: Arc<AtomicBool>,
}

fn capture<T: SizedSample>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    tx: SyncSender<Vec<f32>>,
    failed: Arc<AtomicBool>,
) -> Result<Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let error = failed.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let samples = data
                .chunks_exact(channels)
                .map(|frame| {
                    frame.iter().map(|v| f32::from_sample_(*v)).sum::<f32>() / channels as f32
                })
                .collect();
            // Never wait for inference in the audio callback. Reject a truncated utterance.
            if tx.try_send(samples).is_err() {
                failed.store(true, Ordering::Release);
            }
        },
        move |e| {
            if e.kind() != cpal::ErrorKind::RealtimeDenied {
                error.store(true, Ordering::Release);
            }
        },
        None,
    )
}

fn microphone(device: cpal::Device) -> Option<(Stream, Audio)> {
    let cfg = device.default_input_config().ok()?;
    let rate = cfg.sample_rate();
    if cfg.channels() == 0 || !(8000..=192000).contains(&rate) {
        return None;
    }
    let (tx, packets) = mpsc::sync_channel(1024);
    let failed = Arc::new(AtomicBool::new(false));
    let stream = match cfg.sample_format() {
        SampleFormat::I16 => capture::<i16>(&device, cfg.into(), tx, failed.clone()),
        SampleFormat::I32 => capture::<i32>(&device, cfg.into(), tx, failed.clone()),
        SampleFormat::U16 => capture::<u16>(&device, cfg.into(), tx, failed.clone()),
        SampleFormat::F32 => capture::<f32>(&device, cfg.into(), tx, failed.clone()),
        _ => return None,
    }
    .ok()?;
    stream.play().ok()?;
    Some((
        stream,
        Audio {
            rate,
            packets,
            failed,
        },
    ))
}

fn emit(kind: char, text: &str) {
    let mut out = io::stdout().lock();
    if writeln!(out, "{kind}{text}")
        .and_then(|_| out.flush())
        .is_err()
    {
        std::process::exit(0);
    }
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--devices") => return devices::list(),
        Some("--quiet") => return devices::quiet(),
        _ => {}
    }
    if run().is_none() {
        emit('E', "model");
    }
}

fn run() -> Option<()> {
    let mut line = String::new();
    io::stdin().lock().take(65536).read_line(&mut line).ok()?;
    let plan: Value = serde_json::from_str(&line).ok()?;
    let (stop, release) = mpsc::channel();
    std::thread::spawn(move || {
        for cmd in io::stdin().lock().bytes() {
            if let Ok(b'S') = cmd {
                let _ = stop.send(());
            } else {
                break;
            }
        }
        // The parent pipe closing also stops the device on worker failure.
        let _ = stop.send(());
    });
    let (stream, audio) = devices::open(plan["device"].as_str().unwrap_or("auto"))?;
    let quiet = (plan["mute"] == true).then(devices::Quiet::start).flatten();
    if plan["cue"] == true {
        devices::cue(true);
    }
    let result = std::thread::scope(|scope| {
        let reader = scope.spawn(|| process(audio, &plan));
        let start = std::time::Instant::now();
        while !reader.is_finished() && start.elapsed() < Duration::from_secs(120) {
            if !matches!(
                release.recv_timeout(Duration::from_millis(40)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                break;
            }
        }
        drop(stream);
        drop(quiet);
        if plan["cue"] == true {
            devices::cue(false);
        }
        reader.join().ok()?
    })?;
    emit('D', &result.to_string());
    Some(())
}

fn process(audio: Audio, plan: &Value) -> Option<Value> {
    let mut recording = Recording::new(audio.rate, plan)?;
    let mut level = 0f32;
    let mut count = 0;
    let rate = audio.rate;
    loop {
        let packet = audio.packets.recv_timeout(Duration::from_secs(4));
        if audio.failed.load(Ordering::Acquire) {
            return None;
        }
        let samples = match packet {
            Ok(s) => s,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) => return None,
        };
        level = samples.iter().fold(level, |a, b| a.max(b.abs()));
        count += samples.len();
        recording.feed(samples)?;
        if count >= rate as usize / 12 {
            let percent = ((1. + level.log10() / 3.).clamp(0., 1.) * 100.) as u8;
            let frame = json!({"type":"audio.level","level":percent});
            emit('P', &frame.to_string());
            count = 0;
            level = 0.;
        }
    }
    recording.end_input()?;
    Some(json!({"type":"audio.end"}))
}
