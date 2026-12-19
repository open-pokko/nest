//! Settings kept on this computer, readable only by its user.

use crate::policy::Mode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// One Open-Pokko this computer is connected to, with what its Poks may do here.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// Never used twice, so that nothing meant for one instance reaches another.
    pub id: u64,
    pub url: String,
    /// Empty once the computer was removed from the web: the address stays, to sign in again.
    pub token: String,
    pub name: String,
    pub mode: Mode,
    /// The user may type commands from the web interface.
    pub remote: bool,
    /// Poks may see the screen and use the mouse and keyboard.
    pub control: bool,
    /// Poks may drive a browser window of their own.
    pub web: bool,
    /// Nothing runs for this one, the others carry on.
    pub paused: bool,
}

impl Place {
    /// The address without its scheme: what the user recognises.
    pub fn host(&self) -> &str {
        self.url.split_once("://").map_or(self.url.as_str(), |(_, host)| host)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub places: Vec<Place>,
    /// The one shown in the window. All of them stay connected.
    pub active: u64,
    /// Nothing runs while paused, for any of them. Each one also has its own pause.
    pub paused: bool,
    /// Lets the system give the control back without asking again.
    pub restore: String,
}

fn file() -> PathBuf {
    let base = std::env::var_os("POKKO_NEST_CONFIG").map(PathBuf::from);
    base.unwrap_or_else(|| dirs::config_dir().unwrap_or_default().join("pokko-nest")).join("config.json")
}

impl Config {
    pub fn place(&self, id: u64) -> Option<&Place> {
        self.places.iter().find(|p| p.id == id)
    }

    pub fn place_mut(&mut self, id: u64) -> Option<&mut Place> {
        self.places.iter_mut().find(|p| p.id == id)
    }

    /// The instance shown in the window.
    pub fn shown(&self) -> Option<&Place> {
        self.place(self.active).or(self.places.first())
    }

    pub fn connected(&self) -> bool {
        self.places.iter().any(|p| !p.token.is_empty())
    }

    /// Adds an instance, or connects again to one already there, and shows it. Permissions start from
    /// the careful ones. Returns its id, and the token it replaces.
    pub fn join(&mut self, url: String, token: String, name: String) -> (u64, String) {
        let known = self.places.iter().position(|p| p.url == url);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_millis() as u64);
        let id = known.map(|i| self.places[i].id).unwrap_or_else(|| now.max(self.places.iter().map(|p| p.id + 1).max().unwrap_or(1)));
        let place = Place { id, url, token, name, ..Place::default() };
        let old = match known {
            Some(i) => std::mem::replace(&mut self.places[i], place).token,
            None => {
                self.places.push(place);
                String::new()
            }
        };
        self.active = id;
        (id, old)
    }

    pub fn leave(&mut self, id: u64) {
        self.places.retain(|p| p.id != id);
        if self.active == id {
            self.active = self.places.iter().find(|p| !p.token.is_empty()).or(self.places.first()).map_or(0, |p| p.id);
        }
    }

    fn read(bytes: &[u8]) -> Option<Config> {
        let json: Value = serde_json::from_slice(bytes).ok()?;
        let mut config: Config = serde_json::from_value(json.clone()).ok()?;
        // Until 0.3.6 there was only one instance, at the top of the file.
        if json.get("places").is_none() {
            let place: Place = serde_json::from_value(json).ok()?;
            if !place.url.is_empty() {
                config.active = 1;
                // Its pause was the one for everything, kept above.
                config.places.push(Place { id: 1, paused: false, ..place });
            }
        }
        Some(config)
    }

    pub fn load() -> Config {
        std::fs::read(file()).ok().and_then(|b| Config::read(&b)).unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_of_older_versions_are_kept() {
        let old = br#"{"url":"http://work:7531","token":"abc","name":"PC","mode":"auto","remote":true,"paused":true,"control":true,"web":true,"restore":"r"}"#;
        let config = Config::read(old).unwrap();
        let place = config.shown().unwrap();
        assert_eq!((place.url.as_str(), place.token.as_str(), place.name.as_str()), ("http://work:7531", "abc", "PC"));
        assert!(place.mode == Mode::Auto && place.remote && place.control && place.web);
        assert!(config.paused && !place.paused && config.restore == "r" && config.connected());
        // Written again, they read the same.
        let again = Config::read(&serde_json::to_vec(&config).unwrap()).unwrap();
        assert_eq!((again.places.len(), again.active, again.shown().unwrap().token.as_str()), (1, 1, "abc"));
        assert!(Config::read(b"{}").unwrap().places.is_empty());
    }

    #[test]
    fn instances_come_and_go() {
        let mut config = Config::default();
        let (a, _) = config.join("https://a.example".into(), "ta".into(), "PC".into());
        config.place_mut(a).unwrap().mode = Mode::Bypass;
        let (b, _) = config.join("https://b.example".into(), "tb".into(), "PC".into());
        assert!(a != b && config.active == b);
        // A new instance never takes the permissions of another one.
        assert!(config.place(b).unwrap().mode == Mode::Ask && config.place(a).unwrap().mode == Mode::Bypass);
        // The same address again: replaced, back to the careful permissions.
        assert_eq!(config.join("https://a.example".into(), "ta2".into(), "PC".into()), (a, "ta".into()));
        assert!(config.places.len() == 2 && config.place(a).unwrap().mode == Mode::Ask);
        config.leave(a);
        assert_eq!(config.shown().unwrap().id, b);
        config.leave(b);
        assert!(config.shown().is_none() && !config.connected());
    }
}
