use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Show phone notifications as Windows banners.
    pub banners: bool,
    /// "system", "light" or "dark".
    pub theme: String,
    pub autostart: bool,
    pub clipboard_sync: bool,
    pub auto_accept_files: bool,
    /// Keep running in the tray when the window is closed.
    pub close_to_tray: bool,
    /// Let the phone move the mouse, type, lock the PC and view its screen.
    pub remote_control: bool,
    /// Phones the user allowed to do that (asked on first use).
    pub remote_allowed: BTreeSet<String>,
    /// Packages whose notifications are hidden.
    pub muted: BTreeSet<String>,
    /// UI language: "id" or "en".
    pub lang: String,
    /// Also link over a USB cable (adb forward) when one is plugged in with USB debugging on.
    pub smart_connect: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            banners: true,
            theme: "system".into(),
            autostart: false,
            clipboard_sync: true,
            auto_accept_files: true,
            close_to_tray: true,
            // off until the user allows a phone in the dialog that its first use opens
            remote_control: false,
            remote_allowed: BTreeSet::new(),
            muted: BTreeSet::new(),
            lang: "id".into(),
            smart_connect: true,
        }
    }
}

impl Settings {
    pub fn load(dir: &Path) -> Settings {
        std::fs::read(dir.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> anyhow::Result<()> {
        let tmp = dir.join("settings.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, dir.join("settings.json"))?;
        Ok(())
    }
}
