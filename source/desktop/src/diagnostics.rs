//! Only schema metadata and explicit, public diagnostics cross the CLI boundary.
//! Never serialize an anyhow chain: it can contain paths, text, source or credentials.
use super::*;
use anyhow::Error;

#[derive(Debug)]
pub struct PluginIndex(pub usize);
impl std::fmt::Display for PluginIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "plugins[{}]", self.0)
    }
}

#[derive(Debug)]
pub struct Issue {
    pub code: &'static str,
    pub field: String,
    pub next: &'static str,
    pub expected: V,
    pub received: Option<&'static str>,
}

impl Issue {
    pub fn key(group: &str, k: &str) -> String {
        let safe = if !k.is_empty()
            && k.len() <= 64
            && k.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            k
        } else {
            "*"
        };
        if group.is_empty() {
            safe.to_string()
        } else {
            format!("{group}.{safe}")
        }
    }
    pub fn new(code: &'static str, field: impl Into<String>, next: &'static str) -> Self {
        Self {
            code,
            field: field.into(),
            next,
            expected: V::Null,
            received: None,
        }
    }

    pub fn expected(mut self, spec: V, actual: &V) -> Self {
        self.expected = spec;
        self.received = Some(kind(actual));
        self
    }

    pub fn json(&self) -> V {
        let mut v = json!({"code":self.code,"field":self.field,"next":self.next});
        if !self.expected.is_null() {
            v["expected"] = self.expected.clone();
        }
        if let Some(t) = self.received {
            v["received_type"] = json!(t);
        }
        v
    }
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at {}: {}", self.code, self.field, self.next)
    }
}
impl std::error::Error for Issue {}

fn kind(v: &V) -> &'static str {
    match v {
        V::Null => "null",
        V::Bool(_) => "boolean",
        V::String(_) => "string",
        V::Array(_) => "array",
        V::Object(_) => "object",
        V::Number(n) if n.is_i64() || n.is_u64() => "integer",
        V::Number(_) => "number",
    }
}

// Serde remains authoritative. Only walk the generated schema after a failed decode.
// Do not echo arbitrary map keys (e.g. HTTP headers, phrases and file paths).
fn locate(root: &V, rule: &V, value: &V, field: &str) -> Option<Issue> {
    let ty = kind(value);
    let matches = |t: &V| t == ty || t == "number" && ty == "integer";
    let bad = |spec: V| {
        Issue::new(
            "invalid_request",
            field,
            "Use the declared type and allowed values in --schema.",
        )
        .expected(spec, value)
    };
    if let Some(path) = rule["$ref"].as_str().and_then(|s| s.strip_prefix('#')) {
        return locate(root, root.pointer(path)?, value, field);
    }
    if let Some(options) = rule["anyOf"].as_array() {
        let mut detail = None;
        for option in options {
            let issue = locate(root, option, value, field)?;
            if issue.field != field {
                detail = Some(issue);
            }
        }
        return Some(detail.unwrap_or_else(|| bad(rule["anyOf"].clone())));
    }
    match &rule["type"] {
        V::String(_) if !matches(&rule["type"]) => return Some(bad(rule["type"].clone())),
        V::Array(a) if !a.iter().any(matches) => return Some(bad(rule["type"].clone())),
        _ => {}
    }
    if rule["enum"].as_array().is_some_and(|a| !a.contains(value)) {
        return Some(bad(rule["enum"].clone()));
    }
    if let Some(map) = value.as_object() {
        let child = |k: &str| {
            if field == "$" {
                k.to_owned()
            } else {
                format!("{field}.{k}")
            }
        };
        for k in rule["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(V::as_str)
        {
            if !map.contains_key(k) {
                return Some(Issue::new(
                    "missing_field",
                    child(k),
                    "Supply the required field from --schema.",
                ));
            }
        }
        for (key, v) in map {
            if let Some(property) = rule["properties"].get(key) {
                if let Some(issue) = locate(root, property, v, &child(key)) {
                    return Some(issue);
                }
            } else if rule["additionalProperties"] == false {
                let safe = if key.len() <= 48
                    && key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                {
                    key
                } else {
                    "*"
                };
                return Some(Issue::new(
                    "unknown_field",
                    child(safe),
                    "Remove the undeclared field. Use --schema for supported fields.",
                ));
            } else if rule["additionalProperties"].is_object() {
                if let Some(issue) = locate(root, &rule["additionalProperties"], v, &child("*")) {
                    return Some(issue);
                }
            }
        }
    }
    if rule["items"].is_object() {
        for (i, v) in value.as_array().into_iter().flatten().enumerate() {
            if let Some(issue) = locate(root, &rule["items"], v, &format!("{field}[{i}]")) {
                return Some(issue);
            }
        }
    }
    if rule["minimum"]
        .as_f64()
        .zip(value.as_f64())
        .is_some_and(|(min, v)| v < min)
    {
        return Some(bad(json!({"minimum":rule["minimum"]})));
    }
    None
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(name: &str, args: &V) -> anyhow::Result<T> {
    T::deserialize(args).map_err(|_| {
        let issue = Operations::request_schema(name)
            .ok()
            .and_then(|s| locate(&s, &s, args, "$"));
        Error::new(issue.unwrap_or_else(|| {
            Issue::new(
                "invalid_request",
                "$",
                "Check required fields, numeric ranges and nested types in --schema.",
            )
        }))
    })
}
