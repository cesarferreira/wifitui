//! Fixture backend used by `WIFITUI_FAKE=1` and the UI snapshot tests, so the
//! interface can be developed and regression-tested without a radio.

use std::cell::RefCell;

use anyhow::{Result, bail};

use super::{Caps, Scan, WifiBackend};
use crate::model::{Band, Network, Security, Status};

pub struct FakeBackend {
    connected: RefCell<Option<String>>,
    radio_on: RefCell<bool>,
    saved: RefCell<Vec<String>>,
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBackend {
    pub fn new() -> Self {
        Self {
            connected: RefCell::new(Some("Casa do Cesar".into())),
            radio_on: RefCell::new(true),
            saved: RefCell::new(vec![
                "Casa do Cesar".into(),
                "Toca do Coelho".into(),
                "wayve-internal".into(),
            ]),
        }
    }
}

fn net(
    ssid: &str,
    rssi: i32,
    channel: u32,
    band: Band,
    security: Security,
    phy: &str,
    bss_count: usize,
) -> Network {
    Network {
        ssid: ssid.into(),
        bssid: Some("a4:2b:8c:11:22:33".into()),
        rssi: Some(rssi),
        noise: Some(-93),
        channel,
        width_mhz: Some(if band == Band::G24 { 20 } else { 80 }),
        band,
        security,
        phy: Some(phy.into()),
        saved: false,
        active: false,
        bss_count,
    }
}

impl WifiBackend for FakeBackend {
    fn name(&self) -> &'static str {
        "fixtures (WIFITUI_FAKE)"
    }

    fn iface(&self) -> &str {
        "en0"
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
        if !*self.radio_on.borrow() {
            return Ok(Scan {
                networks: vec![],
                notice: None,
            });
        }
        let networks = vec![
            net(
                "Casa do Cesar",
                -38,
                100,
                Band::G5,
                Security::Wpa2,
                "802.11ac",
                2,
            ),
            net(
                "Casa do Cesar 6G",
                -52,
                37,
                Band::G6,
                Security::Wpa3,
                "802.11ax",
                1,
            ),
            net(
                "Toca do Coelho",
                -61,
                6,
                Band::G24,
                Security::Wpa2,
                "802.11n",
                1,
            ),
            net(
                "wayve-internal",
                -66,
                44,
                Band::G5,
                Security::Enterprise,
                "802.11ax",
                3,
            ),
            net(
                "Pestana_Guest",
                -74,
                11,
                Band::G24,
                Security::Open,
                "802.11g",
                1,
            ),
            net(
                "TP-Link_1548",
                -81,
                1,
                Band::G24,
                Security::Wep,
                "802.11g",
                1,
            ),
            net("", -88, 52, Band::G5, Security::Wpa2, "802.11ac", 1),
        ];
        Ok(Scan {
            networks,
            notice: None,
        })
    }

    fn status(&self) -> Result<Status> {
        let connected = self.connected.borrow().clone();
        Ok(Status {
            iface: "en0".into(),
            radio_on: *self.radio_on.borrow(),
            associated: connected.is_some(),
            rssi: connected.as_ref().map(|_| -38),
            noise: connected.as_ref().map(|_| -93),
            channel: connected.as_ref().map(|_| 100),
            width_mhz: connected.as_ref().map(|_| 80),
            band: connected.as_ref().map(|_| Band::G5),
            security: connected.as_ref().map(|_| Security::Wpa2),
            phy: connected.as_ref().map(|_| "802.11ac".to_string()),
            tx_rate_mbps: connected.as_ref().map(|_| 866),
            ip: connected.as_ref().map(|_| "192.168.1.66".to_string()),
            mac: Some("84:2f:57:34:a5:37".into()),
            bssid: connected.as_ref().map(|_| "a4:2b:8c:11:22:33".to_string()),
            ssid: connected,
        })
    }

    fn saved(&self) -> Result<Vec<String>> {
        Ok(self.saved.borrow().clone())
    }

    fn connect(&self, ssid: &str, _password: Option<&str>) -> Result<()> {
        if ssid == "TP-Link_1548" {
            bail!("could not join {ssid}: authentication failed");
        }
        *self.connected.borrow_mut() = Some(ssid.to_string());
        let mut saved = self.saved.borrow_mut();
        if !saved.iter().any(|s| s == ssid) {
            saved.push(ssid.to_string());
        }
        Ok(())
    }

    fn forget(&self, ssid: &str) -> Result<()> {
        self.saved.borrow_mut().retain(|s| s != ssid);
        if self.connected.borrow().as_deref() == Some(ssid) {
            *self.connected.borrow_mut() = None;
        }
        Ok(())
    }

    fn password(&self, ssid: &str) -> Result<String> {
        if self.saved.borrow().iter().any(|s| s == ssid) {
            Ok("correct-horse-battery-staple".into())
        } else {
            bail!("no stored passphrase for {ssid}")
        }
    }

    fn set_radio(&self, on: bool) -> Result<()> {
        *self.radio_on.borrow_mut() = on;
        if !on {
            *self.connected.borrow_mut() = None;
        }
        Ok(())
    }

    fn hotspot(&self, _ssid: &str, _password: &str) -> Result<()> {
        Ok(())
    }
}
