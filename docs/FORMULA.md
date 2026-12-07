# Formula reference

A formula lives in its own directory inside a tap. Formula fields are validated
before anything is downloaded or installed.

## Tap layout

A tap is a public directory (or git repository) where every top-level directory
is one formula, with its own assets and patches:

```
tap.toml                 # public repository configuration
hello-wine/
  formula.toml           # formula metadata, sources, build, install, launcher
  assets/                # files referenced by this formula only
  patches/               # patch series for this formula only
ra2-rust-ddraw/
  formula.toml
  assets/
```

Asset and patch paths in `formula.toml` are relative to that formula's
directory (`assets/ddraw.ini`, `patches/0001-hello.patch`). The app accepts the
legacy flat `Formula/*.toml` layout for older taps, but new taps should use one
folder per formula.

```toml
# tap.toml
name = "official"
description = "WineCellar official formula repository"
homepage = "https://github.com/colisys/winecellar-taps"
url = "https://github.com/colisys/winecellar-taps"
branch = "main"
```

`url` is the clone/pull source. `branch` is optional and selects a non-default
branch. WineCellar keeps local sync state (`last_sync`, `revision`, and any URL
override) in an untracked `.winecellar-tap.toml`, so pulling a git tap does not
dirty the working tree. The GUI's Settings → Formula repositories section can
set the official URL, add additional repositories, and sync them; after a sync
the local formula index is refreshed and search works offline.

## Formula metadata

```toml
[formula]
name = "my-app"          # lowercase letters, digits, '.', '-', '_'
version = "1.2.3"
description = "..."
homepage = "https://..."
license = "GPL-3.0-or-later"
depends_on = ["runtime"] # other formula names (topologically installed)
trust = "none"           # "none" (default) or "shell"
allow_checksumless = false
```

`trust = "shell"` is required for `shell` build steps. The CLI requires
`--allow-shell`; the GUI refuses shell formulas in the first version.

## Sources

```toml
[[source]]
url = "https://example.com/app.tar.gz"
sha256 = "64 hex characters"
filename = "app.tar.gz"   # optional
extract = "auto"          # auto | file | archive
```

- `sha256` is mandatory unless `allow_checksumless = true`.
- Relative URLs (e.g. `assets/hello.txt`) resolve against the formula directory.
- Supported archives: `.zip`, `.tar`, `.tar.gz`, `.tgz`, `.tar.xz`, `.txz`.
- Downloads are cached by checksum under `~/.cache/winecellar/downloads/<sha>/`.

## Patches

```toml
[patches]
series = ["patches/0001-fix.patch", "patches/0002-*.patch"]
```

Paths are relative to the formula directory. Patches are applied in order with
`patch -p1 --batch --forward`; `git apply` is used as a fallback. Paths that
escape the formula directory are rejected.

## Build steps

```toml
[[build.steps]]
kind = "run"
argv = ["make", "PREFIX=."]
cwd = "."                 # optional, relative to the build dir
env = { CC = "cc" }

[[build.steps]]
kind = "copy"
from = "bin/app"
to = "app"

[[build.steps]]
kind = "mkdir"
path = "out"

[[build.steps]]
kind = "write_file"
to = "out/config.ini"
contents = "key=value\n"

[[build.steps]]
kind = "shell"
script = "echo only-with-trust-shell"
```

Steps run in `~/.cache/winecellar/build/<formula>-<version>/src`. `copy` looks in
the build directory first, then the formula directory.

## Install

```toml
[[install.files]]
from = "ddraw.dll"
to = "drive_c/Program Files/Game/ddraw.dll"
optional = false

[[install.registry]]
key = "HKCU\\Software\\Wine\\DllOverrides"
name = "ddraw"
value = "native"
value_type = "string"     # string | dword
```

Install targets must be relative paths under `drive_c/` and may not contain
`..`. Registry entries are written to a temporary `.reg` file (UTF-16LE) and
applied with `wine regedit /S`.

## Launcher

```toml
[launcher]
id = "game"
name = "My Game"
name_zh = "我的游戏"
exe = "C:\\Program Files\\Game\\game.exe"
args = []
working_dir = "C:\\Program Files\\Game"
icon = "assets/game.png"
categories = ["Game"]
startup_wm_class = "game.exe"
env = { WINEDLLOVERRIDES = "ddraw=n" }
```

Launchers are written to
`~/.local/share/applications/winecellar-<bottle>-<app>.desktop` and invoke
`winecellar run --bottle <slug> --app <id>`.
