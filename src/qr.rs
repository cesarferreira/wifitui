//! `WIFI:` QR payloads, and rendering them as terminal half-blocks.

use anyhow::Result;
use qrcode::QrCode;

use crate::model::Security;

/// Build the standard Wi-Fi provisioning payload understood by iOS and
/// Android cameras:
/// `WIFI:T:WPA;S:<ssid>;P:<password>;H:<true|omitted>;;`
///
/// `\`, `;`, `,`, `:` and `"` are special inside the payload and must be
/// backslash-escaped, otherwise a passphrase containing `;` silently produces a
/// QR code that joins the wrong network.
pub fn payload(ssid: &str, password: Option<&str>, security: Security, hidden: bool) -> String {
    let mut out = format!("WIFI:T:{};S:{};", security.qr_auth(), escape(ssid));
    if let Some(pass) = password.filter(|p| !p.is_empty()) {
        out.push_str(&format!("P:{};", escape(pass)));
    }
    if hidden {
        out.push_str("H:true;");
    }
    out.push(';');
    out
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(c, '\\' | ';' | ',' | ':' | '"') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A QR code as terminal rows.
///
/// Two module rows are packed into each text row with half-block characters,
/// which keeps the code roughly square given cells are twice as tall as wide.
/// Callers must draw these dark-on-light (black on white) — inverted codes are
/// unreadable to a good number of scanners.
pub struct QrArt {
    pub rows: Vec<String>,
}

/// Modules of quiet zone. The spec says 4; anything less risks scanners
/// failing to lock on.
const QUIET: usize = 4;

pub fn render(payload: &str) -> Result<QrArt> {
    let code = QrCode::new(payload.as_bytes())?;
    let modules = code.to_colors();
    let width = code.width();
    let padded = width + QUIET * 2;

    // `true` == dark module, including the quiet zone offset.
    let dark = |x: usize, y: usize| -> bool {
        if x < QUIET || y < QUIET || x >= QUIET + width || y >= QUIET + width {
            return false;
        }
        modules[(y - QUIET) * width + (x - QUIET)] == qrcode::Color::Dark
    };

    let mut rows = Vec::with_capacity(padded.div_ceil(2));
    for pair in (0..padded).step_by(2) {
        let mut row = String::with_capacity(padded);
        for x in 0..padded {
            let top = dark(x, pair);
            let bottom = pair + 1 < padded && dark(x, pair + 1);
            row.push(match (top, bottom) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        rows.push(row);
    }

    Ok(QrArt { rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_shape() {
        assert_eq!(
            payload("home", Some("hunter2"), Security::Wpa2, false),
            "WIFI:T:WPA;S:home;P:hunter2;;"
        );
    }

    #[test]
    fn open_networks_omit_the_password() {
        assert_eq!(
            payload("cafe", None, Security::Open, false),
            "WIFI:T:nopass;S:cafe;;"
        );
    }

    #[test]
    fn wpa3_uses_sae_and_hidden_is_flagged() {
        let out = payload("secret", Some("pw"), Security::Wpa3, true);
        assert!(out.starts_with("WIFI:T:SAE;"));
        assert!(out.contains("H:true;"));
    }

    #[test]
    fn specials_are_escaped() {
        // A passphrase with `;` must not terminate the field.
        let out = payload("my:net", Some("a;b,c\\d\"e"), Security::Wpa2, false);
        assert!(out.contains(r"S:my\:net;"));
        assert!(out.contains(r#"P:a\;b\,c\\d\"e;"#));
    }

    #[test]
    fn art_is_square_and_quiet_zoned() {
        let art = render(&payload("home", Some("hunter2"), Security::Wpa2, false)).unwrap();
        let width = art.rows[0].chars().count();
        // Half-blocks: one text row per two module rows.
        assert_eq!(art.rows.len(), width.div_ceil(2));
        for row in &art.rows {
            assert_eq!(row.chars().count(), width);
        }
        // Outermost row/col of the quiet zone must be blank.
        assert!(art.rows[0].chars().all(|c| c == ' '));
        assert!(art.rows.iter().all(|r| r.starts_with("    ")));
    }
}
