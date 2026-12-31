//! Immutable lexicons. Two sorted offset ranges share the same UTF-8 payload.
//! Phonetic prefixes are contiguous intervals, initials are secondary postings.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs::File, io, ops::Range, sync::Arc};
pub mod bigram;
#[cfg(feature = "compiler")]
pub mod compiler;
const MAGIC: &[u8; 8] = b"INKLEX03";
const LIMIT: u64 = 1 << 30;
const HEADER: usize = 16;
const KINDS: [&str; 3] = ["direct", "phonetic", "mapping"];
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid_lexicon")
}
fn u32_at(data: &[u8], pos: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?) as usize)
}
fn clean(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(char::is_control)
}
fn valid(kind: &str, key: &str, value: &str) -> bool {
    if !clean(key) || !clean(value) {
        return false;
    }
    match kind {
        "direct" => {
            key.len() <= 64
                && !key.chars().any(char::is_whitespace)
                && value.len() <= 160
                && value.trim() == value
        }
        "phonetic" => {
            key.len() <= 256
                && key
                    .split(' ')
                    .all(|s| !s.is_empty() && !s.chars().any(char::is_whitespace))
                && value.len() <= 512
        }
        "mapping" => key.len() <= 255 && value.len() <= 4096,
        _ => false,
    }
}
/// Constraint on the next canonical unit of a reading. The reader holds no
/// language knowledge: callers classify spellings, the index only answers
/// which records terminate, which continue, and where a bounded scan stopped.
#[derive(Clone, Copy, Debug)]
pub enum Constraint<'a> {
    /// One exact canonical unit; never a string-prefix match (an != ang).
    Exact(&'a str),
    /// Any of a nonempty, ordered, deduplicated set of complete units.
    Set(&'a [&'a str]),
    /// A trailing unfinished unit given by its prefix; terminal matches only.
    Prefix(&'a str),
}
/// One matched unit with its terminal record interval and continuation interval.
/// The two are independent: a unit may have homonyms but no deeper words, or
/// deeper words without any terminating record.
#[derive(Clone, Debug)]
pub struct Matched {
    pub unit: String,
    pub ends: Range<usize>,
    pub next: Range<usize>,
}
/// Result of one constrained advance. `cursor` resumes set/prefix enumeration
/// without re-emitting earlier units; `exhausted` is false when a budget cut
/// the enumeration short.
#[derive(Clone, Debug, Default)]
pub struct Advanced {
    pub matches: Vec<Matched>,
    pub cursor: usize,
    pub exhausted: bool,
}
pub struct Index {
    data: memmap2::Mmap,
    count: usize,
    start: usize,
    kind: &'static str,
}
impl Index {
    /// Only remap the same immutable file handle already checked by open().
    pub fn map(file: &File) -> Result<Arc<Self>, i32> {
        if !matches!(file.metadata().map_err(|_| 2)?.len(), 20..=LIMIT) {
            return Err(2);
        }
        let data = unsafe { memmap2::Mmap::map(file).map_err(|_| 2)? };
        let count = u32_at(&data, 12).ok_or(2)?;
        let kind = *KINDS.get(u32_at(&data, 8).ok_or(2)?).ok_or(2)?;
        if &data[..8] != MAGIC || count == 0 || count > 8_000_000 || count > data.len() / 4 {
            return Err(2);
        }
        let start = HEADER + (count + 1) * 4 + if kind == "phonetic" { count * 4 } else { 0 };
        if start >= data.len() {
            return Err(2);
        }
        Ok(Arc::new(Self {
            data,
            count,
            start,
            kind,
        }))
    }
    /// For a previously inspected immutable artifact. A digest match checks
    /// all bytes including the posting order without re-walking every reading.
    pub fn verified(file: &File, meta: &Value) -> Result<Arc<Self>, i32> {
        let view = Self::map(file)?;
        if meta["entries"] != view.count
            || meta["format"] != 3
            || meta["kind"] != view.kind
            || meta["size"] != view.data.len()
            || meta["sha256"] != format!("{:x}", Sha256::digest(&view.data))
            || view.offset(0) != Some(view.start)
            || view.offset(view.count) != Some(view.data.len())
        {
            return Err(2);
        }
        let mut last = view.start;
        for i in 1..=view.count {
            let end = view.offset(i).ok_or(2)?;
            if end < last + 11 || end > view.data.len() || end - last > 65800 {
                return Err(2);
            }
            last = end;
        }
        if view.kind == "phonetic"
            && (0..view.count).any(|i| view.posting(i).is_none_or(|p| p >= view.count))
        {
            return Err(2);
        }
        Ok(view)
    }
    pub fn open(file: File, meta: &Value) -> Result<Arc<Self>, i32> {
        let x = Self::map(&file)?;
        let info = x.inspect().map_err(|_| 2)?;
        if ["kind", "size", "sha256", "initial", "format", "entries"]
            .iter()
            .any(|k| info[*k] != meta[*k])
        {
            return Err(2);
        }
        Ok(x)
    }
    pub fn kind(&self) -> &str {
        self.kind
    }
    fn offset(&self, i: usize) -> Option<usize> {
        if i > self.count {
            return None;
        }
        u32_at(&self.data, HEADER + i * 4)?.checked_add(self.start)
    }
    fn posting(&self, i: usize) -> Option<usize> {
        if self.kind != "phonetic" || i >= self.count {
            return None;
        }
        u32_at(&self.data, HEADER + (self.count + 1 + i) * 4)
    }
    pub fn row(&self, i: usize) -> Option<(usize, &str, &str, f64)> {
        let b = self.data.get(self.offset(i)?..self.offset(i + 1)?)?;
        if b.len() > 65800 {
            return None;
        }
        let (s, f) = b.split_at_checked(b.len().checked_sub(8)?)?;
        let (k, v) = std::str::from_utf8(s).ok()?.split_once('\0')?;
        Some((i + 1, k, v, f64::from_le_bytes(f.try_into().ok()?)))
    }
    pub fn inspect(&self) -> io::Result<Value> {
        if self.offset(0) != Some(self.start) || self.offset(self.count) != Some(self.data.len()) {
            return Err(invalid());
        }
        let mut initial = BTreeSet::new();
        let mut last = "";
        let mut run = 0;
        let mut seen = vec![
            false;
            if self.kind == "phonetic" {
                self.count
            } else {
                0
            }
        ];
        let mut prev = String::new();
        let mut prev_score = f64::INFINITY;
        for i in 0..self.count {
            let (_, k, v, w) = self.row(i).ok_or_else(invalid)?;
            if k < last
                || !w.is_finite()
                || (self.kind == "mapping"
                    && (k == last
                        || v.len() > 65536
                        || !v.split('\0').all(|s| valid(self.kind, k, s))))
                || (self.kind != "mapping" && !valid(self.kind, k, v))
            {
                return Err(invalid());
            }
            run = if last == k { run + 1 } else { 1 };
            if run > 65536
                || self.kind == "phonetic" && !(-200.0..=100.0).contains(&w)
                || self.kind == "direct" && (run > 4096 || w.abs() > 100.)
            {
                return Err(invalid());
            }
            if initial.len() <= 1024 {
                initial.insert(k.chars().next().ok_or_else(invalid)?);
            }
            last = k;
            if self.kind == "phonetic" {
                let id = self.posting(i).ok_or_else(invalid)?;
                if id >= self.count || seen[id] {
                    return Err(invalid());
                }
                seen[id] = true;
                let (_, code, _, score) = self.row(id).ok_or_else(invalid)?;
                let ord = initials(code).cmp(prev.chars());
                if ord.is_lt() || ord.is_eq() && score > prev_score {
                    return Err(invalid());
                }
                prev.clear();
                prev.extend(initials(code));
                prev_score = score;
            }
        }
        if initial.len() > 1024 {
            initial.clear()
        }
        Ok(
            json!({"kind":self.kind,"format":3,"size":self.data.len(),"entries":self.count,
          "initial":initial.into_iter().collect::<String>(),"sha256":format!("{:x}",Sha256::digest(&self.data))}),
        )
    }
    pub fn lower(&self, key: &str) -> usize {
        let mut lo = 0;
        let mut hi = self.count;
        while lo < hi {
            let m = (lo + hi) / 2;
            if self.row(m).is_some_and(|r| r.1 < key) {
                lo = m + 1
            } else {
                hi = m
            }
        }
        lo
    }
    pub fn exact_end(&self, key: &str) -> usize {
        let (mut l, mut h) = (0, self.count);
        while l < h {
            let m = (l + h) / 2;
            if self.row(m).is_some_and(|r| r.1 <= key) {
                l = m + 1
            } else {
                h = m
            }
        }
        l
    }
    pub fn len(&self) -> usize {
        self.count
    }
    /// First row whose key neither precedes nor extends `prefix`.
    pub fn upper(&self, prefix: &str) -> usize {
        let mut lo = 0;
        let mut hi = self.count;
        while lo < hi {
            let m = (lo + hi) / 2;
            if self
                .row(m)
                .is_some_and(|r| r.1 < prefix || r.1.starts_with(prefix))
            {
                lo = m + 1
            } else {
                hi = m
            }
        }
        lo
    }
    /// Contiguous interval of records whose key starts with `prefix`.
    pub fn range(&self, prefix: &str) -> Range<usize> {
        self.lower(prefix)..self.upper(prefix)
    }
    pub fn first(&self, key: &str) -> Option<(&str, &str)> {
        let (_, k, v, _) = self.row(self.lower(key))?;
        k.starts_with(key).then_some((k, v))
    }
    /// Enumerate distinct next units, skipping entire subtrees by binary search.
    /// The returned row cursor resumes the same prefix without materializing a trie.
    pub fn children<'a>(
        &'a self,
        prefix: &str,
        cursor: usize,
        budget: usize,
        mut emit: impl FnMut(&'a str),
    ) -> usize {
        if self.kind != "phonetic" || prefix.len() > 256 {
            return self.count;
        }
        let mut stem = prefix.to_owned();
        if !stem.is_empty() {
            stem.push(' ')
        }
        let mut i = self.lower(&stem).max(cursor);
        for _ in 0..budget {
            let Some(tail) = self.row(i).and_then(|r| r.1.strip_prefix(&stem)) else {
                return self.count;
            };
            let child = tail.split(' ').next().unwrap();
            emit(child);
            // All descendants begin with ASCII space. '!' is its immediate successor.
            i = self.lower(&format!("{stem}{child}!")).max(i + 1);
        }
        i
    }
    /// Read up to `limit` records inside an interval, emitting (reading, word,
    /// frequency). Returns how many were read so a caller can page without loss.
    pub fn rows_in(
        &self,
        range: Range<usize>,
        limit: usize,
        mut emit: impl FnMut(&str, &str, f64),
    ) -> usize {
        let mut n = 0;
        for i in range {
            if n >= limit {
                break;
            }
            if let Some((_, k, v, w)) = self.row(i) {
                emit(k, v, w);
                n += 1;
            }
        }
        n
    }
    /// Advance one unit inside `at`, the interval of records sharing `stem`
    /// (already space-terminated when nonempty). Small sets binary-search each
    /// unit; large sets and trailing prefixes enumerate the actual out-edges so
    /// no input path materializes the full combination of syllables.
    pub fn advance(
        &self,
        stem: &str,
        at: Range<usize>,
        unit: Constraint<'_>,
        budget: usize,
        cursor: usize,
    ) -> Advanced {
        let mut out = Advanced {
            matches: Vec::new(),
            cursor,
            exhausted: true,
        };
        if self.kind != "phonetic" || at.start >= at.end || budget == 0 {
            out.exhausted = at.start >= at.end;
            return out;
        }
        let push = |u: &str, out: &mut Advanced| {
            let full = format!("{stem}{u}");
            let lo = self.lower(&full).max(at.start);
            let hi = self.exact_end(&full).min(at.end);
            let ends = if lo < hi { lo..hi } else { 0..0 };
            let deep = format!("{full} ");
            let lo = self.lower(&deep).max(at.start);
            let hi = self.upper(&deep).min(at.end);
            let next = if lo < hi { lo..hi } else { 0..0 };
            if ends.is_empty() && next.is_empty() {
                return;
            }
            out.matches.push(Matched {
                unit: u.to_owned(),
                ends,
                next,
            });
        };
        match unit {
            Constraint::Exact(u) if !u.is_empty() && cursor == 0 => {
                push(u, &mut out);
                out.cursor = 1;
            }
            Constraint::Set(us) if !us.is_empty() && us.len() <= 64 => {
                out.cursor = cursor.saturating_add(budget).min(us.len());
                out.exhausted = out.cursor == us.len();
                for u in us.get(cursor..out.cursor).unwrap_or_default() {
                    if !u.is_empty() {
                        push(u, &mut out);
                    }
                }
            }
            Constraint::Set(us) if !us.is_empty() => {
                self.enumerate(stem, &at, unit, budget, cursor, &mut out)
            }
            Constraint::Prefix(p) if !p.is_empty() => {
                self.enumerate(stem, &at, unit, budget, cursor, &mut out)
            }
            _ => {}
        }
        out
    }
    fn enumerate(
        &self,
        stem: &str,
        at: &Range<usize>,
        unit: Constraint<'_>,
        budget: usize,
        cursor: usize,
        out: &mut Advanced,
    ) {
        let mut i = self.lower(stem).max(at.start).max(cursor);
        let scan_cap = budget.saturating_mul(32).max(64);
        let (mut visited, mut matched) = (0, 0);
        out.exhausted = false;
        while i < at.end && visited < scan_cap && matched < budget {
            let Some(tail) = self.row(i).and_then(|r| r.1.strip_prefix(stem)) else {
                out.exhausted = true;
                break;
            };
            let child = tail.split(' ').next().unwrap();
            visited += 1;
            let take = match unit {
                Constraint::Set(us) => us.binary_search(&child).is_ok(),
                Constraint::Prefix(p) => child.starts_with(p),
                _ => false,
            };
            if take {
                matched += 1;
                let full = format!("{stem}{child}");
                let lo = self.lower(&full).max(at.start);
                let hi = self.exact_end(&full).min(at.end);
                let ends = if lo < hi { lo..hi } else { 0..0 };
                let next = if matches!(unit, Constraint::Set(_)) {
                    let deep = format!("{full} ");
                    let lo = self.lower(&deep).max(at.start);
                    let hi = self.upper(&deep).min(at.end);
                    if lo < hi { lo..hi } else { 0..0 }
                } else {
                    0..0
                };
                out.matches.push(Matched {
                    unit: child.to_owned(),
                    ends,
                    next,
                });
            }
            // All descendants begin with ASCII space; '!' is its successor.
            i = self.lower(&format!("{stem}{child}!")).max(i + 1);
        }
        out.cursor = i.min(at.end);
        if i >= at.end || self.row(i).and_then(|r| r.1.strip_prefix(stem)).is_none() {
            out.exhausted = true;
        }
    }
    /// Scan the initials posting bucket `key` in base-score order. `check`
    /// validates the full per-unit constraints of a candidate reading; `emit`
    /// receives the matches. Returns (postings scanned incl. filtered, bucket
    /// exhausted) so a caller resumes with `skip + scanned` and can reach a
    /// match that lies past the first page.
    pub fn initials_scan<'a>(
        &'a self,
        key: &str,
        skip: usize,
        budget: usize,
        mut check: impl FnMut(&str) -> bool,
        mut emit: impl FnMut(&'a str, &'a str, f64),
    ) -> (usize, bool) {
        if self.kind != "phonetic" || key.is_empty() {
            return (0, true);
        }
        let (mut l, mut h) = (0, self.count);
        while l < h {
            let m = (l + h) / 2;
            if self
                .posting(m)
                .and_then(|i| self.row(i))
                .is_some_and(|r| initials(r.1).cmp(key.chars()).is_lt())
            {
                l = m + 1
            } else {
                h = m
            }
        }
        let mut scanned = 0;
        let mut p = l.saturating_add(skip);
        while scanned < budget && p < self.count {
            let Some((_, k, v, w)) = self.posting(p).and_then(|i| self.row(i)) else {
                break;
            };
            if !initials(k).eq(key.chars()) {
                break;
            }
            scanned += 1;
            p += 1;
            if check(k) {
                emit(k, v, w);
            }
        }
        let exhausted = p >= self.count
            || self
                .posting(p)
                .and_then(|i| self.row(i))
                .is_none_or(|r| !initials(r.1).eq(key.chars()));
        (scanned, exhausted)
    }
}
fn initials(code: &str) -> impl Iterator<Item = char> + '_ {
    code.split(' ').filter_map(|s| s.chars().next())
}
pub fn inspect(file: File) -> io::Result<Value> {
    Index::map(&file).map_err(|_| invalid())?.inspect()
}

impl Index {
    pub fn lookup(&self, key: &str, limit: usize, mut emit: impl FnMut(&str, f64)) {
        let mut pos = self.lower(key);
        for _ in 0..limit {
            let Some((next, k, v, w)) = self.row(pos) else {
                break;
            };
            if k != key {
                break;
            }
            emit(v, w);
            pos = next;
        }
    }
    pub fn contains(&self, key: &str) -> bool {
        self.row(self.lower(key))
            .is_some_and(|(_, k, _, _)| k == key)
    }
    // Keep offsets rather than expanding all homonyms into owned candidates.
    pub fn positions(&self, key: &str) -> Vec<usize> {
        let mut pos = self.lower(key);
        let mut hits = Vec::new();
        for _ in 0..4096 {
            let Some((next, k, _, weight)) = self.row(pos) else {
                break;
            };
            if k != key {
                break;
            }
            hits.push((pos, weight));
            pos = next;
        }
        hits.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut seen = std::collections::HashSet::new();
        hits.into_iter()
            .filter_map(|(offset, _)| seen.insert(self.text(offset)?).then_some(offset))
            .collect()
    }
    pub fn text(&self, offset: usize) -> Option<&str> {
        Some(self.row(offset)?.2)
    }
    pub fn ranked(&self, key: &str, limit: usize, emit: impl FnMut(&str, f64)) {
        self.ranked_until(key, limit, None, emit)
    }
    pub fn ranked_until(
        &self,
        key: &str,
        limit: usize,
        deadline: Option<std::time::Instant>,
        mut emit: impl FnMut(&str, f64),
    ) {
        if limit == 0 {
            return;
        }
        // Files are sorted by code only. Select the highest scores, preserving
        // file order on ties just like the inline stable sort.
        let mut pos = self.lower(key);
        let mut hits = Vec::new();
        for i in 0..4096 {
            if i % 32 == 0 && deadline.is_some_and(|d| std::time::Instant::now() >= d) {
                return;
            }
            let Some((next, k, v, w)) = self.row(pos) else {
                break;
            };
            if k != key {
                break;
            }
            hits.push((v, w, i));
            pos = next;
        }
        let cmp = |&(_, a, i): &(&str, f64, usize), &(_, b, j): &(&str, f64, usize)| {
            b.total_cmp(&a).then(i.cmp(&j))
        };
        if hits.len() > limit {
            hits.select_nth_unstable_by(limit, cmp);
            hits.truncate(limit);
        }
        hits.sort_unstable_by(cmp);
        for (v, w, _) in hits {
            emit(v, w);
        }
    }
    pub fn prefix(&self, key: &str, limit: usize, mut emit: impl FnMut(&str)) {
        let mut pos = self.exact_end(key);
        for _ in 0..limit {
            let Some((next, k, v, _)) = self.row(pos) else {
                break;
            };
            if !k.starts_with(key) {
                break;
            }
            emit(v);
            pos = next;
        }
    }
    pub fn continuation(&self, prefix: &str, out: &mut String) {
        if prefix.len() >= 64 {
            return;
        }
        let mut pos = self.exact_end(prefix);
        while out.len() < 4096
            && let Some((_, k, _, _)) = self.row(pos)
        {
            let Some(c) = k.strip_prefix(prefix).and_then(|s| s.chars().next()) else {
                break;
            };
            if !out.contains(c) {
                out.push(c)
            }
            let Some(next) =
                char::from_u32(c as u32 + 1).or_else(|| (c == '\u{d7ff}').then_some('\u{e000}'))
            else {
                break;
            };
            pos = self.lower(&format!("{prefix}{next}"));
        }
    }
}
