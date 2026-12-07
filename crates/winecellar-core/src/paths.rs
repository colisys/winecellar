use std::path::{Path, PathBuf};

use crate::error::{IoContext, Result};

/// All on-disk locations used by WineCellar. Everything lives under XDG dirs
/// and never requires root.
#[derive(Debug, Clone)]
pub struct Paths {
    pub data: PathBuf,
    pub config: PathBuf,
    pub cache: PathBuf,
}

impl Paths {
    pub fn discover() -> Result<Self> {
        let home = dirs::home_dir()
            .ok_or_else(|| crate::Error::Other("cannot locate home directory".into()))?;
        let data = dirs::data_dir().unwrap_or_else(|| home.join(".local/share"));
        let config = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
        let cache = dirs::cache_dir().unwrap_or_else(|| home.join(".cache"));
        Ok(Self {
            data: data.join("winecellar"),
            config: config.join("winecellar"),
            cache: cache.join("winecellar"),
        })
    }

    /// Root used by tests and `--root` style overrides.
    pub fn rooted(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            data: root.join("data"),
            config: root.join("config"),
            cache: root.join("cache"),
        }
    }

    pub fn bottles(&self) -> PathBuf {
        self.data.join("Bottles")
    }

    pub fn taps(&self) -> PathBuf {
        self.data.join("Taps")
    }

    pub fn downloads(&self) -> PathBuf {
        self.cache.join("downloads")
    }

    pub fn builds(&self) -> PathBuf {
        self.cache.join("build")
    }

    pub fn applications(&self) -> PathBuf {
        // XDG_DATA_HOME/applications, not inside winecellar.
        self.data
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("applications")
    }

    pub fn icons(&self) -> PathBuf {
        self.data.join("icons")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.toml")
    }

    pub fn ensure(&self) -> Result<()> {
        for dir in [
            self.data.clone(),
            self.bottles(),
            self.taps(),
            self.downloads(),
            self.builds(),
            self.icons(),
            self.applications(),
        ] {
            std::fs::create_dir_all(&dir).at(dir)?;
        }
        std::fs::create_dir_all(&self.config).at(&self.config)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rooted_layout_is_self_contained() {
        let p = Paths::rooted("/tmp/wc-test");
        assert_eq!(p.bottles(), PathBuf::from("/tmp/wc-test/data/Bottles"));
        assert_eq!(p.taps(), PathBuf::from("/tmp/wc-test/data/Taps"));
        assert_eq!(p.downloads(), PathBuf::from("/tmp/wc-test/cache/downloads"));
        assert_eq!(p.applications(), PathBuf::from("/tmp/wc-test/applications"));
    }
}
