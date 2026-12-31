//! Independent dictionary rules shared by the settings store and runtime.
pub const MAX_PHRASES: usize = 500;

pub fn valid_phrase(key: &str, value: &str) -> bool {
    key.len() <= 32 && valid_entry(key, value)
}

pub const MAX_ENTRIES: usize = 10_000;
pub const MAX_CODE: usize = 64;

pub fn valid_name(name: &str) -> bool {
    (1..=48).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "_-".contains(c))
}

pub fn valid_entry(key: &str, val: &str) -> bool {
    (1..=MAX_CODE).contains(&key.len())
        && key.chars().all(|c| !c.is_control() && !c.is_whitespace())
        && !val.is_empty()
        && val.len() <= 160
        && !val.chars().any(char::is_control)
        && val.trim() == val
}

pub fn valid_app(name: &str) -> bool {
    !(cfg!(windows) && name.ends_with(".exe"))
        && (1..=128).contains(&name.len())
        && name
            .bytes()
            .all(|c| (cfg!(windows) && !c.is_ascii()) || c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c))
}

pub fn applications(scope: &serde_json::Value) -> Option<Vec<&str>> {
    let list = scope.get("applications")?.as_array()?;
    if scope.as_object()?.len() != 1 || !(1..=128).contains(&list.len()) {
        return None;
    }
    let mut apps = list
        .iter()
        .map(|v| v.as_str().filter(|s| valid_app(s)))
        .collect::<Option<Vec<_>>>()?;
    apps.sort_unstable();
    apps.dedup();
    Some(apps)
}
