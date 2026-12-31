//! Bounded local matching and formatting. No interpreter or external callbacks.
use serde_json::Value;

#[derive(Default, Clone, Copy)]
pub struct Fields<'a> {
    pub raw: &'a str,
    pub text: &'a str,
    pub note: &'a str,
    pub provider: &'a str,
    pub composing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Literal(String),
    Raw,
    Tail,
    Text,
    Note,
    Provider,
}
impl Part {
    fn parse(name: &str, stage: &str) -> Result<Self, &'static str> {
        match (stage, name) {
            ("edit" | "document", "text") => Ok(Self::Text),
            ("edit" | "document" | "focus" | "learning", _) => Err("field_unavailable"),
            (_, "raw") => Ok(Self::Raw),
            (_, "tail") => Ok(Self::Tail),
            ("row" | "key" | "view", "text") => Ok(Self::Text),
            ("row", "note") => Ok(Self::Note),
            ("row", "provider") => Ok(Self::Provider),
            _ => Err("field_unavailable"),
        }
    }
    fn get<'a>(&'a self, f: Fields<'a>) -> &'a str {
        match self {
            Self::Literal(s) => s,
            Self::Raw => f.raw,
            Self::Tail => f
                .raw
                .get(f.raw.chars().next().map_or(0, char::len_utf8)..)
                .unwrap_or_default(),
            Self::Text => f.text,
            Self::Note => f.note,
            Self::Provider => f.provider,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Check(Part, String, Vec<String>);

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Condition {
    composing: Option<bool>,
    physical: Option<u16>,
    repeat: Option<bool>,
    shift: Option<bool>,
    tests: Vec<Check>,
    format: Vec<Part>,
}
impl Condition {
    pub fn parse(row: &Value, stage: &str) -> Result<Self, &'static str> {
        let mut out = Self::default();
        if let Some(v) = row.get("when") {
            let tests = v
                .as_object()
                .filter(|m| !m.is_empty() && m.len() <= 6)
                .ok_or("invalid_condition")?;
            for (key, value) in tests {
                if stage == "key" {
                    match key.as_str() {
                        "physical" => {
                            out.physical = Some(
                                value
                                    .as_u64()
                                    .and_then(|n| u16::try_from(n).ok())
                                    .filter(|n| *n != 0)
                                    .ok_or("invalid_physical")?,
                            );
                            continue;
                        }
                        "repeat" => {
                            out.repeat = Some(value.as_bool().ok_or("invalid_repeat")?);
                            continue;
                        }
                        "shift" => {
                            out.shift = Some(value.as_bool().ok_or("invalid_shift")?);
                            continue;
                        }
                        _ => {}
                    }
                }
                if key == "composing" && stage == "key" {
                    out.composing = Some(value.as_bool().ok_or("invalid_composing")?);
                    continue;
                }
                let (field, test) = key.split_once('.').unwrap_or((key, "is"));
                if !matches!(test, "is" | "prefix" | "suffix" | "contains" | "not") {
                    return Err("unknown_predicate");
                }
                let patterns = match value.as_array() {
                    Some(items)
                        if matches!(test, "is" | "prefix") && (1..=16).contains(&items.len()) =>
                    {
                        items.as_slice()
                    }
                    Some(_) => return Err("invalid_predicate"),
                    None => std::slice::from_ref(value),
                };
                let patterns = patterns
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .filter(|s| s.len() <= 256 && !s.contains('\0'))
                            .map(str::to_owned)
                            .ok_or("invalid_predicate")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                out.tests
                    .push(Check(Part::parse(field, stage)?, test.into(), patterns));
            }
        }
        if let Some(v) = row.get("format") {
            if row.get("to").is_some() {
                return Err("ambiguous_output");
            }
            for part in v
                .as_array()
                .filter(|a| !a.is_empty() && a.len() <= 12)
                .ok_or("invalid_format")?
            {
                out.format.push(
                    if let Some(s) = part
                        .as_str()
                        .filter(|s| s.len() <= 256 && !s.contains('\0'))
                    {
                        Part::Literal(s.into())
                    } else {
                        let obj = part
                            .as_object()
                            .filter(|o| o.len() == 1)
                            .ok_or("invalid_part")?;
                        Part::parse(
                            obj.get("field")
                                .and_then(Value::as_str)
                                .ok_or("invalid_part")?,
                            stage,
                        )?
                    },
                )
            }
        }
        Ok(out)
    }
    pub fn accepts_key(&self, flags: u32) -> bool {
        self.shift.unwrap_or(false) == (flags & 1 != 0)
            && self.physical.is_none_or(|n| u32::from(n) == flags >> 16)
            && self
                .repeat
                .is_none_or(|v| flags & 8 != 0 && v == (flags & 4 != 0))
    }
    pub fn overlaps(&self, other: &Self) -> bool {
        self.shift.unwrap_or(false) == other.shift.unwrap_or(false)
            && self.repeat.zip(other.repeat).is_none_or(|(a, b)| a == b)
            && self
                .physical
                .zip(other.physical)
                .is_none_or(|(a, b)| a == b)
            && self
                .composing
                .zip(other.composing)
                .is_none_or(|(a, b)| a == b)
    }
    pub fn matches(&self, f: Fields) -> bool {
        self.composing.is_none_or(|v| v == f.composing)
            && self.tests.iter().all(|Check(field, op, patterns)| {
                let text = field.get(f);
                patterns.iter().any(|pattern| match op.as_str() {
                    "is" => text == pattern,
                    "not" => text != pattern,
                    "prefix" => text.starts_with(pattern),
                    "suffix" => text.ends_with(pattern),
                    "contains" => text.contains(pattern),
                    _ => false,
                })
            })
    }
    pub fn output(&self, f: Fields, literal: &str, limit: usize) -> Option<String> {
        if self.format.is_empty() {
            return (!literal.is_empty() && literal.len() <= limit).then(|| literal.to_owned());
        }
        let mut out = String::new();
        for part in &self.format {
            let piece = part.get(f);
            if piece.len() > limit - out.len() {
                return None;
            }
            out.push_str(piece);
        }
        (!out.is_empty()).then_some(out)
    }
}
