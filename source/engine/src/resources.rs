//! Per-runtime verified resources. Core supplies authorized file handles;
//! only engine readers interpret formats and manage their weak views.
use crate::config::PREPARING;
use inkflow_project_data::{resources::digest, schemes};
use serde_json::Value;
use std::{
    cell::RefCell,
    io::Read,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

static LOADS: AtomicUsize = AtomicUsize::new(0);
struct Load;
impl Load {
    fn acquire() -> Result<Self> {
        LOADS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 4).then_some(n + 1)
            })
            .map_err(|_| PREPARING)?;
        Ok(Self)
    }
}
impl Drop for Load {
    fn drop(&mut self) {
        LOADS.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) struct Program {
    pub definition: Value,
    pub initial: String,
    pub inline:Option<Arc<crate::Dictionary>>,
    pub table: Arc<crate::config::Table>,
}
impl Program {
    fn read(file: std::fs::File, descriptor: &Value) -> Result<Self> {
        let object = &descriptor["object"];
        let mut bytes = Vec::new();
        file.take(1_000_001)
            .read_to_end(&mut bytes)
            .map_err(|_| 2)?;
        if bytes.len() > 1_000_000
            || object["size"] != bytes.len()
            || object["sha256"] != digest(&bytes)
        {
            return Err(2);
        }
        let mut definition: Value = serde_json::from_slice(&bytes).map_err(|_| 2)?;
        if !definition.is_object()
            || &schemes::descriptor(&definition, object.clone()) != descriptor
        {
            return Err(2);
        }
        let version = definition
            .as_object_mut()
            .ok_or(2)?
            .remove("version")
            .ok_or(2)?;
        if version != inkflow_project_data::digest_json(&definition) {
            return Err(2);
        }
        schemes::validate(&definition).map_err(|_| 2)?;
        let initial = schemes::initial(&definition);
        let table = crate::config::load_table(&definition)?;
        // Plan::resolve only needs presence; avoid retaining a second full copy.
        if let Some(rows) = definition.get_mut("table") {
            *rows = Value::Array(Vec::new());
        }
        let inline=(definition["base"]=="inline").then(||crate::Dictionary::inline(&definition)).transpose().map_err(|_|2)?;
        Ok(Self {
            inline,definition,
            table,
            initial,
        })
    }
}
type ProgramSlot = Arc<OnceLock<Result<Arc<Program>>>>;

type Result<T> = std::result::Result<T, i32>;
pub struct Resources {
    pub(crate) modules: crate::module::Cache,
    dictionary: Loader,
    programs: RefCell<std::collections::HashMap<String, ProgramSlot>>,
    indexes: RefCell<std::collections::HashMap<String, IndexResource>>,
    ngrams: RefCell<std::collections::HashMap<String, NgramResource>>,
}
struct IndexResource {
    file: std::fs::File,
    ready: std::sync::Arc<std::sync::OnceLock<Result<()>>>,
    view: std::sync::Weak<crate::index::Index>,
}
pub(crate) struct Ngram {
    data: memmap2::Mmap,
    buckets: Arc<inkflow_lexicon::bigram::Buckets>,
}
impl Ngram {
    #[inline]
    pub fn score(&self, before: Option<&str>, previous: &str, next: &str) -> f64 {
        self.buckets.score(&self.data, before, previous, next)
    }
}
struct NgramResource {
    file: std::fs::File,
    ready: std::sync::Arc<std::sync::OnceLock<Result<Arc<inkflow_lexicon::bigram::Buckets>>>>,
    view: std::sync::Weak<Ngram>,
}
impl Resources {
    pub fn new(resources: &std::path::Path) -> Self {
        Self {
            modules: crate::module::Cache::new(resources),
            programs: Default::default(),
            dictionary: Loader::new(resources),
            indexes: Default::default(),
            ngrams: Default::default(),
        }
    }
    pub(crate) fn idle(&self) {
        self.modules.idle();
        self.programs.borrow_mut().retain(|_, s| {
            s.get().is_none()
                || s.get()
                    .is_some_and(|r| r.as_ref().is_ok_and(|p| Arc::strong_count(&p.table) > 1))
        });
        // As for the main lexicon, keep only a few verified file handles.
        // Maps belong to editors; rehashing a GiB on every idle wake is costly.
        let mut retained = 0;
        self.indexes.borrow_mut().retain(|_, s| {
            if s.view.strong_count() > 0 || s.ready.get().is_none() {
                return true;
            }
            if s.ready.get() == Some(&Ok(())) && retained < 8 {
                retained += 1;
                true
            } else {
                false
            }
        });
        // Ngram models are large; keep only a few verified handles. Maps
        // belong to editors and are released with them, same as indexes.
        let mut retained = 0;
        self.ngrams.borrow_mut().retain(|_, s| {
            if s.view.strong_count() > 0 || s.ready.get().is_none() {
                return true;
            }
            if s.ready.get().is_some_and(|r| r.is_ok()) && retained < 2 {
                retained += 1;
                true
            } else {
                false
            }
        });
    }
    pub(crate) fn program(
        &self,
        live: bool,
        open: impl FnOnce() -> Result<std::fs::File>,
        descriptor: &Value,
    ) -> Result<Arc<Program>> {
        let key = inkflow_project_data::digest_json(descriptor);
        let mut cache = self.programs.borrow_mut();
        if !cache.contains_key(&key) {
            if cache.len() >= 8 {
                cache.retain(|_, s| {
                    s.get().is_none()
                        || s.get().is_some_and(|r| {
                            r.as_ref().is_ok_and(|p| Arc::strong_count(&p.table) > 1)
                        })
                });
                if cache.len() >= 8 {
                    return Err(2);
                }
            }
            let permit = Load::acquire()?;
            let file = open()?;
            let desc = descriptor.clone();
            let slot: ProgramSlot = Default::default();
            let ready = slot.clone();
            let load = move || {
                let _permit = permit;
                let _ = ready.set(Program::read(file, &desc).map(Arc::new));
            };
            if live {
                std::thread::Builder::new()
                    .name("input-object".into())
                    .spawn(load)
                    .map_err(|_| 2)?;
            } else {
                load();
            }
            cache.insert(key.clone(), slot);
        }
        cache[&key].get().ok_or(PREPARING)?.clone()
    }
    pub fn prefetch(&self) -> Result<()> {
        self.dictionary.prepare(true).map(|_| ())
    }
    pub(crate) fn lexicon(&self, live: bool) -> Result<Arc<crate::Dictionary>> {
        self.dictionary.get(live)
    }

    pub(crate) fn index(
        &self,
        live: bool,
        open: impl FnOnce() -> Result<std::fs::File>,
        entry: &serde_json::Value,
    ) -> Result<Arc<crate::index::Index>> {
        let key = inkflow_project_data::digest_json(entry);
        let mut indexes = self.indexes.borrow_mut();
        if !indexes.contains_key(&key) {
            if indexes.len() >= 64 {
                indexes.retain(|_, v| v.view.strong_count() > 0 || v.ready.get().is_none());
            }
            if indexes.len() >= 64 {
                return Err(PREPARING);
            }
            let file = open()?;
            let permit = Load::acquire()?;
            let handle = file.try_clone().map_err(|_| 2)?;
            let meta = entry.clone();
            let ready = Arc::new(std::sync::OnceLock::new());
            let signal = ready.clone();
            let verify = move || {
                let _permit = permit;
                let status = crate::index::Index::open(handle, &meta).map(|_| ());
                let _ = signal.set(status);
            };
            if live {
                std::thread::Builder::new()
                    .name("input-index".into())
                    .spawn(verify)
                    .map_err(|_| 2)?;
            } else {
                verify();
            }
            indexes.insert(
                key.clone(),
                IndexResource {
                    file,
                    ready,
                    view: Default::default(),
                },
            );
        }
        let resource = indexes.get_mut(&key).ok_or(2)?;
        if let Some(index) = resource.view.upgrade() {
            return Ok(index);
        }
        (*resource.ready.get().ok_or(PREPARING)?)?;
        let index = crate::index::Index::map(&resource.file)?;
        resource.view = Arc::downgrade(&index);
        Ok(index)
    }

    /// Verified ngram model for sentence search. Validation runs once per
    /// resource off the key path; the mapping is created on demand and owned
    /// by the caller, while the runtime retains only the authorized handle.
    pub(crate) fn ngram(
        &self,
        live: bool,
        open: impl FnOnce() -> Result<std::fs::File>,
        meta: &serde_json::Value,
    ) -> Result<Arc<Ngram>> {
        let key = inkflow_project_data::digest_json(meta);
        let mut ngrams = self.ngrams.borrow_mut();
        if !ngrams.contains_key(&key) {
            if ngrams.len() >= 8 {
                ngrams.retain(|_, v| v.view.strong_count() > 0 || v.ready.get().is_none());
            }
            if ngrams.len() >= 8 {
                return Err(PREPARING);
            }
            let file = open()?;
            let permit = Load::acquire()?;
            let handle = file.try_clone().map_err(|_| 2)?;
            let meta = meta.clone();
            let ready = Arc::new(OnceLock::new());
            let signal = ready.clone();
            let verify = move || {
                let _permit = permit;
                let status = verify_ngram(handle, &meta);
                let _ = signal.set(status);
            };
            if live {
                std::thread::Builder::new()
                    .name("input-ngram".into())
                    .spawn(verify)
                    .map_err(|_| 2)?;
            } else {
                verify();
            }
            ngrams.insert(
                key.clone(),
                NgramResource {
                    file,
                    ready,
                    view: Default::default(),
                },
            );
        }
        let resource = ngrams.get_mut(&key).ok_or(2)?;
        if let Some(map) = resource.view.upgrade() {
            return Ok(map);
        }
        let buckets = resource.ready.get().ok_or(PREPARING)?.clone()?;
        // Objects are published by digest and never rewritten in place.
        let data = unsafe { memmap2::Mmap::map(&resource.file).map_err(|_| 2)? };
        if data.len() != 16 + buckets.count()*12 { return Err(2); }
        let map = Arc::new(Ngram{data,buckets});
        resource.view = Arc::downgrade(&map);
        Ok(map)
    }
}

/// One-time digest and structural verification. The temporary map is dropped
/// afterwards; sessions remap on demand from the retained controlled handle.
fn verify_ngram(file: std::fs::File, meta: &Value) -> Result<Arc<inkflow_lexicon::bigram::Buckets>> {
    let size = meta["size"].as_u64().ok_or(2)?;
    if !matches!(meta["kind"].as_str(), Some("bigram" | "trigram"))
        || meta["format"] != 1
        || size > (1 << 30)
        || file.metadata().map_err(|_| 2)?.len() != size
    {
        return Err(2);
    }
    let data = unsafe { memmap2::Mmap::map(&file).map_err(|_| 2)? };
    if data.len() as u64 != size || meta["sha256"] != digest(&data) {
        return Err(2);
    }
    let entries = inkflow_lexicon::bigram::Buckets::build(&data).map_err(|_| 2)?;
    if meta["entries"] != entries.count() {
        return Err(2);
    }
    Ok(Arc::new(entries))
}
struct Loader {
    mapping: std::sync::Mutex<std::sync::Weak<crate::Dictionary>>,
    folder: PathBuf,
    value: std::sync::OnceLock<Result<Arc<crate::Verified>>>,
    worker: std::sync::Mutex<Option<std::thread::JoinHandle<Result<Arc<crate::Verified>>>>>,
}
impl Loader {
    fn new(resources: &std::path::Path) -> Self {
        let folder = resources.join("lexicon");
        Self {
            value: Default::default(),
            folder,
            worker: Default::default(),
            mapping: Default::default(),
        }
    }
    fn get(&self, live: bool) -> Result<Arc<crate::Dictionary>> {
        let index = self.prepare(live)?;
        // Sessions own the mapping until idle/blur. Never pin it in the runtime.
        let mut mapping = self.mapping.lock().map_err(|_| 2)?;
        if let Some(dict) = mapping.upgrade() {
            return Ok(dict);
        }
        let dict = Arc::new(index.map().map_err(|_| 2)?);
        *mapping = Arc::downgrade(&dict);
        Ok(dict)
    }
    fn prepare(&self, live: bool) -> Result<Arc<crate::Verified>> {
        if let Some(v) = self.value.get() {
            return v.clone();
        }
        let mut guard = self.worker.lock().map_err(|_| 2)?;
        if let Some(v) = self.value.get() {
            return v.clone();
        }
        if guard.is_none() {
            let folder = self.folder.clone();
            *guard = Some(
                std::thread::Builder::new()
                    .name("input-lexicon".into())
                    .spawn(move || crate::Verified::open(&folder).map(Arc::new).map_err(|_| 2))
                    .map_err(|_| 2)?,
            );
        }
        if live && guard.as_ref().is_some_and(|w| !w.is_finished()) {
            return Err(PREPARING);
        }
        self.value
            .get_or_init(|| guard.take().ok_or(2)?.join().map_err(|_| 2)?)
            .clone()
    }
}
