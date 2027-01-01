//! The input thread only queues feedback and borrows the most recent immutable snapshot.
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicUsize, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread,
};

type Counts = BTreeMap<(String, String), i32>;
type Snapshot = Arc<RwLock<BTreeMap<String, Arc<Counts>>>>;
struct Pending(Arc<AtomicUsize>);
impl Pending {
    fn new(pending: &Arc<AtomicUsize>) -> Self {
        pending.fetch_add(1, Ordering::Relaxed);
        Self(pending.clone())
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}
type Update = (String, Vec<(String, String, i32)>, Pending);
pub struct Learning {
    failed: Arc<std::sync::atomic::AtomicBool>,
    snapshot: Snapshot,
    pending: Arc<AtomicUsize>,
    tx: Option<SyncSender<Update>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Learning {
    pub fn start(path: PathBuf) -> Self {
        let failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let error = failed.clone();
        let snapshot = Snapshot::default();
        let view = snapshot.clone();
        let pending = Arc::new(AtomicUsize::new(0));
        let loading = Pending::new(&pending);
        let (tx, rx) = sync_channel::<Update>(128);
        let worker = thread::Builder::new()
            .name("word-preferences".into())
            .spawn(move || {
                let Ok((lock, mut counts)) = load(&path) else {
                    error.store(true, Ordering::Release);
                    return;
                };
                let publish = |counts: &BTreeMap<String, Arc<Counts>>| {
                    if let Ok(mut current) = view.write() {
                        *current = counts.clone()
                    }
                };
                publish(&counts);
                drop(loading);
                let Some(_guard) = lock else {
                    error.store(true, Ordering::Release);
                    return;
                };
                while let Ok((domain, rows, _pending)) = rx.recv() {
                    if counts.len() >= 64 && !counts.contains_key(&domain) {
                        error.store(true, Ordering::Release);
                        continue;
                    }
                    let mut next = counts.clone();
                    let map = Arc::make_mut(next.entry(domain).or_default());
                    if !update(map, rows) {
                        error.store(true, Ordering::Release);
                    }
                    if save(&path, &next).is_ok() {
                        counts = next;
                        publish(&counts);
                    } else {
                        error.store(true, Ordering::Release);
                    }
                }
            })
            .ok();
        Self {
            failed,
            snapshot,
            pending,
            tx: Some(tx),
            worker,
        }
    }
    pub fn read(&self, key: &str, consistent: bool) -> Option<Arc<Counts>> {
        if consistent && self.pending.load(Ordering::Acquire) != 0 {
            return None;
        }
        match self.snapshot.try_read() {
            Ok(s) => Some(s.get(key).cloned().unwrap_or_default()),
            Err(_) if consistent => None,
            Err(_) => Some(Arc::default()),
        }
    }
    pub fn warning(&self) -> bool {
        self.failed.swap(false, Ordering::AcqRel)
    }
    pub fn record(&self, domain: String, rows: Vec<(String, String, i32)>) {
        if let Some(tx) = &self.tx
            && tx
                .try_send((domain, rows, Pending::new(&self.pending)))
                .is_err()
        {
            self.failed.store(true, Ordering::Release);
        }
    }
}
impl Drop for Learning {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
fn load(dir: &Path) -> io::Result<(Option<File>, BTreeMap<String, Arc<Counts>>)> {
    fs::create_dir_all(dir)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("writer.lock"))?;
    let writer = lock.try_lock().ok().map(|_| lock);
    let mut data = BTreeMap::new();
    let path = dir.join("words.json");
    if path.try_exists()? {
        let info = path.symlink_metadata()?;
        if !info.is_file() || info.len() > 8 * 1024 * 1024 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let rows: Vec<(String, String, String, i32)> =
            serde_json::from_reader(io::BufReader::new(File::open(path)?))?;
        for (domain, code, word, n) in rows {
            let map: &mut Arc<Counts> = data.entry(domain).or_default();
            Arc::make_mut(map).insert((code, word), n);
        }
    }
    Ok((writer, data))
}
fn save(dir: &Path, data: &BTreeMap<String, Arc<Counts>>) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    let entries: Vec<_> = data
        .iter()
        .flat_map(|(d, rows)| {
            rows.iter()
                .map(move |((code, text), count)| (d, code, text, count))
        })
        .collect();
    let bytes = serde_json::to_vec(&entries)?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist(dir.join("words.json"))?;
    Ok(())
}

pub(crate) fn update(map: &mut Counts, rows: Vec<(String, String, i32)>) -> bool {
    let mut valid = true;
    // One delivered composition may contain different words with the same reading.
    // Neither they nor a reselected word should compete with their own batch.
    let touched: std::collections::HashSet<_> = rows
        .iter()
        .map(|(k, w, _)| (k.as_str(), w.as_str()))
        .collect();
    let mut learned = std::collections::BTreeSet::new();
    for (code, text, n) in &rows {
        if code.is_empty() || code.len() > 64 || text.is_empty() || text.len() > 160 {
            continue;
        }
        let key = (code.clone(), text.clone());
        let n = *n;
        if n == 0 {
            match map.get_mut(&key) {
                Some(count) if *count > 1 => *count -= 1,
                Some(1) => {
                    map.remove(&key);
                }
                _ => {}
            }
        } else {
            if map.len() >= 4096 && !map.contains_key(&key) {
                // Keep deletion markers and explicit phrase codes even at capacity.
                let victim = map
                    .iter()
                    .filter(|((k, w), count)| {
                        **count > 0
                            && !k.starts_with('\0')
                            && !touched.contains(&(k.as_str(), w.as_str()))
                    })
                    .min_by_key(|(_, count)| **count)
                    .map(|(key, _)| key.clone());
                let Some(victim) = victim else {
                    valid = false;
                    continue;
                };
                map.remove(&victim);
            }
            if n > 0 && !code.starts_with('\0') {
                learned.insert(code);
            }
            let count = map.entry(key).or_default();
            *count = if n < 0 {
                -1
            } else {
                (*count).max(0).saturating_add(n).min(255)
            };
        }
    }
    // A new choice weakens only its homophones, once per committed reading.
    // Unrelated typing must not erase a preference.
    for code in learned {
        for ((k, w), count) in map
            .range_mut((code.clone(), String::new())..)
            .take_while(|((k, _), _)| k == code)
        {
            if *count > 1 && !touched.contains(&(k.as_str(), w.as_str())) {
                *count /= 2;
            }
        }
    }
    valid
}
