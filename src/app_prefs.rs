//! Persistent global application preferences stored in
//! `%LOCALAPPDATA%\CalciteControl\app-prefs.json`.

use std::fs;
use std::path::PathBuf;

use crate::playit_ipc::parse_json;

/// App-wide user preferences (independent of any single server instance).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPrefs {
    pub dark_mode: bool,
    /// `0` = Compact, `1` = Default, `2` = Large.
    pub ui_density: u8,
    pub console_wrap: bool,
    pub console_auto_scroll: bool,
    /// Automatically start the shared Playit.gg tunnel when starting a server.
    pub auto_start_tunnel: bool,
    /// Automatically stop the shared Playit.gg tunnel when the server stops.
    pub auto_stop_tunnel: bool,
    /// Check GitHub Releases for Calcite Server app updates on startup.
    pub check_app_updates: bool,
    /// Check Calcite, Velocity, Geyser, Floodgate, and Playit for updates on startup.
    pub check_component_updates: bool,
    /// Default Velocity JVM heap ceiling (`-Xmx`) in MB.
    pub velocity_heap_mb: u32,
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self {
            dark_mode: true,
            ui_density: 1,
            console_wrap: true,
            console_auto_scroll: true,
            auto_start_tunnel: true,
            auto_stop_tunnel: true,
            check_app_updates: true,
            check_component_updates: true,
            velocity_heap_mb: 1024,
        }
    }
}

pub fn app_data_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("CalciteControl")
}

pub fn app_prefs_path() -> PathBuf {
    app_data_root().join("app-prefs.json")
}

impl AppPrefs {
    pub fn load() -> Self {
        let Ok(raw) = fs::read_to_string(app_prefs_path()) else {
            return Self::default();
        };
        Self::from_json(&raw)
    }

    pub fn save(&self) -> Result<(), String> {
        let path = app_prefs_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, self.to_json()).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    pub fn from_json(text: &str) -> Self {
        let mut prefs = Self::default();
        let Ok(val) = parse_json(text) else {
            return prefs;
        };
        if let Some(v) = val.get_bool("dark_mode") {
            prefs.dark_mode = v;
        }
        if let Some(v) = val.get_u64("ui_density") {
            prefs.ui_density = (v.min(2)) as u8;
        }
        if let Some(v) = val.get_bool("console_wrap") {
            prefs.console_wrap = v;
        }
        if let Some(v) = val.get_bool("console_auto_scroll") {
            prefs.console_auto_scroll = v;
        }
        if let Some(v) = val.get_bool("auto_start_tunnel") {
            prefs.auto_start_tunnel = v;
        }
        if let Some(v) = val.get_bool("auto_stop_tunnel") {
            prefs.auto_stop_tunnel = v;
        }
        if let Some(v) = val.get_bool("check_app_updates") {
            prefs.check_app_updates = v;
        }
        if let Some(v) = val.get_bool("check_component_updates") {
            prefs.check_component_updates = v;
        }
        if let Some(v) = val.get_u64("velocity_heap_mb") {
            prefs.velocity_heap_mb = (v as u32).clamp(256, 8192);
        }
        prefs
    }

    pub fn to_json(&self) -> String {
        format!(
            "{{\n  \"dark_mode\": {},\n  \"ui_density\": {},\n  \"console_wrap\": {},\n  \"console_auto_scroll\": {},\n  \"auto_start_tunnel\": {},\n  \"auto_stop_tunnel\": {},\n  \"check_app_updates\": {},\n  \"check_component_updates\": {},\n  \"velocity_heap_mb\": {}\n}}\n",
            self.dark_mode,
            self.ui_density,
            self.console_wrap,
            self.console_auto_scroll,
            self.auto_start_tunnel,
            self.auto_stop_tunnel,
            self.check_app_updates,
            self.check_component_updates,
            self.velocity_heap_mb,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_prefs_json() {
        let prefs = AppPrefs {
            dark_mode: false,
            ui_density: 2,
            console_wrap: false,
            console_auto_scroll: true,
            auto_start_tunnel: false,
            auto_stop_tunnel: true,
            check_app_updates: true,
            check_component_updates: false,
            velocity_heap_mb: 768,
        };
        assert_eq!(AppPrefs::from_json(&prefs.to_json()), prefs);
    }
}
