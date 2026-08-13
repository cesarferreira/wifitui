//! Application state and key handling. Nothing here draws; see `render.rs`.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::glyphs::Glyphs;
use super::theme::{self, Theme};
use super::worker::{Cmd, Evt, Worker};
use crate::backend::Caps;
use crate::diag;
use crate::model::{
    Network, Notice, Security, Snapshot, Sort, Status, signal_percent, sort_networks,
};
use crate::qr;

/// How often the network list rescans on its own. A real scan takes seconds and
/// wakes the radio, so this is deliberately slower than the status poll.
const AUTO_REFRESH: Duration = Duration::from_secs(12);
/// How often the cheap interface poll runs. This is what keeps the signal
/// sparkline moving.
const STATUS_REFRESH: Duration = Duration::from_secs(2);
const TOAST_TTL: Duration = Duration::from_secs(4);
const TOAST_TTL_ERROR: Duration = Duration::from_secs(8);
/// Samples kept for the signal sparkline.
const HISTORY: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    born: Instant,
}

impl Toast {
    fn expired(&self) -> bool {
        let ttl = if self.kind == ToastKind::Error {
            TOAST_TTL_ERROR
        } else {
            TOAST_TTL
        };
        self.born.elapsed() > ttl
    }
}

/// Which set of networks the list is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// What the radio can actually see right now.
    Nearby,
    /// Everything this machine has saved, whether in range or not. Useful when
    /// macOS hides scan names, and for rejoining a network from memory.
    Saved,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nearby => "NEARBY",
            Self::Saved => "SAVED",
        }
    }
}

/// Which modal, if any, owns the keyboard.
pub enum Mode {
    Normal,
    Filter,
    Password {
        ssid: String,
        input: String,
        masked: bool,
    },
    ConfirmForget {
        ssid: String,
    },
    Qr {
        ssid: String,
        art: qr::QrArt,
    },
    Revealed {
        ssid: String,
        password: String,
    },
    Hotspot {
        ssid: String,
        password: String,
        field: usize,
    },
    Help,
    /// The full "how to fix it" steps for the current notice.
    Fix,
}

pub struct App {
    pub worker: Worker,
    pub backend_name: String,
    pub iface: String,
    pub caps: Caps,

    /// Nearby networks from the last scan.
    pub networks: Vec<Network>,
    /// Saved-network names from the platform's stored profiles.
    pub saved: Vec<String>,
    pub source: Source,
    pub status: Status,
    /// The rows currently listed (from `source`), before filtering.
    pub rows: Vec<Network>,
    /// Indices into `rows` that pass the filter.
    pub view: Vec<usize>,
    pub selected: usize,
    pub sort: Sort,
    pub filter: String,

    pub mode: Mode,
    pub toast: Option<Toast>,
    pub busy: Option<String>,
    pub history: VecDeque<u64>,
    pub diagnostics: Option<diag::Report>,
    pub show_diagnostics: bool,
    /// Backend warning about degraded data: shown as a persistent banner, with
    /// the full steps behind `L`.
    pub notice: Option<Notice>,
    /// The notice can describe something macOS simply won't allow, so let the
    /// banner be dismissed for the session rather than nagging forever.
    pub notice_dismissed: bool,
    /// Set while a passphrase is being fetched *for a QR code* rather than to
    /// be shown as text; carries what the payload needs.
    pending_qr: Option<(Security, bool)>,

    pub theme: Theme,
    theme_index: usize,
    pub glyphs: Glyphs,
    pub tick: usize,
    /// False until the first snapshot arrives, so the header doesn't briefly
    /// claim "Wi-Fi is off" while the first scan is still running.
    pub loaded: bool,
    pub should_quit: bool,
    last_refresh: Instant,
    last_status: Instant,
}

impl App {
    pub fn new(
        worker: Worker,
        backend_name: String,
        iface: String,
        caps: Caps,
        theme_name: &str,
        glyphs: Glyphs,
    ) -> Self {
        let theme_index = theme::index_of(theme_name);
        Self {
            worker,
            backend_name,
            iface,
            caps,
            networks: Vec::new(),
            saved: Vec::new(),
            source: Source::Nearby,
            status: Status::default(),
            rows: Vec::new(),
            view: Vec::new(),
            selected: 0,
            sort: Sort::Signal,
            filter: String::new(),
            mode: Mode::Normal,
            toast: None,
            busy: Some("scanning".into()),
            history: VecDeque::with_capacity(HISTORY),
            diagnostics: None,
            show_diagnostics: false,
            notice: None,
            notice_dismissed: false,
            pending_qr: None,
            theme: theme::ALL[theme_index],
            theme_index,
            glyphs,
            tick: 0,
            loaded: false,
            should_quit: false,
            last_refresh: Instant::now(),
            last_status: Instant::now(),
        }
    }

    /// The banner to draw, if any.
    pub fn banner(&self) -> Option<&Notice> {
        self.notice.as_ref().filter(|_| !self.notice_dismissed)
    }

    pub fn selected_network(&self) -> Option<&Network> {
        self.view.get(self.selected).map(|&i| &self.rows[i])
    }

    /// Toggle between nearby and saved networks.
    fn toggle_source(&mut self) {
        self.source = match self.source {
            Source::Nearby => Source::Saved,
            Source::Saved => Source::Nearby,
        };
        self.rebuild_rows();
        self.selected = 0;
        self.toast(
            ToastKind::Info,
            match self.source {
                Source::Nearby => "showing networks in range".to_string(),
                Source::Saved => format!("showing {} saved networks", self.saved.len()),
            },
        );
    }

    /// Rebuild `rows` from the active source, then re-apply the filter.
    fn rebuild_rows(&mut self) {
        self.rows = match self.source {
            Source::Nearby => self.networks.clone(),
            // A saved network that is also in range keeps its live signal; the
            // rest are listed with no signal, which is the truth.
            Source::Saved => self
                .saved
                .iter()
                .map(|ssid| {
                    self.networks
                        .iter()
                        .find(|n| &n.ssid == ssid)
                        .cloned()
                        .unwrap_or_else(|| Network {
                            ssid: ssid.clone(),
                            bssid: None,
                            rssi: None,
                            noise: None,
                            channel: 0,
                            width_mhz: None,
                            band: crate::model::Band::Unknown,
                            security: crate::model::Security::Unknown,
                            phy: None,
                            saved: true,
                            active: false,
                            bss_count: 1,
                        })
                })
                .collect(),
        };
        sort_networks(&mut self.rows, self.sort);
        self.rebuild_view();
    }

    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            kind,
            born: Instant::now(),
        });
    }

    /// Called on every UI tick (~100 ms): animate, expire toasts, auto-refresh.
    pub fn tick(&mut self) {
        self.tick = self.tick.wrapping_add(1);
        if self.toast.as_ref().is_some_and(Toast::expired) {
            self.toast = None;
        }
        if self.busy.is_none() && self.last_refresh.elapsed() > AUTO_REFRESH {
            self.refresh("scanning");
        } else if self.last_status.elapsed() > STATUS_REFRESH {
            self.last_status = Instant::now();
            self.worker.send(Cmd::Status);
        }
    }

    fn refresh(&mut self, label: &str) {
        self.busy = Some(label.to_string());
        self.last_refresh = Instant::now();
        self.worker.send(Cmd::Refresh);
    }

    pub fn on_event(&mut self, evt: Evt) {
        match evt {
            Evt::Status(status) => {
                self.last_status = Instant::now();
                self.status = status;
                self.loaded = true;
                self.record_signal();
            }
            Evt::Snapshot(snapshot) => self.apply(snapshot),
            Evt::Password { ssid, password } => match self.pending_qr.take() {
                Some((security, hidden)) => self.render_qr(ssid, Some(&password), security, hidden),
                None => self.mode = Mode::Revealed { ssid, password },
            },
            Evt::Diagnostics(report) => {
                self.toast(ToastKind::Info, report.summary());
                self.diagnostics = Some(report);
                self.show_diagnostics = true;
            }
            Evt::Info(text) => self.toast(ToastKind::Success, text),
            Evt::Error(text) => {
                self.busy = None;
                self.toast(ToastKind::Error, text);
            }
        }
    }

    fn apply(&mut self, snapshot: Snapshot) {
        let previous = self.selected_network().map(|n| n.ssid.clone());

        self.notice = snapshot.notice.clone();

        self.networks = snapshot.networks;
        self.saved = snapshot.saved;
        self.status = snapshot.status;
        sort_networks(&mut self.networks, self.sort);
        self.rebuild_rows();

        if let Some(ssid) = previous
            && let Some(pos) = self.view.iter().position(|&i| self.rows[i].ssid == ssid)
        {
            self.selected = pos;
        }

        self.record_signal();
        self.loaded = true;
        self.busy = None;
        self.last_refresh = Instant::now();
    }

    /// Append the current reading to the sparkline history.
    fn record_signal(&mut self) {
        if let Some(rssi) = self.status.rssi.filter(|_| self.status.connected()) {
            if self.history.len() == HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(signal_percent(rssi) as u64);
        }
    }

    fn rebuild_view(&mut self) {
        let needle = self.filter.to_lowercase();
        self.view = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, n)| needle.is_empty() || n.label().to_lowercase().contains(&needle))
            .map(|(i, _)| i)
            .collect();
        self.clamp_selection();
    }

    fn clamp_selection(&mut self) {
        if self.view.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.view.len() {
            self.selected = self.view.len() - 1;
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.view.is_empty() {
            return;
        }
        let len = self.view.len() as isize;
        // Wrap around: with a short list it's what you want.
        self.selected = (((self.selected as isize + delta) % len + len) % len) as usize;
    }

    pub fn on_key(&mut self, key: KeyEvent) {
        // Windows/legacy terminals send both press and release.
        if key.kind == KeyEventKind::Release {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            self.should_quit = true;
            return;
        }

        match &mut self.mode {
            Mode::Normal => self.on_key_normal(key),
            Mode::Filter => self.on_key_filter(key),
            Mode::Password { .. } => self.on_key_password(key),
            Mode::Hotspot { .. } => self.on_key_hotspot(key),
            Mode::ConfirmForget { .. } => self.on_key_confirm(key),
            Mode::Fix => {
                // `x` hides the banner for the session; anything else just closes.
                if matches!(key.code, KeyCode::Char('x')) {
                    self.notice_dismissed = true;
                    self.toast(ToastKind::Info, "banner hidden — press ? for the details");
                }
                self.mode = Mode::Normal;
            }
            // Informational overlays: any key dismisses.
            Mode::Qr { .. } | Mode::Revealed { .. } | Mode::Help => {
                self.mode = Mode::Normal;
            }
        }
    }

    fn on_key_normal(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::Char('g') | KeyCode::Home => self.selected = 0,
            KeyCode::Char('G') | KeyCode::End => self.selected = self.view.len().saturating_sub(1),
            KeyCode::Char('r') => self.refresh("scanning"),
            KeyCode::Char('/') => self.mode = Mode::Filter,
            KeyCode::Char('s') => {
                self.sort = self.sort.next();
                sort_networks(&mut self.networks, self.sort);
                self.rebuild_rows();
                self.toast(ToastKind::Info, format!("sorting by {}", self.sort.label()));
            }
            KeyCode::Char('t') => {
                self.theme_index = (self.theme_index + 1) % theme::ALL.len();
                self.theme = theme::ALL[self.theme_index];
                self.toast(ToastKind::Info, format!("theme: {}", self.theme.name));
            }
            KeyCode::Char('i') => {
                self.show_diagnostics = !self.show_diagnostics;
                if self.show_diagnostics {
                    self.toast(ToastKind::Info, "running diagnostics…");
                    self.worker.send(Cmd::Diagnostics);
                }
            }
            KeyCode::Char('?') => self.mode = Mode::Help,
            KeyCode::Char('w') => self.toggle_radio(),
            KeyCode::Char('S') => self.toggle_source(),
            KeyCode::Char('L') | KeyCode::Char('l') => self.show_fix(),
            KeyCode::Char('H') => self.open_hotspot(),
            KeyCode::Char('d') => self.confirm_forget(),
            KeyCode::Char('p') => self.reveal_password(),
            KeyCode::Char('Q') => self.show_qr(),
            KeyCode::Enter => self.activate(),
            _ => {}
        }
    }

    fn on_key_filter(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.filter.clear();
                self.rebuild_view();
                self.mode = Mode::Normal;
            }
            KeyCode::Enter => self.mode = Mode::Normal,
            KeyCode::Backspace => {
                self.filter.pop();
                self.rebuild_view();
            }
            KeyCode::Char(c) => {
                self.filter.push(c);
                self.rebuild_view();
            }
            _ => {}
        }
    }

    fn on_key_password(&mut self, key: KeyEvent) {
        let Mode::Password {
            ssid,
            input,
            masked,
        } = &mut self.mode
        else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Tab => *masked = !*masked,
            KeyCode::Backspace => {
                input.pop();
            }
            KeyCode::Char(c) => input.push(c),
            KeyCode::Enter => {
                let (ssid, password) = (ssid.clone(), input.clone());
                self.mode = Mode::Normal;
                self.connect(ssid, Some(password));
            }
            _ => {}
        }
    }

    fn on_key_hotspot(&mut self, key: KeyEvent) {
        let Mode::Hotspot {
            ssid,
            password,
            field,
        } = &mut self.mode
        else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Tab | KeyCode::Down | KeyCode::Up => *field = 1 - *field,
            KeyCode::Backspace => {
                if *field == 0 {
                    ssid.pop();
                } else {
                    password.pop();
                }
            }
            KeyCode::Char(c) => {
                if *field == 0 {
                    ssid.push(c);
                } else {
                    password.push(c);
                }
            }
            KeyCode::Enter => {
                let (ssid, password) = (ssid.clone(), password.clone());
                if ssid.is_empty() {
                    self.toast(ToastKind::Error, "hotspot needs a name");
                    return;
                }
                if password.chars().count() < 8 {
                    self.toast(ToastKind::Error, "hotspot password must be 8+ characters");
                    return;
                }
                self.mode = Mode::Normal;
                self.busy = Some("starting hotspot".into());
                self.worker.send(Cmd::Hotspot { ssid, password });
            }
            _ => {}
        }
    }

    fn on_key_confirm(&mut self, key: KeyEvent) {
        let Mode::ConfirmForget { ssid } = &self.mode else {
            return;
        };
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                let ssid = ssid.clone();
                self.mode = Mode::Normal;
                self.busy = Some(format!("forgetting {ssid}"));
                self.worker.send(Cmd::Forget(ssid));
            }
            _ => self.mode = Mode::Normal,
        }
    }

    /// Enter: connect to the selected network, asking for a passphrase only
    /// when we have no other way to get on.
    fn activate(&mut self) {
        let Some(net) = self.selected_network() else {
            return;
        };
        if net.active {
            self.toast(ToastKind::Info, format!("already on {}", net.label()));
            return;
        }
        if net.is_hidden() {
            self.toast(
                ToastKind::Error,
                "cannot join a hidden network from the list",
            );
            return;
        }
        if net.security.is_enterprise() {
            self.toast(
                ToastKind::Error,
                "802.1X networks need a full identity: use the system settings",
            );
            return;
        }

        let ssid = net.ssid.clone();
        // Saved networks and open networks join without a prompt; everything
        // else needs a passphrase.
        if net.saved || !net.security.needs_password() {
            self.connect(ssid, None);
        } else {
            self.mode = Mode::Password {
                ssid,
                input: String::new(),
                masked: true,
            };
        }
    }

    fn connect(&mut self, ssid: String, password: Option<String>) {
        self.busy = Some(format!("connecting to {ssid}"));
        self.worker.send(Cmd::Connect { ssid, password });
    }

    fn confirm_forget(&mut self) {
        if !self.caps.forget {
            self.toast(ToastKind::Error, "this backend cannot forget networks");
            return;
        }
        let Some(net) = self.selected_network() else {
            return;
        };
        if !net.saved {
            self.toast(
                ToastKind::Info,
                format!("{} is not a saved network", net.label()),
            );
            return;
        }
        self.mode = Mode::ConfirmForget {
            ssid: net.ssid.clone(),
        };
    }

    fn reveal_password(&mut self) {
        if !self.caps.reveal_password {
            self.toast(ToastKind::Error, "this backend cannot read stored secrets");
            return;
        }
        let Some((ssid, saved)) = self.selected_network().map(|n| (n.ssid.clone(), n.saved)) else {
            return;
        };
        if !saved {
            self.toast(ToastKind::Info, "no stored passphrase for this network");
            return;
        }
        self.pending_qr = None;
        self.toast(ToastKind::Info, "asking the keystore…");
        self.worker.send(Cmd::RevealPassword(ssid));
    }

    /// Build a shareable QR code. Secured networks need the stored passphrase,
    /// so this reuses the reveal path and renders once it arrives.
    fn show_qr(&mut self) {
        let Some(net) = self.selected_network() else {
            return;
        };
        let (ssid, security, saved, hidden) =
            (net.ssid.clone(), net.security, net.saved, net.is_hidden());

        if !security.needs_password() {
            self.render_qr(ssid, None, security, hidden);
            return;
        }
        if !saved {
            self.toast(
                ToastKind::Error,
                "can only share networks with a stored passphrase",
            );
            return;
        }
        // Ask the keystore; `pending_qr` tells `on_event` to render the code
        // instead of showing the passphrase as text.
        self.pending_qr = Some((security, hidden));
        self.toast(ToastKind::Info, "fetching passphrase for the QR code…");
        self.worker.send(Cmd::RevealPassword(ssid));
    }

    /// Turn a passphrase into a QR overlay.
    fn render_qr(
        &mut self,
        ssid: String,
        password: Option<&str>,
        security: Security,
        hidden: bool,
    ) {
        let payload = qr::payload(&ssid, password, security, hidden);
        match qr::render(&payload) {
            Ok(art) => self.mode = Mode::Qr { ssid, art },
            Err(e) => self.toast(ToastKind::Error, format!("QR failed: {e}")),
        }
    }

    /// Show the notice's steps and, if it has one, open the settings page that
    /// the first step refers to. Opening is best-effort: the steps are written
    /// so they still work if nothing launches.
    fn show_fix(&mut self) {
        let Some(notice) = self.notice.clone() else {
            self.toast(ToastKind::Info, "nothing to fix — everything is working");
            return;
        };
        if let Some(url) = &notice.settings_url
            && let Err(e) = crate::backend::open_url(url)
        {
            self.toast(ToastKind::Error, format!("{e:#}"));
        }
        self.mode = Mode::Fix;
    }

    fn toggle_radio(&mut self) {
        if !self.caps.radio_toggle {
            self.toast(ToastKind::Error, "this backend cannot toggle the radio");
            return;
        }
        let target = !self.status.radio_on;
        self.busy = Some(format!(
            "turning Wi-Fi {}",
            if target { "on" } else { "off" }
        ));
        self.worker.send(Cmd::SetRadio(target));
    }

    fn open_hotspot(&mut self) {
        if !self.caps.hotspot {
            self.toast(
                ToastKind::Error,
                "no scriptable hotspot here: use System Settings → Internet Sharing",
            );
            return;
        }
        self.mode = Mode::Hotspot {
            ssid: format!("{}-hotspot", whoami_ish()),
            password: String::new(),
            field: 0,
        };
    }
}

/// Best-effort short machine/user label for the default hotspot name.
fn whoami_ish() -> String {
    std::env::var("USER")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "wifitui".into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::backend::fake::FakeBackend;
    use crate::backend::{self, WifiBackend};
    use crate::ui::glyphs;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// An app pre-loaded with the fixture snapshot; the worker exists but we
    /// drive state directly so tests stay deterministic.
    pub(crate) fn test_app() -> App {
        let backend = FakeBackend::new();
        let caps = backend.caps();
        let snapshot = backend::snapshot(&backend).unwrap();
        let worker = Worker::spawn(Box::new(FakeBackend::new()));
        let mut app = App::new(
            worker,
            "fixtures".into(),
            "en0".into(),
            caps,
            "catppuccin",
            glyphs::UNICODE,
        );
        app.apply(snapshot);
        app
    }

    #[test]
    fn snapshot_populates_and_marks_the_active_network() {
        let app = test_app();
        assert!(!app.networks.is_empty());
        assert_eq!(app.view.len(), app.networks.len());
        // Active network sorts to the top.
        assert!(app.networks[0].active);
        assert!(app.networks[0].saved);
        assert_eq!(app.status.ssid.as_deref(), Some("Casa do Cesar"));
    }

    #[test]
    fn filtering_narrows_the_view_and_keeps_selection_valid() {
        let mut app = test_app();
        app.on_key(key(KeyCode::Char('G')));
        assert!(app.selected > 0);

        app.on_key(key(KeyCode::Char('/')));
        for c in "toca".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        assert_eq!(app.view.len(), 1);
        assert_eq!(app.selected, 0);
        assert_eq!(app.selected_network().unwrap().ssid, "Toca do Coelho");

        // Esc clears the filter and restores the full list.
        app.on_key(key(KeyCode::Esc));
        assert!(app.filter.is_empty());
        assert_eq!(app.view.len(), app.networks.len());
    }

    #[test]
    fn nearby_list_holds_only_networks_in_range() {
        let app = test_app();
        // The fixture saves three networks, one of which ("wayve-internal") is
        // in range and two of which are not; the nearby list must not invent
        // rows for the out-of-range ones.
        assert_eq!(app.rows.len(), app.networks.len());
        assert!(app.rows.iter().all(|n| n.rssi.is_some()));
        assert!(
            !app.rows
                .iter()
                .any(|n| n.ssid == "Toca do Coelho" && n.rssi.is_none())
        );
    }

    #[test]
    fn saved_view_lists_every_saved_network_in_range_or_not() {
        let mut app = test_app();
        app.on_key(key(KeyCode::Char('S')));
        assert_eq!(app.source, Source::Saved);
        assert_eq!(app.rows.len(), app.saved.len());

        // In-range saved networks keep their live signal...
        let in_range = app.rows.iter().find(|n| n.ssid == "Casa do Cesar").unwrap();
        assert_eq!(in_range.rssi, Some(-38));
        // ...and every row is marked saved, signal or not.
        assert!(app.rows.iter().all(|n| n.saved));

        // Toggling back restores the nearby list.
        app.on_key(key(KeyCode::Char('S')));
        assert_eq!(app.source, Source::Nearby);
        assert_eq!(app.rows.len(), app.networks.len());
    }

    #[test]
    fn saved_view_survives_filtering_and_selection() {
        let mut app = test_app();
        app.on_key(key(KeyCode::Char('S')));
        app.on_key(key(KeyCode::Char('G')));
        app.on_key(key(KeyCode::Char('/')));
        for c in "wayve".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        assert_eq!(app.view.len(), 1);
        assert_eq!(app.selected_network().unwrap().ssid, "wayve-internal");
    }

    #[test]
    fn selection_wraps_both_ways() {
        let mut app = test_app();
        let last = app.view.len() - 1;
        app.on_key(key(KeyCode::Char('k')));
        assert_eq!(app.selected, last);
        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn secured_unsaved_network_prompts_for_a_password() {
        let mut app = test_app();
        let pos = app
            .view
            .iter()
            .position(|&i| app.networks[i].ssid == "TP-Link_1548")
            .unwrap();
        app.selected = pos;
        app.on_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Password { .. }));

        // Typing is masked but captured, and Enter fires the connect.
        for c in "hunter2".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        if let Mode::Password { input, masked, .. } = &app.mode {
            assert_eq!(input, "hunter2");
            assert!(masked);
        } else {
            panic!("expected the password modal");
        }
        app.on_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Normal));
        assert!(app.busy.is_some());
    }

    #[test]
    fn open_network_connects_without_a_prompt() {
        let mut app = test_app();
        let pos = app
            .view
            .iter()
            .position(|&i| app.networks[i].ssid == "Pestana_Guest")
            .unwrap();
        app.selected = pos;
        app.on_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Normal));
        assert!(app.busy.as_deref().unwrap().contains("Pestana_Guest"));
    }

    #[test]
    fn enterprise_networks_are_refused_with_an_explanation() {
        let mut app = test_app();
        let pos = app
            .view
            .iter()
            .position(|&i| app.networks[i].ssid == "wayve-internal")
            .unwrap();
        app.selected = pos;
        app.on_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Normal));
        assert_eq!(app.toast.as_ref().unwrap().kind, ToastKind::Error);
    }

    #[test]
    fn forget_requires_a_saved_network_then_confirms() {
        let mut app = test_app();
        let pos = app
            .view
            .iter()
            .position(|&i| app.networks[i].ssid == "Pestana_Guest")
            .unwrap();
        app.selected = pos;
        app.on_key(key(KeyCode::Char('d')));
        assert!(matches!(app.mode, Mode::Normal));

        let pos = app
            .view
            .iter()
            .position(|&i| app.networks[i].ssid == "Toca do Coelho")
            .unwrap();
        app.selected = pos;
        app.on_key(key(KeyCode::Char('d')));
        assert!(matches!(app.mode, Mode::ConfirmForget { .. }));
        // Anything other than y/Enter cancels.
        app.on_key(key(KeyCode::Char('n')));
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn qr_for_an_open_network_needs_no_passphrase() {
        let mut app = test_app();
        let pos = app
            .view
            .iter()
            .position(|&i| app.networks[i].ssid == "Pestana_Guest")
            .unwrap();
        app.selected = pos;
        app.on_key(key(KeyCode::Char('Q')));
        match &app.mode {
            Mode::Qr { ssid, art } => {
                assert_eq!(ssid, "Pestana_Guest");
                assert!(!art.rows.is_empty());
            }
            _ => panic!("expected the QR overlay"),
        }
        // Any key dismisses.
        app.on_key(key(KeyCode::Char('x')));
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn sort_and_theme_cycle() {
        let mut app = test_app();
        assert_eq!(app.sort, Sort::Signal);
        app.on_key(key(KeyCode::Char('s')));
        assert_eq!(app.sort, Sort::Name);

        let first = app.theme.name;
        app.on_key(key(KeyCode::Char('t')));
        assert_ne!(app.theme.name, first);
    }

    #[test]
    fn hotspot_validates_before_submitting() {
        let mut app = test_app();
        app.on_key(key(KeyCode::Char('H')));
        assert!(matches!(app.mode, Mode::Hotspot { .. }));
        // Too-short passphrase is rejected and the modal stays open.
        app.on_key(key(KeyCode::Tab));
        for c in "short".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        app.on_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Hotspot { .. }));
        assert_eq!(app.toast.as_ref().unwrap().kind, ToastKind::Error);

        for c in "longenough".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        app.on_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn help_and_quit() {
        let mut app = test_app();
        app.on_key(key(KeyCode::Char('?')));
        assert!(matches!(app.mode, Mode::Help));
        app.on_key(key(KeyCode::Char(' ')));
        assert!(matches!(app.mode, Mode::Normal));

        app.on_key(key(KeyCode::Char('q')));
        assert!(app.should_quit);
    }

    #[test]
    fn ctrl_c_quits_from_a_modal() {
        let mut app = test_app();
        app.on_key(key(KeyCode::Char('?')));
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.should_quit);
    }

    #[test]
    fn history_grows_from_status_updates() {
        let mut app = test_app();
        assert_eq!(app.history.len(), 1);
        let snapshot = backend::snapshot(&FakeBackend::new()).unwrap();
        app.apply(snapshot);
        assert_eq!(app.history.len(), 2);
    }
}
