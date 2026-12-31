use super::{Blob, FontState};

impl FontState {
    /// Register a normalized SFNT snapshot, sharing its backing across faces.
    pub fn add_sfnt_blob(&mut self, slot: (&str, &str), blob: Blob) -> Vec<String> {
        if blob.is_empty() || blob.len() > crate::fonts::full_faces::MAX_FONT_BYTES {
            return Vec::new();
        }
        self.register_local_blob(slot, blob)
    }
}
