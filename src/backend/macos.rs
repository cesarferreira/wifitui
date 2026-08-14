//! macOS backend. The `airport` utility was removed in 14.4, so everything
//! here is assembled from what is left:
//!
//! * **CoreWLAN** (`objc2-core-wlan`) for scanning: RSSI, channel, width, band.
//! * **`ipconfig getsummary <iface>`** for the current SSID/BSSID — ~10 ms and,
//!   unlike `networksetup -getairportnetwork` and `CWInterface.ssid()`, not
//!   gated behind Location Services.
//! * **`networksetup`** for the mutations (connect, forget, radio) and the
//!   preferred-network list, plus `security` for Keychain passphrases.
//!
//! `system_profiler SPAirPortDataType` is deliberately *not* used: it is gated by
//! the same authorisation as everything else (so it never knows a name the cheap
//! calls didn't) and costs ~4.5 s per invocation.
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
//! * and the UI shows a notice built by [`no_names_notice`], which reads the
//!   actual CoreLocation state so the steps match whichever switch is off.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use objc2::rc::{Retained, autoreleasepool};
use objc2_core_location::{CLAuthorizationStatus, CLLocationManager};
use objc2_core_wlan::{
    CWChannelBand, CWChannelWidth, CWInterface, CWNetwork, CWPHYMode, CWSecurity, CWWiFiClient,
};
use objc2_foundation::{NSDate, NSRunLoop, NSString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::util::run;
use super::{Caps, Scan, WifiBackend};
use crate::model::{Band, Network, Notice, Security, Status};

/// macOS does not omit names it won't disclose — it hands back this literal
/// string, which would otherwise be displayed as if it were an SSID.
const REDACTED: &str = "<redacted>";

/// Treat the placeholder (and blanks) as "no value".
pub fn disclosed(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && v != REDACTED)
}

/// Deep link to Privacy & Security → Location Services. Bundle id and anchor
/// both verified against `SecurityPrivacyExtension.appex` on macOS 26.
/// Bundle name written by `make bundle`.
const SCANNER_APP: &str = "Wifitui Scanner.app";

const LOCATION_SETTINGS_URL: &str = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_LocationServices";

/// What macOS will tell us about location access, which decides what the user
/// actually has to go and change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationAccess {
    /// The system-wide switch is off: nothing app-level will help until it's on.
    ServicesOff,
    /// Never asked, or asked and never answered. This is also what you see when
    /// macOS declines to attribute a request to the terminal at all.
    NotDetermined,
    /// Explicitly refused, by the user or by policy.
    Denied,
    Allowed,
}

impl LocationAccess {
    pub fn describe(self) -> &'static str {
        match self {
            Self::ServicesOff => "off system-wide",
            Self::NotDetermined => "on, but this terminal has never been granted access",
            Self::Denied => "on, but denied for this terminal",
            Self::Allowed => "allowed",
        }
    }
}

pub fn location_access() -> LocationAccess {
    // Both are class methods and pure reads: no prompt, no run loop, no delegate.
    // `authorizationStatus` is deprecated in favour of the instance property,
    // but instantiating a CLLocationManager inside a TUI risks CoreLocation
    // logging to stderr and scribbling over the screen. A static read cannot.
    #[allow(deprecated)]
    unsafe {
        if !CLLocationManager::locationServicesEnabled_class() {
            return LocationAccess::ServicesOff;
        }
        match CLLocationManager::authorizationStatus_class() {
            CLAuthorizationStatus::AuthorizedAlways
            | CLAuthorizationStatus::AuthorizedWhenInUse => LocationAccess::Allowed,
            CLAuthorizationStatus::Denied | CLAuthorizationStatus::Restricted => {
                LocationAccess::Denied
            }
            _ => LocationAccess::NotDetermined,
        }
    }
}

/// Ask macOS for location access.
///
/// This is the only way a terminal ever appears in the Location Services list:
/// that list shows apps that have *requested* access, and a terminal never
/// requests it on its own. A command-line tool has no bundle of its own, so the
/// request is attributed to the app macOS holds responsible for us — the
/// terminal — which is exactly the row the user needs.
///
/// Returns the access state once the system has settled, or after `timeout`.
pub fn request_location_access(timeout: Duration) -> LocationAccess {
    // Requesting while the system-wide switch is off can't lead anywhere.
    if location_access() == LocationAccess::ServicesOff {
        return LocationAccess::ServicesOff;
    }

    autoreleasepool(|_| unsafe {
        let manager = CLLocationManager::new();
        manager.requestWhenInUseAuthorization();
        // Asking for authorisation is not always enough on macOS: the prompt
        // tends to appear only once something actually tries to use location.
        // Starting updates is that trigger; we never read a fix.
        manager.startUpdatingLocation();

        // The answer arrives on the run loop, so it has to be pumped. Polling in
        // slices lets us stop as soon as the user answers instead of always
        // waiting out the timeout.
        let run_loop = NSRunLoop::currentRunLoop();
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            run_loop.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.25));
            let access = location_access();
            if access != LocationAccess::NotDetermined {
                manager.stopUpdatingLocation();
                return access;
            }
        }
        manager.stopUpdatingLocation();
        location_access()
    })
}

/// Best-effort name of the app macOS holds responsible for us, since that is
/// what the user has to tick in the settings list.
pub fn host_app() -> String {
    friendly_app_name(&std::env::var("TERM_PROGRAM").unwrap_or_default()).to_string()
}

fn friendly_app_name(term_program: &str) -> &str {
    match term_program {
        "Apple_Terminal" => "Terminal",
        "iTerm.app" => "iTerm",
        "ghostty" => "Ghostty",
        "WarpTerminal" => "Warp",
        "WezTerm" => "WezTerm",
        "vscode" => "Visual Studio Code",
        "Hyper" => "Hyper",
        "kitty" => "kitty",
        "alacritty" => "Alacritty",
        "" => "your terminal app",
        other => other,
    }
}

/// Build the "macOS is hiding the names" explanation, tailored to which switch
/// is actually in the way.
/// How long to wait for the helper: long enough to answer a permission prompt
/// on the first run, short enough that a refusal doesn't stall a scan for a
/// minute. It is only ever paid once per session.
const HELPER_TIMEOUT: Duration = Duration::from_secs(40);

/// The helper exists but couldn't be used.
fn helper_failed_notice(detail: &str) -> Notice {
    Notice {
        headline: format!("the scanner app couldn't run, so names are hidden ({detail})"),
        steps: vec![
            "Rebuild it with: make bundle".to_string(),
            "If it keeps failing, wifitui works without names: press S for saved networks"
                .to_string(),
        ],
        settings_url: None,
    }
}

fn no_names_notice() -> Notice {
    notice_for(location_access(), &host_app(), scanner_app().is_some())
}

/// Pure so both branches can be tested without depending on the machine's own
/// privacy settings.
fn notice_for(access: LocationAccess, app: &str, helper_installed: bool) -> Notice {
    // Without the helper there is a concrete thing to install; with it, macOS
    // has already refused and there is nothing left to try.
    if !helper_installed {
        // A downloaded release ships the bundle next to the binary; a source
        // checkout has to build it. Lead with whichever applies.
        let install_step = if adjacent_scanner_app().is_some() {
            "Quit wifitui (q) and run: wifi install-helper".to_string()
        } else {
            "Quit wifitui (q) and run: wifi install-helper   (from a release), or: make bundle   (from a checkout)".to_string()
        };
        return Notice {
            headline: "macOS is hiding nearby network names — install the scanner app to see them"
                .to_string(),
            steps: vec![
                "macOS won't disclose network names to a tool run from a terminal, but it will to an app bundle".to_string(),
                install_step,
                "Run wifi again and approve the permission prompt — once only".to_string(),
                "Until then the rest works: press S to see and join your saved networks".to_string(),
            ],
            settings_url: None,
        };
    }

    let (headline, mut steps) = match access {
        LocationAccess::ServicesOff => (
            "macOS hides nearby network names while Location Services is off".to_string(),
            vec![
                "Press L, then open System Settings → Privacy & Security → Location Services"
                    .to_string(),
                "Turn the “Location Services” switch on".to_string(),
                "Quit wifitui (q) and run: wifi allow-location".to_string(),
            ],
        ),
        _ => (
            "macOS is hiding nearby network names — signal, band and security are real"
                .to_string(),
            vec![
                "Quit wifitui (q) and run: wifi allow-location — it asks macOS for the permission that reveals names"
                    .to_string(),
                "If a prompt appears, approve it and run wifi again".to_string(),
                format!(
                    "macOS often refuses to attribute that request to a tool run from a terminal. If no prompt appears, {app} cannot be granted it and names will stay hidden here"
                ),
            ],
        ),
    };
    steps
        .push("Either way the rest works: press S to see and join your saved networks".to_string());

    Notice {
        headline,
        steps,
        settings_url: Some(LOCATION_SETTINGS_URL.to_string()),
    }
}

pub struct MacBackend {
    iface: String,
    /// Last name the helper saw for the connected network. The CLI itself is
    /// never authorised to read it, so this is the only source.
    helper_ssid: Mutex<Option<String>>,
    /// The bundled helper is only worth asking once per session: if macOS
    /// wouldn't disclose names to it the first time, it won't the next time
    /// either, and each attempt costs seconds.
    helper_exhausted: AtomicBool,
}

impl MacBackend {
    pub fn new(iface: Option<&str>) -> Result<Self> {
        let iface = match iface {
            Some(name) => name.to_string(),
            None => default_interface()?,
        };
        Ok(Self {
            iface,
            helper_ssid: Mutex::new(None),
            helper_exhausted: AtomicBool::new(false),
        })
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
        self.with_interface(scan_interface)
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
        if radios.iter().any(|n| !n.ssid.is_empty()) || radios.is_empty() {
            // Either we're authorised, or there is nothing to name.
            return Ok(Scan {
                networks: radios,
                notice: None,
            });
        }

        // Names withheld. The bundled helper has an identity macOS is willing
        // to attribute a location request to, so ask it to scan instead.
        if let Some(app) = scanner_app().filter(|_| !self.helper_exhausted.load(Ordering::Relaxed))
        {
            match scan_via_helper(&app, HELPER_TIMEOUT) {
                Ok(report) if report.networks.iter().any(|n| !n.ssid.is_empty()) => {
                    if let Ok(mut cached) = self.helper_ssid.lock() {
                        *cached = report.current_ssid.clone();
                    }
                    return Ok(Scan {
                        networks: report.networks,
                        notice: None,
                    });
                }
                // The helper ran but is no better off than we are: fall through
                // to the unnamed list, and don't pay for it again this session.
                Ok(_) => self.helper_exhausted.store(true, Ordering::Relaxed),
                Err(e) => {
                    self.helper_exhausted.store(true, Ordering::Relaxed);
                    return Ok(Scan {
                        networks: radios,
                        notice: Some(helper_failed_notice(&e.to_string())),
                    });
                }
            }
        }

        Ok(Scan {
            notice: Some(no_names_notice()),
            networks: radios,
        })
    }

    fn status(&self) -> Result<Status> {
        let mut status = Status {
            iface: self.iface.clone(),
            ..Default::default()
        };

        // Cheapest source of SSID/BSSID (~10 ms), though macOS may redact both.
        if let Ok(summary) = run("ipconfig", &["getsummary", &self.iface]) {
            let (ssid, bssid) = parse_ipconfig_summary(&summary);
            status.ssid = disclosed(ssid);
            status.bssid = disclosed(bssid);
        }

        // Radio-level detail from CoreWLAN.
        let from_corewlan = self.with_interface(|iface| unsafe {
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
        if from_corewlan.is_err() {
            // Only worth a subprocess when CoreWLAN itself was unavailable.
            status.radio_on = radio_on(&self.iface).unwrap_or(true);
        }

        // The CLI is never authorised to read the connected network's name, but
        // the bundled helper is; reuse what it saw on the last scan.
        if status.ssid.is_none()
            && let Ok(cached) = self.helper_ssid.lock()
        {
            status.ssid = cached.clone();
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

/// What the bundled helper hands back. Shared by both sides of the pipe, so the
/// contract can't drift.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ScanReport {
    pub networks: Vec<Network>,
    /// The connected network, which the CLI also can't read for itself.
    #[serde(default)]
    pub current_ssid: Option<String>,
    #[serde(default)]
    pub current_bssid: Option<String>,
    /// `LocationAccess` as seen by the helper, for diagnosis.
    pub access: String,
    pub error: Option<String>,
}

/// Where `make bundle` puts the helper, plus the places worth checking during
/// development. First hit wins.
fn scanner_app_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = dirs::data_dir() {
        out.push(dir.join("wifitui").join(SCANNER_APP));
    }
    // Next to the running binary: `target/debug/Wifitui Scanner.app`.
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        out.push(dir.join(SCANNER_APP));
    }
    out.push(PathBuf::from("/Applications").join(SCANNER_APP));
    out
}

pub fn scanner_app() -> Option<PathBuf> {
    scanner_app_candidates().into_iter().find(|p| p.is_dir())
}

/// Where the helper is expected to live once installed.
pub fn scanner_install_dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("wifitui"))
}

/// A bundle shipped alongside the `wifi` binary — how a downloaded release
/// arrives before anything has been installed.
pub fn adjacent_scanner_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.join(SCANNER_APP);
    candidate.is_dir().then_some(candidate)
}

/// Copy a bundle into place. The signature lives inside the copied files, so a
/// plain recursive copy preserves it.
pub fn install_scanner_app(source: &Path) -> Result<PathBuf> {
    if !source.is_dir() {
        bail!("{} is not an app bundle", source.display());
    }
    let dir = scanner_install_dir().ok_or_else(|| anyhow!("no data directory on this system"))?;
    let dest = dir.join(SCANNER_APP);
    if dest == source {
        return Ok(dest);
    }
    std::fs::create_dir_all(&dir)?;
    if dest.exists() {
        std::fs::remove_dir_all(&dest)?;
    }
    copy_tree(source, &dest)?;
    Ok(dest)
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_symlink() {
            // Frameworks and versioned bundles use symlinks; recreate rather
            // than dereference, or the signature stops matching.
            let link = std::fs::read_link(entry.path())?;
            std::os::unix::fs::symlink(link, &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Run the bundled helper and read back its scan.
///
/// `open` is used rather than exec'ing the inner binary directly: launching
/// through Launch Services is what makes the *bundle* the responsible process,
/// which is the entire point of the exercise.
fn scan_via_helper(app: &Path, timeout: Duration) -> Result<ScanReport> {
    let out = std::env::temp_dir().join(format!("wifitui-scan-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&out);

    let status = Command::new("open")
        // -n: always start a fresh instance. Without it `open` just activates a
        // still-running helper and silently drops these arguments, so we would
        // wait out the timeout for a file that nothing is writing.
        .arg("-n")
        // -g: don't steal focus. -W would block until it exits, but we poll so
        // that a permission prompt left unanswered can't hang the UI.
        .arg("-g")
        .arg("-a")
        .arg(app)
        .arg("--args")
        .arg("--out")
        .arg(&out)
        .status()
        .map_err(|e| anyhow!("could not launch the scanner app: {e}"))?;
    if !status.success() {
        bail!("the scanner app failed to launch");
    }

    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(bytes) = std::fs::read(&out) {
            let _ = std::fs::remove_file(&out);
            return serde_json::from_slice(&bytes)
                .map_err(|e| anyhow!("malformed scan from the helper: {e}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(&out);
    bail!("the scanner app did not answer in time")
}

/// The scan itself, split out so the helper binary in the app bundle can run
/// exactly the same code with a different (location-authorised) identity.
pub fn scan_interface(iface: &CWInterface) -> Result<Vec<Network>> {
    unsafe {
        let found = iface
            .scanForNetworksWithSSID_error(None)
            .map_err(|e| anyhow!("CoreWLAN scan failed: {}", e.localizedDescription()))?;
        Ok(found.to_vec().iter().map(|n| network_from_cw(n)).collect())
    }
}

/// Run `f` with the default Wi-Fi interface. Objective-C objects are created
/// per call and never stored, so nothing here has to be `Send`.
pub fn with_default_interface<T>(f: impl FnOnce(&CWInterface) -> Result<T>) -> Result<T> {
    autoreleasepool(|_| unsafe {
        let client = CWWiFiClient::sharedWiFiClient();
        let iface = client
            .interface()
            .ok_or_else(|| anyhow!("no Wi-Fi interface on this machine"))?;
        f(&iface)
    })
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
    fn copying_a_bundle_preserves_its_shape() {
        // App bundles are directory trees whose signature lives in the copied
        // files, so the copy has to be faithful — including symlinks, which
        // must be recreated rather than followed.
        let root = std::env::temp_dir().join(format!("wifitui-copy-test-{}", std::process::id()));
        let src = root.join("src.app");
        let dst = root.join("dst.app");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(src.join("Contents/MacOS")).unwrap();
        std::fs::write(src.join("Contents/Info.plist"), b"<plist/>").unwrap();
        std::fs::write(src.join("Contents/MacOS/scanner"), b"binary").unwrap();
        std::os::unix::fs::symlink("MacOS/scanner", src.join("Contents/current")).unwrap();

        copy_tree(&src, &dst).unwrap();

        assert_eq!(
            std::fs::read(dst.join("Contents/MacOS/scanner")).unwrap(),
            b"binary"
        );
        assert_eq!(
            std::fs::read(dst.join("Contents/Info.plist")).unwrap(),
            b"<plist/>"
        );
        let link = dst.join("Contents/current");
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "symlink was dereferenced, which would break the signature"
        );
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            std::path::Path::new("MacOS/scanner")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn installing_a_missing_bundle_is_an_error_not_a_panic() {
        let missing = std::env::temp_dir().join("wifitui-does-not-exist.app");
        assert!(install_scanner_app(&missing).is_err());
    }

    #[test]
    fn scan_report_survives_the_process_boundary() {
        // The helper writes this as JSON and the CLI reads it back; both sides
        // are built from the same struct, so the risk is a field silently
        // disappearing rather than a type mismatch.
        let report = ScanReport {
            networks: vec![Network {
                ssid: "home".into(),
                bssid: Some("a4:2b:8c:11:22:33".into()),
                rssi: Some(-42),
                noise: Some(-93),
                channel: 100,
                width_mhz: Some(80),
                band: Band::G5,
                security: Security::Wpa3,
                phy: Some("802.11ax".into()),
                saved: false,
                active: false,
                bss_count: 2,
            }],
            current_ssid: Some("home".into()),
            current_bssid: Some("a4:2b:8c:11:22:33".into()),
            access: "Allowed".into(),
            error: None,
        };
        let json = serde_json::to_vec(&report).unwrap();
        let back: ScanReport = serde_json::from_slice(&json).unwrap();

        assert_eq!(back.networks.len(), 1);
        assert_eq!(back.networks[0].ssid, "home");
        assert_eq!(back.networks[0].rssi, Some(-42));
        assert_eq!(back.networks[0].band, Band::G5);
        assert_eq!(back.networks[0].security, Security::Wpa3);
        assert_eq!(back.networks[0].bss_count, 2);
        assert_eq!(back.current_ssid.as_deref(), Some("home"));
        assert_eq!(back.access, "Allowed");
    }

    #[test]
    fn older_reports_without_the_current_network_still_parse() {
        // `current_ssid`/`current_bssid` were added after the first version of
        // the helper; a stale bundle must not break the CLI.
        let json = br#"{"networks":[],"access":"Allowed","error":null}"#;
        let back: ScanReport = serde_json::from_slice(json).unwrap();
        assert!(back.current_ssid.is_none());
    }

    #[test]
    fn helper_is_looked_for_in_install_and_dev_locations() {
        let candidates = scanner_app_candidates();
        assert!(candidates.len() >= 2, "{candidates:?}");
        assert!(candidates.iter().all(|p| p.ends_with(SCANNER_APP)));
        // The installed copy wins over a stray development build.
        assert!(
            candidates[0]
                .to_string_lossy()
                .contains("Application Support"),
            "{candidates:?}"
        );
    }

    #[test]
    fn terminal_names_are_what_the_settings_list_shows() {
        assert_eq!(friendly_app_name("Apple_Terminal"), "Terminal");
        assert_eq!(friendly_app_name("iTerm.app"), "iTerm");
        assert_eq!(friendly_app_name("ghostty"), "Ghostty");
        assert_eq!(friendly_app_name("vscode"), "Visual Studio Code");
        // Unknown terminals are named as-is rather than guessed at.
        assert_eq!(friendly_app_name("SomeNewTerm"), "SomeNewTerm");
        assert_eq!(friendly_app_name(""), "your terminal app");
    }

    #[test]
    fn notice_tells_you_to_flip_the_system_switch_first() {
        let notice = notice_for(LocationAccess::ServicesOff, "Ghostty", true);
        assert!(
            notice.headline.contains("Location Services is off"),
            "{}",
            notice.headline
        );
        assert!(notice.steps[0].contains("Press L"), "{:?}", notice.steps);
        assert!(
            notice.steps[0].contains("Privacy & Security"),
            "{:?}",
            notice.steps
        );
        // The app list is useless until the system-wide switch is on, so that
        // has to come before anything app-specific.
        assert!(notice.steps[1].contains("switch on"), "{:?}", notice.steps);
        // Flipping the system switch alone isn't enough: the request still has
        // to be made afterwards.
        assert!(
            notice.steps[2].contains("wifi allow-location"),
            "{:?}",
            notice.steps
        );
    }

    #[test]
    fn notice_is_honest_that_macos_may_simply_refuse() {
        // Promising a fix macOS won't grant is worse than saying so: on current
        // macOS this request is refused for tools run from a terminal.
        let notice = notice_for(LocationAccess::NotDetermined, "Ghostty", true);
        assert!(
            notice
                .steps
                .iter()
                .any(|s| s.contains("often refuses") && s.contains("Ghostty")),
            "{:?}",
            notice.steps
        );
    }

    #[test]
    fn notice_explains_why_the_terminal_is_missing_from_the_list() {
        for access in [
            LocationAccess::ServicesOff,
            LocationAccess::NotDetermined,
            LocationAccess::Denied,
        ] {
            let notice = notice_for(access, "Ghostty", true);
            assert_eq!(notice.settings_url.as_deref(), Some(LOCATION_SETTINGS_URL));
            assert!(notice.headline.contains("network names"), "{:?}", notice);
            // The terminal never appears in Location Services on its own, so
            // every path has to point at the command that asks for it.
            assert!(
                notice
                    .steps
                    .iter()
                    .any(|s| s.contains("wifi allow-location")),
                "{:?}",
                notice.steps
            );
            // ...and leave the user somewhere useful even when macOS says no.
            assert!(notice.steps.iter().any(|s| s.contains("press S")));
        }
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
