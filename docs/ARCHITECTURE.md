# Architecture

WineCellar is a Cargo workspace with a UI-free core:

```
crates/winecellar-core   domain + execution engine (no UI deps)
crates/winecellar-cli    binary `winecellar` (also used by .desktop entries)
crates/winecellar-gui    GPUI front-end
taps/official            bundled formulas (embedded into the binary)
```

## Core modules

| Module | Responsibility |
| --- | --- |
| `paths` | XDG data/config/cache locations |
| `settings` | language, default arch/winver, system-Wine fallback |
| `runtime` | portable Wine catalog, download/verify/extract, per-bottle runtime store |
| `wine` | select the loader matching the prefix architecture; build the isolated Wine environment |
| `bottle` | prefix metadata, runtime binding, create/adopt/list/remove |
| `formula` | TOML schema, validation, path safety |
| `tap` | public `tap.toml`, one folder per formula, git-backed clone/pull, sync state, local formula index |
| `source` | download cache, SHA256, zip/tar extraction with traversal protection |
| `patch` | ordered patch series, `patch` + `git apply` fallback |
| `plan` | build step executor (argv steps by default, optional shell) |
| `registry` | generate `.reg` and call `wine regedit /S` |
| `install` | dependency ordering, build/install orchestration, receipts |
| `launcher` | `.desktop` generation and desktop database sync |
| `runner` | launch installed apps / winecfg with the right environment |
| `doctor` | environment checks |
| `reporter` | `Event::{Log,Phase,Plan}` stream shared by CLI and GUI |

## Runtime isolation

Bottles do not call the host Wine installation by default. `runtime` downloads a
portable build from the embedded catalog (`taps/official/runtimes.toml`), verifies
its SHA256, extracts it under `Runtimes/wine/<name>/`, and records metadata next
to it. `bottle.toml` stores the selected runtime name. `wine::wine_command`
constructs an environment with:

- `WINEPREFIX` and `WINEARCH` for the bottle
- `PATH` starting with the runtime's `bin/` (so `wineboot`, `wineserver`,
  `regedit` and friends come from the same build)
- `LD_LIBRARY_PATH` and `WINEDLLPATH` pointing into the runtime's `lib/`
- `LD_PRELOAD` removed
- optional `WINEDLLOVERRIDES` from the bottle/formula

System Wine is only used when `settings.allow_system_wine = true`, which is off
by default. Fresh prefixes are created with `WINEDLLOVERRIDES=mscoree,mshtml=`
so the Mono/Gecko installers cannot block `wineboot`.

`runtime update` fetches the latest release's `sha256sums.txt` from the upstream
portable-Wine releases (or the embedded catalog when offline), compares versions
within the same architecture/family, installs the newer build, rebinds the
bottles that used the old runtime, and only then removes the old runtime. The
GUI exposes the same flow as a per-runtime "Update" button; `--check` performs
the remote check without changing anything.

## GUI

`winecellar-gui` uses `gpui-kit` (GPUI + components). Long-running work runs on
an OS thread with a `crossbeam-channel`; a GPUI async task polls the channel and
updates the activity log. The UI never calls blocking Wine operations directly.

## Safety invariants

- Never use root.
- Never delete an adopted external prefix.
- Install paths are relative, confined to `drive_c/`, and reject `..`.
- Archive extraction rejects path traversal.
- Checksums are mandatory for production formulas and runtime downloads.
- Build steps use argv by default; `shell` requires explicit formula trust and
  CLI `--allow-shell`.
- Uninstall only removes files recorded in the receipt and generated desktop
  entries.
- A bottle's Wine loader always comes from its bound managed runtime, and the
  loader is selected explicitly for the prefix architecture (32-bit runtime for
  win32, 64-bit runtime for win64).
- Runtimes are downloaded from the embedded catalog with SHA256 verification;
  custom URLs must also supply a checksum.
- Runtime removal is refused while a bottle is still bound to it.
