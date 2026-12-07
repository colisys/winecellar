use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::bottle::Bottle;
use crate::error::{IoContext, Result};
use crate::formula::RegistryEntry;
use crate::paths::Paths;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRecord {
    /// Path relative to the bottle prefix (e.g. `drive_c/Game/file.dll`).
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppRecord {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub name_zh: Option<String>,
    pub exe: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub startup_wm_class: Option<String>,
    #[serde(default)]
    pub desktop_file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub formula: String,
    pub version: String,
    pub installed_at: String,
    pub files: Vec<FileRecord>,
    #[serde(default)]
    pub registry: Vec<RegistryEntry>,
    #[serde(default)]
    pub apps: Vec<AppRecord>,
}

impl Receipt {
    pub fn file_count(&self) -> usize {
        self.files.len()
    }
}

pub fn receipt_path(paths: &Paths, bottle: &Bottle, formula: &str) -> PathBuf {
    bottle
        .receipts_dir(paths)
        .join(format!("{}.toml", sanitize_id(formula)))
}

pub fn load(paths: &Paths, bottle: &Bottle, formula: &str) -> Result<Option<Receipt>> {
    let file = receipt_path(paths, bottle, formula);
    if !file.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&file).at(&file)?;
    Ok(Some(toml::from_str(&text)?))
}

pub fn save(paths: &Paths, bottle: &Bottle, receipt: &Receipt) -> Result<()> {
    let file = receipt_path(paths, bottle, &receipt.formula);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).at(parent)?;
    }
    let text = toml::to_string_pretty(receipt)
        .map_err(|e| crate::Error::Other(format!("cannot serialize receipt: {e}")))?;
    crate::settings::write_atomic(&file, text.as_bytes())
}

pub fn remove(paths: &Paths, bottle: &Bottle, formula: &str) -> Result<()> {
    let file = receipt_path(paths, bottle, formula);
    if file.exists() {
        std::fs::remove_file(&file).at(&file)?;
    }
    Ok(())
}

pub fn list(paths: &Paths, bottle: &Bottle) -> Result<Vec<Receipt>> {
    let dir = bottle.receipts_dir(paths);
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut receipts = Vec::new();
    for entry in std::fs::read_dir(&dir).at(&dir)? {
        let entry = entry.at(&dir)?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("toml") {
            continue;
        }
        let text = std::fs::read_to_string(&path).at(&path)?;
        match toml::from_str::<Receipt>(&text) {
            Ok(receipt) => receipts.push(receipt),
            Err(err) => tracing::warn!("ignoring invalid receipt {}: {err}", path.display()),
        }
    }
    receipts.sort_by(|a, b| a.formula.cmp(&b.formula));
    Ok(receipts)
}

pub fn sanitize_id(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_formula_id() {
        assert_eq!(sanitize_id("ra2-rust-ddraw"), "ra2-rust-ddraw");
        assert_eq!(sanitize_id("a/b c"), "a-b-c");
    }
}
