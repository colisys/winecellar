use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{IoContext, Result};
use crate::paths::Paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Language {
    #[default]
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en")]
    En,
}

impl Language {
    pub fn label(self) -> &'static str {
        match self {
            Language::ZhCn => "中文",
            Language::En => "English",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Language::ZhCn => Language::En,
            Language::En => Language::ZhCn,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WinArch {
    #[serde(rename = "win32")]
    Win32,
    #[serde(rename = "win64")]
    Win64,
}

impl Default for WinArch {
    fn default() -> Self {
        WinArch::Win32
    }
}

impl WinArch {
    pub fn id(self) -> &'static str {
        match self {
            WinArch::Win32 => "win32",
            WinArch::Win64 => "win64",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WinArch::Win32 => "32-bit",
            WinArch::Win64 => "64-bit",
        }
    }
}

impl std::str::FromStr for WinArch {
    type Err = crate::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "win32" | "32" | "32bit" | "i386" | "i686" => Ok(WinArch::Win32),
            "win64" | "64" | "64bit" | "amd64" | "x86_64" => Ok(WinArch::Win64),
            other => Err(crate::Error::Other(format!(
                "unknown architecture {other:?}; use win32 or win64"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub default_arch: WinArch,
    pub default_windows_version: String,
    pub wine_bin: Option<PathBuf>,
    pub sync_desktop: bool,
    /// Escape hatch for the host Wine installation. Off by default: bottles
    /// use a WineCellar-managed portable runtime.
    #[serde(default)]
    pub allow_system_wine: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::ZhCn,
            default_arch: WinArch::Win32,
            default_windows_version: "win10".into(),
            wine_bin: None,
            sync_desktop: true,
            allow_system_wine: false,
        }
    }
}

impl Settings {
    pub fn load(paths: &Paths) -> Result<Self> {
        let file = paths.settings_file();
        if !file.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&file).at(&file)?;
        let mut settings: Settings = toml::from_str(&text)?;
        if settings.default_windows_version.trim().is_empty() {
            settings.default_windows_version = "win10".into();
        }
        Ok(settings)
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        paths.ensure()?;
        let file = paths.settings_file();
        let text = toml::to_string_pretty(self)
            .map_err(|e| crate::Error::Other(format!("cannot serialize settings: {e}")))?;
        write_atomic(&file, text.as_bytes())
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).at(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|s| s.to_str()).unwrap_or("tmp")
    ));
    std::fs::write(&tmp, bytes).at(&tmp)?;
    std::fs::rename(&tmp, path).at(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arch_parse() {
        use std::str::FromStr;
        assert_eq!(WinArch::from_str("win32").unwrap(), WinArch::Win32);
        assert_eq!(WinArch::from_str("WIN64").unwrap(), WinArch::Win64);
        assert!(WinArch::from_str("sparc").is_err());
    }

    #[test]
    fn settings_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::rooted(dir.path());
        let mut s = Settings::default();
        s.language = Language::En;
        s.default_arch = WinArch::Win64;
        s.save(&paths).unwrap();
        let loaded = Settings::load(&paths).unwrap();
        assert_eq!(loaded.language, Language::En);
        assert_eq!(loaded.default_arch, WinArch::Win64);
    }
}
