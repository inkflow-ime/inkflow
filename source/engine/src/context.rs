//! Quantized character transitions, scoped to the current composition.
//! The optional file lives next to the dictionary. A missing or broken table
//! must never block normal typing.
use memmap2::Mmap;
use std::{fs::File, path::Path};

const FIRST: usize = 0x4e00;
const OFFSET: usize = (0xa000 - FIRST) * 2;
const WIDTH: usize = 2048;
const BYTES: usize = OFFSET + WIDTH * WIDTH / 2;

pub(crate) fn verify(folder: &Path, manifest: &serde_json::Value) -> Option<File> {
    let digest = manifest["context"].as_str()?;
    let file = File::open(folder.join("context.bin")).ok()?;
    if file.metadata().ok()?.len() != BYTES as u64 {
        return None;
    }
    // Same immutable lifetime as the other installed lexical objects.
    let data = unsafe { Mmap::map(&file).ok()? };
    (inkflow_project_data::resources::digest(&data) == digest).then_some(file)
}

pub(crate) struct Pairs(Mmap);

impl Pairs {
    pub(crate) fn map(file: &File) -> Option<Self> {
        let data = unsafe { Mmap::map(file).ok()? };
        (data.len() == BYTES).then_some(Self(data))
    }

    // Non-Han boundaries are neutral. Unknown Han letters have a small
    // penalty. Keep each lookup bounded even if a table contains a bad ID.
    #[inline]
    pub(crate) fn id(&self, ch: Option<char>) -> u16 {
        let Some(ch @ '一'..='鿿') = ch else {
            return u16::MAX;
        };
        let i = ch as usize - FIRST;
        u16::from_le_bytes([self.0[2 * i], self.0[2 * i + 1]])
    }

    #[inline]
    pub(crate) fn score(&self, a: u16, b: u16) -> f64 {
        let i = a.wrapping_sub(1) as usize;
        let j = b.wrapping_sub(1) as usize;
        if i >= WIDTH || j >= WIDTH {
            return if a == u16::MAX || b == u16::MAX {
                0.
            } else {
                -1.
            };
        }
        let pair = self.0[OFFSET + (i * WIDTH + j) / 2];
        let value = (pair >> (4 * (j & 1))) & 15;
        f64::from(value) * 0.4 - 2.
    }

    #[inline]
    pub(crate) fn boundary(&self, previous: &str, next: &str) -> f64 {
        self.score(
            self.id(previous.chars().next_back()),
            self.id(next.chars().next()),
        )
    }

    pub(crate) fn word(&self, text: &str) -> (u16, f64) {
        let mut chars = text.chars();
        let head = self.id(chars.next());
        let mut prior = head;
        let mut gain = 0.;
        for ch in chars {
            let id = self.id(Some(ch));
            gain += self.score(prior, id);
            prior = id;
        }
        // Word frequency already captures some within-word association.
        (head, gain * 0.5)
    }
}
