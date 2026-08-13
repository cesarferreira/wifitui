//! Colour palettes. Every colour the UI draws comes from here, so a theme
//! swap is a single struct swap and nothing hardcodes a colour.

use ratatui::style::Color;

use crate::model::{Band, Quality, Security};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    pub bg: Color,
    pub panel: Color,
    pub text: Color,
    pub dim: Color,
    pub border: Color,
    pub accent: Color,
    pub accent_alt: Color,
    pub good: Color,
    pub warn: Color,
    pub bad: Color,
    pub sel_bg: Color,
    pub band_24: Color,
    pub band_5: Color,
    pub band_6: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    )
}

pub const CATPPUCCIN: Theme = Theme {
    name: "catppuccin",
    bg: rgb(0x1e1e2e),
    panel: rgb(0x181825),
    text: rgb(0xcdd6f4),
    dim: rgb(0x7f849c),
    border: rgb(0x45475a),
    accent: rgb(0xcba6f7),
    accent_alt: rgb(0x89dceb),
    good: rgb(0xa6e3a1),
    warn: rgb(0xf9e2af),
    bad: rgb(0xf38ba8),
    sel_bg: rgb(0x313244),
    band_24: rgb(0xfab387),
    band_5: rgb(0x89dceb),
    band_6: rgb(0xcba6f7),
};

pub const TOKYO_NIGHT: Theme = Theme {
    name: "tokyonight",
    bg: rgb(0x1a1b26),
    panel: rgb(0x16161e),
    text: rgb(0xc0caf5),
    dim: rgb(0x565f89),
    border: rgb(0x3b4261),
    accent: rgb(0xbb9af7),
    accent_alt: rgb(0x7dcfff),
    good: rgb(0x9ece6a),
    warn: rgb(0xe0af68),
    bad: rgb(0xf7768e),
    sel_bg: rgb(0x292e42),
    band_24: rgb(0xff9e64),
    band_5: rgb(0x7dcfff),
    band_6: rgb(0xbb9af7),
};

pub const GRUVBOX: Theme = Theme {
    name: "gruvbox",
    bg: rgb(0x282828),
    panel: rgb(0x1d2021),
    text: rgb(0xebdbb2),
    dim: rgb(0x928374),
    border: rgb(0x504945),
    accent: rgb(0xd3869b),
    accent_alt: rgb(0x83a598),
    good: rgb(0xb8bb26),
    warn: rgb(0xfabd2f),
    bad: rgb(0xfb4934),
    sel_bg: rgb(0x3c3836),
    band_24: rgb(0xfe8019),
    band_5: rgb(0x83a598),
    band_6: rgb(0xd3869b),
};

pub const NORD: Theme = Theme {
    name: "nord",
    bg: rgb(0x2e3440),
    panel: rgb(0x272c36),
    text: rgb(0xeceff4),
    dim: rgb(0x7b88a1),
    border: rgb(0x434c5e),
    accent: rgb(0xb48ead),
    accent_alt: rgb(0x81a1c1),
    good: rgb(0xa3be8c),
    warn: rgb(0xebcb8b),
    bad: rgb(0xbf616a),
    sel_bg: rgb(0x3b4252),
    band_24: rgb(0xd08770),
    band_5: rgb(0x88c0d0),
    band_6: rgb(0xb48ead),
};

pub const DRACULA: Theme = Theme {
    name: "dracula",
    bg: rgb(0x282a36),
    panel: rgb(0x21222c),
    text: rgb(0xf8f8f2),
    dim: rgb(0x6272a4),
    border: rgb(0x44475a),
    accent: rgb(0xff79c6),
    accent_alt: rgb(0x8be9fd),
    good: rgb(0x50fa7b),
    warn: rgb(0xf1fa8c),
    bad: rgb(0xff5555),
    sel_bg: rgb(0x44475a),
    band_24: rgb(0xffb86c),
    band_5: rgb(0x8be9fd),
    band_6: rgb(0xbd93f9),
};

pub const ALL: &[Theme] = &[CATPPUCCIN, TOKYO_NIGHT, GRUVBOX, NORD, DRACULA];

/// Index of a theme by name, falling back to the default. Unknown names lose
/// silently on purpose: a typo in the config shouldn't stop the app starting.
pub fn index_of(name: &str) -> usize {
    let wanted = name.trim().to_lowercase();
    ALL.iter().position(|t| t.name == wanted).unwrap_or(0)
}

impl Theme {
    /// Colour for a signal reading: green when strong, red when unusable.
    pub fn signal(&self, quality: Quality) -> Color {
        match quality {
            Quality::Excellent | Quality::Good => self.good,
            Quality::Fair => self.warn,
            Quality::Weak => self.band_24,
            Quality::Poor => self.bad,
        }
    }

    pub fn band(&self, band: Band) -> Color {
        match band {
            Band::G24 => self.band_24,
            Band::G5 => self.band_5,
            Band::G6 => self.band_6,
            Band::Unknown => self.dim,
        }
    }

    /// Open networks are called out in red: that is the point of the colour.
    pub fn security(&self, security: Security) -> Color {
        match security {
            Security::Open | Security::Wep => self.bad,
            Security::Owe => self.warn,
            Security::Wpa3 => self.good,
            Security::Enterprise => self.accent_alt,
            _ => self.dim,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_falls_back_to_default() {
        assert_eq!(ALL[index_of("nord")].name, "nord");
        assert_eq!(ALL[index_of("NORD")].name, "nord");
        assert_eq!(ALL[index_of("does-not-exist")].name, CATPPUCCIN.name);
    }

    #[test]
    fn every_theme_has_a_unique_name() {
        for (i, theme) in ALL.iter().enumerate() {
            assert_eq!(index_of(theme.name), i, "{} misindexed", theme.name);
        }
    }
}
