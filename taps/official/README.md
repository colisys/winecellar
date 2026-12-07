# Official WineCellar tap

This is the public formula repository for WineCellar:

https://github.com/colisys/winecellar-taps

It contains `tap.toml`, the formula index, assets and patches. WineCellar clones
this repository into `~/.local/share/winecellar/Taps/official` when you press
"Sync" and then indexes `Formula/*.toml` locally, so search works offline. The
built-in formulas are only used as an offline fallback when the official tap is
not a git checkout.

Layout:

```
tap.toml                 # public repository configuration
Formula/*.toml           # formulas
Formula/assets/          # files referenced by formulas
Formula/patches/         # patch series
```

## Adding a formula

1. Add `Formula/<name>.toml` with a pinned source URL and SHA256 checksum.
2. Add any assets/patches under `Formula/assets/` or `Formula/patches/`.
3. Commit and push to `main`.
4. In WineCellar: **Settings → Formula repositories → Sync** (or run
   `winecellar tap sync official`). The new formula appears in the local search.

Formulas are licensed GPL-3.0-or-later, same as WineCellar.
