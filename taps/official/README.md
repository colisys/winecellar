# Official WineCellar tap

This is the public formula repository for WineCellar:

https://github.com/colisys/winecellar-taps

Every top-level folder is one formula with its own `formula.toml`, `assets/`
and `patches/`. WineCellar clones this repository into
`~/.local/share/winecellar/Taps/official` when you press "Sync" and then indexes
every `formula.toml` locally, so search works offline. The built-in formulas are
only used as an offline fallback when the official tap is not a git checkout.

Layout:

```
tap.toml                 # public repository configuration
hello-wine/
  formula.toml
  assets/hello.txt
  patches/0001-hello.patch
ra2-rust-ddraw/
  formula.toml
  assets/ddraw.ini
  assets/game.png
```

## Adding a formula

1. Create a new top-level folder, e.g. `my-app/`.
2. Add `my-app/formula.toml` with a pinned source URL and SHA256 checksum.
3. Put assets/patches under `my-app/assets/` and `my-app/patches/`; paths in
   the formula are relative to `my-app/`.
4. Commit and push to `main`.
5. In WineCellar: **Settings → Formula repositories → Sync** (or run
   `winecellar tap sync official`). The new formula appears in the local search.

Formulas are licensed GPL-3.0-or-later, same as WineCellar.
