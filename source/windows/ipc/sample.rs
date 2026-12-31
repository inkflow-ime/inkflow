// Numeric status only. The tray validates the current child PID before publishing.
use super::wire::TRAY_CLASS;
#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    fn PostMessageW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> i32;
}
pub fn send(field: u32, value: u32) {
    static CLASS: std::sync::LazyLock<Vec<u16>> =
        std::sync::LazyLock::new(|| TRAY_CLASS.encode_utf16().chain([0]).collect());
    unsafe {
        let hwnd = FindWindowW(CLASS.as_ptr(), std::ptr::null());
        if hwnd != 0 {
            PostMessageW(hwnd, field, std::process::id() as usize, value as isize);
        }
    }
}
