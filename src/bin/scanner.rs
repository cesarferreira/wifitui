//! The scan helper that lives inside `Wifitui Scanner.app`.
//!
//! macOS will not attribute a Location Services request to a binary run from a
//! terminal, and without that authorisation it withholds every scanned SSID.
//! An app bundle *can* be attributed: it has a bundle identifier, a usage
//! string and an icon-less identity that the permission prompt can name.
//!
//! So the naming problem is solved by moving the scan here. The `wifi` CLI
//! launches this bundle, this binary asks for location (once, ever), performs
//! the CoreWLAN scan with names intact, and writes the result as JSON for the
//! CLI to read back.
//!
//! Usage: `wifitui-scanner --out <path>`; the JSON is written atomically so a
//! reader can never see a half-written file.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("wifitui-scanner is only used on macOS");
    std::process::exit(1);
}

#[cfg(target_os = "macos")]
fn main() {
    use std::time::Duration;

    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    use wifitui::backend::macos::{
        LocationAccess, ScanReport, disclosed, request_location_access, scan_interface,
        with_default_interface,
    };

    // Become a real (icon-less) application before asking for anything. A bare
    // `main` that never touches AppKit is not an app session as far as macOS is
    // concerned, and CoreLocation silently answers "not determined" instead of
    // prompting — which is exactly the dead end this bundle exists to escape.
    let mtm = MainThreadMarker::new().expect("the scanner runs on the main thread");
    let ns_app = NSApplication::sharedApplication(mtm);
    ns_app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    #[allow(deprecated)]
    ns_app.finishLaunching();

    let out = match out_path() {
        Some(path) => path,
        None => {
            eprintln!("usage: wifitui-scanner --out <path>");
            std::process::exit(2);
        }
    };

    // Ask on every run: it only prompts the first time, and if the user
    // dismissed that prompt this is what gives them another chance. A decision
    // that has already been made comes back immediately.
    let access = request_location_access(Duration::from_secs(30));

    // Authorised, so `ssid()`/`bssid()` return real values here — the CLI gets
    // `<redacted>` for the same calls.
    let current = with_default_interface(|iface| unsafe {
        Ok((
            disclosed(iface.ssid().map(|s| s.to_string())),
            disclosed(iface.bssid().map(|s| s.to_string())),
        ))
    })
    .unwrap_or((None, None));

    let report = match with_default_interface(scan_interface) {
        Ok(networks) => ScanReport {
            networks,
            current_ssid: current.0,
            current_bssid: current.1,
            access: format!("{access:?}"),
            error: None,
        },
        Err(e) => ScanReport {
            networks: Vec::new(),
            current_ssid: current.0,
            current_bssid: current.1,
            access: format!("{access:?}"),
            error: Some(format!("{e:#}")),
        },
    };

    if let Err(e) = write_atomically(&out, &report) {
        eprintln!("could not write {}: {e:#}", out.display());
        std::process::exit(1);
    }

    // Tell the caller whether this was worth it.
    if access != LocationAccess::Allowed {
        std::process::exit(3);
    }
}

#[cfg(target_os = "macos")]
fn out_path() -> Option<std::path::PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--out" {
            return args.next().map(std::path::PathBuf::from);
        }
    }
    None
}

/// Write to a sibling temp file and rename, so the CLI polling for this path
/// either sees nothing or sees a complete document.
#[cfg(target_os = "macos")]
fn write_atomically(
    path: &std::path::Path,
    report: &wifitui::backend::macos::ScanReport,
) -> anyhow::Result<()> {
    let json = serde_json::to_vec(report)?;
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, json)?;
    std::fs::rename(&temp, path)?;
    Ok(())
}
