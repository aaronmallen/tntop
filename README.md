# tntop

[![Build][build-badge]][build-workflow]
[![Version][crates-badge]][crates.io]
[![GitHub Sponsors][sponsor-badge]][sponsor-link]
[![Discord][discord-badge]][discord-link]

A [TUI] to monitor resources and apps on your [TrueNAS] server from a terminal.

> [!WARNING]
> tntop is in active development. Features and configuration may change without notice, and you may encounter bugs.

![tntop dashboard showing TrueNAS resources and apps][showcase]

## Install

Run the installer directly, without saving the script first.

Bash, Zsh or Fish:

```sh
curl -fsSL https://aaronmallen.dev/aaron/tntop/raw/branch/main/assets/install.sh | sh
```

PowerShell 7 on Windows:

```powershell
Invoke-RestMethod https://aaronmallen.dev/aaron/tntop/raw/branch/main/assets/install.ps1 | Invoke-Expression
```

The installers select the latest stable release and verify its SHA-256 checksum.
Published targets are macOS ARM64, Linux x86-64 and Windows x86-64. Other platforms
must build from source. Run the installer again to update.

To choose a version or directory:

```sh
curl -fsSL https://aaronmallen.dev/aaron/tntop/raw/branch/main/assets/install.sh | sh -s -- 0.2.0 "$HOME/.local/bin"
```

```powershell
& ([scriptblock]::Create((Invoke-RestMethod https://aaronmallen.dev/aaron/tntop/raw/branch/main/assets/install.ps1))) -Version 0.2.0 -Directory "$env:LOCALAPPDATA\tntop\bin"
```

Defaults are `~/.local/bin` on Unix and `%LOCALAPPDATA%\tntop\bin` on Windows.
The installer prints PATH setup guidance when needed.

On Linux, the installer also adds tntop to desktop launchers such as KRunner
and Vicinae. It uses your default terminal and records the binary's absolute
path, so the desktop session does not need that directory on `PATH`.
Launcher files go under `${XDG_DATA_HOME:-$HOME/.local/share}`. Rerun the
installer to refresh them. Older releases without these files still install
the binary.

For manual installation, download an archive from [Releases], verify it against
the release's `SHA256SUMS`, and extract the binary into a directory on your PATH.

Linux needs a running, unlocked Secret Service keyring to store API keys.
See the [ArchWiki keyring setup guide](https://wiki.archlinux.org/title/GNOME/Keyring)
for daemon and session setup, including systems without a desktop.

### Linux packagers

Linux release archives include the following files beside the binary. Install
them beneath your package prefix, usually `/usr`:

| Archive file | Destination beneath the prefix |
| --- | --- |
| `tntop.desktop` | `share/applications/tntop.desktop` |
| `icon.svg` | `share/icons/hicolor/scalable/apps/tntop.svg` |
| `icon.png` | `share/icons/hicolor/48x48/apps/tntop.png` |

The packaged desktop entry uses `Exec=tntop` and `TryExec=tntop`; install the
binary on the desktop session's `PATH`, or set both keys to its absolute
path. Keep `Terminal=true`. Refresh desktop and icon caches through your
package manager's hooks. Remove the same three files when uninstalling.

## Update

Choose **Update** in the main menu to install the latest stable release. It reports
both versions, skips older releases, and checks the archive's SHA-256 checksum
before replacing the executable. It leaves your settings and saved API keys alone.
This updates only the binary. Rerun the Linux installer to refresh launcher files.

Self-update needs `curl` and `tar` on PATH, including Windows' built-in versions.
You must have write access to the executable's directory. The updater never asks
for elevated access. On Windows, it arranges cleanup of the running executable
after exit.

Quitting or Ctrl-C cancels pending downloads and extraction, removes staged files,
and leaves the installed binary intact. Extraction has a 30-second limit.
Once final replacement starts, exit waits for that atomic step to finish.

## Connections

tntop supports the `v25.10.0` and `v27.0.0` API contracts. Choose 25.10 or 27
when adding a server. For an existing server, set `api_version = "v27.0.0"`
in its `[[servers]]` config entry and restart. Omitted versions retain 25.10.
The server list shows the selected contract; tntop does not switch it on upgrade.

Verified on TrueNAS-27.0.0: both versioned endpoints authenticate, return
`system.info` and `app.query`, and stream `reporting.realtime` and `app.stats`.
The live samples include CPU, memory, network, pool capacity, disk I/O, and
11 Apps. This check used loopback WebSockets through SSH on December 15, 2026.

Press **L** for LXC containers, separate from Docker Apps. This view needs
API 27 and `CONTAINER_READ`. CPU uses percent, memory MiB, and disk I/O KiB/s.
Enter shows throttling and pressure, the time workloads wait for resources.
The live 27.0.0 server had no LXC containers; populated metrics use fixtures
checked against that build's schema and ID mapping.

Add a server using its HTTP or HTTPS origin, such as `https://nas.local` or
`http://nas.local:8080`. Do not include a path, credentials or query string.

HTTPS uses encrypted WebSockets and the configured CA certificate or trusted
certificate fingerprint. HTTP uses plain WebSockets and skips certificate checks
and trust prompts. API 25.10 sends the API key without encryption over HTTP.

API 27 uses SCRAM-SHA-512 through `auth.login_ex`, verifies the server proof,
and never falls back to plaintext-key login. Enter the key owner's username
when adding a server, or press **U** in Servers. Existing 27 entries prompt
for a missing username; their saved keys remain intact. In config, use
`username = "your-user"` in the server entry.

Use a raw key in `<id>-<alphanumeric-key>` format. Precomputed-key exports
are not supported. Verified the Rust client against TrueNAS-27.0.0 over
certificate-pinned HTTPS, including both dashboard subscriptions.
SCRAM leaves HTTP dashboard traffic unencrypted; prefer HTTPS.

Reconnects use the saved API key through the same authentication flow.
On TrueNAS-27.0.0, SCRAM returns `SCRAM_RESPONSE` without a reconnect
token; the legacy API 25.10 login returns a boolean. Neither flow used
by tntop can request or renew a reconnect token. The server's
`PASSWORD_PLAIN`, `API_KEY_PLAIN`, `OTP_TOKEN`, and `TOKEN_PLAIN` flows
can request one through `login_options.reconnect_token` when their
credentials permit token creation. tntop does not switch to these
mechanisms to obtain a token.

Each reconnect restores subscriptions and starts fresh rate baselines.
Saved credentials stay in the keyring; the collector holds its own
in-memory copy for reconnects. Rejected or expired credentials stop
retries until you update the connection.

After each API 27 login, tntop calls `privilege.become_readonly` before
collecting data. The footer says **Read-only enforced** only after the
server confirms the restriction. On TrueNAS-27.0.0, this reduces the
current connection's roles and redacts sensitive output. A live check
with two connections using the same key confirmed that it leaves the
other connection and fresh logins unchanged. Monitoring queries and
dashboard subscriptions still work after the restriction.

The call requires `READONLY_ADMIN`. If the server denies it or lacks the
method, tntop keeps the account's existing permissions and shows
**Read-only not enforced** with the reason. You do not need to grant
broader roles to use an account with narrow read permissions. API 25.10
also shows **Read-only not enforced**. Features whose read roles are
missing report unavailable data.

## Start and configure

Run `tntop` in a terminal at least 70 columns by 24 rows. On first run,
use **a** in Servers to add a server and enter its API key. tntop stores
keys in the OS keyring, not the config file. It opens a sole configured
server automatically; otherwise choose one from Servers.

```sh
tntop --server home
tntop --config ./config.toml
tntop --preset 2
tntop --help
```

The default file is `tntop/config.toml` under your platform's config
directory. `--config` selects another file. Defaults, TOML, then
`TNTOP_` environment values set preferences, in that order. For example,
`TNTOP_UPDATE_MS=1000` sets the redraw interval. Environment overrides
stay out of saved preferences.

Options applies valid changes at once. **Save on exit** controls saving
display preferences; server and certificate changes save when accepted.
**Ctrl-R** reloads display preferences without replacing server sessions.
Invalid changes keep the prior settings. Saves preserve server entries,
comments and unrelated config values.

## Menus and controls

Main contains **Options, Help, Servers, Update and Quit**. Options groups
settings under **General, CPU, Memory, Network and Apps**. General owns
themes, presets, display modes, input, clock, refresh, logging and saving.
Each panel category owns its display settings.

| Where | Keys | Action |
| --- | --- | --- |
| Navigation | m / Esc | Open Main; Esc closes the active layer first |
| Navigation | F2 / o | Open Options |
| Navigation | F1 / ? / h / H | Open Help; h navigates when Vim keys are on |
| Navigation | s | Open Servers |
| Dashboard / Main / Servers | q | Quit |
| Anywhere | Ctrl-C | Quit, including during text editing |
| Outside editors | Ctrl-R | Reload preferences |
| Dashboard | 1 / 2 / 3 / 4 | Toggle CPU / Memory / Network / Apps |
| Dashboard | p / P | Next / previous enabled preset |
| Dashboard | + / = / - | Change redraw interval; held +/- accelerates |
| Dashboard | [ / ] | Previous / next matching pool |
| Dashboard | b / n | Previous / next network interface |
| Dashboard | a / y | Toggle automatic / synchronized network scales |
| Dashboard | z | Toggle a local baseline for session estimates |
| Apps | Up / Down | Select an app |
| Apps | Page Up / Page Down, Home / End | Page, or select first / last |
| Apps | Left / Right, r | Cycle sort field, or reverse order |
| Apps | Enter, F, u / Space | Details, follow details, pause presentation |
| Apps | f / /, Delete | Edit filter, or clear it outside text editing |
| Apps | c / % | Toggle per-core CPU / memory bytes |
| Storage | i / d | Toggle I/O view / show storage |
| App filter | Enter / Down, Esc | Accept edits, or restore the previous filter |
| Servers | Up / Down, Enter | Select, then open a server |
| Servers | a / d | Add / delete a server |
| Servers | e / t | Change API key / review HTTPS certificate |
| Server form | Tab / Up / Down | Switch fields |
| Main | Up / Down, Enter | Select and open an entry |
| Options | Tab / Shift-Tab, 1–5 | Change category |
| Options | Up / Down, Page Up / Down, Home / End | Select a setting; arrows and pages wrap |
| Options | Left / Right | Change the selected value |
| Options | Enter / Space | Toggle, cycle or edit the selected setting |
| Option edit | Enter / Esc | Accept / cancel |
| Options | Esc / q / o / Backspace | Close when not editing |
| Theme preview | Arrows, Home / End, Enter / Esc | Preview, then keep / cancel |
| Help | Up / Down, Page Up / Down, Home / End | Scroll |
| Help | Esc / q / h / Enter / Space / Backspace, click | Close Help |

Server, Options and app filter text fields support Left/Right, Home/End and
Backspace/Delete. Typing inserts at the cursor; long fields scroll.
Editors consume shortcuts before dashboard actions, so letters such as
`q`, `f` and `h` remain text. App filtering updates live while typing;
Enter or Down accepts it, and Escape restores the previous filter.

Click Main choices, Options categories and settings, theme-preview
controls, preset controls and panel-border controls. Hotkeys use a
highlight color within each control. Click a panel title to hide it;
keys **1–4** or Options show it again. Click a server
to open it or an app row to select it. Scroll over lists and Help.
**Disable mouse** releases capture for terminal text selection.

Panel titles use superscript numbers and join into their borders.
TTY mode uses plain digits. Menu and Preset sit in the CPU border;
the header keeps them reachable when that panel is hidden or too narrow.
The CPU border's right edge holds **- interval +**. With CPU at the bottom,
its title and controls use the lower border.

## Themes

All 49 bundled btop themes work offline, with no theme files to install.
Installers and Main → Update replace a binary that embeds the themes;
neither needs to copy a theme folder. Your custom theme files stay separate.
Open **Options → General → Color theme** and press Enter to browse them.
Arrows preview a theme, Enter keeps it, and Escape restores the prior theme.
Accepted choices follow **Save on exit**. **Theme background** switches between
the theme's background and your terminal's background.

Set `theme = "dracula"` in your config to use a bundled name, or use `"Default"`
for tntop's black background. The bundled notices and source are in [themes](themes/README.md).

Put custom `.theme` files in a `themes/` folder beside your selected config file.
A user file takes precedence over a bundled theme with the same name. `Default`
and `TTY` always mean the built-in palettes. Invalid user files report an error rather than
silently loading a different theme. Names are case-sensitive.

Explicit paths still work: `theme = "themes/personal.theme"` resolves relative to
the selected config file, and absolute paths remain absolute.

## Graphs

**Options → General → Graph symbol** cycles `braille`, `block` and `tty`.
Each panel category has an override; `default` inherits the General choice.
Braille uses four vertical dots and block uses two half-cell rows, both with
two samples per column. TTY uses one ASCII cell per sample. Switching symbols
changes how much history fits, without discarding the collected history.

Turn off **Truecolor** in General for 256-color output. **Force TTY** uses the
built-in 16-color TTY palette, ASCII text and TTY graphs across the whole UI.
Turning it off restores your selected theme and graph choices. Selecting the
`TTY` theme also enables TTY output.

## Panels

Press **1–4** to toggle CPU, Memory/ZFS, Network and Apps. Each panel's Options
category also has a **Show panel** setting. CPU can sit above or below the other
panels, Apps can sit on either side, and Memory/ZFS can sit above or below Network.
Storage stays inside Memory/ZFS. Hidden panels keep their sessions and history;
the menu remains available when every panel is hidden.

## Preset definitions

The `presets` setting holds up to nine space-separated layouts. Each layout
contains comma-separated `panel:position:graph` entries. Panels are `cpu`, `mem`,
`net` and `apps`; `proc` aliases `apps`. Positions are `0` or `1`; `1` puts CPU
at the bottom, Memory below Network, or Apps on the left. Network follows Memory's
position, as in btop. Graphs accept `default`, `braille`, `block` or `tty`.

Preset 0 always shows all four panels in their default positions. The three
configured defaults are:

```toml
presets = "cpu:1:default,proc:0:default cpu:0:default,mem:0:default,net:0:default cpu:0:block,net:0:tty"
```

Edit definitions in General Options or the config file. Invalid definitions
leave the live settings intact. An empty string leaves only preset 0.

Press **p/P** to cycle forward/back, or click Preset to cycle forward.
The CPU border shows the active preset, or **\*** after a layout change.
When the CPU border cannot hold these controls, header arrows and **manual**
provide the same controls and status. `tntop --preset 2` selects
a preset at startup. **Disable presets** in General accepts `off`, `default`
(preset 0), `custom` (presets 1–9) or `all`. Cycling skips disabled choices;
startup selection reports an error for a disabled or missing preset.

For example, replace the defaults with two custom layouts:

```toml
presets = "cpu:0:block,mem:1:default,net:1:tty apps:1:braille"
disable_presets = "off"
```

`tntop --preset 1` selects CPU, Memory and Network; `--preset 2` selects
Apps alone. Preset 0 remains the all-panel layout. `proc` and `apps`
refer to the same panel, so do not put both in one layout.

## Appearance and input

General Options controls rounded corners, synchronized terminal output,
Vim keys, byte units and the clock. TTY mode uses ASCII borders and disables
synchronized output. Turn synchronization off if your terminal does not
support it.

With Vim keys enabled, **h/j/k/l** act as Left/Down/Up/Right in lists and
menus. **H** still opens Help. Text fields and the app filter keep literal
letters.

**Base-10 sizes** uses kB/MB/GB (1000 bytes per step); otherwise displays use
KiB/MiB/GiB (1024). This applies to memory, storage, network and apps.

**Clock format** accepts UTC strftime formats such as `%H:%M:%S UTC`.
An empty format hides the clock. `/host` uses the configured server URL
host, `/user` shows `N/A` because API identity is unavailable, and `/uptime`
uses the existing TrueNAS uptime reading.

## Refresh and logging

Set **Redraw interval (ms)** in Options or press **+**, **=** or **-** on the dashboard to
change redraw timing by 100 ms, within 100..86400000 ms. Collection has a
2000 ms floor; TrueNAS stream intervals round up to whole seconds. Changes
above that floor reconnect the existing collector with its history intact.
Faster painting does not produce more server data.
After 50 repeated **+** or **-** presses, repeats within 200 ms use
1000 ms steps when the interval bounds allow.

Turn **Background update** off to freeze the dashboard behind menus.
Collection continues, and resizing redraws the background once.

**Log level** accepts OFF, ERROR, WARN, INFO, DEBUG and TRACE. During the
TUI, logs append to `tntop.log` beside the config file. They do not print
over the display. Exit and error paths restore the prior logging state.

## CPU display

CPU Options selects each graph from total usage, the busiest core, or a
core available on the current server. **Auto** means total for the upper
graph and busiest core for the lower. A saved core missing on another
server shows **N/A**. Single-graph mode shows only the upper source.
The lower graph can point up or down.

Show or hide CPU/core temperatures and uptime, choose Celsius, Fahrenheit,
Kelvin or Rankine, and set a custom CPU name. An empty name uses the model
from TrueNAS. Missing temperatures stay **N/A**. These settings use the
readings already collected.

## Memory and ZFS

**Memory graphs** switches between history graphs and current-value meters.
Both use total RAM as their scale. **Show storage** hides or shows pools and
disk I/O; memory uses the whole panel when storage is hidden.

**Show ARC/cache** adds separate ARC-size and reported ARC-free rows.
Used RAM remains total minus available. ARC overlaps RAM, so tntop never
adds it to Used or Available or guesses reclaimable RAM. Turn this option
off for RAM-only display. Missing ARC-free readings show **N/A**.

## Storage

**Pool filter** accepts space-separated name fragments. Prefix `exclude=`
to hide matches; empty shows all pools. **[ / ]** cycles matching pools,
keeping selection by name as pools change.

**Show disk I/O** toggles aggregate statistics. **I/O view** replaces pool
capacity with read/write graphs. Combine read and write or show read above
write on a shared scale. **I/O scale (bytes/s)** sets a fixed maximum;
zero uses retained history. Capacity belongs to each pool, but disk busy,
read/write rates and IOPS always describe **all disks**.

## Network

Set a **Preferred interface** or use **b/n** to cycle and save one.
If it is absent on another server, tntop prefers an up interface with the
most estimated session traffic, while keeping your preference. Ties use
interface name order.

**a** toggles automatic/fixed scaling; **y** gives both directions the
larger scale. Automatic scales use recent traffic, headroom and thresholds
so old bursts do not flatten later traffic. Set fixed maxima in bytes/s in
Network Options. Swap graph positions and their matching readings, or
enable bitrate units there. Arrows point up for the upper graph and down
for the lower graph, and reverse with each traffic label when swapped.
Bitrates use decimal or binary
units from General Options; totals stay in bytes.

**z** sets a local baseline for the current server/interface. Press it
again to show the full session estimate. Labels keep `~` because these
totals come from sampled rates. This never changes server counters.

## App display

Apps Options sorts by CPU, memory, name or state. **Left/Right** cycles
fields; **r** reverses the order. Ties sort by name, missing stats stay
last, and selection follows app identity across sorts and filters.

Choose app colors, resource gradients and CPU history graphs. Memory can
show bytes or percent of remote physical RAM. **HOST%** is the reported
share of host CPU; **CORE%** multiplies it by the current logical core
count and may exceed 100. Graphs always show host capacity. Missing
stats or core counts remain **N/A**.

**Enter** opens/closes app details. Clicking the selected row does the same.
**F** pins details to the selected app
by name, even while you browse or filter the list. A missing app shows
unavailable; another **F** unpins it. Details use the existing version,
state, update, CPU, memory, network and disk-total readings.

**u** or **Space** freezes only app presentation. Collection and the other panels
continue; press it again to show current data. Switching servers clears
pause and follow. Use **Page Up/Down**, **Home/End** to navigate, and
**Delete** outside text editing to clear the app filter.

## Scope and unavailable data

tntop displays existing TrueNAS CPU, RAM/ARC, pool, aggregate disk,
network and app readings. Denied or missing readings show unavailable
states; a stale reading keeps its age or error.

These btop features do not apply to the current data:

- GPU and battery panels; CPU frequency, wattage, sensor discovery/remapping.
- Swap, physical-device or mount-table filters, fstab and dataset controls.
- Raw processes, PIDs, users, threads, process trees and kernel-process filters.
- Signals, renice, process termination and app start/stop/restart.

App disk totals come from app counters. Disk-panel I/O is aggregate across
disks, not a measurement of the selected pool. Network totals estimate this
session from sampled rates, and ARC rows overlap RAM.

## LICENSE

tntop is licensed under the [AGPLv3 License]. Copyright © 2026 [Aaron Allen].

[Aaron Allen]: https://aaronmallen.me
[AGPLv3 License]: LICENSE
[build-badge]: https://aaronmallen.dev/aaron/tntop/actions/workflows/ci.yml/badge.svg?branch=main&style=for-the-badge
[build-workflow]: https://aaronmallen.dev/aaron/tntop/actions?workflow=ci.yml
[crates-badge]: https://img.shields.io/crates/v/tntop?style=for-the-badge&logo=rust
[crates.io]: https://crates.io/crates/tntop
[discord-badge]:
https://img.shields.io/discord/1441938388780585062?style=for-the-badge&logo=discord&logoColor=white&label=Discord&labelColor=%235865F2
[discord-link]: https://discord.gg/PqQdhf9VMF
[Releases]: https://aaronmallen.dev/aaron/tntop/releases
[showcase]: assets/tntop.showcase.01.png
[sponsor-badge]: https://img.shields.io/github/sponsors/aaronmallen?style=for-the-badge
[sponsor-link]: https://github.com/sponsors/aaronmallen
[TrueNAS]: https://www.truenas.com/
[TUI]: https://en.wikipedia.org/wiki/Text-based_user_interface
