//! Only the platform installer may write these paths. Never accept paths from an archive.
use serde_json::Value as V;
use std::{fs, path::Path};
pub const PLATFORM: &str = if cfg!(windows) { "windows" } else { "linux" };
pub fn names() -> Vec<String> {
    let workers: &[&str] = if cfg!(windows) {
        &[
            "InkFlow-Voice.exe",
            "InkFlow-Worker-asr.exe",
            "sherpa-onnx-c-api.dll",
            "onnxruntime.dll",
            "onnxruntime_providers_shared.dll",
        ]
    } else {
        &[
            "inkflow-voice",
            "inkflow-worker-asr",
            "libsherpa-onnx-c-api.so",
            "libonnxruntime.so",
        ]
    };
    let prefix = if cfg!(windows) {
        "workers"
    } else {
        "lib/workers"
    };
    workers
        .iter()
        .map(|n| format!("{prefix}/{n}"))
        .chain(
            [
                "encoder.int8.onnx",
                "decoder.onnx",
                "joiner.int8.onnx",
                "tokens.txt",
                "bpe.vocab",
            ]
            .map(|n| format!("resources/voice/{n}")),
        )
        .chain(
            [
                "README.md",
                "X-ASR-Apache-2.0.txt",
                "ort-1.28.2-notices",
                "ort-LICENSE",
                "sherpa-LICENSE",
                "sherpa-deps.txt",
            ]
            .map(|n| format!("resources/licenses/voice/{n}")),
        )
        .collect()
}
pub fn manifest(root: &Path) -> Option<V> {
    let path = root.join("voice.json");
    let m = path.symlink_metadata().ok()?;
    if !m.is_file() || m.len() > 32768 {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}
pub fn status(root: &Path, full: bool) -> &'static str {
    let Some(v) = manifest(root) else {
        return if root.join("voice.json").exists() || names().iter().any(|p| root.join(p).exists())
        {
            "incomplete"
        } else {
            "absent"
        };
    };
    if v["platform"] != PLATFORM || v["arch"] != std::env::consts::ARCH || v["api"] != 1 || v["version"].as_str().is_none_or(str::is_empty) {
        return "incompatible";
    }
    for name in names() {
        let path = root.join(&name);
        let entry = &v["files"][&name];
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0 && Some(m.len()) == entry["size"].as_u64())
            || full && crate::resources::verify_file(&path, entry).is_err()
        {
            return "incomplete";
        }
    }
    "ready"
}
pub fn ready(root: &Path, full: bool) -> bool {
    status(root, full) == "ready"
}
pub fn available_at(workers: &Path) -> bool {
    let Some(dir) = workers.parent() else {
        return false;
    };
    (if cfg!(windows) {
        Some(dir)
    } else {
        dir.parent()
    })
    .is_some_and(|root| ready(root, false))
}
pub fn uses(p: &V) -> bool {
    p["workers"]
        .as_object()
        .is_some_and(|m| m.values().any(|w| w["bundled"] == "asr"))
        || p["requires"]
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s == "capture"))
}
pub fn selected(book: &V, id: &str) -> bool {
    book["enabled"][id] == true
        || book["bindings"]
            .as_object()
            .is_some_and(|m| m.values().any(|a| a[id] == true))
}
