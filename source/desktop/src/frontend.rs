//! Installed capabilities only. A focused editor can further restrict them.
use crate::{Store, themes::panel};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Frontend {
    Fcitx,
    IBus,
    Tsf,
}

impl Store {
    pub fn frontend(&self) -> Frontend {
        if cfg!(windows) {
            Frontend::Tsf
        } else if self.base.join("ibus/inkflow.xml").is_file() {
            Frontend::IBus
        } else {
            Frontend::Fcitx
        }
    }
}

impl Frontend {
    pub fn name(self) -> &'static str {
        match self {
            Self::Fcitx => "fcitx5",
            Self::IBus => "ibus",
            Self::Tsf => "tsf",
        }
    }
    pub fn supports(self, group: &str, name: &str) -> bool {
        if group == "applications" && name == "window" {
            return self == Self::Tsf;
        }
        !matches!(
            (self, group, name),
            (Self::IBus, "settings", "paired" | "reselect" | "renderer")
                | (Self::IBus, "shortcuts", "remove" | "reselect")
                | (Self::Tsf, "settings", "reselect" | "paths" | "numbers")
                | (Self::Tsf, "shortcuts", "reselect")
        )
    }
    pub fn rune_panel(self) -> bool {
        self.supports("settings", "renderer")
    }
    pub fn task_view(self) -> &'static str {
        if self.rune_panel() {
            "rune"
        } else {
            "auxiliary"
        }
    }
    pub fn page_limit(self) -> usize {
        match self {
            Self::IBus => panel::IBUS_PAGE_LIMIT,
            _ => panel::MAX_CANDIDATES,
        }
    }
    pub(crate) fn plugin_features(self) -> Vec<&'static str> {
        let mut features = vec![
            "native",
            "plugin_events",
            "plugin_state",
            "plugin_actions",
            "events",
            "actions",
            "imports",
            "resources",
            "http",
            "websocket",
            "window",
            "overlay",
            "preedit",
            "playback",
            "review",
        ];
        if crate::Store::locate().is_ok_and(|s|inkflow_project_data::voice::ready(s.active_root(),false)){features.push("capture");}
        if self.rune_panel() {
            features.push("task_view");
        }
        features
    }
}
