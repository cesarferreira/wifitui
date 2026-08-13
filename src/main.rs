//! wifitui — a colourful Wi-Fi TUI for macOS and Linux.
//!
//! Running `wifi` with no arguments opens the interface; the subcommands exist
//! so the same logic is usable from scripts.

mod backend;
mod config;
mod diag;
mod model;
mod qr;
mod ui;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};

use model::{Quality, Sort, sort_networks};
use ui::glyphs::Glyphs;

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
        Some(Command::Status { json }) => {
            let status = backend.status()?;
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
        None => println!("state      not connected"),
        Some(ssid) => {
            println!("network    {ssid}");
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

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
    out.push('…');
    out
}
