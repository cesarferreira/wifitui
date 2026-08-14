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
    <table>
      <tr>
        <td align="center"><img src="assets/screenshot-1.png" alt="wifitui main view" width="440" /></td>
        <td align="center"><img src="assets/screenshot-2.png" alt="wifitui network list" width="440" /></td>
      </tr>
      <tr>
        <td align="center"><img src="assets/screenshot-3.png" alt="wifitui detail pane" width="440" /></td>
        <td align="center"><img src="assets/screenshot-4.png" alt="wifitui sharing and diagnostics" width="440" /></td>
      </tr>
    </table>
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

## Features

- **Live network list** of what's actually in range, with colour-graded signal
  bars, band pills (2.4/5/6 GHz), security badges and a `★` on saved networks.
  Multiple BSSes of one SSID collapse into a single row.
- **Saved-network view** (`S`) for everything this machine remembers, in range or
  not — the nearby list stays nearby.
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
<summary><strong>Download a release</strong> — macOS needs one extra step</summary>

macOS archives contain the `wifi` binary **and** `Wifitui Scanner.app`, the helper
that makes network names visible (see [Platform notes](#platform-notes)). Install
the helper once, from the extracted folder:

```bash
tar xzf wifitui-aarch64-apple-darwin.tar.gz
./wifi install-helper      # copies the app to ~/Library/Application Support/wifitui
mv wifi /usr/local/bin/    # or anywhere on your PATH
```

Linux archives are just the binary; there is nothing else to install.

</details>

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

wifi list                     # networks in range, as a table
wifi list --json              # ... or as JSON
wifi saved                    # saved networks, in range or not
wifi status                   # what am I connected to?
wifi connect "cafe wifi" -p hunter2
wifi forget "cafe wifi"
wifi qr "Casa do Cesar"       # QR code in the terminal
wifi on / wifi off            # radio power
wifi diag                     # gateway, DNS, captive portal

# macOS only
wifi install-helper           # install the scanner app that reveals network names
wifi allow-location           # ask for the Location Services permission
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
| `S` | switch between nearby and saved networks |
| `L` | when a banner is showing: explain it (and open the relevant setting) |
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

**Network names need Location Services.** Since Sonoma, macOS withholds SSIDs and
BSSIDs from apps without Location Services authorisation — including the name of
the network you are currently on. Worse, it doesn't omit them: `ipconfig`,
`system_profiler` and friends return the **literal string `<redacted>`** in place
of the name, so a tool that trusts them will happily display `<redacted>` as if it
were a network. wifitui filters that placeholder everywhere and instead:

- lists nearby networks truthfully as unnamed radios — real channel, band,
  security and signal, no name,
- reports the connection as *connected · name hidden by macOS* rather than
  pretending to be offline (signal, band, rate and IP all still work),
- keeps `S` (saved networks) fully usable, so joining a known network still works,
- and shows a persistent banner explaining the fix.

**wifitui gets the names back with a helper app.** A binary run from a terminal can
never be granted this — macOS won't attribute a Location Services request to it, no
matter how it is signed. An app bundle can be, so `make bundle` builds
`Wifitui Scanner.app`: an icon-less (`LSUIElement`) helper containing the same
CoreWLAN scan code. The `wifi` CLI launches it, it scans with names intact, and
returns the result as JSON. You approve one permission prompt, once.

```bash
make bundle          # from a checkout — `make install` does it for you
wifi install-helper  # from a downloaded release, run in the extracted folder
wifi                 # approve the prompt on first run
```

Three details are load-bearing, each of which silently produces "no names" if
missing:

| Detail | Why |
|---|---|
| `com.apple.security.personal-information.location` entitlement | Under the hardened runtime, CoreLocation is denied without it — **no prompt ever appears** |
| `NSApplication` + `LSUIElement` in the helper | A bare `main()` is not an app session, and macOS won't prompt for one |
| `open -n` when launching the bundle | Without it `open` activates an already-running instance and drops the arguments |

`scripts/macos-bundle.sh` assembles and signs the bundle, and is used by both
`make bundle` and the release workflow so the two can't drift.

Signing identity is picked automatically: Developer ID, then Apple Development,
then ad-hoc. **An ad-hoc signature is enough to get names** — the entitlement is
what matters — but it keys the permission to the binary's hash, so macOS asks
again after every upgrade; a real identity keys it to the bundle id and team, and
the grant survives. Releases are signed if `MACOS_CERT_P12` / `MACOS_CERT_PASSWORD`
secrets are configured, and fall back to ad-hoc when they aren't.

*Credit where due: [macwifi-cli](https://github.com/jaisonerick/macwifi-cli) proved
this was possible and is where the entitlement requirement came from.*

If the helper isn't installed or macOS refuses it, wifitui degrades honestly rather
than pretending: nearby networks are listed as unnamed radios with **real** signal,
band, channel and security; the connection shows as *connected · name hidden by
macOS*; and `S` (or `wifi saved`) lists your saved networks, which stay joinable.
The banner explains it and `x` hides it for the session.

`system_profiler` is not a workaround — it is gated by the same authorisation, so
it never knows a name the cheap calls didn't, and it costs ~4.5 s per call.
wifitui doesn't use it at all.

Note that a genuine scan on macOS takes a few seconds, which is why the header
paints the connection immediately and the list fills in after.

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
make install      # install debug binary (+ builds and signs the macOS helper)
make install-release
make bundle       # macOS: (re)build "Wifitui Scanner.app" only
make run ARGS="list --json"
make check        # cargo check + clippy
make fmt          # format
make lint         # fmt check + clippy
make lint-cross   # clippy for the *other* platform (cfg-hidden code)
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
