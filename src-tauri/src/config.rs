//! Settings kept on this computer, readable only by its user.

use crate::policy::Mode;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub url: String,
    pub token: String,
    pub name: String,
    pub mode: Mode,
    /// The user may type commands from the web interface.
    pub remote: bool,
    /// Nothing runs while paused.
    pub paused: bool,
    /// Poks may see the screen and use the mouse and keyboard.
    #[serde(default)]
    pub control: bool,
    /// Poks may drive a browser window of their own.
    #[serde(default)]
    pub web: bool,
    /// Lets the system give the control back without asking again.
    #[serde(default)]
    pub restore: String,
}

fn file() -> PathBuf {
    let base = std::env::var_os("POKKO_NEST_CONFIG").map(PathBuf::from);
    base.unwrap_or_else(|| dirs::config_dir().unwrap_or_default().join("pokko-nest")).join("config.json")
}

impl Config {
    pub fn load() -> Config {
        std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = file();
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&path, serde_json::to_vec_pretty(self).unwrap()).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}
