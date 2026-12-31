use super::{Blob, TextSystem};

impl TextSystem {
    /// Register an SFNT/TTC snapshot in this instance's collection without
    /// copying its backing. Decode WOFF2 before calling this method.
    pub fn add_sfnt_blob(&mut self, blob: Blob) -> Vec<String> {
        let names = self
            .font_state
            .add_sfnt_blob((&self.sans, &self.mono), blob);
        self.flush_font_effects();
        names
    }
}
