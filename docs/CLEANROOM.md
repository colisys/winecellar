# Clean-room statement

WineCellar is an independent implementation.

- No source code from CrossOver, Homebrew, MacPorts, Lutris, Bottles or
  PlayOnLinux has been copied into this repository.
- Public, high-level ideas — taps, formulas, checksums, patches, receipts,
  "bottles" as a user-facing name for Wine prefixes, and generated desktop
  launchers — are used as concepts only. The TOML schema, CLI surface, data
  layout and implementation are original.
- Third-party crates are used under their own licenses, notably GPUI and
  gpui-kit (Apache-2.0). Apache-2.0 and MIT dependencies are compatible with
  GPL-3.0-or-later. WineCellar's own code is GPL-3.0-or-later.
- External programs (`wine`, `patch`, `git`, `wineboot`, `regedit`,
  `update-desktop-database`) are invoked as separate processes and are not
  linked into WineCellar. Portable Wine builds are downloaded from the embedded
  runtime catalog and run as separate executables under the user's data
  directory.

If you believe a file violates this statement, please open an issue with the
specific path and source.
