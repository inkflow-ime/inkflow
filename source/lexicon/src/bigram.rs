//! MSNG v1 bigram / trigram weights (水杉). A 16-byte header ("MSNG", version 1,
//! count, reserved zero) precedes two packed arrays: sorted little-endian u64
//! keys followed by the corresponding finite little-endian f32 gains. The key
//! is FNV-1a 64 over UTF-8 words separated by zero bytes; sentence
//! start is U+0001. Gains are ln(P(next|previous)/P(next)), may be negative,
//! and a missing pair scores zero. Keys only serve scoring lookups, never
//! path identity, permissions or learning. Callers own mapping and lifetime.
use std::io;

const MAGIC: &[u8; 4] = b"MSNG";
const VERSION: u32 = 1;
const HEADER: usize = 16;
const RECORD: usize = 12;
const LIMIT: usize = 1 << 30;
#[cfg(feature = "compiler")]
const WORD: usize = 256;
const BOS: &str = "\u{1}";

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid_bigram")
}
fn u32_at(data: &[u8], pos: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?))
}
fn u64_at(data: &[u8], pos: usize) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(pos..pos + 8)?.try_into().ok()?))
}
fn gain_at(data: &[u8], pos: usize) -> Option<f32> {
    Some(f32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?))
}
#[cfg(feature = "compiler")]
fn clean(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(char::is_control)
}
fn key(before: Option<&str>, previous: &str, next: &str) -> u64 {
    let previous = if previous.is_empty() { BOS } else { previous };
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in before
        .into_iter()
        .flat_map(|w| w.as_bytes().iter().chain([&0]))
        .chain(previous.as_bytes())
        .chain([&0])
        .chain(next.as_bytes())
    {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
/// Header sanity plus exact record sizing; checked before any index allocation.
fn header(data: &[u8]) -> Option<usize> {
    if data.len() < HEADER || &data[..4] != MAGIC {
        return None;
    }
    if u32_at(data, 4)? != VERSION || u32_at(data, 12)? != 0 {
        return None;
    }
    let count = u32_at(data, 8)? as usize;
    if count == 0 || data.len() != HEADER.checked_add(count.checked_mul(RECORD)?)? {
        return None;
    }
    Some(count)
}
/// Validate a complete MSNG v1 image and return its entry count. Keys must
/// be strictly ascending (duplicates and hash collisions alike) and every
/// gain finite. Empty models are rejected: no resource means no model.
pub fn validate(data: &[u8]) -> io::Result<usize> {
    let count = header(data).ok_or_else(invalid)?;
    if data.len() > LIMIT || count > 8_000_000 {
        return Err(invalid());
    }
    let mut last: Option<u64> = None;
    for i in 0..count {
        let pos = HEADER + i * 8;
        let k = u64_at(data, pos).ok_or_else(invalid)?;
        if last.is_some_and(|p| k <= p) {
            return Err(invalid());
        }
        last = Some(k);
        if !gain_at(data, HEADER + count * 8 + i * 4)
            .ok_or_else(invalid)?
            .is_finite()
        {
            return Err(invalid());
        }
    }
    Ok(count)
}
/// The verification worker builds a small directory over the sorted key
/// array. Most transitions are absent, so reject them without paging in keys.
pub struct Buckets {
    start: Vec<u32>,
    bits: Vec<u64>,
}

impl Buckets {
    pub fn build(data: &[u8]) -> io::Result<Self> {
        let count = validate(data)?;
        let mut start = vec![0u32; 65537];
        let mut bits = vec![0u64; 65536];
        for i in 0..count {
            let k = u64_at(data, HEADER + i * 8).ok_or_else(invalid)?;
            let bucket = (k >> 48) as usize;
            start[bucket + 1] += 1;
            bits[bucket] |= 1 << (k & 63);
        }
        for i in 1..start.len() {
            start[i] += start[i - 1];
        }
        Ok(Self { start, bits })
    }
    pub fn count(&self) -> usize {
        self.start[65536] as usize
    }
    #[inline]
    pub fn score(&self, data: &[u8], before: Option<&str>, previous: &str, next: &str) -> f64 {
        let k = key(before, previous, next);
        let bucket = (k >> 48) as usize;
        if self.bits[bucket] & (1 << (k & 63)) == 0 {
            return 0.;
        }
        let mut lo = self.start[bucket] as usize;
        let mut hi = self.start[bucket + 1] as usize;
        while lo < hi {
            let mid = (hi + lo) / 2;
            match u64_at(data, HEADER + mid * 8).map(|v| v.cmp(&k)) {
                Some(std::cmp::Ordering::Less) => lo = mid + 1,
                Some(std::cmp::Ordering::Greater) => hi = mid,
                Some(std::cmp::Ordering::Equal) => {
                    return gain_at(data, HEADER + self.count() * 8 + mid * 4).unwrap_or_default()
                        as f64;
                }
                None => break,
            }
        }
        0.
    }
}

/// Compile UTF-8 TSV (trigrams prepend a nonempty word to the three columns) (previous, next, finite gain; an empty
/// first column is sentence start) into the same MSNG v1 image. Format
/// conversion and validation only: rejects ambiguous separators, control
/// characters, overlong words, non-finite gains, duplicate or colliding
/// keys, empty input and oversized data.
#[cfg(feature = "compiler")]
pub fn compile(tsv: &str, trigram: bool) -> io::Result<Vec<u8>> {
    if tsv.len() > LIMIT {
        return Err(invalid());
    }
    let mut rows: Vec<(u64, f32)> = Vec::new();
    for line in tsv.lines() {
        let mut fields = line.split('\t');
        let before = if trigram {
            Some(
                fields
                    .next()
                    .filter(|s| clean(s) && s.len() <= WORD)
                    .ok_or_else(invalid)?,
            )
        } else {
            None
        };
        let (Some(previous), Some(next), Some(gain), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(invalid());
        };
        if (trigram && previous.is_empty())
            || (!previous.is_empty() && !clean(previous))
            || !clean(next)
            || previous.len() > WORD
            || next.len() > WORD
        {
            return Err(invalid());
        }
        let previous = if previous.is_empty() { BOS } else { previous };
        let gain: f32 = gain.parse().map_err(|_| invalid())?;
        if !gain.is_finite() {
            return Err(invalid());
        }
        if rows.len() >= 8_000_000 {
            return Err(invalid());
        }
        rows.push((key(before, previous, next), gain));
    }
    rows.sort_unstable_by_key(|&(k, _)| k);
    if rows.is_empty() || rows.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(invalid());
    }
    let size = rows
        .len()
        .checked_mul(RECORD)
        .and_then(|n| n.checked_add(HEADER))
        .filter(|&n| n <= LIMIT)
        .ok_or_else(invalid)?;
    let mut data = Vec::with_capacity(size);
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(&VERSION.to_le_bytes());
    data.extend_from_slice(&(rows.len() as u32).to_le_bytes());
    data.extend_from_slice(&0u32.to_le_bytes());
    for (k, _) in &rows {
        data.extend_from_slice(&k.to_le_bytes());
    }
    for (_, g) in rows {
        data.extend_from_slice(&g.to_le_bytes());
    }
    Ok(data)
}
