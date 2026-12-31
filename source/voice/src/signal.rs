//! Audio utilities from the bundled sherpa C API. No recognizer is created.
use std::ffi::c_void;

#[repr(C)]
struct Output {
    samples: *const f32,
    n: i32,
}
type Handle = *const c_void;
unsafe extern "C" {
    fn SherpaOnnxCreateLinearResampler(input: i32, output: i32, cutoff: f32, zeros: i32) -> Handle;
    fn SherpaOnnxDestroyLinearResampler(handle: Handle);
    fn SherpaOnnxLinearResamplerResample(
        handle: Handle,
        samples: *const f32,
        n: i32,
        flush: i32,
    ) -> *const Output;
    fn SherpaOnnxLinearResamplerResampleFree(out: *const Output);
    fn SherpaOnnxWaveFileSize(n: i32) -> i64;
    fn SherpaOnnxWriteWaveToBuffer(samples: *const f32, n: i32, rate: i32, buffer: *mut u8);
}

// Keep filter history across packet and network chunk boundaries.
pub(super) struct Resampler {
    handle: Handle,
    last: Vec<f32>,
}
impl Resampler {
    pub fn new(input: u32, output: u32) -> Option<Self> {
        let handle = unsafe { SherpaOnnxCreateLinearResampler(input as i32, output as i32, 0., 0) };
        (!handle.is_null()).then(|| Self {
            handle,
            last: Vec::new(),
        })
    }
    // Retain the last real packet so flush accompanies samples, including
    // when recording ends exactly on a network chunk boundary.
    pub fn append(&mut self, dst: &mut Vec<f32>, packet: Option<Vec<f32>>) -> Option<()> {
        let flush = packet.is_none();
        let samples = std::mem::replace(&mut self.last, packet.unwrap_or_default());
        if samples.is_empty() {
            return Some(());
        }
        let n = samples.len().try_into().ok()?;
        // The output belongs to sherpa until freed. Copy only its valid sample range.
        unsafe {
            let p =
                SherpaOnnxLinearResamplerResample(self.handle, samples.as_ptr(), n, flush.into());
            let out = p.as_ref()?;
            let valid = out.n == 0 || (out.n > 0 && !out.samples.is_null());
            if valid && out.n > 0 {
                dst.extend_from_slice(std::slice::from_raw_parts(out.samples, out.n as usize));
            }
            SherpaOnnxLinearResamplerResampleFree(p);
            valid.then_some(())
        }
    }
}
impl Drop for Resampler {
    fn drop(&mut self) {
        unsafe { SherpaOnnxDestroyLinearResampler(self.handle) }
    }
}

pub(super) fn wav(rate: u32, samples: &[f32]) -> Option<Vec<u8>> {
    let n = samples.len().try_into().ok()?;
    let len = usize::try_from(unsafe { SherpaOnnxWaveFileSize(n) }).ok()?;
    if len == 0 || len > 48 << 20 {
        return None;
    }
    let mut bytes = vec![0; len];
    unsafe { SherpaOnnxWriteWaveToBuffer(samples.as_ptr(), n, rate as i32, bytes.as_mut_ptr()) }
    Some(bytes)
}
