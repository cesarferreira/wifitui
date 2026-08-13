<div align="center">
  <h1>wifitui</h1>

  <p><strong>Beautiful cross-platform Wi-Fi TUI</strong></p>

  <p>
    <img alt="License" src="https://img.shields.io/badge/license-MIT-green">
    <img alt="Rust" src="https://img.shields.io/badge/rust-1.88%2B-orange">
    <img alt="Edition" src="https://img.shields.io/badge/edition-2024-blue">
    <a href="https://crates.io/crates/wifitui"><img alt="crates.io" src="https://img.shields.io/crates/v/wifitui.svg"></a>
  </p>

  <p>
    <a href="#install">Install</a>
    &nbsp;·&nbsp;
    <a href="#quickstart">Quickstart</a>
    &nbsp;·&nbsp;
    <a href="#keys">Keys</a>
    &nbsp;·&nbsp;
    <a href="#platform-notes">Platform notes</a>
    &nbsp;·&nbsp;
    <a href="#development">Development</a>
  </p>
</div>

---

```
╭ ◈ wifitui v0.1.0 ─────────────────────────────────────────────────────────────────── en0 ╮
│✔ Casa do Cesar · ▁▂▄▆█ -38 dBm                        5G  ch100 · 866 Mbps · 192.168.1.66│
╰──────────────────────────────────────────────────────────────────────────────────────────╯
╭ NETWORKS 7 ──────────────────────────────────╮╭ DETAILS ─────────────────────────────────╮
│ ▎ ▁▂▄▆█  -38 dBm Casa do Cesar     ★🔒   5G   ││ Casa do Cesar                            │
│   ▁▂▄▆·  -52 dBm Casa do Cesar 6G  🔐    6G   ││ ▁▂▄▆█  -38 dBm  excellent                │
│   ▁▂▄··  -61 dBm Toca do Coelho    ★🔒   2.4G ││ ▁▃▄▆█▇▆▅▆█▇▆▅▄▃▂▁▂▃▄▅▆▇█▇▆▅▄▃▂▁▂▃▄▅▆▇█▆▅ │
│   ▁▂▄··  -66 dBm wayve-internal    ★🏢   5G   ││                                          │
│   ▁▂···  -74 dBm Pestana_Guest     🔓    2.4G ││ Band     5 GHz                           │
│   ▁····  -81 dBm TP-Link_1548      🔒    2.4G ││ Channel  100 · 80 MHz                    │
│   ▁····  -88 dBm (unnamed · ch 52) 🔒    5G   ││ Security WPA2 Personal                   │
│                                              ││ PHY      802.11ac                        │
│                                              ││ SNR      55 dB                           │
│                                              ││ BSSID    a4:2b:8c:11:22:33               │
│                                              ││ Radios   2 access points                 │
╰──────────────────────────────── sort: signal ╯╰──────────────────────────────────────────╯
 ↑↓ move · ⏎ connect · d forget · p password · Q share · r rescan · ? help · q quit
```

## Features

- **Live network list** with colour-graded signal bars, band pills (2.4/5/6 GHz),
  security badges and a `★` on saved networks. Multiple BSSes of one SSID collapse
  into a single row.
- **Join, forget, share.** Saved and open networks join with `⏎`; anything else
  prompts for a passphrase. `Q` renders a scannable QR code so a phone can join
  without typing, and `p` reveals a stored passphrase from the OS keystore.
- **Detail pane** with a rolling signal graph for the connected network, plus
  channel width, PHY mode, SNR, BSSID, rate, IP and MAC.
- **Diagnostics** (`i`): gateway latency, DNS timing and captive-portal detection.
- **Radio and hotspot control**: `w` toggles the radio, `H` starts a hotspot
  (Linux; macOS explains why it can't).
- **Five themes** — catppuccin, tokyonight, gruvbox, nord, dracula — live-cycled
  with `t`, plus an ASCII mode for terminals without Unicode.
- **Scriptable**: every action has a non-interactive subcommand, with `--json`
  where output is structured.

## Install

Requires [Rust](https://rustup.rs) **1.88+** and `~/.cargo/bin` on your `PATH`.

```bash
cargo install wifitui
```

Verify:

```bash
wifi --help
```

<details>
<summary><strong>Build from source</strong> — for development or unreleased changes</summary>

```bash
git clone https://github.com/cesarferreira/wifitui.git
cd wifitui
cargo install --path . --locked
# or
make install-release
```

Debug install (faster compile, larger binary):

```bash
make install
```

Run without installing:

```bash
make build-release
./target/release/wifi
```

</details>

<a id="quickstart"></a>
## Quickstart

```bash
wifi                          # the interface

wifi list                     # nearby networks as a table
wifi list --json              # ... or as JSON
wifi status                   # what am I connected to?
wifi connect "cafe wifi" -p hunter2
wifi forget "cafe wifi"
wifi qr "Casa do Cesar"       # QR code in the terminal
wifi on / wifi off            # radio power
wifi diag                     # gateway, DNS, captive portal
```

Flags: `--iface <name>`, `--theme <name>`, `--ascii`.

<a id="keys"></a>
## Keys

| Key | Action |
|---|---|
| `j` `k` `↑` `↓` | move (wraps) |
| `g` `G` | first / last |
| `⏎` | connect |
| `d` | forget a saved network |
| `p` | reveal the stored passphrase |
| `Q` | show a QR code to share the network |
| `r` | rescan now |
| `/` | filter by name |
| `s` | cycle sort: signal / name / band |
| `t` | cycle theme |
| `w` | radio on/off |
| `H` | start a hotspot |
| `i` | toggle diagnostics |
| `?` | help |
| `q` `esc` | quit |

## Configuration

Optional, at `~/.config/wifitui/config.toml`:

```toml
theme = "tokyonight"   # catppuccin | tokyonight | gruvbox | nord | dracula
ascii = false          # force the ASCII glyph set
```

Command-line flags win over the file. `WIFITUI_ASCII=1` forces ASCII glyphs, and
`WIFITUI_FAKE=1` runs against fixture data — handy for screenshots and for
hacking on the UI without touching the radio.

The interface polls the interface state every 2 s (cheap, and what animates the
signal graph) and rescans every 12 s; `r` rescans on demand. A real scan takes
a few seconds on macOS, so the header paints the current connection immediately
rather than waiting for the list.

<a id="platform-notes"></a>
## Platform notes

### macOS

Scanning uses **CoreWLAN** directly; the `airport` utility this kind of tool used
to rely on was removed in macOS 14.4. `networksetup` handles joining, forgetting
and radio power, and passphrases come from the Keychain (which shows its own
authorisation prompt — that dialog is macOS, not wifitui).

**Network names need Location Services.** Since Sonoma, macOS withholds the SSID
and BSSID of *scanned* networks from apps without Location Services
authorisation. Without it, wifitui shows nearby networks truthfully as unnamed
radios — real channel, band, security and signal, no name — and says so in a
notice. Your saved networks are still listed and still joinable, so the tool
stays useful either way. To see names: **System Settings → Privacy & Security →
Location Services**, on, and enable it for your terminal app.

`system_profiler` is not a workaround: measured on macOS 26.5 it reports every
neighbouring network under the *connected* network's name, which is worse than no
name. wifitui therefore never uses it for the network list.

Forgetting a network edits system preferences and may require admin rights.
Hotspots aren't scriptable on macOS at all — use System Settings → General →
Sharing → Internet Sharing.

### Linux

Requires **NetworkManager** (`nmcli`); `iwd`/`wpa_supplicant`-only systems are not
supported yet. NetworkManager reports signal as a 0-100 quality percentage rather
than dBm, so the displayed dBm is derived (`percent / 2 - 100`) — the bars and
ordering are right, the absolute number is approximate.

<a id="development"></a>
## Development

Common tasks via the `Makefile`:

```bash
make              # check + build + test
make build        # debug build
make build-release
make install      # install debug binary
make install-release
make run ARGS="list --json"
make check        # cargo check + clippy
make fmt          # format
make lint         # fmt check + clippy
make test
make clean
make demo         # install + show --help
```

Releasing (requires [cargo-release](https://github.com/crate-ci/cargo-release) and [git-cliff](https://github.com/orhun/git-cliff)):

```bash
make release                  # default minor bump
make release LEVEL=patch      # patch bump
make release LEVEL=major      # major bump
```

The pre-release hook regenerates `CHANGELOG.md` with `git-cliff` from your conventional-commit history (grouped into Features, Bug Fixes, etc. per `cliff.toml`) and commits it alongside the version bump. Pushing the resulting `v*` tag triggers the release workflow, which builds the multi-platform binaries and publishes a GitHub Release whose notes are generated by `git-cliff` from the same config.

## License

MIT
