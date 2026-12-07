use std::path::Path;

use crate::error::{Error, IoContext, Result};
use crate::paths::Paths;
use crate::reporter::{Event, Reporter};
use crate::settings::write_atomic;
use crate::tap::TapMeta;

const TAP: &str = include_str!("../../../taps/official/tap.toml");
const RA2_DDRAW: &str = include_str!("../../../taps/official/Formula/ra2-rust-ddraw.toml");
const HELLO_WINE: &str = include_str!("../../../taps/official/Formula/hello-wine.toml");
const DDRAW_INI: &str = include_str!("../../../taps/official/Formula/assets/ddraw.ini");
const HELLO_TXT: &str = include_str!("../../../taps/official/Formula/assets/hello.txt");
const HELLO_PATCH: &str = include_str!("../../../taps/official/Formula/patches/0001-hello.patch");
const GAME_ICON: &[u8] = include_bytes!("../../../taps/official/Formula/assets/game.png");

/// Materialize the built-in official tap under `~/.local/share/winecellar/Taps`.
/// Official files are managed by WineCellar and rewritten on startup so a
/// bundled upgrade brings new formulas along.
pub fn install(paths: &Paths, reporter: &dyn Reporter) -> Result<()> {
    let root = paths.taps().join("official");
    if root.join(".git").is_dir() {
        reporter.report(Event::Log(format!(
            "official tap is a git checkout at {}",
            root.display()
        )));
        return Ok(());
    }
    let formula_dir = root.join("Formula");
    let assets = formula_dir.join("assets");
    let patches = formula_dir.join("patches");
    for dir in [&root, &formula_dir, &assets, &patches] {
        std::fs::create_dir_all(dir).at(dir)?;
    }

    let meta_file = root.join("tap.toml");
    if !meta_file.exists() {
        write_atomic(&meta_file, TAP.as_bytes())?;
    } else if let Ok(text) = std::fs::read_to_string(&meta_file) {
        if let Ok(mut meta) = toml::from_str::<TapMeta>(&text) {
            let embedded: TapMeta = toml::from_str(TAP)
                .map_err(|e| Error::Other(format!("invalid embedded tap config: {e}")))?;
            let mut changed = false;
            if meta.url.is_none() {
                meta.url = embedded.url;
                changed = true;
            }
            if meta.branch.is_none() {
                meta.branch = embedded.branch;
                changed = true;
            }
            if meta.homepage.is_none() {
                meta.homepage = embedded.homepage;
                changed = true;
            }
            if changed {
                let updated = toml::to_string_pretty(&meta)
                    .map_err(|e| Error::Other(format!("cannot serialize tap config: {e}")))?;
                write_atomic(&meta_file, updated.as_bytes())?;
            }
        }
    }
    write_if_changed(
        &formula_dir.join("ra2-rust-ddraw.toml"),
        RA2_DDRAW.as_bytes(),
    )?;
    write_if_changed(&formula_dir.join("hello-wine.toml"), HELLO_WINE.as_bytes())?;
    write_if_changed(&assets.join("ddraw.ini"), DDRAW_INI.as_bytes())?;
    write_if_changed(&assets.join("hello.txt"), HELLO_TXT.as_bytes())?;
    write_if_changed(&assets.join("game.png"), GAME_ICON)?;
    write_if_changed(&patches.join("0001-hello.patch"), HELLO_PATCH.as_bytes())?;
    reporter.report(Event::Log(format!(
        "official tap ready at {}",
        root.display()
    )));
    Ok(())
}

pub fn official_root(paths: &Paths) -> std::path::PathBuf {
    paths.taps().join("official")
}

fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Ok(existing) = std::fs::read(path) {
        if existing == bytes {
            return Ok(());
        }
    }
    write_atomic(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_formulas_validate() {
        for text in [RA2_DDRAW, HELLO_WINE] {
            let formula: crate::formula::Formula = toml::from_str(text).unwrap();
            formula.validate().unwrap();
        }
    }
}
