// Shared by the project publisher and the native Rune host.
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WindowSpec {
    pub surface: String,
    pub width: u32,
    pub height: u32,
    pub title: Option<String>,
    pub centered: Option<bool>,
    pub backdrop: Option<String>,
    pub color_scheme: Option<String>,
    pub resize_anchor: Option<String>,
    pub position: Option<(i32, i32)>,
    pub physical_size: Option<(u32, u32)>,
    pub min_size: Option<(u32, u32)>,
    pub max_size: Option<(u32, u32)>,
    pub aspect_ratio: Option<(u32, u32)>,
    pub opacity: Option<f32>,
    pub transparent: Option<bool>,
    pub borderless: Option<bool>,
    pub resizable: Option<bool>,
    pub visible: Option<bool>,
    pub input_regions: Option<Vec<[i32; 4]>>,
    pub click_through: Option<bool>,
    pub always_on_top: Option<bool>,
    pub open_inactive: Option<bool>,
    pub no_activate: Option<bool>,
    pub skip_taskbar: Option<bool>,
    pub tool_window: Option<bool>,
    pub undecorated_shadow: Option<bool>,
    pub keep_running: Option<bool>,
}

pub fn title_valid(s: &str) -> bool {
    !s.chars().any(char::is_control)
}

pub fn parse(value: &Value) -> Result<Vec<WindowSpec>, &'static str> {
    let items: Vec<WindowSpec> =
        serde_json::from_value(value.clone()).map_err(|_| "E_WINDOW_FIELDS")?;
    let mut names = std::collections::HashSet::new();
    for w in &items {
        if !super::safe_name(&w.surface) || w.surface == "main" || !names.insert(&w.surface) {
            return Err("E_WINDOW_SURFACE");
        }
        if let Some(rects) = &w.input_regions
            && (w.click_through == Some(true) || !rects.iter().all(valid_region))
        {
            return Err("E_WINDOW_INPUT_REGIONS");
        }
        if w.centered == Some(true) && w.position.is_some()
            || w.backdrop.as_deref().is_some_and(|s| backdrop(s).is_none())
            || w.color_scheme
                .as_deref()
                .is_some_and(|s| scheme(s).is_none())
            || w.resize_anchor
                .as_deref()
                .is_some_and(|s| anchor(s).is_none())
            || w.title.as_deref().is_some_and(|s| !title_valid(s))
            || w.opacity.is_some_and(|v| !(0.0..=1.0).contains(&v))
            || [
                Some((w.width, w.height)),
                w.max_size,
                w.physical_size,
                w.aspect_ratio,
            ]
            .into_iter()
            .flatten()
            .any(|(x, y)| x == 0 || y == 0)
            || w.min_size
                .zip(w.max_size)
                .is_some_and(|((x, y), (a, b))| x > a || y > b)
        {
            return Err("E_WINDOW_OPTIONS");
        }
    }
    Ok(items)
}

pub fn valid_region([x, y, w, h]: &[i32; 4]) -> bool {
    *w > 0 && *h > 0 && x.checked_add(*w).is_some() && y.checked_add(*h).is_some()
}

pub fn scheme(s: &str) -> Option<rune::ColorScheme> {
    use rune::ColorScheme::*;
    Some(match s {
        "light" => Light,
        "dark" => Dark,
        "system" => System,
        _ => return None,
    })
}
pub fn backdrop(s: &str) -> Option<rune::WindowBackdrop> {
    use rune::WindowBackdrop as B;
    Some(match s {
        "none" => B::None,
        "mica" => B::Mica,
        "micaAlt" => B::MicaAlt,
        "acrylic" => B::Acrylic,
        "blur" => B::Blur,
        _ => return None,
    })
}
pub fn anchor(s: &str) -> Option<rune::ResizeAnchor> {
    use rune::ResizeAnchor::*;
    Some(match s {
        "topLeft" => TopLeft,
        "top" => Top,
        "topRight" => TopRight,
        "left" => Left,
        "center" => Center,
        "right" => Right,
        "bottomLeft" => BottomLeft,
        "bottom" => Bottom,
        "bottomRight" => BottomRight,
        _ => return None,
    })
}
