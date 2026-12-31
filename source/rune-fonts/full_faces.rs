use super::{ARRIVED, Blob, COUNT, MAX_FONT_BYTES, RegisterMode, register_sfnt_into};

/// Register an SFNT/TTC snapshot in the shared collection. Use the same
/// deduplication and invalidation rules as runtime-owned font bytes.
pub fn add_sfnt_blob(blob: Blob) -> Vec<String> {
    if blob.is_empty() || blob.len() > MAX_FONT_BYTES {
        return Vec::new();
    }
    register_sfnt_into(
        &ARRIVED,
        &COUNT,
        blob,
        RegisterMode::Replace,
        std::convert::identity,
    )
    .0
}
