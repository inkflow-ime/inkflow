// A candidate panel owns its font collection. Loading a draft or a failed reload
// must never change the fonts of an already running theme.
use crate::assets;
use rune::{Family, TextStyle};
use rune_psychoscript::{HostNode, NodeArgs};
use serde::Deserialize;
use serde_json::Value;
use rune_text::fonts::blob::FontBlob;
use std::{collections::BTreeMap, rc::Rc};

#[derive(Clone)]
pub struct Typography {
    pub candidate: TextStyle,
    pub number: TextStyle,
    pub preedit: TextStyle,
    pub comment: TextStyle,
    pub show_comment: bool,
    pub show_preedit: bool,
    families: Rc<BTreeMap<String, Family>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Style {
    font_family: Option<String>,
    font_size: Option<u32>,
    weight: Option<u32>,
    tracking: Option<f32>,
}

fn named(name: &str) -> Result<Family, String> {
    if name.len() > 160 || name.chars().any(char::is_control) || name.trim().is_empty() {
        return Err("E_FAMILY".into());
    }
    Family::try_intern(name).ok_or_else(|| "E_FONT_POOL".into())
}

impl Style {
    fn resolve(
        &self,
        base: TextStyle,
        families: &BTreeMap<String, Family>,
    ) -> Result<TextStyle, String> {
        let family = match self.font_family.as_deref() {
            None => base.family,
            Some(s) => match s.strip_prefix("asset:") {
                Some(file) => *families.get(file).ok_or("E_FONT_ASSET")?,
                None => named(s)?,
            },
        };
        let size = self.font_size.map_or(base.size, |x| x as f32);
        let weight = self.weight.map_or(base.weight, |x| x as f32);
        let tracking = self.tracking.unwrap_or(base.tracking);
        if !(1.0..=crate::join::FONT_MAX as f32).contains(&size)
            || !(300.0..=800.0).contains(&weight)
            || !(-1.0..=4.0).contains(&tracking)
        {
            return Err("E_FONT_STYLE".into());
        }
        Ok(TextStyle::new(size, weight)
            .family(family)
            .tracking(tracking))
    }
}

impl Typography {
    pub fn load(
        m: &Value,
        files: &assets::Assets,
        mut register: impl FnMut(FontBlob) -> Vec<String>,
    ) -> Result<Self, String> {
        let mut families = BTreeMap::new();
        let mut remaining = assets::FONT_BYTES;
        for (key, file) in files.iter().filter(|(k, _)| assets::is_font(k)) {
            let blob = match &file.bytes {
                assets::Bytes::Font(blob) => blob.clone(),
                assets::Bytes::Owned(bytes) if key.ends_with(".woff2") => FontBlob::from_vec(
                    rune_text::decode_woff2_with_limit(bytes, remaining).map_err(|_| "E_WOFF2")?,
                ),
                assets::Bytes::Owned(bytes) => FontBlob::from_arc_slice(bytes.clone()),
            };
            remaining = remaining.checked_sub(blob.len()).ok_or("E_FONT_SIZE")?;
            let names = register(blob);
            let name = names.first().ok_or("E_FONT_DATA")?;
            families.insert(key.clone(), named(name)?);
        }
        let style = |v: &Value, size, weight| {
            let map = v
                .as_object()
                .filter(|map| !map.values().any(Value::is_null))
                .ok_or("E_FONT_STYLE")?;
            serde_json::from_value::<Style>(Value::Object(map.clone()))
                .map_err(|_| "E_FONT_STYLE")?
                .resolve(TextStyle::new(size, weight), &families)
        };
        let role = |key: &str, size, weight| match m.get(key) {
            Some(v) => style(v, size, weight),
            None => Ok(TextStyle::new(size, weight)),
        };
        let candidate = ["fontFamily", "fontSize", "weight", "tracking"]
            .into_iter()
            .filter_map(|key| m.get(key).map(|v| (key.to_owned(), v.clone())))
            .collect();
        Ok(Self {
            candidate: style(&Value::Object(candidate), 18., 500.)?,
            number: role("numberStyle", 12., 600.)?,
            preedit: role("preeditStyle", 16., 400.)?,
            comment: role("commentStyle", 12., 400.)?,
            show_preedit: m.get("preeditStyle").is_some(),
            show_comment: m.get("commentStyle").is_some(),
            families: Rc::new(families),
        })
    }

    fn style(&self, a: &NodeArgs) -> Result<TextStyle, String> {
        let base = match a.string("part") {
            Some("candidate") => self.candidate,
            Some("number") => self.number,
            Some("comment") => self.comment,
            Some("preedit") => self.preedit,
            _ => return Err("E_TEXT_PART".into()),
        };
        let number = |key| {
            a.get(key)
                .map(|_| {
                    a.number(key)
                        .filter(|n| n.is_finite())
                        .ok_or("E_FONT_STYLE")
                })
                .transpose()
        };
        let integer = |key| {
            number(key)?
                .map(|n| {
                    if n.fract() != 0. || n < 0. {
                        Err("E_FONT_STYLE")
                    } else {
                        Ok(n as u32)
                    }
                })
                .transpose()
        };
        let style = Style {
            font_family: a
                .get("fontFamily")
                .map(|_| a.string("fontFamily").map(str::to_owned).ok_or("E_FAMILY"))
                .transpose()?,
            font_size: integer("fontSize")?,
            weight: integer("weight")?,
            tracking: number("tracking")?.map(|t| t as f32),
        };
        style.resolve(base, &self.families)
    }

    pub fn node(self) -> HostNode {
        HostNode::new("imeText", move |a| {
            crate::leaf(a)?;
            let value = crate::read_literal(a, "value")?;
            let mut label = rune::text(value)
                .font(self.style(a)?)
                .single_line()
                .color(a.color("color").ok_or("E_COLOR")?);
            if a.flag("truncate") {
                label.set_truncate();
            }
            Ok(label)
        })
        .props(|k| {
            matches!(
                k,
                "value"
                    | "part"
                    | "fontFamily"
                    | "fontSize"
                    | "weight"
                    | "tracking"
                    | "color"
                    | "truncate"
            )
        })
    }
}
