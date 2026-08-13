//! Optional config file: `~/.config/wifitui/config.toml`.
//!
//! ```toml
//! theme = "tokyonight"   # catppuccin | tokyonight | gruvbox | nord | dracula
//! ascii = false          # force the ASCII glyph set
//! ```

use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub theme: String,
    pub ascii: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: "catppuccin".into(),
            ascii: false,
        }
    }
}

pub fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("wifitui").join("config.toml"))
}

/// Load the config, ignoring a missing file. A malformed file is reported so a
/// typo doesn't silently do nothing.
pub fn load() -> (Config, Option<String>) {
    let Some(path) = path() else {
        return (Config::default(), None);
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return (Config::default(), None);
    };
    match toml::from_str(&text) {
        Ok(config) => (config, None),
        Err(e) => (
            Config::default(),
            Some(format!("{}: {}", path.display(), e.message())),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_keeps_defaults() {
        let config: Config = toml::from_str(r#"theme = "nord""#).unwrap();
        assert_eq!(config.theme, "nord");
        assert!(!config.ascii);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(toml::from_str::<Config>("colour = \"nord\"").is_err());
    }
}
