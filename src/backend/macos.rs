//! macOS backend. The `airport` utility was removed in 14.4, so everything
//! here is assembled from what is left:
//!
//! * **CoreWLAN** (`objc2-core-wlan`) for scanning: RSSI, channel, width, band.
//! * **`ipconfig getsummary <iface>`** for the current SSID/BSSID — ~10 ms and,
//!   unlike `networksetup -getairportnetwork` and `CWInterface.ssid()`, not
//!   gated behind Location Services.
//! * **`networksetup`** for the mutations (connect, forget, radio) and the
//!   preferred-network list, plus `security` for Keychain passphrases.
//! * **`system_profiler SPAirPortDataType -json`** as the fallback list of
//!   neighbouring networks.
//!
//! ## The Location Services problem
//!
//! Since Sonoma, macOS withholds the SSID and BSSID of *scanned* networks
//! unless the responsible app has Location Services authorisation. This is easy
//! to test wrong: Apple-signed binaries are exempt, so a scan run through
//! `swift script.swift` returns names while the same code in an unsigned build
//! returns nameless networks.
//!
//! Worse, the withheld values are not absent: `ipconfig getsummary`,
//! `system_profiler` and friends return the literal string `<redacted>` where
//! the SSID or BSSID should be, so anything that forwards them unchecked ends up
//! displaying `<redacted>` as though it were a network name. Everything read
//! from those tools goes through [`disclosed`] for that reason — including the
//! *connected* network's name, which macOS also withholds.
//!
//! So when authorisation is missing:
//!
//! * nearby networks are reported truthfully as unnamed radios (channel, band,
//!   security and signal are all still real),
//! * the connection itself is reported as associated-but-unnamed rather than
//!   disconnected: signal, band, channel, rate and IP are all still available,
//! * the saved-network list still comes from `networksetup`, so joining a known
//!   network keeps working (see `backend::snapshot`),
//! * and the UI shows [`NO_NAMES_NOTICE`] explaining how to lift the limit.

use anyhow::{Context, Result, anyhow, bail};
use objc2::rc::{Retained, autoreleasepool};
use objc2_core_wlan::{
    CWChannelBand, CWChannelWidth, CWInterface, CWNetwork, CWPHYMode, CWSecurity, CWWiFiClient,
};
use objc2_foundation::NSString;

use super::util::run;
use super::{Caps, Scan, WifiBackend};
use crate::model::{Band, Network, Security, Status};

/// macOS does not omit names it won't disclose — it hands back this literal
/// string, which would otherwise be displayed as if it were an SSID.
const REDACTED: &str = "<redacted>";

/// Treat the placeholder (and blanks) as "no value".
fn disclosed(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && v != REDACTED)
}

/// Shown once when macOS withholds scanned network names.
pub const NO_NAMES_NOTICE: &str = "macOS is withholding nearby network names: enable Location Services for your terminal to see them (saved networks still work)";

pub struct MacBackend {
    iface: String,
}

impl MacBackend {
    pub fn new(iface: Option<&str>) -> Result<Self> {
        let iface = match iface {
            Some(name) => name.to_string(),
            None => default_interface()?,
        };
        Ok(Self { iface })
    }

    /// Run a closure with the CoreWLAN interface. The Objective-C objects are
    /// created per call and never stored, which keeps `MacBackend` plain data
    /// and safe to move between threads.
    fn with_interface<T>(&self, f: impl FnOnce(&CWInterface) -> Result<T>) -> Result<T> {
        autoreleasepool(|_| unsafe {
            let client = CWWiFiClient::sharedWiFiClient();
            let name = NSString::from_str(&self.iface);
            let iface: Retained<CWInterface> = client
                .interfaceWithName(Some(&name))
                .or_else(|| client.interface())
                .ok_or_else(|| anyhow!("no Wi-Fi interface named {}", self.iface))?;
            f(&iface)
        })
    }

    fn corewlan_scan(&self) -> Result<Vec<Network>> {
        self.with_interface(|iface| unsafe {
            let found = iface
                .scanForNetworksWithSSID_error(None)
                .map_err(|e| anyhow!("CoreWLAN scan failed: {}", e.localizedDescription()))?;
            Ok(found.to_vec().iter().map(|n| network_from_cw(n)).collect())
        })
    }
}

impl WifiBackend for MacBackend {
    fn name(&self) -> &'static str {
        "macOS (CoreWLAN + networksetup)"
    }

    fn iface(&self) -> &str {
        &self.iface
    }

    fn caps(&self) -> Caps {
        Caps {
            forget: true,
            reveal_password: true,
            radio_toggle: true,
            // Internet Sharing is not scriptable; the UI explains instead.
            hotspot: false,
        }
    }

    fn scan(&self) -> Result<Scan> {
        let radios = self.corewlan_scan()?;
        let names_available = radios.iter().any(|n| !n.ssid.is_empty());

        Ok(Scan {
            notice: (!names_available && !radios.is_empty()).then(|| NO_NAMES_NOTICE.to_string()),
            networks: radios,
        })
    }

    fn status(&self) -> Result<Status> {
        let mut status = Status {
            iface: self.iface.clone(),
            radio_on: radio_on(&self.iface).unwrap_or(true),
            ..Default::default()
        };

        // Cheapest source of SSID/BSSID (~10 ms), though macOS may redact both.
        if let Ok(summary) = run("ipconfig", &["getsummary", &self.iface]) {
            let (ssid, bssid) = parse_ipconfig_summary(&summary);
            status.ssid = disclosed(ssid);
            status.bssid = disclosed(bssid);
        }

        // Radio-level detail from CoreWLAN.
        let _ = self.with_interface(|iface| unsafe {
            status.radio_on = iface.powerOn();
            let rssi = iface.rssiValue() as i32;
            if rssi != 0 {
                status.rssi = Some(rssi);
            }
            let noise = iface.noiseMeasurement() as i32;
            if noise != 0 {
                status.noise = Some(noise);
            }
            if let Some(channel) = iface.wlanChannel() {
                status.channel = Some(channel.channelNumber() as u32);
                status.width_mhz = width_mhz(channel.channelWidth());
                status.band = Some(band_from_cw(channel.channelBand(), channel.channelNumber()));
            }
            status.phy = phy_label(iface.activePHYMode());
            let rate = iface.transmitRate();
            if rate > 0.0 {
                status.tx_rate_mbps = Some(rate.round() as u32);
            }
            status.security = security_from_cw(iface.security());
            status.mac = disclosed(iface.hardwareAddress().map(|s| s.to_string()));
            // CWInterface.ssid() needs Location Services too; only worth trying
            // when ipconfig gave us nothing.
            if status.ssid.is_none() {
                status.ssid = disclosed(iface.ssid().map(|s| s.to_string()));
            }
            Ok(())
        });

        if status.ssid.is_none() && status.radio_on {
            // Last resort: slow, and also subject to redaction.
            status.ssid = disclosed(system_profiler_ssid(&self.iface));
        }

        status.ip = disclosed(run("ipconfig", &["getifaddr", &self.iface]).ok());

        // A channel and a signal reading mean we are on a network, whether or
        // not macOS is willing to name it.
        status.associated = status.radio_on && status.channel.is_some() && status.rssi.is_some();

        Ok(status)
    }

    fn saved(&self) -> Result<Vec<String>> {
        let out = run(
            "networksetup",
            &["-listpreferredwirelessnetworks", &self.iface],
        )?;
        Ok(parse_preferred_networks(&out))
    }

    fn connect(&self, ssid: &str, password: Option<&str>) -> Result<()> {
        let mut args = vec!["-setairportnetwork", self.iface.as_str(), ssid];
        if let Some(pass) = password {
            args.push(pass);
        }
        let out = run("networksetup", &args)?;
        // networksetup exits 0 even when it fails to join, and says so on stdout.
        let trimmed = out.trim();
        if trimmed.to_lowercase().contains("could not") || trimmed.to_lowercase().contains("failed")
        {
            bail!("{trimmed}");
        }
        Ok(())
    }

    fn forget(&self, ssid: &str) -> Result<()> {
        run(
            "networksetup",
            &["-removepreferredwirelessnetwork", &self.iface, ssid],
        )
        .context("forgetting a network needs admin rights on macOS")?;
        Ok(())
    }

    fn password(&self, ssid: &str) -> Result<String> {
        // AirPort items are stored with the SSID as both account and service
        // depending on how they were created, so try both before giving up.
        // Either way the system shows its own authorisation prompt.
        let attempts: [&[&str]; 2] = [
            &["find-generic-password", "-wa", ssid],
            &["find-generic-password", "-ws", ssid],
        ];
        let mut last = None;
        for args in attempts {
            match run("security", args) {
                Ok(out) => {
                    let pass = out.trim().to_string();
                    if !pass.is_empty() {
                        return Ok(pass);
                    }
                }
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| anyhow!("no Keychain entry for {ssid}")))
    }

    fn set_radio(&self, on: bool) -> Result<()> {
        run(
            "networksetup",
            &[
                "-setairportpower",
                &self.iface,
                if on { "on" } else { "off" },
            ],
        )?;
        Ok(())
    }

    fn hotspot(&self, _ssid: &str, _password: &str) -> Result<()> {
        bail!(
            "macOS has no scriptable hotspot: System Settings → General → Sharing → Internet Sharing"
        )
    }
}

/// First device listed under the `Wi-Fi` hardware port.
fn default_interface() -> Result<String> {
    let out = run("networksetup", &["-listallhardwareports"])?;
    parse_wifi_device(&out)
        .ok_or_else(|| anyhow!("no Wi-Fi hardware port found (is this machine wireless?)"))
}

fn parse_wifi_device(listing: &str) -> Option<String> {
    let mut in_wifi = false;
    for line in listing.lines() {
        let line = line.trim();
        if let Some(port) = line.strip_prefix("Hardware Port:") {
            in_wifi = matches!(port.trim(), "Wi-Fi" | "AirPort");
        } else if in_wifi && let Some(dev) = line.strip_prefix("Device:") {
            return Some(dev.trim().to_string());
        }
    }
    None
}

fn radio_on(iface: &str) -> Option<bool> {
    let out = run("networksetup", &["-getairportpower", iface]).ok()?;
    Some(out.trim().ends_with("On"))
}

/// Pull `SSID` and `BSSID` out of `ipconfig getsummary`, whose lines look like
/// `  SSID : my network`.
fn parse_ipconfig_summary(summary: &str) -> (Option<String>, Option<String>) {
    let mut ssid = None;
    let mut bssid = None;
    for line in summary.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "SSID" if ssid.is_none() => ssid = Some(value.to_string()),
            "BSSID" if bssid.is_none() => bssid = Some(value.to_string()),
            _ => {}
        }
    }
    (ssid, bssid)
}

fn parse_preferred_networks(listing: &str) -> Vec<String> {
    listing
        .lines()
        .skip_while(|l| l.starts_with("Preferred networks"))
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Slow (~4.5 s) fallback for the *connected* network's name only. Unlike its
/// neighbour list, this field is trustworthy: you are allowed to know the name
/// of the network you are on.
fn system_profiler_ssid(iface: &str) -> Option<String> {
    let out = run("system_profiler", &["-json", "SPAirPortDataType"]).ok()?;
    let json: serde_json::Value = serde_json::from_str(&out).ok()?;
    let interfaces = json
        .get("SPAirPortDataType")?
        .get(0)?
        .get("spairport_airport_interfaces")?
        .as_array()?;
    let entry = interfaces
        .iter()
        .find(|i| i.get("_name").and_then(|n| n.as_str()) == Some(iface))
        .or_else(|| interfaces.first())?;
    entry
        .get("spairport_current_network_information")?
        .get("_name")?
        .as_str()
        .map(str::to_string)
}

fn network_from_cw(net: &CWNetwork) -> Network {
    unsafe {
        let (channel, width_mhz, band) = match net.wlanChannel() {
            Some(ch) => {
                let number = ch.channelNumber();
                (
                    number as u32,
                    width_mhz(ch.channelWidth()),
                    band_from_cw(ch.channelBand(), number),
                )
            }
            None => (0, None, Band::Unknown),
        };

        Network {
            ssid: net.ssid().map(|s| s.to_string()).unwrap_or_default(),
            bssid: net.bssid().map(|s| s.to_string()),
            rssi: match net.rssiValue() as i32 {
                0 => None,
                rssi => Some(rssi),
            },
            noise: match net.noiseMeasurement() as i32 {
                0 => None,
                n => Some(n),
            },
            channel,
            width_mhz,
            band,
            security: security_of_network(net),
            phy: phy_of_network(net),
            saved: false,
            active: false,
            bss_count: 1,
        }
    }
}

/// CoreWLAN exposes security as a set of predicates rather than one value, so
/// probe from strongest to weakest and report the best match.
fn security_of_network(net: &CWNetwork) -> Security {
    const CANDIDATES: &[(CWSecurity, Security)] = &[
        (CWSecurity::WPA3Enterprise, Security::Enterprise),
        (CWSecurity::WPA2Enterprise, Security::Enterprise),
        (CWSecurity::WPAEnterprise, Security::Enterprise),
        (CWSecurity::Enterprise, Security::Enterprise),
        (CWSecurity::WPA3Personal, Security::Wpa3),
        (CWSecurity::WPA3Transition, Security::Wpa3),
        (CWSecurity::WPA2Personal, Security::Wpa2),
        (CWSecurity::WPAPersonal, Security::Wpa),
        (CWSecurity::OWE, Security::Owe),
        (CWSecurity::OWETransition, Security::Owe),
        (CWSecurity::WEP, Security::Wep),
        (CWSecurity::None, Security::Open),
    ];
    for (cw, mapped) in CANDIDATES {
        if unsafe { net.supportsSecurity(*cw) } {
            return *mapped;
        }
    }
    Security::Unknown
}

fn phy_of_network(net: &CWNetwork) -> Option<String> {
    const MODES: &[(CWPHYMode, &str)] = &[
        (CWPHYMode::Mode11ax, "802.11ax"),
        (CWPHYMode::Mode11ac, "802.11ac"),
        (CWPHYMode::Mode11n, "802.11n"),
        (CWPHYMode::Mode11g, "802.11g"),
        (CWPHYMode::Mode11b, "802.11b"),
        (CWPHYMode::Mode11a, "802.11a"),
    ];
    MODES
        .iter()
        .find(|(mode, _)| unsafe { net.supportsPHYMode(*mode) })
        .map(|(_, label)| (*label).to_string())
}

fn phy_label(mode: CWPHYMode) -> Option<String> {
    let label = match mode {
        CWPHYMode::Mode11a => "802.11a",
        CWPHYMode::Mode11b => "802.11b",
        CWPHYMode::Mode11g => "802.11g",
        CWPHYMode::Mode11n => "802.11n",
        CWPHYMode::Mode11ac => "802.11ac",
        CWPHYMode::Mode11ax => "802.11ax",
        _ => return None,
    };
    Some(label.to_string())
}

fn security_from_cw(security: CWSecurity) -> Option<Security> {
    let mapped = match security {
        CWSecurity::None => Security::Open,
        CWSecurity::WEP | CWSecurity::DynamicWEP => Security::Wep,
        CWSecurity::WPAPersonal | CWSecurity::WPAPersonalMixed => Security::Wpa,
        CWSecurity::WPA2Personal | CWSecurity::Personal => Security::Wpa2,
        CWSecurity::WPA3Personal | CWSecurity::WPA3Transition => Security::Wpa3,
        CWSecurity::OWE | CWSecurity::OWETransition => Security::Owe,
        CWSecurity::WPAEnterprise
        | CWSecurity::WPAEnterpriseMixed
        | CWSecurity::WPA2Enterprise
        | CWSecurity::WPA3Enterprise
        | CWSecurity::Enterprise => Security::Enterprise,
        _ => return None,
    };
    Some(mapped)
}

fn width_mhz(width: CWChannelWidth) -> Option<u32> {
    match width {
        CWChannelWidth::Width20MHz => Some(20),
        CWChannelWidth::Width40MHz => Some(40),
        CWChannelWidth::Width80MHz => Some(80),
        CWChannelWidth::Width160MHz => Some(160),
        _ => None,
    }
}

fn band_from_cw(band: CWChannelBand, channel: isize) -> Band {
    match band {
        CWChannelBand::Band2GHz => Band::G24,
        CWChannelBand::Band5GHz => Band::G5,
        CWChannelBand::Band6GHz => Band::G6,
        _ => Band::from_channel(channel.max(0) as u32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_wifi_device() {
        let listing = "\
Hardware Port: Ethernet Adapter (en4)
Device: en4
Ethernet Address: fa:d6:a9:9a:73:e7

Hardware Port: Wi-Fi
Device: en0
Ethernet Address: 84:2f:57:34:a5:37

Hardware Port: Thunderbolt 1
Device: en1
";
        assert_eq!(parse_wifi_device(listing).as_deref(), Some("en0"));
    }

    #[test]
    fn no_wifi_port() {
        let listing = "Hardware Port: Ethernet\nDevice: en4\n";
        assert_eq!(parse_wifi_device(listing), None);
    }

    #[test]
    fn macos_redaction_placeholder_is_not_a_name() {
        // macOS hands back this literal string instead of omitting the field;
        // forwarding it would print "<redacted>" as if it were an SSID.
        assert_eq!(disclosed(Some("<redacted>".into())), None);
        assert_eq!(disclosed(Some(" <redacted> ".into())), None);
        assert_eq!(disclosed(Some("".into())), None);
        assert_eq!(disclosed(None), None);
        assert_eq!(
            disclosed(Some(" Casa do Cesar \n".into())),
            Some("Casa do Cesar".to_string())
        );
        // A network genuinely called that would be filtered too; an SSID we
        // cannot distinguish from the placeholder is not worth the false name.
    }

    #[test]
    fn redacted_summary_yields_no_ssid() {
        // Real output from a machine without Location Services authorisation.
        let summary = "en0\n  BSSID : <redacted>\n  SSID : <redacted>\n  ipv4 : yes\n";
        let (ssid, bssid) = parse_ipconfig_summary(summary);
        assert_eq!(disclosed(ssid), None);
        assert_eq!(disclosed(bssid), None);
    }

    #[test]
    fn ipconfig_summary_is_parsed() {
        // Real shape of `ipconfig getsummary en0`, trimmed.
        let summary = "\
en0
  BSSID : a4:2b:8c:11:22:33
  Interface : en0
  SSID : My Home Network
  ipv4 : yes
";
        let (ssid, bssid) = parse_ipconfig_summary(summary);
        assert_eq!(ssid.as_deref(), Some("My Home Network"));
        assert_eq!(bssid.as_deref(), Some("a4:2b:8c:11:22:33"));
    }

    #[test]
    fn ipconfig_summary_when_disconnected() {
        let (ssid, bssid) = parse_ipconfig_summary("en0\n  Interface : en0\n");
        assert!(ssid.is_none() && bssid.is_none());
    }

    #[test]
    fn preferred_networks_are_parsed() {
        let listing = "Preferred networks on en0:\n\thome\n\tcafé wifi\n\twayve-internal\n";
        assert_eq!(
            parse_preferred_networks(listing),
            vec!["home", "café wifi", "wayve-internal"]
        );
    }
}
