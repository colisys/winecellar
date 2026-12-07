# WineCellar

A clean-room Wine manager for Linux, built with Rust and **GPUI**.

- Main repository: https://github.com/colisys/winecellar
- Official formula tap: https://github.com/colisys/winecellar-taps

WineCellar takes ideas from CrossOver, Homebrew and MacPorts — taps, formulas,
checksums, patches, receipts and desktop launchers — and implements them from
scratch for a Linux desktop.

> Status: first vertical slice. CLI and GPUI front-end both work end-to-end;
> more formula polish and packaging are still in progress. WineCellar never
> needs root and keeps everything under XDG directories.

## Features

- **Bottles (Wine prefixes)**: create win32/win64 prefixes, adopt existing ones,
  launch `winecfg`, open the prefix folder, remove metadata safely.
- **Managed Wine runtimes**: download portable 32-bit and 64-bit Wine builds
  (Kron4ek Wine-Builds, SHA256-verified), keep them under WineCellar's own data
  directory, and bind one per bottle. System Wine is **off by default**; each
  command gets an isolated `PATH`, `LD_LIBRARY_PATH`, `WINEDLLPATH`, `WINESERVER`
  search path and `WINEPREFIX`. No host Wine packages are required at runtime.
- **Taps and formulas**: a tap is a directory (or git repo) of TOML formulas.
  Formulas declare sources + SHA256, patches, build steps, install targets,
  registry entries and a launcher.
- **Patch-based builds**: sources are downloaded into a cache, verified, extracted,
  patched with `patch` (falling back to `git apply`), built in an isolated work
  directory, then installed into a bottle with a receipt for clean uninstall.
- **Desktop launchers**: every app gets a `winecellar-<bottle>-<app>.desktop`
  entry that calls `winecellar run`, so it shows up in the application menu like
  a Steam shortcut.
- **GPUI library UI**: library, bottles, formulas, runtimes, activity log and
  settings, with Chinese/English UI.
- **Clean-room**: no CrossOver/Homebrew/MacPorts source code is copied. See
  [`docs/CLEANROOM.md`](docs/CLEANROOM.md).

## Build

WineCellar selects **nightly** in `rust-toolchain.toml`. The published GPUI
snapshots used by `gpui-kit 0.12` rely on a few std APIs that are still unstable
in that compiler (`drop_guard`, `trim_prefix_suffix`). `.cargo/config.toml`
injects the matching feature gates at the crate root with
`-Zcrate-attr=feature(...)`; no upstream source is patched. `filetime` is pinned
to 0.2.29 because 0.2.30 assumes a newer `fs_set_times` stabilization than the
selected nightly provides.

```bash
cargo build -p winecellar-cli
cargo build -p winecellar-gui
```

If crates.io is unreachable, use a mirror for the build only (example uses the
Aliyun sparse mirror):

```bash
cargo \
  --config 'source.crates-io.replace-with="aliyun"' \
  --config 'source.aliyun.registry="sparse+https://mirrors.aliyun.com/crates.io-index/"' \
  build -p winecellar-gui
```

System packages needed by GPUI/font-kit on Debian/Ubuntu:

```bash
sudo apt install libfontconfig1-dev libfreetype-dev libxkbcommon-dev \
  libxkbcommon-x11-dev libx11-dev libvulkan-dev
```

## Quick start (CLI)

```bash
# environment check
cargo run -p winecellar-cli -- doctor

# install a portable runtime (32-bit for win32 prefixes, 64-bit for win64)
cargo run -p winecellar-cli -- runtime list
cargo run -p winecellar-cli -- runtime install wine-11.23-x86
cargo run -p winecellar-cli -- runtime install wine-11.23-amd64

# check for a newer build / update it (rebinds bottles, keeps the old one if
# removal is unsafe)
cargo run -p winecellar-cli -- runtime update wine-11.23-x86 --check
cargo run -p winecellar-cli -- runtime update wine-11.23-x86
cargo run -p winecellar-cli -- runtime update --all

# create a bottle (auto-binds the first installed runtime for the arch)
cargo run -p winecellar-cli -- bottle create mygame --arch win32

# adopt an existing prefix (metadata only; never moves/deletes it)
cargo run -p winecellar-cli -- bottle adopt ra2 \
  --prefix ~/.local/share/wineprefixes/CAC --arch win32

# rebind a bottle to a specific runtime
cargo run -p winecellar-cli -- bottle set-runtime ra2 wine-11.23-x86

# list formulas from the bundled official tap
cargo run -p winecellar-cli -- formula list

# formula repositories (taps). The official URL points at the published tap.
cargo run -p winecellar-cli -- tap list
cargo run -p winecellar-cli -- tap set-url official \
  https://github.com/colisys/winecellar-taps
cargo run -p winecellar-cli -- tap sync official
cargo run -p winecellar-cli -- tap add https://github.com/you/extra-taps
cargo run -p winecellar-cli -- tap sync --all
cargo run -p winecellar-cli -- formula list

# preview and install
cargo run -p winecellar-cli -- install ra2-rust-ddraw --bottle ra2 --dry-run
cargo run -p winecellar-cli -- install ra2-rust-ddraw --bottle ra2

# list installed apps and launch one
cargo run -p winecellar-cli -- list --bottle ra2
cargo run -p winecellar-cli -- run --bottle ra2 --app ra2

# regenerate .desktop files from receipts
cargo run -p winecellar-cli -- desktop sync
```

The bundled `ra2-rust-ddraw` formula installs the Rust/wgpu DirectDraw renderer
into an existing Red Alert 2 prefix and creates a launcher. It does **not**
contain the game itself.

### Formula repositories

`taps/official/` is the public layout of the official tap: `tap.toml` plus
`Formula/*.toml`, assets and patches. Publish it as a GitHub repository and set
that URL in **Settings → Formula repositories** (or `tap set-url official ...`).
Pressing **Sync** clones/pulls the repository into
`~/.local/share/winecellar/Taps/official`; the GUI then indexes all
`Formula/*.toml` files locally, so formula search works offline. Additional
repositories can be added by URL, synced, and removed in the same section.

Local sync metadata (URL override, revision, last sync) is stored in an
untracked `.winecellar-tap.toml` next to `tap.toml`, so syncing never dirties
the git working tree. The default URL in the repository is a placeholder; it
must be replaced with the real published repository.

## GUI

```bash
cargo +nightly run -p winecellar-gui
```

The GPUI window has six main areas: Library (installed apps), Bottles, Formulas
(install/dry-run with a live activity log), Runtimes (portable Wine downloads),
Activity, and Settings (language, defaults, system-Wine fallback, environment
checks). Runtime downloads and formula jobs always stream into Activity.

If GitHub release downloads are slow, set the mirror before launching either
front-end:

```bash
export WINE_CELLAR_GITHUB_MIRROR=https://gh-proxy.com/
cargo run -p winecellar-gui
```

## Formula example

```toml
[formula]
name = "hello-wine"
version = "1.0.0"
description = "Minimal patch-based formula"
license = "GPL-3.0-or-later"
depends_on = []

[[source]]
url = "assets/hello.txt"
sha256 = "a7838164587e496fff3a2b36bf21724e98d83163e8d3e6e03f11609cd94cd7ff"
filename = "hello.txt"

[patches]
series = ["patches/0001-hello.patch"]

[[install.files]]
from = "hello.txt"
to = "drive_c/winecellar-hello/hello.txt"

[launcher]
id = "hello"
name = "Hello Wine"
name_zh = "你好 Wine"
exe = "C:\\windows\\notepad.exe"
args = ["C:\\winecellar-hello\\hello.txt"]
```

Full schema and security rules: [`docs/FORMULA.md`](docs/FORMULA.md).

## Data layout

```
~/.local/share/winecellar/
├── Bottles/<slug>/
│   ├── bottle.toml
│   ├── .winecellar/receipts/<formula>.toml
│   └── .winecellar/icons/
├── Runtimes/wine/<runtime>/          # portable Wine build + bin/wine
├── Runtimes/wine/<runtime>.toml      # runtime metadata
├── Taps/official/...
~/.cache/winecellar/{downloads,build}/
~/.config/winecellar/settings.toml
~/.local/share/applications/winecellar-<bottle>-<app>.desktop
```

## License

GNU General Public License v3.0 or later (GPL-3.0-or-later). See `LICENSE`.

The application source is copyleft. Formula metadata may carry the license of
the software it packages (for example the Rust RA2 renderer is MIT); that does
not change the license of WineCellar itself.
