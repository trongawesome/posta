//! The app's colour theme (Additions 0.12). The desktop app keeps its own
//! copy for the first paint; this one lets the window itself start in the
//! right colours.

use serde::{Deserialize, Serialize};

use crate::db;
use crate::{Posta, Result};

/// Setting key of the theme.
pub const THEME_KEY: &str = "theme";

/// Light, dark, or whatever the computer uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Posta {
    pub fn theme(&self) -> Result<Theme> {
        Ok(self
            .db(|c| db::get_setting(c, THEME_KEY))?
            .and_then(|s| serde_json::from_value(serde_json::Value::String(s)).ok())
            .unwrap_or_default())
    }

    pub fn set_theme(&self, theme: Theme) -> Result<Theme> {
        let name = match theme {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        };
        self.db(|c| db::set_setting(c, THEME_KEY, name))?;
        Ok(theme)
    }
}
