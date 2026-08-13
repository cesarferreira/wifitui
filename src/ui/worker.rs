//! Background worker.
//!
//! Every radio operation is slow (a scan is 1-4 s, a connect can be 10 s), so
//! all of it happens on a worker thread and the UI thread only ever moves
//! messages. That's what keeps the spinner spinning while a scan is in flight.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::backend::{self, WifiBackend};
use crate::diag;
use crate::model::{Snapshot, Status};

/// Requests from the UI.
pub enum Cmd {
    /// Full refresh: status + scan + saved list.
    Refresh,
    /// Interface state only — cheap enough to poll every couple of seconds.
    Status,
    Connect {
        ssid: String,
        password: Option<String>,
    },
    Forget(String),
    RevealPassword(String),
    SetRadio(bool),
    Hotspot {
        ssid: String,
        password: String,
    },
    Diagnostics,
}

/// Results back to the UI.
pub enum Evt {
    /// Interface state only. Sent ahead of the scan because it costs ~200 ms
    /// against a real radio while a scan costs seconds — the header should not
    /// wait for the list.
    Status(Status),
    Snapshot(Snapshot),
    Password {
        ssid: String,
        password: String,
    },
    Diagnostics(diag::Report),
    Info(String),
    Error(String),
}

pub struct Worker {
    cmd_tx: Sender<Cmd>,
    evt_rx: Receiver<Evt>,
}

impl Worker {
    /// Take ownership of the backend and start serving commands. Commands are
    /// handled one at a time on purpose: overlapping radio operations produce
    /// confusing results. Diagnostics are the exception and get their own
    /// thread, since a captive-portal probe shouldn't hold up a rescan.
    pub fn spawn(backend: Box<dyn WifiBackend>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
        let (evt_tx, evt_rx) = mpsc::channel::<Evt>();

        thread::spawn(move || {
            for cmd in cmd_rx {
                handle(backend.as_ref(), cmd, &evt_tx);
            }
        });

        Self { cmd_tx, evt_rx }
    }

    pub fn send(&self, cmd: Cmd) {
        // A dead worker means the process is going down anyway.
        let _ = self.cmd_tx.send(cmd);
    }

    /// Non-blocking: a disconnected worker reads the same as an idle one,
    /// which is what we want (the process is shutting down either way).
    pub fn try_recv(&self) -> Option<Evt> {
        self.evt_rx.try_recv().ok()
    }
}

fn handle(backend: &dyn WifiBackend, cmd: Cmd, tx: &Sender<Evt>) {
    match cmd {
        Cmd::Refresh => refresh(backend, tx),
        // A failed status poll is not worth a toast; the next one may work.
        Cmd::Status => {
            if let Ok(status) = backend.status() {
                send(tx, Evt::Status(status));
            }
        }
        Cmd::Connect { ssid, password } => {
            match backend.connect(&ssid, password.as_deref()) {
                Ok(()) => send(tx, Evt::Info(format!("connected to {ssid}"))),
                Err(e) => send(tx, Evt::Error(format!("{e:#}"))),
            }
            refresh(backend, tx);
        }
        Cmd::Forget(ssid) => {
            match backend.forget(&ssid) {
                Ok(()) => send(tx, Evt::Info(format!("forgot {ssid}"))),
                Err(e) => send(tx, Evt::Error(format!("{e:#}"))),
            }
            refresh(backend, tx);
        }
        Cmd::RevealPassword(ssid) => match backend.password(&ssid) {
            Ok(password) => send(tx, Evt::Password { ssid, password }),
            Err(e) => send(tx, Evt::Error(format!("{e:#}"))),
        },
        Cmd::SetRadio(on) => {
            match backend.set_radio(on) {
                Ok(()) => send(
                    tx,
                    Evt::Info(format!("Wi-Fi turned {}", if on { "on" } else { "off" })),
                ),
                Err(e) => send(tx, Evt::Error(format!("{e:#}"))),
            }
            refresh(backend, tx);
        }
        Cmd::Hotspot { ssid, password } => {
            match backend.hotspot(&ssid, &password) {
                Ok(()) => send(tx, Evt::Info(format!("hotspot {ssid} started"))),
                Err(e) => send(tx, Evt::Error(format!("{e:#}"))),
            }
            refresh(backend, tx);
        }
        Cmd::Diagnostics => {
            let tx = tx.clone();
            thread::spawn(move || {
                send(&tx, Evt::Diagnostics(diag::run_diagnostics()));
            });
        }
    }
}

fn refresh(backend: &dyn WifiBackend, tx: &Sender<Evt>) {
    // Cheap first pass so the header paints immediately.
    if let Ok(status) = backend.status() {
        send(tx, Evt::Status(status));
    }
    match backend::snapshot(backend) {
        Ok(snapshot) => send(tx, Evt::Snapshot(snapshot)),
        Err(e) => send(tx, Evt::Error(format!("{e:#}"))),
    }
}

fn send(tx: &Sender<Evt>, evt: Evt) {
    let _ = tx.send(evt);
}
