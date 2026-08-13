//! Terminal UI: state (`app`), drawing (`render`) and the background worker.

pub mod app;
pub mod glyphs;
pub mod render;
pub mod theme;
pub mod worker;

use std::time::Duration;

use anyhow::Result;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event};

use app::{App, ToastKind};
use glyphs::Glyphs;
use worker::{Cmd, Worker};

use crate::backend::WifiBackend;

/// One UI frame budget. Short enough that spinners look smooth, long enough
/// that an idle wifitui costs nothing.
const TICK: Duration = Duration::from_millis(100);

pub fn run(
    backend: Box<dyn WifiBackend>,
    theme_name: &str,
    ascii: bool,
    config_warning: Option<String>,
) -> Result<()> {
    let backend_name = backend.name().to_string();
    let iface = backend.iface().to_string();
    let caps = backend.caps();

    let worker = Worker::spawn(backend);
    // Get the first scan moving before the terminal is even set up.
    worker.send(Cmd::Refresh);

    let mut app = App::new(
        worker,
        backend_name,
        iface,
        caps,
        theme_name,
        Glyphs::resolve(ascii),
    );
    if let Some(warning) = config_warning {
        app.toast(ToastKind::Error, warning);
    }

    // `try_init` installs a panic hook that restores the terminal, so a crash
    // can't leave the user with a broken shell.
    let mut terminal = ratatui::try_init()?;
    let result = event_loop(&mut terminal, &mut app);
    ratatui::try_restore()?;
    result
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App) -> Result<()> {
    while !app.should_quit {
        terminal.draw(|frame| render::draw(frame, app))?;

        // Anything that isn't a key press just means "redraw", which the next
        // iteration does anyway.
        if event::poll(TICK)?
            && let Event::Key(key) = event::read()?
        {
            app.on_key(key);
        }

        // Drain the worker before mutating, so the borrow checker stays happy
        // without holding a borrow across `on_event`.
        let mut events = Vec::new();
        while let Some(evt) = app.worker.try_recv() {
            events.push(evt);
        }
        for evt in events {
            app.on_event(evt);
        }

        app.tick();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::app::App;
    use super::render;

    /// Render an app to a fixed-size buffer and return it as text lines.
    fn render_lines(app: &App, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| render::draw(frame, app)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    /// Stand-in for what the macOS backend builds when names are withheld.
    fn test_notice() -> crate::model::Notice {
        crate::model::Notice {
            headline: "macOS is hiding Wi-Fi names because Location Services is turned off"
                .to_string(),
            steps: vec![
                "Press L to open System Settings → Privacy & Security → Location Services"
                    .to_string(),
                "Turn the “Location Services” switch on".to_string(),
                "In the app list below it, turn on Ghostty".to_string(),
            ],
            settings_url: Some("x-apple.systempreferences:test".to_string()),
        }
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// Not a test: prints the fixture screen for README screenshots.
    /// `cargo test print_demo_screen -- --ignored --nocapture`
    #[test]
    #[ignore = "prints a screenshot rather than asserting"]
    fn print_demo_screen() {
        let mut app = super::app::tests::test_app();
        if std::env::var("DEMO_FIX").is_ok() {
            app.notice = Some(test_notice());
            app.mode = super::app::Mode::Fix;
        }
        for line in render_lines(&app, 92, 18) {
            println!("{}", line.trim_end());
        }
    }

    #[test]
    fn main_screen_has_header_list_detail_and_footer() {
        let app = super::app::tests::test_app();
        let lines = render_lines(&app, 100, 24);
        let screen = lines.join("\n");

        // Header: branding, interface, connected network and its address.
        assert!(screen.contains("wifitui"), "{screen}");
        assert!(lines[0].contains("en0"), "{}", lines[0]);
        assert!(lines[1].contains("Casa do Cesar"));
        assert!(lines[1].contains("192.168.1.66"));

        // List and detail panes are both present.
        assert!(screen.contains("NEARBY"));
        assert!(screen.contains("DETAILS"));

        // The selected (and connected) network is the first row, marked.
        let row = lines
            .iter()
            .find(|l| l.contains("Casa do Cesar") && l.contains("▎"))
            .expect("selected row");
        assert!(row.contains("-38 dBm"), "{row}");
        assert!(row.contains("5G"), "{row}");
        assert!(row.contains('★'), "saved marker missing: {row}");

        // Detail pane facts for the selection.
        assert!(screen.contains("WPA2 Personal"));
        assert!(screen.contains("802.11ac"));
        assert!(screen.contains("866 Mbps"));

        // Footer keybar.
        assert!(lines[23].contains("connect"));
        assert!(lines[23].contains("quit"));
    }

    #[test]
    fn narrow_terminals_drop_the_detail_pane() {
        let app = super::app::tests::test_app();
        let screen = render_lines(&app, 60, 20).join("\n");
        assert!(screen.contains("NEARBY"));
        assert!(!screen.contains("DETAILS"));
        // The list still renders its rows in the reduced width.
        assert!(screen.contains("Casa do Cesar"));
    }

    #[test]
    fn unnamed_radios_get_a_readable_label() {
        let app = super::app::tests::test_app();
        let screen = render_lines(&app, 100, 24).join("\n");
        // The fixture's nameless network is on channel 52.
        assert!(screen.contains("(unnamed · ch 52)"), "{screen}");
    }

    #[test]
    fn open_network_is_flagged_in_the_detail_pane() {
        let mut app = super::app::tests::test_app();
        let pos = app
            .view
            .iter()
            .position(|&i| app.networks[i].ssid == "Pestana_Guest")
            .unwrap();
        app.selected = pos;
        let screen = render_lines(&app, 100, 24).join("\n");
        assert!(screen.contains("Open"));
    }

    #[test]
    fn password_modal_masks_input() {
        let mut app = super::app::tests::test_app();
        let pos = app
            .view
            .iter()
            .position(|&i| app.networks[i].ssid == "TP-Link_1548")
            .unwrap();
        app.selected = pos;
        app.on_key(key(KeyCode::Enter));
        for c in "hunter2".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }

        let screen = render_lines(&app, 100, 24).join("\n");
        assert!(screen.contains("Join TP-Link_1548"));
        assert!(screen.contains("•••••••"), "{screen}");
        assert!(!screen.contains("hunter2"));

        // Tab reveals it.
        app.on_key(key(KeyCode::Tab));
        assert!(render_lines(&app, 100, 24).join("\n").contains("hunter2"));
    }

    #[test]
    fn qr_overlay_renders_a_scannable_block() {
        let mut app = super::app::tests::test_app();
        let pos = app
            .view
            .iter()
            .position(|&i| app.networks[i].ssid == "Pestana_Guest")
            .unwrap();
        app.selected = pos;
        app.on_key(key(KeyCode::Char('Q')));

        let lines = render_lines(&app, 100, 40);
        let screen = lines.join("\n");
        assert!(screen.contains("Share Pestana_Guest"));
        assert!(screen.contains("scan to join"));
        // Half-block glyphs are the QR itself.
        assert!(
            lines.iter().any(|l| l.contains('█') || l.contains('▀')),
            "no QR modules drawn"
        );
    }

    #[test]
    fn help_overlay_lists_the_keys_and_backend() {
        let mut app = super::app::tests::test_app();
        app.on_key(key(KeyCode::Char('?')));
        let screen = render_lines(&app, 100, 30).join("\n");
        assert!(screen.contains("Keys"));
        assert!(screen.contains("cycle theme"));
        assert!(screen.contains("fixtures"));
    }

    #[test]
    fn first_frame_does_not_claim_the_radio_is_off() {
        // Before any snapshot arrives the status struct is all defaults, and
        // `radio_on: false` must not be reported as fact.
        let mut app = super::app::tests::test_app();
        app.loaded = false;
        app.status = Default::default();
        app.networks.clear();
        app.view.clear();
        let screen = render_lines(&app, 100, 24).join("\n");
        assert!(screen.contains("reading interface"));
        assert!(!screen.contains("Wi-Fi is off"));
        assert!(screen.contains("scanning"));
    }

    #[test]
    fn withheld_names_show_a_banner_and_no_redacted_placeholder() {
        let mut app = super::app::tests::test_app();
        // Simulate macOS without Location Services: associated, no name, and a
        // list of unnamed radios.
        app.notice = Some(test_notice());
        app.status.ssid = None;
        app.status.bssid = None;
        app.status.associated = true;
        for net in &mut app.networks {
            net.ssid.clear();
        }
        app.rows = app.networks.clone();
        let screen = render_lines(&app, 100, 24).join("\n");

        assert!(
            screen.contains("Location Services is turned off"),
            "{screen}"
        );
        // The banner must advertise the way out, not just the problem.
        assert!(screen.contains("details"), "{screen}");
        assert!(screen.contains("name hidden by macOS"), "{screen}");
        assert!(!screen.contains("not connected"));
        // The OS placeholder must never reach the screen.
        assert!(!screen.contains("<redacted>"));
    }

    #[test]
    fn fix_overlay_spells_out_numbered_steps() {
        let mut app = super::app::tests::test_app();
        app.notice = Some(test_notice());
        // Set the mode directly: pressing L would really open System Settings.
        app.mode = super::app::Mode::Fix;
        let screen = render_lines(&app, 100, 30).join("\n");

        assert!(screen.contains("Why names are hidden"), "{screen}");
        assert!(
            screen.contains("1. Press L to open System Settings"),
            "{screen}"
        );
        assert!(screen.contains("2. Turn the"), "{screen}");
        assert!(screen.contains("3. In the app list"), "{screen}");
        assert!(screen.contains("hide this banner"));
    }

    #[test]
    fn fix_key_without_a_notice_does_nothing_drastic() {
        // The fixture backend reports no notice, so L must not open anything.
        let mut app = super::app::tests::test_app();
        assert!(app.notice.is_none());
        app.on_key(key(KeyCode::Char('L')));
        assert!(matches!(app.mode, super::app::Mode::Normal));
    }

    #[test]
    fn banner_can_be_dismissed_for_the_session() {
        let mut app = super::app::tests::test_app();
        app.notice = Some(test_notice());
        assert!(app.banner().is_some());
        assert!(
            render_lines(&app, 100, 24)
                .join("\n")
                .contains("Location Services")
        );

        app.mode = super::app::Mode::Fix;
        app.on_key(key(KeyCode::Char('x')));
        assert!(app.banner().is_none());
        // The notice itself is kept so `?` can still explain it.
        assert!(app.notice.is_some());

        let screen = render_lines(&app, 100, 24).join("\n");
        assert!(!screen.contains("Location Services is off"));
        assert!(screen.contains("NEARBY"));
    }

    #[test]
    fn saved_view_is_labelled_and_separate() {
        let mut app = super::app::tests::test_app();
        let nearby = render_lines(&app, 100, 24).join("\n");
        assert!(nearby.contains("NEARBY"));
        // An out-of-range saved network is absent from the nearby list...
        assert!(
            !nearby.contains("Toca do Coelho")
                || app.networks.iter().any(|n| n.ssid == "Toca do Coelho")
        );

        app.on_key(key(KeyCode::Char('S')));
        let saved = render_lines(&app, 100, 24).join("\n");
        assert!(saved.contains("SAVED"));
        assert!(saved.contains("wayve-internal"), "{saved}");
    }

    #[test]
    fn radio_off_state_is_obvious_and_offers_the_fix() {
        let mut app = super::app::tests::test_app();
        app.status.radio_on = false;
        app.networks.clear();
        app.view.clear();
        app.busy = None;
        let screen = render_lines(&app, 100, 24).join("\n");
        assert!(screen.contains("Wi-Fi is off"));
        assert!(screen.contains("press w to turn it on"));
    }

    #[test]
    fn filter_mode_takes_over_the_footer() {
        let mut app = super::app::tests::test_app();
        app.on_key(key(KeyCode::Char('/')));
        for c in "casa".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        let lines = render_lines(&app, 100, 24);
        assert!(lines[23].contains("filter"));
        assert!(lines[23].contains("casa"));
    }

    #[test]
    fn toasts_float_over_the_list() {
        let mut app = super::app::tests::test_app();
        app.toast(super::ToastKind::Error, "authentication failed");
        let screen = render_lines(&app, 100, 24).join("\n");
        assert!(screen.contains("authentication failed"));
    }

    #[test]
    fn tiny_terminals_do_not_panic() {
        let app = super::app::tests::test_app();
        for (w, h) in [(20, 5), (30, 8), (1, 1), (200, 60)] {
            let _ = render_lines(&app, w, h);
        }
    }

    #[test]
    fn every_theme_renders() {
        let mut app = super::app::tests::test_app();
        for _ in 0..super::theme::ALL.len() {
            app.on_key(key(KeyCode::Char('t')));
            let screen = render_lines(&app, 100, 24).join("\n");
            assert!(screen.contains("NEARBY"));
        }
    }
}
