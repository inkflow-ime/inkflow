//! CLI diagnostics. Never use translated labels as preference keys or user data.
use std::collections::HashMap;
use std::sync::{
    LazyLock,
    atomic::{AtomicU8, Ordering},
};

type Catalog = HashMap<String, [String; 2]>;
static MESSAGES: LazyLock<Catalog> =
    LazyLock::new(|| serde_json::from_str(include_str!("locale.json")).expect("locale catalog"));
static SYSTEM: LazyLock<&'static str> = LazyLock::new(system_language);
static LANGUAGE: AtomicU8 = AtomicU8::new(0);

fn language(code: &str) -> &'static str {
    let code = code
        .split(['.', '@', ':'])
        .next()
        .unwrap_or("")
        .replace('_', "-")
        .to_ascii_lowercase();
    let mut parts = code.split('-');
    if parts.next() != Some("zh") {
        return "en";
    }
    if parts.any(|s| matches!(s, "hant" | "tw" | "hk" | "mo")) && !code.contains("-hans") {
        "zh-TW"
    } else {
        "zh-CN"
    }
}

#[cfg(not(windows))]
fn system_language() -> &'static str {
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|s| !s.is_empty())
        .map_or("en", |s| language(&s))
}

#[cfg(windows)]
fn system_language() -> &'static str {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: Win32 returns the calling user's UI language without any pointers.
    match unsafe { GetUserDefaultUILanguage() } {
        0x0404 | 0x0c04 | 0x1404 | 0x7c04 => "zh-TW",
        0x0804 | 0x1004 | 0x0004 => "zh-CN",
        _ => "en",
    }
}

pub fn resolve(code: &str) -> &'static str {
    if code == "auto" { *SYSTEM } else { language(code) }
}

pub fn select(code: &str) {
    let name = resolve(code);
    LANGUAGE.store(
        match name {
            "zh-TW" => 1,
            "en" => 2,
            _ => 0,
        },
        Ordering::Relaxed,
    );
}

pub fn tr(key: &str) -> &str {
    match LANGUAGE.load(Ordering::Relaxed) {
        0 => key,
        n => MESSAGES
            .get(key)
            .map_or(key, |pair| pair[n as usize - 1].as_str()),
    }
}

// Positional slots are filled once, so braces in filenames or user text stay literal.
pub fn message(key: &str, values: &[&dyn std::fmt::Display]) -> String {
    use std::fmt::Write;
    let mut parts = tr(key).split("{}");
    let mut text = parts.next().unwrap().to_owned();
    for value in values {
        write!(text, "{value}{}", parts.next().unwrap_or_default()).unwrap();
    }
    text
}
