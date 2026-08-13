//! Platform-independent data model shared by the backends, the TUI and the
//! JSON output of the non-interactive subcommands.

use serde::{Deserialize, Serialize};

/// Radio band a network lives on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Band {
    G24,
    G5,
    G6,
    Unknown,
}

impl Band {
    /// Only the Linux backend reports frequencies.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn from_freq_mhz(mhz: u32) -> Self {
        match mhz {
            0 => Self::Unknown,
            m if m < 2500 => Self::G24,
            m if m < 5925 => Self::G5,
            m if m <= 7125 => Self::G6,
            _ => Self::Unknown,
        }
    }

    /// Fallback for sources that only report a channel number. Ambiguous for
    /// 6 GHz (channels 1-93 repeat 2.4 GHz numbering), so callers with band
    /// information should always prefer it.
    pub fn from_channel(channel: u32) -> Self {
        match channel {
            0 => Self::Unknown,
            1..=14 => Self::G24,
            _ => Self::G5,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::G24 => "2.4 GHz",
            Self::G5 => "5 GHz",
            Self::G6 => "6 GHz",
            Self::Unknown => "unknown",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::G24 => "2.4G",
            Self::G5 => "5G",
            Self::G6 => "6G",
            Self::Unknown => "?",
        }
    }
}

/// Security type of a network, normalised across platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Security {
    Open,
    /// Enhanced Open / opportunistic wireless encryption: no passphrase.
    Owe,
    Wep,
    Wpa,
    Wpa2,
    Wpa3,
    Enterprise,
    Unknown,
}

impl Security {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Owe => "Enhanced Open",
            Self::Wep => "WEP",
            Self::Wpa => "WPA Personal",
            Self::Wpa2 => "WPA2 Personal",
            Self::Wpa3 => "WPA3 Personal",
            Self::Enterprise => "Enterprise (802.1X)",
            Self::Unknown => "Unknown",
        }
    }

    pub fn is_enterprise(self) -> bool {
        matches!(self, Self::Enterprise)
    }

    /// Whether connecting needs a passphrase we can prompt for.
    pub fn needs_password(self) -> bool {
        !matches!(self, Self::Open | Self::Owe)
    }

    /// Auth token for the `WIFI:` QR payload.
    pub fn qr_auth(self) -> &'static str {
        match self {
            Self::Open | Self::Owe => "nopass",
            Self::Wep => "WEP",
            Self::Wpa3 => "SAE",
            _ => "WPA",
        }
    }

    /// Parse NetworkManager's terse security column (Linux only), e.g. `WPA2`,
    /// `WPA1 WPA2`, `WPA3`, `WPA2 802.1X`, `` (open).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn parse_nm(field: &str) -> Self {
        let f = field.to_ascii_uppercase();
        if f.contains("802.1X") || f.contains("EAP") {
            Self::Enterprise
        } else if f.contains("WPA3") || f.contains("SAE") {
            Self::Wpa3
        } else if f.contains("OWE") {
            Self::Owe
        } else if f.contains("WPA2") || f.contains("RSN") {
            Self::Wpa2
        } else if f.contains("WPA") {
            Self::Wpa
        } else if f.contains("WEP") {
            Self::Wep
        } else if f.trim().is_empty() || f.contains("--") || f.contains("NONE") {
            Self::Open
        } else {
            Self::Unknown
        }
    }
}

/// Human bucket for an RSSI reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Quality {
    Excellent,
    Good,
    Fair,
    Weak,
    Poor,
}

impl Quality {
    pub fn from_rssi(rssi: i32) -> Self {
        match rssi {
            r if r >= -50 => Self::Excellent,
            r if r >= -60 => Self::Good,
            r if r >= -67 => Self::Fair,
            r if r >= -75 => Self::Weak,
            _ => Self::Poor,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Excellent => "excellent",
            Self::Good => "good",
            Self::Fair => "fair",
            Self::Weak => "weak",
            Self::Poor => "poor",
        }
    }

    /// Filled bars out of five.
    pub fn bars(self) -> usize {
        match self {
            Self::Excellent => 5,
            Self::Good => 4,
            Self::Fair => 3,
            Self::Weak => 2,
            Self::Poor => 1,
        }
    }
}

/// Map an RSSI reading onto 0-100 for gauges and sparklines.
pub fn signal_percent(rssi: i32) -> u16 {
    let clamped = rssi.clamp(-95, -30);
    (((clamped + 95) as f32 / 65.0) * 100.0).round() as u16
}

/// A network as presented in the list: one row per SSID, collapsed from
/// however many BSSes were seen.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Network {
    pub ssid: String,
    pub bssid: Option<String>,
    /// `None` when the platform gave us a name but no signal reading (see the
    /// macOS backend's degraded mode). Never invent a value here: a fake bar
    /// count is worse than an honest blank.
    pub rssi: Option<i32>,
    pub noise: Option<i32>,
    pub channel: u32,
    pub width_mhz: Option<u32>,
    pub band: Band,
    pub security: Security,
    pub phy: Option<String>,
    /// Present in the platform's saved/preferred network list.
    pub saved: bool,
    /// Currently associated.
    pub active: bool,
    /// How many BSSes were merged into this row.
    pub bss_count: usize,
}

impl Network {
    pub fn quality(&self) -> Option<Quality> {
        self.rssi.map(Quality::from_rssi)
    }

    pub fn snr(&self) -> Option<i32> {
        Some(self.rssi? - self.noise?)
    }

    pub fn is_hidden(&self) -> bool {
        self.ssid.is_empty()
    }

    /// Row label: the SSID, or a description of an unnamed radio (either a
    /// genuinely hidden network or one whose name the OS withheld).
    pub fn label(&self) -> String {
        if !self.ssid.is_empty() {
            self.ssid.clone()
        } else if self.channel > 0 {
            format!("(unnamed · ch {})", self.channel)
        } else {
            "(unnamed network)".to_string()
        }
    }
}

/// State of the local Wi-Fi interface.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    pub iface: String,
    pub radio_on: bool,
    /// Joined to a network. Separate from `ssid` because macOS can confirm the
    /// association while refusing to name it (see the macOS backend).
    pub associated: bool,
    pub ssid: Option<String>,
    pub bssid: Option<String>,
    pub rssi: Option<i32>,
    pub noise: Option<i32>,
    pub channel: Option<u32>,
    pub width_mhz: Option<u32>,
    pub band: Option<Band>,
    pub security: Option<Security>,
    pub phy: Option<String>,
    pub tx_rate_mbps: Option<u32>,
    pub ip: Option<String>,
    pub mac: Option<String>,
}

impl Status {
    pub fn connected(&self) -> bool {
        self.associated || self.ssid.is_some()
    }

    /// Connected, but the OS won't tell us to what.
    pub fn unnamed_connection(&self) -> bool {
        self.associated && self.ssid.is_none()
    }
}

/// A fixable limitation, explained. Backends build these so platform knowledge
/// stays in the backend, while the UI decides how to present them: the headline
/// goes in a banner, the steps in an overlay, and `settings_url` behind a key.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Notice {
    pub headline: String,
    pub steps: Vec<String>,
    pub settings_url: Option<String>,
}

/// One consistent read of the world, as handed to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub networks: Vec<Network>,
    pub status: Status,
    pub saved: Vec<String>,
    /// Backend-supplied warning about reduced data (see `backend::Scan`).
    pub notice: Option<Notice>,
}

/// How the network list is ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Signal,
    Name,
    Band,
}

impl Sort {
    pub fn next(self) -> Self {
        match self {
            Self::Signal => Self::Name,
            Self::Name => Self::Band,
            Self::Band => Self::Signal,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Signal => "signal",
            Self::Name => "name",
            Self::Band => "band",
        }
    }
}

/// Collapse multiple BSSes of the same SSID into one row, keeping the
/// strongest reading and recording how many were seen. Hidden networks (empty
/// SSID) are kept separate per BSSID so they don't all merge into one row.
pub fn dedupe(networks: Vec<Network>) -> Vec<Network> {
    let mut out: Vec<Network> = Vec::with_capacity(networks.len());
    for net in networks {
        let key_matches = |existing: &Network| {
            if net.ssid.is_empty() {
                // Unnamed radios only merge when we can prove they are the same
                // BSS; with no BSSID (macOS withholds it too) each stays its own
                // row, which is the truth we actually have.
                match (&existing.bssid, &net.bssid) {
                    (Some(a), Some(b)) => existing.ssid.is_empty() && a == b,
                    _ => false,
                }
            } else {
                existing.ssid == net.ssid
            }
        };
        match out.iter_mut().find(|e| key_matches(e)) {
            Some(existing) => {
                existing.bss_count += 1;
                if net.rssi.unwrap_or(i32::MIN) > existing.rssi.unwrap_or(i32::MIN) {
                    let count = existing.bss_count;
                    *existing = net;
                    existing.bss_count = count;
                }
            }
            None => out.push(net),
        }
    }
    out
}

/// Sort in place: the active network always floats to the top so the row you
/// care about is where your eye already is.
pub fn sort_networks(networks: &mut [Network], sort: Sort) {
    networks.sort_by(|a, b| {
        b.active.cmp(&a.active).then_with(|| match sort {
            // Unknown signal sorts last rather than as "very weak".
            Sort::Signal => b.rssi.unwrap_or(i32::MIN).cmp(&a.rssi.unwrap_or(i32::MIN)),
            Sort::Name => a.label().to_lowercase().cmp(&b.label().to_lowercase()),
            Sort::Band => a
                .band
                .cmp(&b.band)
                .then(b.rssi.unwrap_or(i32::MIN).cmp(&a.rssi.unwrap_or(i32::MIN))),
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(ssid: &str, rssi: i32) -> Network {
        Network {
            ssid: ssid.into(),
            bssid: None,
            rssi: Some(rssi),
            noise: None,
            channel: 6,
            width_mhz: None,
            band: Band::G24,
            security: Security::Wpa2,
            phy: None,
            saved: false,
            active: false,
            bss_count: 1,
        }
    }

    #[test]
    fn band_boundaries() {
        assert_eq!(Band::from_freq_mhz(2412), Band::G24);
        assert_eq!(Band::from_freq_mhz(5180), Band::G5);
        assert_eq!(Band::from_freq_mhz(5955), Band::G6);
        assert_eq!(Band::from_freq_mhz(0), Band::Unknown);
    }

    #[test]
    fn unknown_signal_sorts_last() {
        let mut nets = vec![net("unknown", -50), net("weak", -85)];
        nets[0].rssi = None;
        sort_networks(&mut nets, Sort::Signal);
        assert_eq!(nets[0].ssid, "weak");
    }

    #[test]
    fn nm_security_parsing() {
        assert_eq!(Security::parse_nm(""), Security::Open);
        assert_eq!(Security::parse_nm("WPA2"), Security::Wpa2);
        assert_eq!(Security::parse_nm("WPA1 WPA2"), Security::Wpa2);
        assert_eq!(Security::parse_nm("WPA2 WPA3"), Security::Wpa3);
        assert_eq!(Security::parse_nm("WPA2 802.1X"), Security::Enterprise);
    }

    #[test]
    fn dedupe_keeps_strongest_and_counts() {
        let nets = vec![net("home", -70), net("home", -42), net("other", -60)];
        let out = dedupe(nets);
        assert_eq!(out.len(), 2);
        let home = out.iter().find(|n| n.ssid == "home").unwrap();
        assert_eq!(home.rssi, Some(-42));
        assert_eq!(home.bss_count, 2);
    }

    #[test]
    fn active_network_sorts_first() {
        let mut nets = vec![net("strong", -30), net("weak", -80)];
        nets[1].active = true;
        sort_networks(&mut nets, Sort::Signal);
        assert_eq!(nets[0].ssid, "weak");
    }

    #[test]
    fn association_without_a_name_still_counts_as_connected() {
        let mut status = Status {
            associated: true,
            ..Default::default()
        };
        assert!(status.connected());
        assert!(status.unnamed_connection());

        status.ssid = Some("home".into());
        assert!(!status.unnamed_connection());

        let offline = Status::default();
        assert!(!offline.connected() && !offline.unnamed_connection());
    }

    #[test]
    fn signal_percent_is_clamped() {
        assert_eq!(signal_percent(-20), 100);
        assert_eq!(signal_percent(-200), 0);
    }
}
