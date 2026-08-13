//! Platform backends.
//!
//! Every platform implements [`WifiBackend`]; the UI only ever talks to the
//! trait, and asks [`Caps`] whether an action is even possible so unsupported
//! keys can be greyed out instead of failing when pressed.

use anyhow::{Context, Result};

use crate::model::{Network, Notice, Snapshot, Status, dedupe};

pub mod fake;
#[cfg(target_os = "macos")]
pub mod macos;
// Not gated to Linux: it is pure text-parsing over `nmcli` output plus a thin
// command wrapper, so compiling and testing it everywhere keeps the Linux
// backend honest on a macOS development machine. Only the backend *selection*
// below is platform-specific.
pub mod nmcli;

mod util;
pub use util::{open_url, run};

/// Result of a scan: the networks, plus an optional human-readable note about
/// a degraded mode the user could fix (macOS Location Services, for one).
pub struct Scan {
    pub networks: Vec<Network>,
    /// Set when the platform gave us less than it could have — currently macOS
    /// withholding scanned SSIDs. Shown as a persistent banner, since it is a
    /// standing limitation the user can fix rather than a passing error.
    pub notice: Option<Notice>,
}

/// What a backend can actually do on this platform.
#[derive(Debug, Clone, Copy)]
pub struct Caps {
    pub forget: bool,
    /// Can read a stored passphrase back (Keychain / NetworkManager secrets).
    pub reveal_password: bool,
    pub radio_toggle: bool,
    pub hotspot: bool,
}

/// `Send` so the whole backend can be handed to the UI worker thread. Backends
/// keep only plain data (an interface name) and build any platform handles per
/// call, which is what makes that safe.
pub trait WifiBackend: Send {
    /// Short backend name, shown in the help overlay.
    fn name(&self) -> &'static str;
    fn iface(&self) -> &str;
    fn caps(&self) -> Caps;

    /// Scan for nearby networks. Backends return raw results; enrichment
    /// (saved/active flags, dedupe) happens in [`snapshot`].
    fn scan(&self) -> Result<Scan>;
    fn status(&self) -> Result<Status>;
    fn saved(&self) -> Result<Vec<String>>;

    fn connect(&self, ssid: &str, password: Option<&str>) -> Result<()>;
    fn forget(&self, ssid: &str) -> Result<()>;
    fn password(&self, ssid: &str) -> Result<String>;
    fn set_radio(&self, on: bool) -> Result<()>;
    fn hotspot(&self, ssid: &str, password: &str) -> Result<()>;
}

/// Pick the backend for this platform.
///
/// `WIFITUI_FAKE=1` forces the fixture backend, which is how the UI is
/// developed and snapshot-tested without touching a radio.
pub fn detect(iface: Option<&str>) -> Result<Box<dyn WifiBackend>> {
    if std::env::var("WIFITUI_FAKE").is_ok_and(|v| v != "0") {
        return Ok(Box::new(fake::FakeBackend::new()));
    }

    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(macos::MacBackend::new(iface)?))
    }

    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(nmcli::NmcliBackend::new(iface)?))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = iface;
        anyhow::bail!("wifitui supports macOS and Linux (NetworkManager) only")
    }
}

/// One consistent read of the world: scan + status + saved list, with the
/// results deduped and cross-referenced.
pub fn snapshot(backend: &dyn WifiBackend) -> Result<Snapshot> {
    let status = backend.status().context("reading interface status")?;
    let saved = backend.saved().unwrap_or_default();
    let scan = backend.scan().context("scanning for networks")?;
    let mut networks = dedupe(scan.networks);

    for net in &mut networks {
        if !net.saved {
            net.saved = saved.iter().any(|s| s == &net.ssid);
        }
        if !net.active {
            net.active = status.ssid.as_deref() == Some(net.ssid.as_str());
        }
    }

    // A connected network the scan missed (it happens, especially right after
    // associating) still belongs in the list.
    if let Some(ssid) = status.ssid.clone()
        && !networks.iter().any(|n| n.ssid == ssid)
    {
        networks.push(Network {
            ssid: ssid.clone(),
            bssid: status.bssid.clone(),
            rssi: status.rssi,
            noise: status.noise,
            channel: status.channel.unwrap_or(0),
            width_mhz: status.width_mhz,
            band: status.band.unwrap_or(crate::model::Band::Unknown),
            security: status.security.unwrap_or(crate::model::Security::Unknown),
            phy: status.phy.clone(),
            saved: saved.contains(&ssid),
            active: true,
            bss_count: 1,
        });
    }

    Ok(Snapshot {
        networks,
        status,
        saved,
        notice: scan.notice,
    })
}
