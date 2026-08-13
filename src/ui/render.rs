//! All drawing. Pure function of `&App` -> frame, so the snapshot tests can
//! render any state against a `TestBackend` without a terminal.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Sparkline};
use unicode_width::UnicodeWidthStr;

use super::app::{App, Mode, ToastKind};
use super::theme::Theme;
use crate::model::{Network, Quality, Security, signal_percent};

/// Below this width the detail pane is dropped and the list gets everything.
const DETAIL_MIN_TOTAL_WIDTH: u16 = 84;
const DETAIL_WIDTH: u16 = 44;

pub fn draw(frame: &mut Frame, app: &App) {
    let theme = &app.theme;
    let area = frame.area();

    // Paint the background first so themes work on terminals with a different
    // default background.
    frame.render_widget(Block::new().style(Style::new().bg(theme.bg)), area);

    // The notice only takes a row when there is one to show.
    let notice_height = u16::from(app.banner().is_some());
    let [header_area, notice_area, body_area, footer_area] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(notice_height),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_header(frame, app, header_area);
    if let Some(notice) = app.banner() {
        // Persistent, not a toast: this is a standing limitation the user can
        // fix, and it explains a screen full of unnamed networks.
        frame.render_widget(
            Paragraph::new(pad_between(
                vec![
                    Span::styled(
                        format!(" {} ", app.glyphs.open),
                        Style::new().fg(theme.warn),
                    ),
                    Span::styled(
                        fit(
                            &notice.headline,
                            notice_area.width.saturating_sub(20) as usize,
                        ),
                        Style::new().fg(theme.warn),
                    ),
                ],
                vec![
                    Span::styled(
                        "L",
                        Style::new()
                            .fg(theme.bg)
                            .bg(theme.warn)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" details ", Style::new().fg(theme.warn)),
                ],
                notice_area.width as usize,
            ))
            .style(Style::new().bg(theme.panel)),
            notice_area,
        );
    }

    if area.width >= DETAIL_MIN_TOTAL_WIDTH {
        let [list_area, side_area] =
            Layout::horizontal([Constraint::Min(30), Constraint::Length(DETAIL_WIDTH)])
                .areas(body_area);
        draw_list(frame, app, list_area);
        if app.show_diagnostics {
            let [detail_area, diag_area] =
                Layout::vertical([Constraint::Min(6), Constraint::Length(7)]).areas(side_area);
            draw_detail(frame, app, detail_area);
            draw_diagnostics(frame, app, diag_area);
        } else {
            draw_detail(frame, app, side_area);
        }
    } else {
        draw_list(frame, app, body_area);
    }

    draw_footer(frame, app, footer_area);
    draw_modal(frame, app, area);
    draw_toast(frame, app, area);
}

// ---------------------------------------------------------------- header

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let g = &app.glyphs;

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme.border))
        .style(Style::new().bg(theme.bg))
        .title_top(
            Line::from(vec![
                Span::styled(
                    format!(" {} wifitui ", g.wifi),
                    Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("v{} ", env!("CARGO_PKG_VERSION")),
                    Style::new().fg(theme.dim),
                ),
            ])
            .left_aligned(),
        )
        .title_top(
            Line::from(Span::styled(
                format!(" {} ", app.iface),
                Style::new().fg(theme.accent_alt),
            ))
            .right_aligned(),
        );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut left: Vec<Span> = Vec::new();
    if !app.loaded {
        left.push(Span::styled(
            "reading interface…",
            Style::new().fg(theme.dim),
        ));
    } else if !app.status.radio_on {
        left.push(Span::styled(
            format!("{} Wi-Fi is off", g.cross),
            Style::new().fg(theme.bad).add_modifier(Modifier::BOLD),
        ));
    } else if app.status.connected() {
        left.push(Span::styled(
            format!("{} ", g.check),
            Style::new().fg(theme.good),
        ));
        if app.status.unnamed_connection() {
            // macOS withheld the name; say so rather than showing its
            // `<redacted>` placeholder or claiming we're offline.
            left.push(Span::styled(
                "connected · name hidden by macOS",
                Style::new().fg(theme.dim).add_modifier(Modifier::ITALIC),
            ));
        } else if let Some(ssid) = &app.status.ssid {
            left.push(Span::styled(
                ssid.clone(),
                Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
            ));
        }
        if let Some(rssi) = app.status.rssi {
            let quality = Quality::from_rssi(rssi);
            left.push(separator(theme));
            left.push(Span::styled(
                g.signal_bars(quality.bars()),
                Style::new().fg(theme.signal(quality)),
            ));
            left.push(Span::styled(
                format!(" {rssi} dBm"),
                Style::new().fg(theme.signal(quality)),
            ));
        }
    } else {
        left.push(Span::styled("not connected", Style::new().fg(theme.dim)));
    }

    let mut right: Vec<Span> = Vec::new();
    if let Some(band) = app.status.band {
        right.push(Span::styled(
            format!(" {} ", band.short()),
            Style::new().fg(theme.bg).bg(theme.band(band)),
        ));
    }
    if let Some(channel) = app.status.channel {
        right.push(Span::styled(
            format!(" ch{channel}"),
            Style::new().fg(theme.dim),
        ));
    }
    if let Some(rate) = app.status.tx_rate_mbps {
        right.push(separator(theme));
        right.push(Span::styled(
            format!("{rate} Mbps"),
            Style::new().fg(theme.text),
        ));
    }
    if let Some(ip) = &app.status.ip {
        right.push(separator(theme));
        right.push(Span::styled(ip.clone(), Style::new().fg(theme.accent_alt)));
    }
    if let Some(busy) = &app.busy {
        right.push(separator(theme));
        right.push(Span::styled(
            format!("{} {busy}", g.spinner_frame(app.tick / 2)),
            Style::new().fg(theme.accent),
        ));
    }

    frame.render_widget(
        Paragraph::new(pad_between(left, right, inner.width as usize)),
        inner,
    );
}

// ------------------------------------------------------------------ list

fn draw_list(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let g = &app.glyphs;

    let mut title_bottom = vec![Span::styled(
        format!(" sort: {} ", app.sort.label()),
        Style::new().fg(theme.dim),
    )];
    if !app.filter.is_empty() {
        title_bottom.push(Span::styled(
            format!("filter: {} ", app.filter),
            Style::new().fg(theme.warn),
        ));
    }

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme.border))
        .style(Style::new().bg(theme.bg))
        .padding(Padding::horizontal(1))
        .title_top(
            Line::from(vec![
                Span::styled(
                    format!(" {} ", app.source.label()),
                    Style::new()
                        .fg(theme.accent_alt)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{} ", app.view.len()), Style::new().fg(theme.dim)),
            ])
            .left_aligned(),
        )
        .title_bottom(Line::from(title_bottom).right_aligned());

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if app.view.is_empty() {
        let message = if app.busy.is_some() || !app.loaded {
            format!("{} scanning…", g.spinner_frame(app.tick / 2))
        } else if !app.status.radio_on {
            "Wi-Fi is off — press w to turn it on".into()
        } else if !app.filter.is_empty() {
            format!("nothing matches “{}”", app.filter)
        } else {
            "no networks found".into()
        };
        frame.render_widget(
            Paragraph::new(Line::styled(message, Style::new().fg(theme.dim)))
                .alignment(Alignment::Center),
            inner,
        );
        return;
    }

    let height = inner.height as usize;
    let offset = scroll_offset(app.selected, app.view.len(), height);
    let rows: Vec<Line> = app
        .view
        .iter()
        .enumerate()
        .skip(offset)
        .take(height)
        .map(|(index, &net_index)| {
            network_row(
                &app.rows[net_index],
                index == app.selected,
                inner.width as usize,
                app,
            )
        })
        .collect();

    frame.render_widget(Paragraph::new(rows), inner);
}

/// Keep the selected row inside the window, scrolling only when it would fall
/// off the edge.
fn scroll_offset(selected: usize, total: usize, height: usize) -> usize {
    if height == 0 || total <= height {
        return 0;
    }
    let max_offset = total - height;
    // Aim to keep two rows of context below the cursor.
    selected
        .saturating_sub(height.saturating_sub(2))
        .min(max_offset)
}

fn network_row<'a>(net: &Network, selected: bool, width: usize, app: &App) -> Line<'a> {
    let theme = &app.theme;
    let g = &app.glyphs;

    // marker + gap + bars(5) + gap + "-38 dBm"(8) + gap + badges(4) + gap + band(4).
    // Widths are display columns, not chars: the lock emoji is two cells wide.
    let fixed = 1 + 1 + 5 + 1 + 8 + 1 + 4 + 1 + 4;
    let ssid_width = width.saturating_sub(fixed).max(6);

    let ssid_style = if net.active {
        Style::new().fg(theme.good).add_modifier(Modifier::BOLD)
    } else if selected {
        Style::new().fg(theme.text).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(theme.text)
    };

    let mut badges = String::new();
    if net.saved {
        badges.push_str(g.saved);
    }
    badges.push_str(match net.security {
        Security::Open => g.open,
        Security::Owe => g.lock,
        Security::Wpa3 => g.lock_strong,
        Security::Enterprise => g.enterprise,
        _ => g.lock,
    });

    let spans = vec![
        Span::styled(
            if selected { g.marker } else { " " },
            Style::new().fg(theme.accent),
        ),
        Span::raw(" "),
        Span::styled(
            g.signal_bars(net.quality().map_or(0, Quality::bars)),
            Style::new().fg(signal_colour(net.rssi, theme)),
        ),
        Span::raw(" "),
        Span::styled(
            match net.rssi {
                Some(rssi) => format!("{rssi:>4} dBm"),
                None => "   ? dBm".to_string(),
            },
            Style::new().fg(theme.dim),
        ),
        Span::raw(" "),
        Span::styled(fit(&net.label(), ssid_width), ssid_style),
        Span::styled(
            fit(&badges, 4),
            Style::new().fg(theme.security(net.security)),
        ),
        Span::raw(" "),
        Span::styled(
            fit(net.band.short(), 4),
            Style::new().fg(theme.band(net.band)),
        ),
    ];

    let mut line = Line::from(spans);
    if selected {
        line = line.style(Style::new().bg(theme.sel_bg));
    }
    line
}

// ---------------------------------------------------------------- detail

fn draw_detail(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let g = &app.glyphs;

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme.border))
        .style(Style::new().bg(theme.bg))
        .padding(Padding::horizontal(1))
        .title_top(
            Line::from(Span::styled(
                " DETAILS ",
                Style::new()
                    .fg(theme.accent_alt)
                    .add_modifier(Modifier::BOLD),
            ))
            .left_aligned(),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some(net) = app.selected_network() else {
        return;
    };
    if inner.height < 4 {
        return;
    }

    let [name_area, meter_area, rest_area] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .areas(inner);

    frame.render_widget(
        Paragraph::new(vec![
            Line::styled(
                fit(&net.label(), inner.width as usize),
                Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Line::from(vec![
                Span::styled(
                    g.signal_bars(net.quality().map_or(0, Quality::bars)),
                    Style::new().fg(signal_colour(net.rssi, theme)),
                ),
                Span::styled(
                    match net.rssi {
                        Some(rssi) => format!("  {rssi} dBm  "),
                        None => "  signal unknown  ".to_string(),
                    },
                    Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    net.quality().map_or("", Quality::label),
                    Style::new().fg(theme.dim),
                ),
            ]),
        ]),
        name_area,
    );

    // The connected network gets a live history graph; everything else gets a
    // static meter of its current strength.
    if net.active && app.history.len() > 1 {
        frame.render_widget(
            Sparkline::default()
                .data(app.history.iter().copied().collect::<Vec<u64>>())
                .max(100)
                .style(Style::new().fg(signal_colour(net.rssi, theme)).bg(theme.bg)),
            meter_area,
        );
    } else if let Some(rssi) = net.rssi {
        frame.render_widget(
            Paragraph::new(meter(
                signal_percent(rssi),
                meter_area.width as usize,
                theme,
                Quality::from_rssi(rssi),
            )),
            meter_area,
        );
    }

    let mut rows: Vec<Line> = Vec::new();
    rows.push(Line::raw(""));
    rows.push(kv("Band", net.band.label(), theme));
    rows.push(kv(
        "Channel",
        &match net.width_mhz {
            Some(width) => format!("{} · {} MHz", net.channel, width),
            None => net.channel.to_string(),
        },
        theme,
    ));
    rows.push(Line::from(vec![
        Span::styled(format!("{:<9}", "Security"), Style::new().fg(theme.dim)),
        Span::styled(
            net.security.label(),
            Style::new().fg(theme.security(net.security)),
        ),
    ]));
    if let Some(phy) = &net.phy {
        rows.push(kv("PHY", phy, theme));
    }
    if let Some(snr) = net.snr() {
        rows.push(kv("SNR", &format!("{snr} dB"), theme));
    }
    if let Some(bssid) = &net.bssid {
        rows.push(kv("BSSID", bssid, theme));
    }
    if net.bss_count > 1 {
        rows.push(kv(
            "Radios",
            &format!("{} access points", net.bss_count),
            theme,
        ));
    }
    rows.push(Line::from(vec![
        Span::styled(format!("{:<9}", "Saved"), Style::new().fg(theme.dim)),
        if net.saved {
            Span::styled(format!("{} yes", g.saved), Style::new().fg(theme.warn))
        } else {
            Span::styled("no", Style::new().fg(theme.dim))
        },
    ]));

    if net.active {
        rows.push(Line::raw(""));
        rows.push(Line::styled(
            "— this connection —",
            Style::new().fg(theme.dim),
        ));
        if let Some(rate) = app.status.tx_rate_mbps {
            rows.push(kv("Rate", &format!("{rate} Mbps"), theme));
        }
        if let Some(ip) = &app.status.ip {
            rows.push(kv("IP", ip, theme));
        }
        if let Some(mac) = &app.status.mac {
            rows.push(kv("MAC", mac, theme));
        }
    }

    frame.render_widget(Paragraph::new(rows), rest_area);
}

fn draw_diagnostics(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let g = &app.glyphs;

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme.border))
        .style(Style::new().bg(theme.bg))
        .padding(Padding::horizontal(1))
        .title_top(
            Line::from(Span::styled(
                " DIAGNOSTICS ",
                Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
            ))
            .left_aligned(),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = match &app.diagnostics {
        None => vec![Line::styled(
            format!("{} probing the network…", g.spinner_frame(app.tick / 2)),
            Style::new().fg(theme.dim),
        )],
        Some(report) => {
            let mut rows = vec![kv(
                "Gateway",
                report.gateway.as_deref().unwrap_or("none"),
                theme,
            )];
            rows.push(kv(
                "Latency",
                &match report.gateway_ms {
                    Some(ms) => format!("{ms:.1} ms"),
                    None => "unreachable".into(),
                },
                theme,
            ));
            rows.push(kv(
                "DNS",
                &match report.dns_ms {
                    Some(ms) => format!("{ms:.0} ms"),
                    None => "failed".into(),
                },
                theme,
            ));
            let (label, colour) = match report.captive_portal {
                Some(true) => ("captive portal", theme.warn),
                Some(false) => ("reachable", theme.good),
                None => ("unreachable", theme.bad),
            };
            rows.push(Line::from(vec![
                Span::styled(format!("{:<9}", "Internet"), Style::new().fg(theme.dim)),
                Span::styled(label, Style::new().fg(colour)),
            ]));
            rows
        }
    };

    frame.render_widget(Paragraph::new(rows), inner);
}

// ---------------------------------------------------------------- footer

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;

    if matches!(app.mode, Mode::Filter) {
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(" filter ", Style::new().fg(theme.bg).bg(theme.warn)),
                Span::raw(" "),
                Span::styled(
                    app.filter.clone(),
                    Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
                Span::styled("▌", Style::new().fg(theme.accent)),
                Span::styled("   enter: keep · esc: clear", Style::new().fg(theme.dim)),
            ]))
            .style(Style::new().bg(theme.panel)),
            area,
        );
        return;
    }

    // Keys in priority order; help and quit are always shown, the rest drop off
    // from the least important end when the terminal is narrow.
    const OPTIONAL: &[(&str, &str)] = &[
        ("↑↓", "move"),
        ("⏎", "connect"),
        ("d", "forget"),
        ("p", "password"),
        ("Q", "share"),
        ("S", "saved"),
        ("r", "rescan"),
        ("/", "filter"),
        ("s", "sort"),
        ("t", "theme"),
        ("w", "radio"),
        ("i", "diag"),
    ];
    const ESSENTIAL: &[(&str, &str)] = &[("?", "help"), ("q", "quit")];

    let entry_width = |(key, label): &(&str, &str)| key.width() + 1 + label.width() + 3;
    let mut reserved: usize = ESSENTIAL.iter().map(entry_width).sum();
    if app.banner().is_some() {
        reserved += entry_width(&("L", "why"));
    }
    let budget = (area.width as usize).saturating_sub(reserved + 1);

    let mut shown: Vec<&(&str, &str)> = Vec::new();
    let mut used = 0;
    for entry in OPTIONAL {
        let w = entry_width(entry);
        if used + w > budget {
            break;
        }
        used += w;
        shown.push(entry);
    }
    shown.extend(ESSENTIAL);

    let mut spans = vec![Span::raw(" ")];
    if app.banner().is_some() {
        // Worth a permanent slot in the keybar while the banner is up.
        spans.push(Span::styled(
            "L",
            Style::new().fg(theme.warn).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(" why", Style::new().fg(theme.warn)));
        spans.push(Span::styled(" · ", Style::new().fg(theme.border)));
    }
    for (i, (key, label)) in shown.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" · ", Style::new().fg(theme.border)));
        }
        spans.push(Span::styled(
            *key,
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(" {label}"),
            Style::new().fg(theme.dim),
        ));
    }

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::new().bg(theme.panel)),
        area,
    );
}

// ---------------------------------------------------------------- modals

fn draw_modal(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let g = &app.glyphs;

    match &app.mode {
        Mode::Normal | Mode::Filter => {}
        Mode::Password {
            ssid,
            input,
            masked,
        } => {
            let shown = if *masked {
                "•".repeat(input.chars().count())
            } else {
                input.clone()
            };
            let body = vec![
                Line::from(vec![
                    Span::styled("passphrase ", Style::new().fg(theme.dim)),
                    Span::styled(
                        shown,
                        Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("▌", Style::new().fg(theme.accent)),
                ]),
                Line::raw(""),
                hint("tab: reveal · enter: join · esc: cancel", theme),
            ];
            popup(
                frame,
                area,
                &format!(" Join {ssid} "),
                body,
                theme,
                theme.accent,
            );
        }
        Mode::ConfirmForget { ssid } => {
            let body = vec![
                Line::from(vec![
                    Span::styled("Forget ", Style::new().fg(theme.text)),
                    Span::styled(
                        ssid.clone(),
                        Style::new().fg(theme.warn).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("?", Style::new().fg(theme.text)),
                ]),
                Line::raw(""),
                hint("y: forget · any other key: cancel", theme),
            ];
            popup(frame, area, " Forget network ", body, theme, theme.warn);
        }
        Mode::Revealed { ssid, password } => {
            let body = vec![
                Line::from(vec![
                    Span::styled("passphrase ", Style::new().fg(theme.dim)),
                    Span::styled(
                        password.clone(),
                        Style::new().fg(theme.good).add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::raw(""),
                hint("any key to close", theme),
            ];
            popup(frame, area, &format!(" {ssid} "), body, theme, theme.good);
        }
        Mode::Hotspot {
            ssid,
            password,
            field,
        } => {
            let body = vec![
                field_line("name", ssid, *field == 0, theme),
                field_line("password", password, *field == 1, theme),
                Line::raw(""),
                hint("tab: switch · enter: start · esc: cancel", theme),
            ];
            popup(frame, area, " Start hotspot ", body, theme, theme.accent);
        }
        Mode::Qr { ssid, art } => {
            // Dark modules on a light background: inverted codes defeat a lot
            // of scanners.
            let style = Style::new().fg(Color::Black).bg(Color::White);
            let mut body: Vec<Line> = art
                .rows
                .iter()
                .map(|row| Line::styled(row.clone(), style))
                .collect();
            body.push(Line::raw(""));
            body.push(hint("scan to join · any key to close", theme));
            popup(
                frame,
                area,
                &format!(" Share {ssid} "),
                body,
                theme,
                theme.accent_alt,
            );
        }
        Mode::Fix => {
            let mut body: Vec<Line> = Vec::new();
            match &app.notice {
                None => body.push(Line::styled(
                    "Nothing to fix.".to_string(),
                    Style::new().fg(theme.text),
                )),
                Some(notice) => {
                    for chunk in wrap(&notice.headline, 62) {
                        body.push(Line::styled(
                            chunk,
                            Style::new().fg(theme.warn).add_modifier(Modifier::BOLD),
                        ));
                    }
                    body.push(Line::raw(""));
                    for (i, step) in notice.steps.iter().enumerate() {
                        let mut first = true;
                        // Wrapped continuation lines stay indented under their number.
                        for chunk in wrap(step, 58) {
                            body.push(Line::from(vec![
                                Span::styled(
                                    if first {
                                        format!("{}. ", i + 1)
                                    } else {
                                        "   ".to_string()
                                    },
                                    Style::new().fg(theme.accent),
                                ),
                                Span::styled(chunk, Style::new().fg(theme.text)),
                            ]));
                            first = false;
                        }
                    }
                    if notice.settings_url.is_some() {
                        body.push(Line::raw(""));
                        body.push(hint(
                            "System Settings should now be open on that page",
                            theme,
                        ));
                    }
                }
            }
            body.push(Line::raw(""));
            body.push(hint("x: hide this banner · any other key: close", theme));
            popup(
                frame,
                area,
                " Why names are hidden ",
                body,
                theme,
                theme.warn,
            );
        }
        Mode::Help => {
            let mut body = vec![
                Line::from(vec![
                    Span::styled("backend  ", Style::new().fg(theme.dim)),
                    Span::styled(app.backend_name.clone(), Style::new().fg(theme.text)),
                ]),
                Line::from(vec![
                    Span::styled("theme    ", Style::new().fg(theme.dim)),
                    Span::styled(app.theme.name, Style::new().fg(theme.accent)),
                ]),
                Line::raw(""),
            ];
            for (key, description) in [
                ("j / k / ↑ ↓", "move (wraps around)"),
                ("g / G", "first / last network"),
                ("enter", "connect to the selected network"),
                ("d", "forget a saved network"),
                ("p", "reveal the stored passphrase"),
                ("Q", "show a QR code to share the network"),
                ("S", "switch between nearby and saved networks"),
                ("r", "rescan now"),
                ("/", "filter by name"),
                ("s", "cycle sort: signal / name / band"),
                ("t", "cycle theme"),
                ("w", "turn the radio on or off"),
                ("H", "start a hotspot"),
                ("i", "toggle diagnostics"),
                ("q / esc", "quit"),
            ] {
                body.push(Line::from(vec![
                    Span::styled(
                        format!("{key:<12}"),
                        Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(description, Style::new().fg(theme.text)),
                ]));
            }
            if let Some(notice) = &app.notice {
                body.push(Line::raw(""));
                for chunk in wrap(&notice.headline, 58) {
                    body.push(Line::styled(chunk, Style::new().fg(theme.warn)));
                }
                body.push(Line::styled(
                    "press L for the details",
                    Style::new().fg(theme.accent),
                ));
            }
            body.push(Line::raw(""));
            body.push(hint(&format!("{} any key to close", g.bullet), theme));
            popup(frame, area, " Keys ", body, theme, theme.accent);
        }
    }
}

fn field_line<'a>(label: &'a str, value: &str, focused: bool, theme: &Theme) -> Line<'a> {
    let mut spans = vec![
        Span::styled(
            format!("{label:<9}"),
            Style::new().fg(if focused { theme.accent } else { theme.dim }),
        ),
        Span::styled(
            value.to_string(),
            Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
        ),
    ];
    if focused {
        spans.push(Span::styled("▌", Style::new().fg(theme.accent)));
    }
    Line::from(spans)
}

fn popup(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    body: Vec<Line<'static>>,
    theme: &Theme,
    accent: Color,
) {
    let content_width = body
        .iter()
        .map(|line| line.width())
        .chain(std::iter::once(title.width()))
        .max()
        .unwrap_or(20);
    let width = (content_width as u16 + 4)
        .min(area.width.saturating_sub(2))
        .max(24);
    let height = (body.len() as u16 + 2)
        .min(area.height.saturating_sub(2))
        .max(3);
    let rect = centered(area, width, height);

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(accent))
        .style(Style::new().bg(theme.panel))
        .padding(Padding::horizontal(1))
        .title_top(
            Line::from(Span::styled(
                title.to_string(),
                Style::new().fg(accent).add_modifier(Modifier::BOLD),
            ))
            .centered(),
        );

    frame.render_widget(Clear, rect);
    frame.render_widget(Paragraph::new(body).block(block), rect);
}

fn draw_toast(frame: &mut Frame, app: &App, area: Rect) {
    let Some(toast) = &app.toast else {
        return;
    };
    let theme = &app.theme;
    let (colour, icon) = match toast.kind {
        ToastKind::Info => (theme.accent_alt, app.glyphs.bullet),
        ToastKind::Success => (theme.good, app.glyphs.check),
        ToastKind::Error => (theme.bad, app.glyphs.cross),
    };

    let max_width = area.width.saturating_sub(4).max(20);
    let text = fit(&toast.text, max_width.saturating_sub(6) as usize);
    let width = (text.width() as u16 + 6).min(max_width);
    let height = 3;
    // Bottom-right, clear of the footer.
    let rect = Rect {
        x: area.x + area.width.saturating_sub(width + 1),
        y: area.y + area.height.saturating_sub(height + 1),
        width,
        height,
    };

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(colour))
        .style(Style::new().bg(theme.panel));

    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!("{icon} "), Style::new().fg(colour)),
            Span::styled(text, Style::new().fg(theme.text)),
        ]))
        .block(block),
        rect,
    );
}

// --------------------------------------------------------------- helpers

/// Break text into lines of at most `width` columns, on word boundaries.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if !current.is_empty() && current.width() + 1 + word.width() > width {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Signal colour, dimmed when the platform couldn't tell us the strength.
fn signal_colour(rssi: Option<i32>, theme: &Theme) -> Color {
    match rssi {
        Some(rssi) => theme.signal(Quality::from_rssi(rssi)),
        None => theme.border,
    }
}

fn separator(theme: &Theme) -> Span<'static> {
    Span::styled(" · ", Style::new().fg(theme.border))
}

fn hint(text: &str, theme: &Theme) -> Line<'static> {
    Line::styled(text.to_string(), Style::new().fg(theme.dim))
}

fn kv(label: &str, value: &str, theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label:<9}"), Style::new().fg(theme.dim)),
        Span::styled(value.to_string(), Style::new().fg(theme.text)),
    ])
}

/// A filled bar meter, e.g. `████████░░░░░░` for 55%.
fn meter(percent: u16, width: usize, theme: &Theme, quality: Quality) -> Line<'static> {
    if width == 0 {
        return Line::raw("");
    }
    let filled = (percent as usize * width).div_ceil(100).min(width);
    Line::from(vec![
        Span::styled("█".repeat(filled), Style::new().fg(theme.signal(quality))),
        Span::styled("░".repeat(width - filled), Style::new().fg(theme.border)),
    ])
}

/// Truncate to a display width, with an ellipsis when something was cut, and
/// pad to exactly `width` so columns line up.
fn fit(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.width() <= width {
        return format!("{text}{}", " ".repeat(width - text.width()));
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.to_string().width();
        if used + w > width.saturating_sub(1) {
            break;
        }
        out.push(c);
        used += w;
    }
    out.push('…');
    used += 1;
    out.push_str(&" ".repeat(width.saturating_sub(used)));
    out
}

/// Left spans, then right spans pushed against the right edge.
fn pad_between(left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let used: usize = left.iter().chain(right.iter()).map(|s| s.width()).sum();
    let mut spans = left;
    spans.push(Span::raw(" ".repeat(width.saturating_sub(used))));
    spans.extend(right);
    Line::from(spans)
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width: width.min(area.width),
        height: height.min(area.height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_pads_and_truncates_to_exact_width() {
        assert_eq!(fit("abc", 6), "abc   ");
        assert_eq!(fit("abcdefgh", 4), "abc…");
        assert_eq!(fit("", 3), "   ");
        assert_eq!(fit("abc", 0), "");
    }

    #[test]
    fn fit_respects_wide_characters() {
        // Each CJK glyph is two cells wide.
        assert_eq!(fit("日本語", 6).width(), 6);
        assert_eq!(fit("日本語ネット", 6).width(), 6);
    }

    #[test]
    fn meter_never_overflows_its_width() {
        for percent in [0, 1, 50, 99, 100] {
            let line = meter(percent, 10, &crate::ui::theme::CATPPUCCIN, Quality::Good);
            assert_eq!(line.width(), 10, "percent {percent}");
        }
    }

    #[test]
    fn scroll_offset_keeps_selection_visible() {
        // Everything fits: no scrolling.
        assert_eq!(scroll_offset(4, 5, 10), 0);
        // Selection near the end pins to the maximum offset.
        assert_eq!(scroll_offset(19, 20, 5), 15);
        // Selection at the top never scrolls past zero.
        assert_eq!(scroll_offset(0, 20, 5), 0);
    }

    #[test]
    fn wrap_breaks_on_words_and_respects_width() {
        let wrapped = wrap(
            "enable Location Services for your terminal for complete scans",
            20,
        );
        assert!(wrapped.iter().all(|l| l.width() <= 20), "{wrapped:?}");
        assert_eq!(
            wrapped.join(" "),
            "enable Location Services for your terminal for complete scans"
        );
        // A single over-long word still gets its own line rather than vanishing.
        assert_eq!(
            wrap("supercalifragilistic", 5),
            vec!["supercalifragilistic"]
        );
    }

    #[test]
    fn pad_between_fills_the_width() {
        let line = pad_between(vec![Span::raw("left")], vec![Span::raw("right")], 20);
        assert_eq!(line.width(), 20);
    }
}
