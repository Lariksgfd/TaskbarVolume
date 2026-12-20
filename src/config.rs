use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DEFAULT_STEP: u8 = 2;
pub const MIN_STEP: u8 = 1;
pub const MAX_STEP: u8 = 20;
pub const DEFAULT_OSD_TIMEOUT_MS: u32 = 1200;
pub const MIN_OSD_TIMEOUT_MS: u32 = 200;
pub const MAX_OSD_TIMEOUT_MS: u32 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub step: u8,
    pub osd_timeout_ms: u32,
    pub theme: ThemeMode,
    pub accent: String,
    pub autostart_synced: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            step: DEFAULT_STEP,
            osd_timeout_ms: DEFAULT_OSD_TIMEOUT_MS,
            theme: ThemeMode::Auto,
            accent: String::new(),
            autostart_synced: false,
        }
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join("TaskbarVolume").join("config.toml")
    }

    pub fn load(path: &Path) -> Self {
        let content = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                log::warn!("не удалось прочитать конфиг {}: {err}", path.display());
                return Self::default();
            }
        };

        Self::parse_or_default(&content)
    }

    pub fn parse_or_default(content: &str) -> Self {
        match toml::from_str::<Self>(content) {
            Ok(mut cfg) => {
                cfg.normalize();
                cfg
            }
            Err(err) => {
                log::warn!("ошибка разбора конфига, используются значения по умолчанию: {err}");
                Self::default()
            }
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut normalized = self.clone();
        normalized.normalize();
        let text = toml::to_string_pretty(&normalized).map_err(std::io::Error::other)?;
        fs::write(path, text)
    }

    pub fn ensure_exists(path: &Path) -> std::io::Result<()> {
        if !path.exists() {
            Self::default().save(path)?;
        }
        Ok(())
    }

    pub fn normalize(&mut self) {
        self.step = self.step.clamp(MIN_STEP, MAX_STEP);
        self.osd_timeout_ms = self
            .osd_timeout_ms
            .clamp(MIN_OSD_TIMEOUT_MS, MAX_OSD_TIMEOUT_MS);
        self.accent = self.accent.trim().to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_file(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir()
            .join(format!("taskbar_vol_cfg_{}_{}", std::process::id(), nanos))
            .join(name)
    }

    #[test]
    fn default_values_match_spec() {
        let cfg = Config::default();
        assert_eq!(cfg.step, 2);
        assert_eq!(cfg.osd_timeout_ms, 1200);
        assert_eq!(cfg.theme, ThemeMode::Auto);
        assert_eq!(cfg.accent, "");
        assert!(!cfg.autostart_synced);
    }

    #[test]
    fn default_path_ends_with_taskbar_volume_config_toml() {
        let path = Config::default_path();
        assert!(path.ends_with(Path::new("TaskbarVolume").join("config.toml")));
    }

    #[test]
    fn parse_partial_and_clamps_values() {
        let raw = r##"
step = 50
osd_timeout_ms = 50
theme = "dark"
accent = "  #FF5500  "
"##;
        let cfg = Config::parse_or_default(raw);
        assert_eq!(cfg.step, 20);
        assert_eq!(cfg.osd_timeout_ms, 200);
        assert_eq!(cfg.theme, ThemeMode::Dark);
        assert_eq!(cfg.accent, "#FF5500");
        assert!(!cfg.autostart_synced);
    }

    #[test]
    fn invalid_toml_falls_back_to_default() {
        let cfg = Config::parse_or_default("step = [broken");
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn missing_file_loads_default_and_save_roundtrips() {
        let path = unique_temp_file("config.toml");
        assert_eq!(Config::load(&path), Config::default());

        let custom = Config {
            step: 5,
            osd_timeout_ms: 1500,
            theme: ThemeMode::Light,
            accent: "#60A5FA".to_string(),
            autostart_synced: true,
        };
        custom.save(&path).unwrap();
        let reloaded = Config::load(&path);
        assert_eq!(reloaded, custom);

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn ensure_exists_creates_default_only_when_missing() {
        let path = unique_temp_file("config.toml");
        assert!(!path.exists());
        Config::ensure_exists(&path).unwrap();
        assert!(path.exists());
        assert_eq!(Config::load(&path), Config::default());

        let custom = Config {
            step: 7,
            ..Config::default()
        };
        custom.save(&path).unwrap();
        Config::ensure_exists(&path).unwrap();
        assert_eq!(Config::load(&path).step, 7);

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}
