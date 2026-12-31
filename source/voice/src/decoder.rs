//! Native Sherpa adapter. No device or project policy lives here.
use serde_json::Value;
use std::ffi::{CStr, c_char, c_void};
type Handle = *const c_void;
unsafe extern "C" {
    fn voice_model(paths: *const *const c_char) -> Handle;
    fn voice_free(model: Handle);
    fn voice_begin(model: Handle) -> Handle;
    fn voice_end(stream: Handle);
    fn voice_feed(
        model: Handle,
        stream: Handle,
        rate: i32,
        pcm: *const f32,
        count: i32,
        finish: i32,
        out: *mut c_char,
        capacity: usize,
    ) -> i32;
}

pub(super) struct Model(Handle);
impl Drop for Model {
    fn drop(&mut self) {
        unsafe { voice_free(self.0) }
    }
}
struct Utterance(Handle);
impl Drop for Utterance {
    fn drop(&mut self) {
        unsafe { voice_end(self.0) }
    }
}

pub(super) struct Decoder<'a> {
    model: &'a Model,
    stream: Utterance,
    confirmed: String,
    pub(super) text: String,
}
impl Model {
    pub(super) fn load(files: &Value) -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let root = exe.parent()?.parent()?;
        #[cfg(target_os = "linux")]
        let root = root.parent()?;
        let paths = ["encoder", "decoder", "joiner", "tokens", "vocab"]
            .map(|key| {
                let path = root.join("resources/voice").join(files[key].as_str()?);
                if !path.is_file() {
                    return None;
                }
                std::ffi::CString::new(path.to_str()?).ok()
            })
            .into_iter()
            .collect::<Option<Vec<_>>>()?;
        let ptrs = paths.iter().map(|p| p.as_ptr()).collect::<Vec<_>>();
        let ptr = unsafe { voice_model(ptrs.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        Some(Model(ptr))
    }
}
impl<'a> Decoder<'a> {
    pub(super) fn open(model: &'a Model) -> Option<Self> {
        let ptr = unsafe { voice_begin(model.0) };
        if ptr.is_null() {
            return None;
        }
        Some(Self {
            model,
            stream: Utterance(ptr),
            confirmed: String::new(),
            text: String::new(),
        })
    }
    pub(super) fn feed(&mut self, rate: u32, pcm: &[f32], finish: bool) -> Option<()> {
        let mut buf = [0 as c_char; 8192];
        let state = unsafe {
            voice_feed(
                self.model.0,
                self.stream.0,
                rate as i32,
                pcm.as_ptr(),
                pcm.len().try_into().ok()?,
                finish as i32,
                buf.as_mut_ptr(),
                buf.len(),
            )
        };
        if state < 0 {
            return None;
        }
        if state > 0 {
            let raw = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().ok()?;
            self.text.clone_from(&self.confirmed);
            self.text.extend(raw.chars().filter(|c| !c.is_control()));
            if self.text.len() > 8192 {
                return None;
            }
            if state == 2 {
                self.confirmed.clone_from(&self.text);
            }
        }
        Some(())
    }
}
