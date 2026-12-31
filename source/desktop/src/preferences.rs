//! Settings file contract for the desktop store.
use serde_json::{Value as V, json};
pub use inkflow_project_data::{STUDIO, data_dir};

pub fn valid(spec: &V, _name: &str, value: &V) -> bool {
    if _name == "scheme" {
        return value.as_str().is_some_and(|s| s.is_empty() || inkflow_project_data::valid_id(s))
    }
    match spec["type"].as_str() {
        Some("boolean") => value.is_boolean(),
        Some("integer") if spec.get("minimum").is_some() => {
            matches!((value.as_i64(), spec["minimum"].as_i64(), spec["maximum"].as_i64()),
                (Some(n), Some(min), Some(max)) if (min..=max).contains(&n))
        }
        Some("integer" | "string") => spec["enum"].as_array().is_some_and(|a| a.contains(value)),
        _ => false,
    }
}

// Missing keys inherit defaults. A present value must match its wire type
// and the registry.
pub fn decode(specs: &V, raw: &V, prefix: &str) -> Option<V> {
    if !raw.is_null() && raw.as_object()?.keys().any(|k|
        k.starts_with(prefix) && specs.get(k).is_none()) {
        return None;
    }
    let mut out = json!({});
    for (name, spec) in specs.as_object()? {
        if !name.starts_with(prefix) { continue; }
        let default = &spec["default"];
        let Some(saved) = raw.get(name) else {
            out[name] = default.clone();
            continue;
        };
        let text = saved.as_str()?;
        let value = match default {
            V::Bool(_) if matches!(text, "0" | "1") => json!(text == "1"),
            V::Number(_) => {
                let number = text.parse::<i64>().ok()?;
                if number.to_string() != text { return None; }
                json!(number)
            }
            V::String(_) => saved.clone(),
            _ => return None,
        };
        if !valid(spec, name, &value) { return None; }
        out[name] = value;
    }
    Some(out)
}
