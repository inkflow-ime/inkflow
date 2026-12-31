//! Disk-backed snapshots for fonts from mutable project directories.
//! Never map the original handle, even if it was opened read-only.
use super::{
    FontBlob, checked_font_file_len, is_regular_non_reparse, map_readonly, open_readonly_no_follow,
};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

#[cfg(target_os = "linux")]
fn private_file(dir: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    // No directory entry at any point. O_EXCL prevents linking the inode
    // later. Mode 000 prevents reopens through /proc while we populate it.
    File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_TMPFILE | libc::O_EXCL)
        .mode(0)
        .open(dir)
}

#[cfg(windows)]
fn private_file(dir: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(dir.join(format!("font-{}-{id}.tmp", std::process::id())))
}

fn disk_snapshot(source: &File, dir: &Path, len: usize) -> Option<FontBlob> {
    std::fs::create_dir_all(dir).ok()?;
    let mut snapshot = private_file(dir).ok()?;
    if io::copy(&mut source.take(len as u64 + 1), &mut snapshot).ok()? != len as u64 {
        return None;
    }
    // As for immutable system fonts, no other writer can truncate or
    // overwrite this inode. No writable handle is exposed to callers.
    // Windows keeps the section alive and deletion pending until unmap.
    let blob = map_readonly(&snapshot, len)?;
    #[cfg(target_os = "linux")]
    release_cold_pages(snapshot, &blob);
    Some(blob)
}

// Copying a mutable font dirties *every* page of the private inode. After
// initial layout, allow the kernel to discard pages no glyph has touched.
// Never sync the source file or block layout on writeback. Short-lived
// previews and workers superseded during startup can skip writeback.
#[cfg(target_os = "linux")]
fn release_cold_pages(snapshot: File, blob: &FontBlob) {
    use std::{os::fd::AsRawFd, sync::Arc, time::Duration};
    let live = Arc::downgrade(&blob.clone().into_raw_parts().0);
    let _ = rune_core::task::spawn_after("font-cache", Duration::from_secs(1), move || {
        if live.strong_count() > 0 && snapshot.sync_data().is_ok() {
            // SAFETY: this is a live, private file descriptor. The hint only
            // targets its page cache and cannot invalidate mapped slices.
            unsafe {
                libc::posix_fadvise(snapshot.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
            }
        }
    });
}

/// Capture a regular, non-symlink font file without retaining a reference
/// to the mutable original. Large fonts use a private file on the caller's
/// cache volume. Small fonts and volumes without private file support use
/// bounded owned storage. The caller validates the font format separately.
pub fn snapshot_file(path: &Path, cache: Option<&Path>, limit: usize) -> Option<FontBlob> {
    use std::io::Seek;
    let mut source = open_readonly_no_follow(path).ok()?;
    let meta = source.metadata().ok()?;
    let len = checked_font_file_len(meta.len())?;
    if !is_regular_non_reparse(&meta) || len > limit {
        return None;
    }
    if len >= 256 * 1024
        && let Some(dir) = cache
    {
        if let Some(blob) = disk_snapshot(&source, dir, len) {
            return Some(blob);
        }
        source.rewind().ok()?;
    }
    let mut bytes = Vec::with_capacity(len);
    source.take(len as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() == len).then(|| FontBlob::from_vec(bytes))
}
