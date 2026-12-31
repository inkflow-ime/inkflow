//! One atomic reservation per Windows action. The Host issues a grant only
//! under the action lock. A callable action takes that lock and withdraws
//! an unused grant before it starts. TSF can only claim an issued grant.
//! No OS lock or input data is held in the injected process.
use std::{
    fs::File,
    path::Path,
    sync::atomic::{AtomicU64, Ordering::SeqCst},
    time::{SystemTime, UNIX_EPOCH},
};

pub struct Cell {
    pub name: String,
    mapping: memmap2::MmapRaw,
}

fn millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl Cell {
    pub fn open(home: &Path, id: &str, action: &str) -> Option<Self> {
        let name = super::resources::digest(format!("{id}.{action}").as_bytes());
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(home.join("status").join(format!("{name}.grant")))
            .ok()?;
        match file.metadata().ok()?.len() {
            0 => file.set_len(8).ok()?,
            8 => (),
            _ => return None,
        }
        let mapping = memmap2::MmapOptions::new().len(8).map_raw(&file).ok()?;
        Some(Self { name, mapping })
    }
    fn word(&self) -> &AtomicU64 {
        // The mapping starts at page offset zero. Both TSF architectures
        // access these eight aligned bytes exclusively with Interlocked64.
        unsafe { AtomicU64::from_ptr(self.mapping.as_mut_ptr().cast()) }
    }

    // A crashed Host must not leave a claimed handoff on disk indefinitely.
    // A live Host normally clears it on transfer, timeout or disconnection.
    pub fn withdraw_idle(&self) -> Option<()> {
        let value = self.word().load(SeqCst);
        if value & 1 != 0 && millis().abs_diff(value >> 21) < 2000 {
            return None;
        }
        self.word()
            .compare_exchange(value, 0, SeqCst, SeqCst)
            .ok()?;
        Some(())
    }

    pub fn issue(&self, lock: &File) -> Option<u64> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        lock.try_lock().ok()?;
        let result = self.withdraw_idle().map(|()| {
            let serial = NEXT.fetch_add(1, SeqCst) ^ u64::from(std::process::id());
            let token = (millis() << 21) | ((serial & 0x7ffff) << 2);
            self.word().store(token, SeqCst);
            token
        });
        lock.unlock().ok()?;
        result
    }

    pub fn value(&self) -> u64 {
        self.word().load(SeqCst)
    }

    pub fn retire(&self, token: u64) -> bool {
        self.word()
            .compare_exchange(token, 0, SeqCst, SeqCst)
            .map_or_else(|current| current & !3 != token, |_| true)
    }

    pub fn revoke(&self, token: u64) {
        for value in [token, token | 1, token | 3] {
            let _ = self.word().compare_exchange(value, 0, SeqCst, SeqCst);
        }
    }
}
