//! Bounded runs ordered by code then source order. Merge one homophone group at a time.
use super::*;
use anyhow::{Context, Result, bail, ensure};
use schemars::JsonSchema;
use serde::Deserialize;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap, HashSet},
    io::{BufRead, BufReader, BufWriter, Read, Seek, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// direct, mapping or phonetic
    pub kind: String,
    pub sources: Vec<Source>,
    pub output: PathBuf,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: PathBuf,
    /// tsv (key, text, weight) or rime (text, code, weight)
    pub format: String,
    /// score or frequency. Omit for mappings.
    pub weight: Option<String>,
    pub license: String,
    pub redistribute: bool,
    /// Explicitly permit character-based readings for missing codes.
    #[serde(default)]
    pub derive: bool,
    /// Later override and exclude sources take precedence.
    pub action: Option<String>,
}
#[derive(Debug)]
pub struct Problem {
    pub source: usize,
    pub line: usize,
    pub field: &'static str,
}
impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "invalid lexicon source {} line {} ({})",
            self.source, self.line, self.field
        )
    }
}
impl std::error::Error for Problem {}
pub fn local(path: &Path, output: bool) -> Result<()> {
    ensure!(!path.as_os_str().is_empty(), "missing_path");
    for part in path.components() {
        ensure!(part != std::path::Component::ParentDir, "invalid_path")
    }
    for a in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        if a == path && output {
            ensure!(!a.try_exists()?, "output_exists");
            continue;
        }
        let m = a.symlink_metadata()?;
        ensure!(
            if a == path { m.is_file() } else { m.is_dir() },
            "invalid_path"
        );
    }
    Ok(())
}
type Run = BufReader<File>;
#[derive(Default)]
struct Runs {
    rows: Vec<String>,
    files: Vec<Run>,
    size: usize,
    bytes: u64,
}
impl Runs {
    fn add(
        &mut self,
        key: &str,
        text: &str,
        score: f64,
        action: &str,
        source: usize,
    ) -> Result<()> {
        let line = format!("{key}\t{text}\t{score}\t{source}\t{action}\n");
        self.size += line.len() + 24;
        self.bytes += line.len() as u64;
        ensure!(self.bytes <= 2 * LIMIT, "expanded_size_limit");
        self.rows.push(line);
        if self.size >= 64 << 20 {
            self.flush()?
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if self.rows.is_empty() {
            return Ok(());
        }
        ensure!(self.files.len() < 128, "run_limit");
        self.rows.sort_by(|a, b| {
            a.split_once('\t')
                .unwrap()
                .0
                .cmp(b.split_once('\t').unwrap().0)
        });
        let mut file = BufWriter::new(tempfile::tempfile()?);
        for row in self.rows.drain(..) {
            file.write_all(row.as_bytes())?
        }
        file.rewind()?;
        self.files.push(BufReader::new(file.into_inner()?));
        self.size = 0;
        Ok(())
    }
}
type Heap = BinaryHeap<Reverse<(String, usize, String)>>;
fn advance(files: &mut [Run], i: usize, q: &mut Heap) -> Result<()> {
    let mut row = String::new();
    if files[i].read_line(&mut row)? > 0 {
        let (key, rest) = row.trim_end_matches('\n').split_once('\t').context("run")?;
        q.push(Reverse((key.into(), i, rest.into())))
    }
    Ok(())
}
#[derive(Default)]
struct Group {
    rows: Vec<(String, f64, bool)>,
    seen: BTreeMap<String, usize>,
}
impl Group {
    fn insert(&mut self, line: &str, duplicates: &mut [u64]) -> Result<()> {
        let (v, rest) = line.split_once('\t').context("run")?;
        let (s, rest) = rest.split_once('\t').context("run")?;
        let (source, op) = rest.split_once('\t').context("run")?;
        let value = (v.into(), s.parse()?, op != "exclude");
        if let Some(i) = self.seen.get(v) {
            duplicates[source.parse::<usize>()?] += 1;
            if op != "add" {
                self.rows[*i] = value
            }
        } else {
            ensure!(self.rows.len() < 65536, "group_limit");
            self.seen.insert(v.into(), self.rows.len());
            self.rows.push(value);
        }
        Ok(())
    }
}
struct Body {
    file: BufWriter<File>,
    offsets: Vec<u32>,
    postings: Vec<(String, f64, u32)>,
    size: usize,
}
impl Body {
    fn group(&mut self, key: &str, g: &mut Group, kind: &str) -> Result<()> {
        g.seen.clear();
        g.rows.retain(|r| r.2);
        if g.rows.is_empty() {
            return Ok(());
        }
        if kind == "mapping" {
            let values = g
                .rows
                .iter()
                .map(|r| r.0.as_str())
                .collect::<Vec<_>>()
                .join("\0");
            ensure!(values.len() <= 65536, "mapping_limit");
            g.rows.clear();
            g.rows.push((values, 0., true));
        } else if kind == "direct" {
            ensure!(g.rows.len() <= 4096, "too_many_homonyms")
        } else {
            g.rows.sort_by(|a, b| a.0.cmp(&b.0))
        }
        for (v, w, _) in g.rows.drain(..) {
            let n = self.offsets.len();
            ensure!(n < 8_000_000, "entry_limit");
            if kind == "phonetic" {
                self.postings.push((initials(key).collect(), w, n as u32))
            }
            self.offsets.push(self.size as u32);
            self.size += key.len() + 1 + v.len() + 8;
            ensure!(
                self.size + HEADER + (n + 2) * 4 + self.postings.len() * 4 <= LIMIT as usize,
                "output_limit"
            );
            write!(self.file, "{key}\0{v}")?;
            self.file.write_all(&w.to_le_bytes())?;
        }
        Ok(())
    }
    fn finish(mut self, kind: usize, file: &mut File) -> Result<()> {
        let mut out = BufWriter::new(file);
        ensure!(!self.offsets.is_empty(), "empty_index");
        out.write_all(MAGIC)?;
        out.write_all(&(kind as u32).to_le_bytes())?;
        out.write_all(&(self.offsets.len() as u32).to_le_bytes())?;
        self.offsets.push(self.size as u32);
        for o in self.offsets {
            out.write_all(&o.to_le_bytes())?
        }
        self.postings.sort_unstable_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.1.total_cmp(&a.1))
                .then(a.2.cmp(&b.2))
        });
        for (_, _, i) in self.postings {
            out.write_all(&i.to_le_bytes())?
        }
        self.file.rewind()?;
        io::copy(&mut self.file.into_inner()?, &mut out)?;
        out.flush()?;
        Ok(())
    }
}
fn score(n: f64, freq: bool) -> f64 {
    if freq {
        (n as f32 as f64).max(f64::EPSILON).ln() - 32.23619130191664
    } else {
        n
    }
}
type Readings = BTreeMap<char, BTreeMap<String, f64>>;
fn derive(word: &str, readings: &Readings) -> Option<Vec<String>> {
    let mut keys = vec![String::new()];
    for c in word.chars() {
        let r = readings.get(&c)?;
        if r.is_empty() {
            return None;
        }
        let threshold = r.values().sum::<f64>() * 0.05;
        let mut next = Vec::new();
        for code in r.iter().filter(|(_, w)| **w >= threshold).map(|(k, _)| k) {
            for k in &keys {
                if next.len() >= 256 {
                    return None;
                }
                next.push(if k.is_empty() {
                    code.clone()
                } else {
                    format!("{k} {code}")
                })
            }
        }
        keys = next;
    }
    Some(keys)
}
pub fn compile(req: Request) -> Result<Value> {
    let kind = req.kind.as_str();
    let id = KINDS
        .iter()
        .position(|k| *k == kind)
        .context("invalid_kind")?;
    ensure!((1..=64).contains(&req.sources.len()), "source_limit");
    local(&req.output, true)?;
    let mut runs = Runs::default();
    let mut reports = Vec::new();
    let mut readings = Readings::new();
    let mut pending = BufWriter::new(tempfile::tempfile()?);
    let mut licenses = BTreeSet::new();
    let mut total = 0;
    let mut explicit = HashSet::new();
    let mut source_scale = None;
    let need_derive = req.sources.iter().any(|s| s.derive);
    for (index, s) in req.sources.iter().enumerate() {
        local(&s.path, false)?;
        ensure!(clean(&s.license) && s.license.len() <= 256, "license");
        licenses.insert(s.license.clone());
        let action = s.action.as_deref().unwrap_or("add");
        ensure!(matches!(action, "add" | "override" | "exclude"), "action");
        let freq = s.weight.as_deref() == Some("frequency");
        ensure!(
            match kind {
                "mapping" => s.weight.is_none() && !s.derive,
                _ => freq || s.weight.as_deref() == Some("score"),
            },
            "weight_kind"
        );
        if kind != "mapping" {
            ensure!(
                source_scale.replace(freq).is_none_or(|scale| scale == freq),
                "mixed_weight_scale"
            );
        }
        ensure!(
            !s.derive || kind == "phonetic" && freq && action == "add",
            "derive"
        );
        let mut stream = BufReader::new(File::open(&s.path)?);
        let mut hash = Sha256::new();
        let mut header = match s.format.as_str() {
            "tsv" => false,
            "rime" if kind != "mapping" => true,
            _ => bail!("format"),
        };
        let mut columns = Vec::new();
        let mut list = false;
        let mut line = String::new();
        let mut count = 0u64;
        let mut exclusions = 0u64;
        let mut deferred = 0;
        let mut number = 0;
        loop {
            line.clear();
            number += 1;
            let problem = |field| Problem {
                source: index + 1,
                line: number,
                field,
            };
            let n = stream
                .by_ref()
                .take(8193)
                .read_line(&mut line)
                .map_err(|_| problem("utf8"))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            ensure!(total <= LIMIT, "source_limit");
            if n > 8192 {
                return Err(problem("length").into());
            }
            hash.update(line.as_bytes());
            let r = line.trim_end_matches(['\r', '\n']);
            let r = if number == 1 {
                r.trim_start_matches('\u{feff}')
            } else {
                r
            };
            if r.is_empty() || s.format == "rime" && r.starts_with('#') {
                continue;
            }
            if header {
                if r == "..." {
                    header = false;
                    continue;
                }
                if r.starts_with("columns:") {
                    if r != "columns:" || list || !columns.is_empty() {
                        return Err(problem("columns").into());
                    }
                    list = true
                } else if list && r.starts_with("  - ") {
                    let c = r[4..].trim();
                    if !matches!(c, "text" | "code" | "weight") || columns.contains(&c.to_owned()) {
                        return Err(problem("columns").into());
                    }
                    columns.push(c.to_owned());
                } else if !r.starts_with(' ') {
                    list = false
                }
                continue;
            }
            let a: Vec<_> = r.split('\t').collect();
            let (k, v, w, cost) = if s.format == "rime" {
                if columns.is_empty() {
                    columns = vec!["text".into(), "code".into(), "weight".into()]
                }
                if a.len() > columns.len() {
                    return Err(problem("columns").into());
                }
                let get = |field: &str| {
                    columns
                        .iter()
                        .position(|c| c == field)
                        .and_then(|i| a.get(i))
                        .copied()
                        .unwrap_or("")
                        .trim()
                };
                (get("code"), get("text"), get("weight"), "0")
            } else {
                if !(match kind {
                    "mapping" => a.len() == 2,
                    "phonetic" => matches!(a.len(), 3 | 4),
                    _ => a.len() == 3,
                }) {
                    return Err(problem("columns").into());
                }
                (
                    a[0],
                    a[1],
                    a.get(2).copied().unwrap_or("0"),
                    a.get(3).copied().unwrap_or("0"),
                )
            };
            let weight = if w.is_empty() && s.format == "rime" {
                0.
            } else {
                w.parse::<f64>().map_err(|_| problem("weight"))?
            };
            let cost = cost.parse::<f64>().map_err(|_| problem("cost"))?;
            if !weight.is_finite()
                || if freq {
                    !(0.0..=f32::MAX as f64).contains(&weight)
                } else {
                    weight.abs() > 100.
                }
            {
                return Err(problem("weight").into());
            }
            if !(0.0..=100.).contains(&cost) {
                return Err(problem("cost").into());
            }
            let w = score(weight, freq) - cost;
            count += 1;
            if action == "exclude" {
                exclusions += 1
            }
            if k.is_empty() && s.derive && valid(kind, "_", v) {
                writeln!(pending, "{index}\t{v}\t{w}")?;
                deferred += 1;
                continue;
            }
            if !valid(kind, k, v) {
                return Err(problem("key_or_text").into());
            }
            if need_derive {
                if v.chars().count() == 1 && !k.contains(' ') {
                    ensure!(readings.len() < 200000, "reading_limit");
                    let map = readings.entry(v.chars().next().unwrap()).or_default();
                    ensure!(map.len() < 1024, "reading_limit");
                    match action {
                        "exclude" => {
                            map.remove(k);
                        }
                        "override" => {
                            map.insert(k.into(), weight);
                        }
                        _ => {
                            map.entry(k.into()).or_insert(weight);
                        }
                    }
                } else if action == "override" {
                    explicit.insert(v.to_owned());
                }
            }
            runs.add(k, v, w, action, index)?;
        }
        if header || count == 0 {
            return Err(Problem {
                source: index + 1,
                line: number,
                field: "header",
            }
            .into());
        }
        reports.push(json!({"sha256":format!("{:x}",hash.finalize()),"license":s.license,"rows":count,"action":action,"weight":s.weight,"exclusions":exclusions,"pending":deferred,"derived":0,"ambiguous":0,"unresolved":0,"superseded":0}));
    }
    pending.rewind()?;
    for line in BufReader::new(pending.into_inner()?).lines() {
        let line = line?;
        let mut parts = line.split('\t');
        let index = parts.next().context("run")?.parse::<usize>()?;
        let word = parts.next().context("run")?;
        let w = parts.next().context("run")?.parse()?;
        let stats = &mut reports[index];
        let mut add =
            |field: &str, n: u64| stats[field] = json!(stats[field].as_u64().unwrap() + n);
        if explicit.contains(word) {
            add("superseded", 1);
            continue;
        }
        let Some(keys) = derive(word, &readings) else {
            add("unresolved", 1);
            continue;
        };
        if keys.len() > 1 {
            add("ambiguous", 1)
        }
        for k in keys {
            ensure!(valid(kind, &k, word), "derived_length");
            runs.add(&k, word, w, "add", index)?;
            add("derived", 1)
        }
    }
    runs.flush()?;
    let mut body = Body {
        file: BufWriter::new(tempfile::tempfile()?),
        offsets: vec![],
        postings: vec![],
        size: 0,
    };
    let mut heap = Heap::new();
    for i in 0..runs.files.len() {
        advance(&mut runs.files, i, &mut heap)?
    }
    let mut group = Group::default();
    let mut current = String::new();
    let mut duplicates = vec![0u64; reports.len()];
    while let Some(Reverse((k, i, rest))) = heap.pop() {
        if k != current {
            body.group(&current, &mut group, kind)?;
            current = k;
        }
        group.insert(&rest, &mut duplicates)?;
        advance(&mut runs.files, i, &mut heap)?;
    }
    body.group(&current, &mut group, kind)?;
    for (r, n) in reports.iter_mut().zip(&duplicates) {
        r["duplicates"] = json!(n);
    }
    let duplicates = duplicates.into_iter().sum::<u64>();
    let directory = req
        .output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = NamedTempFile::new_in(directory)?;
    body.finish(id, tmp.as_file_mut())?;
    tmp.as_file().sync_all()?;
    let mut meta = inspect(tmp.reopen()?)?;
    meta["license"] = json!(licenses.into_iter().collect::<Vec<_>>().join(", "));
    ensure!(
        meta["license"].as_str().unwrap().len() <= 256,
        "license_limit"
    );
    meta["redistribute"] = json!(req.sources.iter().all(|s| s.redistribute));
    tmp.persist_noclobber(req.output)?;
    Ok(json!({"resource":meta,"sources":reports,"duplicates":duplicates}))
}
