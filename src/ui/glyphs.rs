//! Glyph sets. The pretty set assumes a UTF-8 terminal; the ASCII set keeps
//! the layout identical for `--ascii`, `WIFITUI_ASCII=1` or a non-UTF-8 locale.

#[derive(Debug, Clone, Copy)]
pub struct Glyphs {
    pub wifi: &'static str,
    pub saved: &'static str,
    pub lock: &'static str,
    pub lock_strong: &'static str,
    pub open: &'static str,
    pub enterprise: &'static str,
    pub marker: &'static str,
    pub bars: [&'static str; 5],
    pub bar_empty: &'static str,
    pub spinner: &'static [&'static str],
    pub check: &'static str,
    pub cross: &'static str,
    pub bullet: &'static str,
}

pub const UNICODE: Glyphs = Glyphs {
    wifi: "◈",
    saved: "★",
    // All three security glyphs are deliberately double-width emoji: mixing in
    // a narrow symbol like ⚠ or 🛡 (width 1 per UAX #11, but rendered wide by
    // most terminals) shifts the columns after it.
    lock: "🔒",
    lock_strong: "🔐",
    open: "🔓",
    enterprise: "🏢",
    marker: "▎",
    bars: ["▁", "▂", "▄", "▆", "█"],
    bar_empty: "·",
    spinner: &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"],
    check: "✔",
    cross: "✖",
    bullet: "·",
};

pub const ASCII: Glyphs = Glyphs {
    wifi: "*",
    saved: "*",
    lock: "#",
    lock_strong: "#",
    open: "!",
    enterprise: "@",
    marker: "|",
    bars: ["_", ".", "-", "=", "#"],
    bar_empty: " ",
    spinner: &["-", "\\", "|", "/"],
    check: "+",
    cross: "x",
    bullet: ".",
};

impl Glyphs {
    /// Pick a set: explicit `--ascii` wins, then `WIFITUI_ASCII`, then the
    /// locale (a non-UTF-8 terminal would render the pretty set as mojibake).
    pub fn resolve(force_ascii: bool) -> Self {
        if force_ascii || std::env::var("WIFITUI_ASCII").is_ok_and(|v| v != "0") {
            return ASCII;
        }
        let utf8 = ["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|key| {
            std::env::var(key).is_ok_and(|v| {
                let v = v.to_ascii_uppercase();
                v.contains("UTF-8") || v.contains("UTF8")
            })
        });
        if utf8 { UNICODE } else { ASCII }
    }

    /// Five-slot bar meter, filled according to `bars` (0-5).
    pub fn signal_bars(&self, filled: usize) -> String {
        (0..5)
            .map(|i| {
                if i < filled {
                    self.bars[i]
                } else {
                    self.bar_empty
                }
            })
            .collect()
    }

    pub fn spinner_frame(&self, tick: usize) -> &'static str {
        self.spinner[tick % self.spinner.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_fill_from_the_left() {
        assert_eq!(ASCII.signal_bars(0), "     ");
        assert_eq!(ASCII.signal_bars(3), "_.-  ");
        assert_eq!(ASCII.signal_bars(5), "_.-=#");
        // Over-filling must not panic or overflow the meter.
        assert_eq!(ASCII.signal_bars(9).chars().count(), 5);
    }

    #[test]
    fn spinner_wraps() {
        assert_eq!(ASCII.spinner_frame(0), ASCII.spinner_frame(4));
    }
}
