//! Device-side sampling only. The owner decides what to do with a block.
use super::signal::{Resampler, wav};
use serde_json::{Value, json};
use std::io::{self, Write};

#[derive(Clone, Copy)]
enum Format {
    Wav,
    Pcm16,
    Float32,
}
impl Format {
    fn sample_size(self) -> usize {
        match self {
            Self::Float32 => 4,
            _ => 2,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Pcm16 => "pcm16",
            Self::Float32 => "float32",
        }
    }
}

pub(super) struct Recording {
    samples: Vec<f32>,
    resampler: Option<Resampler>,
    format: Option<Format>,
    chunks: Option<usize>,
    rate: u32,
    seq: u32,
}
impl Recording {
    pub(super) fn new(rate: u32, plan: &Value) -> Option<Self> {
        let format = match plan.get("audio") {
            None | Some(Value::Null) => None,
            Some(v) => Some(match v["format"].as_str()? {
                "wav" => Format::Wav,
                "pcm16" => Format::Pcm16,
                "float32" => Format::Float32,
                _ => return None,
            }),
        };
        let input_rate = rate;
        let rate = match plan["audio"].get("sampleRate") {
            None => input_rate,
            Some(value) => u32::try_from(value.as_u64()?)
                .ok()
                .filter(|v| (8000..=192000).contains(v))?,
        };
        let resampler = if rate == input_rate {
            None
        } else {
            Some(Resampler::new(input_rate, rate)?)
        };
        let chunks = if let Some(c) = plan["audio"].get("chunks") {
            let ms = match c.get("ms") {
                None => 500,
                Some(v) => v.as_u64()?,
            };
            if !(1..=120_000).contains(&ms) {
                return None;
            }
            let samples = (ms * u64::from(rate)).div_ceil(1000);
            Some(usize::try_from(samples).ok()?)
        } else {
            None
        };
        Some(Self {
            samples: Vec::new(),
            resampler,
            format,
            chunks,
            rate,
            seq: 0,
        })
    }
    pub(super) fn feed(&mut self, samples: Vec<f32>) -> Option<()> {
        let Some(format) = self.format else {
            return Some(());
        };
        if let Some(resampler) = &mut self.resampler {
            resampler.append(&mut self.samples, Some(samples))?;
        } else {
            self.samples.extend(samples);
        }
        if self.samples.len() * format.sample_size() > 48 << 20 {
            return None;
        }
        self.drain(false)
    }
    pub(super) fn end_input(&mut self) -> Option<()> {
        if let Some(mut resampler) = self.resampler.take() {
            resampler.append(&mut self.samples, None)?;
        }
        self.drain(true)
    }
    fn drain(&mut self, finish: bool) -> Option<()> {
        let Some(format) = self.format else {
            return Some(());
        };
        if self.samples.is_empty()
            || (!finish && self.chunks.is_none_or(|n| n > self.samples.len()))
        {
            return Some(());
        }
        let samples = self.samples.len();
        if samples * format.sample_size() > 48 << 20 {
            return None;
        }
        let bytes = match format {
            Format::Wav => wav(self.rate, &self.samples)?,
            Format::Float32 => self.samples.iter().flat_map(|x| x.to_le_bytes()).collect(),
            Format::Pcm16 => self
                .samples
                .iter()
                .flat_map(|x| ((x.clamp(-1., 1.) * 32767.) as i16).to_le_bytes())
                .collect(),
        };

        let header = json!({"rate":self.rate,"samples":samples,"index":self.seq,"format":format.name(),"size":bytes.len()});
        let mut out = io::stdout().lock();
        writeln!(out, "A{header}").ok()?;
        out.write_all(&bytes).ok()?;
        out.flush().ok()?;
        self.seq += 1;
        self.samples.clear();
        Some(())
    }
}
