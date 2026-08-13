//! Connection diagnostics: is the gateway there, is the internet there, and is
//! a captive portal in the way?
//!
//! Deliberately dependency-free — the captive-portal probe is a hand-rolled
//! HTTP/1.0 request over `TcpStream`, which is all we need and avoids pulling
//! in an HTTP stack for three lines of protocol.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::backend::run;

const TIMEOUT: Duration = Duration::from_secs(3);
/// Apple's captive-portal probe: returns a page containing "Success" when the
/// network is genuinely open. Anything else means we're behind a portal.
const PROBE_HOST: &str = "captive.apple.com";
const PROBE_PATH: &str = "/hotspot-detect.html";

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub gateway: Option<String>,
    pub gateway_ms: Option<f64>,
    pub dns_ms: Option<f64>,
    pub internet: bool,
    /// `Some(true)` when a captive portal intercepted the probe.
    pub captive_portal: Option<bool>,
}

pub fn run_diagnostics() -> Report {
    let gateway = default_gateway();
    let gateway_ms = gateway.as_deref().and_then(ping_ms);
    let (dns_ms, resolved) = resolve_probe_host();
    let captive_portal = if resolved { probe_portal() } else { None };

    Report {
        gateway,
        gateway_ms,
        dns_ms,
        internet: captive_portal == Some(false),
        captive_portal,
    }
}

/// Default gateway, from `route` on macOS and `ip` on Linux.
pub fn default_gateway() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let out = run("route", &["-n", "get", "default"]).ok()?;
        parse_route_gateway(&out)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let out = run("ip", &["route", "show", "default"]).ok()?;
        parse_ip_route_gateway(&out)
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_route_gateway(out: &str) -> Option<String> {
    out.lines()
        .find_map(|l| l.trim().strip_prefix("gateway:"))
        .map(|g| g.trim().to_string())
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn parse_ip_route_gateway(out: &str) -> Option<String> {
    // `default via 192.168.1.254 dev wlan0 proto dhcp metric 600`
    let mut fields = out.split_whitespace();
    while let Some(field) = fields.next() {
        if field == "via" {
            return fields.next().map(str::to_string);
        }
    }
    None
}

/// Average round-trip in ms via the system `ping`. The summary line
/// (`... = 1.234/5.678/9.012 ms`) has the same shape on macOS and Linux even
/// though the flags differ.
pub fn ping_ms(host: &str) -> Option<f64> {
    #[cfg(target_os = "macos")]
    let args = ["-c", "3", "-t", "3", host];
    #[cfg(not(target_os = "macos"))]
    let args = ["-c", "3", "-w", "3", host];

    let out = run("ping", &args).ok()?;
    parse_ping_avg(&out)
}

fn parse_ping_avg(out: &str) -> Option<f64> {
    let line = out.lines().find(|l| l.contains("min/avg/max"))?;
    let stats = line.rsplit_once('=')?.1;
    let avg = stats.trim().split('/').nth(1)?;
    avg.trim().parse().ok()
}

/// Time a DNS resolution of the probe host.
fn resolve_probe_host() -> (Option<f64>, bool) {
    let start = Instant::now();
    let resolved = (PROBE_HOST, 80)
        .to_socket_addrs()
        .map(|mut addrs| addrs.next().is_some())
        .unwrap_or(false);
    if resolved {
        (Some(start.elapsed().as_secs_f64() * 1000.0), true)
    } else {
        (None, false)
    }
}

/// `Some(true)` behind a captive portal, `Some(false)` on a clean connection,
/// `None` when we couldn't reach anything at all.
fn probe_portal() -> Option<bool> {
    let addr = (PROBE_HOST, 80).to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&addr, TIMEOUT).ok()?;
    stream.set_read_timeout(Some(TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(TIMEOUT)).ok()?;
    let request =
        format!("GET {PROBE_PATH} HTTP/1.0\r\nHost: {PROBE_HOST}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;

    let mut body = Vec::new();
    // The real page is tiny; cap the read so a portal streaming a big login
    // page can't hang the worker.
    stream.take(16 * 1024).read_to_end(&mut body).ok()?;
    let body = String::from_utf8_lossy(&body);
    Some(!body.contains("Success"))
}

impl Report {
    /// One-line summary for the toast shown when diagnostics finish.
    pub fn summary(&self) -> String {
        let gateway = match (&self.gateway, self.gateway_ms) {
            (Some(gw), Some(ms)) => format!("gateway {gw} {ms:.0}ms"),
            (Some(gw), None) => format!("gateway {gw} unreachable"),
            _ => "no default gateway".to_string(),
        };
        let internet = match self.captive_portal {
            Some(true) => "captive portal detected".to_string(),
            Some(false) => match self.dns_ms {
                Some(ms) => format!("internet ok (dns {ms:.0}ms)"),
                None => "internet ok".to_string(),
            },
            None => "no internet".to_string(),
        };
        format!("{gateway} · {internet}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_route_output() {
        let out = "\
   route to: default
destination: default
       mask: default
    gateway: 192.168.1.254
  interface: en0
";
        assert_eq!(parse_route_gateway(out).as_deref(), Some("192.168.1.254"));
    }

    #[test]
    fn linux_ip_route_output() {
        let out = "default via 10.0.0.1 dev wlan0 proto dhcp src 10.0.0.55 metric 600\n";
        assert_eq!(parse_ip_route_gateway(out).as_deref(), Some("10.0.0.1"));
    }

    #[test]
    fn no_gateway_lines() {
        assert_eq!(
            parse_route_gateway("route: writing to routing socket"),
            None
        );
        assert_eq!(parse_ip_route_gateway(""), None);
    }

    #[test]
    fn ping_summary_macos() {
        let out = "\
--- 192.168.1.254 ping statistics ---
3 packets transmitted, 3 packets received, 0.0% packet loss
round-trip min/avg/max/stddev = 2.114/3.302/4.905/1.164 ms
";
        assert_eq!(parse_ping_avg(out), Some(3.302));
    }

    #[test]
    fn ping_summary_linux() {
        let out = "rtt min/avg/max/mdev = 1.020/1.500/2.100/0.400 ms\n";
        assert_eq!(parse_ping_avg(out), Some(1.5));
    }

    #[test]
    fn ping_failure_has_no_average() {
        assert_eq!(parse_ping_avg("100% packet loss\n"), None);
    }

    #[test]
    fn summary_reads_well_in_every_state() {
        let mut report = Report::default();
        assert!(report.summary().contains("no default gateway"));
        report.gateway = Some("10.0.0.1".into());
        assert!(report.summary().contains("unreachable"));
        report.gateway_ms = Some(2.0);
        report.captive_portal = Some(true);
        assert!(report.summary().contains("captive portal"));
    }
}
