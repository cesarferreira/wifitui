//! wifitui — a colourful Wi-Fi TUI for macOS and Linux.
//!
//! Running `wifi` with no arguments opens the interface; the subcommands exist
//! so the same logic is usable from scripts.

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};

use wifitui::model::{Quality, Sort, sort_networks};
use wifitui::ui::glyphs::Glyphs;
use wifitui::{backend, config, diag, model, qr, ui};

#[derive(Parser, Debug)]
#[command(
    name = "wifi",
    version,
    about = "Beautiful cross-platform Wi-Fi TUI",
    long_about = "Browse, join and share Wi-Fi networks from the terminal.\n\
                  Run without arguments for the interactive interface."
)]
struct Cli {
    /// Wi-Fi interface to use (default: the first wireless device)
    #[arg(long, global = true)]
    iface: Option<String>,

    /// Colour theme: catppuccin, tokyonight, gruvbox, nord, dracula
    #[arg(long, global = true)]
    theme: Option<String>,

    /// Use ASCII glyphs instead of Unicode
    #[arg(long, global = true)]
    ascii: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// List nearby networks
    List {
        /// Emit JSON instead of a table
        #[arg(long)]
        json: bool,
    },
    /// List saved networks, in range or not
    Saved {
        #[arg(long)]
        json: bool,
    },
    /// Show the current connection
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Join a network
    Connect {
        ssid: String,
        /// Passphrase; omit for open or already-saved networks
        #[arg(long, short)]
        password: Option<String>,
    },
    /// Remove a saved network
    Forget { ssid: String },
    /// Print a QR code others can scan to join
    Qr { ssid: String },
    /// Turn the Wi-Fi radio on
    On,
    /// Turn the Wi-Fi radio off
    Off,
    /// Check gateway, DNS and captive portal
    Diag {
        #[arg(long)]
        json: bool,
    },
    /// macOS: ask for the Location Services permission that reveals network names
    #[cfg(target_os = "macos")]
    AllowLocation,
    /// macOS: install the scanner app that makes network names visible
    #[cfg(target_os = "macos")]
    InstallHelper {
        /// Bundle to install; defaults to the one shipped next to this binary
        #[arg(long)]
        from: Option<std::path::PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let (file_config, config_warning) = config::load();
    let theme = cli.theme.unwrap_or(file_config.theme);
    let ascii = cli.ascii || file_config.ascii;

    let backend = backend::detect(cli.iface.as_deref())?;

    match cli.command {
        None => ui::run(backend, &theme, ascii, config_warning),
        Some(Command::List { json }) => {
            let snapshot = backend::snapshot(backend.as_ref())?;
            let mut networks = snapshot.networks;
            sort_networks(&mut networks, Sort::Signal);
            if json {
                println!("{}", serde_json::to_string_pretty(&networks)?);
            } else {
                print_table(&networks, Glyphs::resolve(ascii));
            }
            Ok(())
        }
        Some(Command::Saved { json }) => {
            let saved = backend.saved()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&saved)?);
            } else {
                for ssid in saved {
                    println!("{ssid}");
                }
            }
            Ok(())
        }
        Some(Command::Status { json }) => {
            let mut status = backend.status()?;
            // On macOS the connected network's name may only be readable by the
            // bundled helper, which a scan is what invokes. Only pay for that
            // when there is a name missing to find.
            if status.ssid.is_none() && status.connected() {
                let _ = backend::snapshot(backend.as_ref());
                status = backend.status()?;
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
                print_status(&status);
            }
            Ok(())
        }
        Some(Command::Connect { ssid, password }) => {
            backend.connect(&ssid, password.as_deref())?;
            println!("connected to {ssid}");
            Ok(())
        }
        Some(Command::Forget { ssid }) => {
            backend.forget(&ssid)?;
            println!("forgot {ssid}");
            Ok(())
        }
        Some(Command::Qr { ssid }) => print_qr(backend.as_ref(), &ssid),
        Some(Command::On) => {
            backend.set_radio(true)?;
            println!("Wi-Fi on");
            Ok(())
        }
        Some(Command::Off) => {
            backend.set_radio(false)?;
            println!("Wi-Fi off");
            Ok(())
        }
        #[cfg(target_os = "macos")]
        Some(Command::AllowLocation) => allow_location(),
        #[cfg(target_os = "macos")]
        Some(Command::InstallHelper { from }) => install_helper(from),
        Some(Command::Diag { json }) => {
            let report = diag::run_diagnostics();
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("{}", report.summary());
            }
            Ok(())
        }
    }
}

fn print_table(networks: &[model::Network], glyphs: Glyphs) {
    println!(
        "{:<32} {:<7} {:>5}  {:<5} {:<5} {:<20} FLAGS",
        "SSID", "SIGNAL", "DBM", "BAND", "CHAN", "SECURITY"
    );
    for net in networks {
        let mut flags = String::new();
        if net.active {
            flags.push_str("connected ");
        }
        if net.saved {
            flags.push_str("saved ");
        }
        if net.bss_count > 1 {
            flags.push_str(&format!("x{}", net.bss_count));
        }
        println!(
            "{:<32} {:<7} {:>5}  {:<5} {:<5} {:<20} {}",
            truncate(&net.label(), 32),
            glyphs.signal_bars(net.quality().map_or(0, Quality::bars)),
            net.rssi.map_or("?".to_string(), |r| r.to_string()),
            net.band.short(),
            net.channel,
            net.security.label(),
            flags.trim_end()
        );
    }
}

fn print_status(status: &model::Status) {
    println!("interface  {}", status.iface);
    println!("radio      {}", if status.radio_on { "on" } else { "off" });
    match &status.ssid {
        None if !status.connected() => println!("state      not connected"),
        ssid => {
            match ssid {
                Some(ssid) => println!("network    {ssid}"),
                // Connected, but macOS won't name it (see the macOS backend).
                None => println!("network    <name hidden by macOS>"),
            }
            if let Some(rssi) = status.rssi {
                println!(
                    "signal     {rssi} dBm ({})",
                    Quality::from_rssi(rssi).label()
                );
            }
            if let (Some(band), Some(channel)) = (status.band, status.channel) {
                println!("radio      {} channel {channel}", band.label());
            }
            if let Some(security) = status.security {
                println!("security   {}", security.label());
            }
            if let Some(rate) = status.tx_rate_mbps {
                println!("rate       {rate} Mbps");
            }
            if let Some(ip) = &status.ip {
                println!("address    {ip}");
            }
        }
    }
}

fn print_qr(backend: &dyn backend::WifiBackend, ssid: &str) -> Result<()> {
    let snapshot = backend::snapshot(backend)?;
    let network = snapshot
        .networks
        .iter()
        .find(|n| n.ssid == ssid)
        .ok_or_else(|| anyhow::anyhow!("{ssid} is not in range"))?;

    let password = if network.security.needs_password() {
        if !network.saved {
            bail!("{ssid} has no stored passphrase to share");
        }
        Some(backend.password(ssid)?)
    } else {
        None
    };

    let payload = qr::payload(ssid, password.as_deref(), network.security, false);
    let art = qr::render(&payload)?;
    println!();
    for row in &art.rows {
        // Dark-on-light: inverted QR codes fail on many scanners.
        println!("\x1b[30;47m{row}\x1b[0m");
    }
    println!();
    Ok(())
}

/// Put `Wifitui Scanner.app` where wifitui looks for it.
///
/// Release archives ship the bundle next to the `wifi` binary, which is no use
/// once you move `wifi` onto your `PATH` — this copies it somewhere stable.
#[cfg(target_os = "macos")]
fn install_helper(from: Option<std::path::PathBuf>) -> Result<()> {
    use backend::macos::{adjacent_scanner_app, install_scanner_app, scanner_install_dir};

    let source = match from {
        Some(path) => path,
        None => adjacent_scanner_app().ok_or_else(|| {
            anyhow::anyhow!(
                "no \"Wifitui Scanner.app\" next to this binary.\n\n\
                 Downloaded a release? Run this from the extracted folder.\n\
                 Working from a checkout? Run `make bundle` instead.\n\
                 Have it elsewhere? Pass --from <path>."
            )
        })?,
    };

    let dest = install_scanner_app(&source)?;
    println!("installed {}", dest.display());
    if let Some(dir) = scanner_install_dir() {
        println!("(wifitui looks for it in {})", dir.display());
    }
    println!("\nRun `wifi` and approve the permission prompt — once only.");
    Ok(())
}

/// macOS decides who a permission request belongs to partly from the code
/// signature. Cargo's binaries carry only the linker's ad-hoc signature, which
/// TCC tends to disregard — so the embedded Info.plist never gets a chance to
/// name us in the prompt. Detect that and say what to do about it.
#[cfg(target_os = "macos")]
fn weak_signature_hint() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    // `codesign` reports to stderr, not stdout.
    let report = std::process::Command::new("codesign")
        .args(["-dvvv", &exe.to_string_lossy()])
        .output()
        .ok()?;
    let report = String::from_utf8_lossy(&report.stderr);
    report.contains("linker-signed").then(|| {
        format!(
            "\nNote: this binary carries only the linker's ad-hoc signature, which macOS tends to\n\
             disregard when deciding who a permission request belongs to. If no prompt appears:\n\n    \
             codesign --force -s - {}\n\n\
             (`make install` and `make install-release` do this for you.)",
            exe.display()
        )
    })
}

/// Walk the user through granting Location Services, which is the only thing
/// that makes macOS disclose Wi-Fi names.
///
/// This lives in a subcommand rather than a key in the TUI for two reasons: the
/// system prompt needs a normal terminal to appear over, and CoreLocation may
/// log to stderr, which would scribble over the interface.
#[cfg(target_os = "macos")]
fn allow_location() -> Result<()> {
    use backend::macos::{LocationAccess, host_app, location_access, request_location_access};

    let app = host_app();
    println!("Location Services: {}", location_access().describe());

    match location_access() {
        LocationAccess::Allowed => {
            println!("\nAlready allowed — run `wifi` and you'll see network names.");
            return Ok(());
        }
        LocationAccess::ServicesOff => {
            println!(
                "\nLocation Services is switched off for the whole machine, so no app can be\n\
                 granted access yet.\n\n\
                 1. Open System Settings → Privacy & Security → Location Services\n\
                 2. Turn the “Location Services” switch on\n\
                 3. Run `wifi allow-location` again"
            );
            let _ = backend::open_url(
                "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_LocationServices",
            );
            return Ok(());
        }
        LocationAccess::NotDetermined | LocationAccess::Denied => {}
    }

    if let Some(hint) = weak_signature_hint() {
        println!("{hint}");
    }

    println!(
        "\nAsking macOS for permission on behalf of {app} — approve the prompt if one appears…"
    );
    let access = request_location_access(std::time::Duration::from_secs(30));
    println!("Location Services: {}", access.describe());

    match access {
        LocationAccess::Allowed => {
            println!("\nDone. Run `wifi` — network names will be there.");
        }
        LocationAccess::Denied => {
            println!(
                "\nThe request was refused. Open System Settings → Privacy & Security →\n\
                 Location Services and switch {app} on there, then run `wifi`."
            );
        }
        _ => {
            println!(
                "\nmacOS never answered, which means it would not attribute the request to {app}.\n\
                 Check whether {app} has appeared in System Settings → Privacy & Security →\n\
                 Location Services; if it has, switch it on and run `wifi`.\n\n\
                 If it hasn't, this terminal cannot be granted Wi-Fi name access, and macOS will\n\
                 keep hiding network names for any unsigned tool run from it. wifitui still works:\n\
                 signal, band, channel and security are real, `wifi saved` lists your known\n\
                 networks, and joining them works normally."
            );
        }
    }
    Ok(())
}

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
    out.push('…');
    out
}
