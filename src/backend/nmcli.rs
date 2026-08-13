//! Linux backend, driving NetworkManager through `nmcli`.
//!
//! Everything uses `nmcli -t` (terse) output: it is the documented stable
//! machine format, colon-separated with `\:` escapes.
//!
//! One wrinkle: NetworkManager reports signal as a 0-100 quality percentage,
//! not dBm (real dBm needs `iw`, which needs root). We invert NM's own mapping
//! with `dBm = percent / 2 - 100`, so 100% reads as -50 dBm and 40% as -80 dBm.

use anyhow::{Result, anyhow, bail};

use super::util::run;
use super::{Caps, Scan, WifiBackend};
use crate::model::{Band, Network, Security, Status};

const SCAN_FIELDS: &str = "ACTIVE,SSID,BSSID,SIGNAL,FREQ,CHAN,SECURITY,RATE";

pub struct NmcliBackend {
    iface: String,
}

impl NmcliBackend {
    pub fn new(iface: Option<&str>) -> Result<Self> {
        if run("nmcli", &["--version"]).is_err() {
            bail!("nmcli not found: wifitui needs NetworkManager on Linux");
        }
        let iface = match iface {
            Some(name) => name.to_string(),
            None => default_interface()?,
        };
        Ok(Self { iface })
    }

    fn scan_rows(&self, rescan: bool) -> Result<Vec<Network>> {
        let mut args = vec!["-t", "-f", SCAN_FIELDS, "dev", "wifi", "list", "ifname"];
        args.push(&self.iface);
        if rescan {
            args.extend_from_slice(&["--rescan", "yes"]);
        }
        let out = run("nmcli", &args)?;
        Ok(parse_scan(&out))
    }
}

impl WifiBackend for NmcliBackend {
    fn name(&self) -> &'static str {
        "Linux (NetworkManager)"
    }

    fn iface(&self) -> &str {
        &self.iface
    }

    fn caps(&self) -> Caps {
        Caps {
            forget: true,
            reveal_password: true,
            radio_toggle: true,
            hotspot: true,
        }
    }

    fn scan(&self) -> Result<Scan> {
        Ok(Scan {
            networks: self.scan_rows(true)?,
            notice: None,
        })
    }

    fn status(&self) -> Result<Status> {
        let radio_on = run("nmcli", &["radio", "wifi"])
            .map(|o| o.trim() == "enabled")
            .unwrap_or(true);

        let mut status = Status {
            iface: self.iface.clone(),
            radio_on,
            ..Default::default()
        };

        // The active row of the cached scan carries everything about the
        // network we are on; `--rescan no` keeps this call cheap.
        if let Ok(networks) = self.scan_rows(false) {
            if let Some(active) = networks.into_iter().find(|n| n.active) {
                status.associated = true;
                status.ssid = Some(active.ssid);
                status.bssid = active.bssid;
                status.rssi = active.rssi;
                status.channel = Some(active.channel);
                status.band = Some(active.band);
                status.security = Some(active.security);
            }
        }

        if let Ok(out) = run(
            "nmcli",
            &[
                "-t",
                "-f",
                "GENERAL.HWADDR,IP4.ADDRESS,GENERAL.CONNECTION",
                "dev",
                "show",
                &self.iface,
            ],
        ) {
            for line in out.lines() {
                let fields = split_terse(line);
                let (Some(key), Some(value)) = (fields.first(), fields.get(1)) else {
                    continue;
                };
                if value.is_empty() || value == "--" {
                    continue;
                }
                match key.as_str() {
                    "GENERAL.HWADDR" => status.mac = Some(value.clone()),
                    // `192.168.1.20/24` -> `192.168.1.20`
                    "IP4.ADDRESS[1]" => {
                        status.ip = Some(value.split('/').next().unwrap_or(value).to_string())
                    }
                    "GENERAL.CONNECTION" if status.ssid.is_none() => {
                        status.ssid = Some(value.clone())
                    }
                    _ => {}
                }
            }
        }

        Ok(status)
    }

    fn saved(&self) -> Result<Vec<String>> {
        let out = run("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"])?;
        Ok(parse_saved(&out))
    }

    fn connect(&self, ssid: &str, password: Option<&str>) -> Result<()> {
        let mut args = vec!["dev", "wifi", "connect", ssid, "ifname", &self.iface];
        if let Some(pass) = password {
            args.extend_from_slice(&["password", pass]);
        }
        run("nmcli", &args)?;
        Ok(())
    }

    fn forget(&self, ssid: &str) -> Result<()> {
        run("nmcli", &["connection", "delete", "id", ssid])?;
        Ok(())
    }

    fn password(&self, ssid: &str) -> Result<String> {
        let out = run(
            "nmcli",
            &[
                "-s",
                "-g",
                "802-11-wireless-security.psk",
                "connection",
                "show",
                "id",
                ssid,
            ],
        )?;
        let pass = out.trim().to_string();
        if pass.is_empty() {
            return Err(anyhow!("no stored passphrase for {ssid}"));
        }
        Ok(pass)
    }

    fn set_radio(&self, on: bool) -> Result<()> {
        run("nmcli", &["radio", "wifi", if on { "on" } else { "off" }])?;
        Ok(())
    }

    fn hotspot(&self, ssid: &str, password: &str) -> Result<()> {
        run(
            "nmcli",
            &[
                "dev",
                "wifi",
                "hotspot",
                "ifname",
                &self.iface,
                "ssid",
                ssid,
                "password",
                password,
            ],
        )?;
        Ok(())
    }
}

fn default_interface() -> Result<String> {
    let out = run("nmcli", &["-t", "-f", "DEVICE,TYPE", "dev", "status"])?;
    out.lines()
        .map(|l| split_terse(l))
        .find(|f| f.get(1).map(String::as_str) == Some("wifi"))
        .and_then(|f| f.first().cloned())
        .ok_or_else(|| anyhow!("NetworkManager reports no Wi-Fi device"))
}

/// Split one line of `nmcli -t` output, honouring `\:` and `\\` escapes.
fn split_terse(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    fields.last_mut().expect("always non-empty").push(next);
                }
            }
            ':' => fields.push(String::new()),
            _ => fields.last_mut().expect("always non-empty").push(c),
        }
    }
    fields
}

/// Leading integer of values like `2412 MHz` or `270 Mbit/s`.
fn leading_number(value: &str) -> Option<u32> {
    let digits: String = value
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// NetworkManager quality percentage -> approximate dBm.
fn percent_to_dbm(percent: u32) -> i32 {
    (percent.min(100) as i32) / 2 - 100
}

fn parse_scan(out: &str) -> Vec<Network> {
    out.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let f = split_terse(line);
            if f.len() < 7 {
                return None;
            }
            let freq = leading_number(&f[4]).unwrap_or(0);
            let channel = leading_number(&f[5]).unwrap_or(0);
            let band = match Band::from_freq_mhz(freq) {
                Band::Unknown => Band::from_channel(channel),
                band => band,
            };
            Some(Network {
                active: f[0] == "yes",
                ssid: f[1].clone(),
                bssid: Some(f[2].clone()).filter(|b| !b.is_empty()),
                rssi: Some(percent_to_dbm(f[3].parse().unwrap_or(0))),
                noise: None,
                channel,
                width_mhz: None,
                band,
                security: Security::parse_nm(&f[6]),
                phy: None,
                saved: false,
                bss_count: 1,
            })
        })
        .collect()
}

fn parse_saved(out: &str) -> Vec<String> {
    out.lines()
        .map(|l| split_terse(l))
        .filter(|f| f.get(1).map(String::as_str) == Some("802-11-wireless"))
        .filter_map(|f| f.first().cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terse_escapes_are_unescaped() {
        let fields = split_terse(r"yes:home:A4\:2B\:8C\:11\:22\:33:82:5180 MHz:36:WPA2:270 Mbit/s");
        assert_eq!(fields[0], "yes");
        assert_eq!(fields[1], "home");
        assert_eq!(fields[2], "A4:2B:8C:11:22:33");
        assert_eq!(fields[6], "WPA2");
    }

    #[test]
    fn scan_output_is_parsed() {
        let out = "\
yes:home:A4\\:2B\\:8C\\:11\\:22\\:33:82:5180 MHz:36:WPA2:270 Mbit/s
no:café:B4\\:2B\\:8C\\:11\\:22\\:34:40:2412 MHz:1::54 Mbit/s
no::C4\\:2B\\:8C\\:11\\:22\\:35:20:5955 MHz:1:WPA3:1200 Mbit/s
";
        let nets = parse_scan(out);
        assert_eq!(nets.len(), 3);

        assert_eq!(nets[0].ssid, "home");
        assert!(nets[0].active);
        assert_eq!(nets[0].rssi, Some(-59));
        assert_eq!(nets[0].band, Band::G5);
        assert_eq!(nets[0].channel, 36);
        assert_eq!(nets[0].security, Security::Wpa2);

        // Empty SECURITY means open.
        assert_eq!(nets[1].security, Security::Open);
        assert_eq!(nets[1].band, Band::G24);
        assert_eq!(nets[1].rssi, Some(-80));

        // Hidden network on 6 GHz: channel numbering overlaps 2.4 GHz, so the
        // frequency has to win.
        assert!(nets[2].ssid.is_empty());
        assert_eq!(nets[2].band, Band::G6);
    }

    #[test]
    fn only_wifi_connections_count_as_saved() {
        let out = "\
home:802-11-wireless
docker0:bridge
Wired connection 1:802-3-ethernet
café\\:bar:802-11-wireless
";
        assert_eq!(parse_saved(out), vec!["home", "café:bar"]);
    }

    #[test]
    fn quality_percent_maps_to_dbm() {
        assert_eq!(percent_to_dbm(100), -50);
        assert_eq!(percent_to_dbm(0), -100);
        assert_eq!(percent_to_dbm(200), -50);
    }
}
