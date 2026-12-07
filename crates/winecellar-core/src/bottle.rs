use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, IoContext, Result};
use crate::paths::Paths;
use crate::runtime::InstalledRuntime;
use crate::settings::{write_atomic, WinArch};
use crate::wine;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bottle {
    pub name: String,
    pub slug: String,
    pub arch: WinArch,
    pub windows_version: String,
    pub prefix_path: PathBuf,
    pub created_at: String,
    /// True when WineCellar created the prefix inside its own Bottles dir.
    /// Adopted prefixes point at an external directory and are never deleted.
    #[serde(default)]
    pub managed: bool,
    #[serde(default)]
    pub dll_overrides: String,
    /// Name of the WineCellar-managed runtime bound to this bottle.
    #[serde(default)]
    pub runtime: Option<String>,
}

impl Bottle {
    pub fn drive_c(&self) -> PathBuf {
        self.prefix_path.join("drive_c")
    }

    pub fn meta_dir(&self, paths: &Paths) -> PathBuf {
        paths.bottles().join(&self.slug)
    }

    pub fn receipts_dir(&self, paths: &Paths) -> PathBuf {
        self.meta_dir(paths).join(".winecellar/receipts")
    }

    pub fn icons_dir(&self, paths: &Paths) -> PathBuf {
        self.meta_dir(paths).join(".winecellar/icons")
    }

    pub fn is_managed(&self, paths: &Paths) -> bool {
        self.managed && self.prefix_path.starts_with(paths.bottles())
    }
}

#[derive(Debug, Clone)]
pub struct CreateBottleOptions {
    pub name: String,
    pub arch: WinArch,
    pub windows_version: String,
    /// Run `wineboot -u` after creating metadata. Tests set this to false.
    pub init_prefix: bool,
    pub runtime: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AdoptBottleOptions {
    pub name: String,
    pub prefix_path: PathBuf,
    pub arch: WinArch,
    pub windows_version: String,
    pub runtime: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BottleStore {
    paths: Paths,
}

impl BottleStore {
    pub fn new(paths: Paths) -> Self {
        Self { paths }
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn list(&self) -> Result<Vec<Bottle>> {
        let dir = self.paths.bottles();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut bottles = Vec::new();
        for entry in std::fs::read_dir(&dir).at(&dir)? {
            let entry = entry.at(&dir)?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let meta = path.join("bottle.toml");
            if !meta.exists() {
                continue;
            }
            match read_bottle(&meta) {
                Ok(bottle) => bottles.push(bottle),
                Err(err) => {
                    tracing::warn!("ignoring invalid bottle metadata {}: {err}", meta.display())
                }
            }
        }
        bottles.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(bottles)
    }

    pub fn get(&self, name_or_slug: &str) -> Result<Bottle> {
        let wanted = name_or_slug.to_lowercase();
        for bottle in self.list()? {
            if bottle.slug.to_lowercase() == wanted || bottle.name.to_lowercase() == wanted {
                return Ok(bottle);
            }
        }
        Err(Error::BottleNotFound(name_or_slug.to_string()))
    }

    pub fn create(
        &self,
        options: CreateBottleOptions,
        runtime: Option<&InstalledRuntime>,
    ) -> Result<Bottle> {
        validate_name(&options.name)?;
        self.paths.ensure()?;
        if let Some(rt) = runtime {
            if rt.meta.arch != options.arch {
                return Err(Error::RuntimeArchMismatch {
                    runtime: rt.meta.name.clone(),
                    expected: options.arch.label().to_string(),
                    actual: rt.meta.arch.label().to_string(),
                });
            }
        }

        let slug = self.unique_slug(&options.name)?;
        let meta_dir = self.paths.bottles().join(&slug);
        let prefix_path = meta_dir.join("prefix");
        let runtime_name = options
            .runtime
            .clone()
            .or_else(|| runtime.map(|rt| rt.meta.name.clone()));
        let bottle = Bottle {
            name: options.name.trim().to_string(),
            slug,
            arch: options.arch,
            windows_version: normalize_winver(&options.windows_version),
            prefix_path,
            created_at: now(),
            managed: true,
            dll_overrides: String::new(),
            runtime: runtime_name,
        };

        if options.init_prefix {
            let rt = runtime.ok_or_else(|| {
                Error::InvalidBottle("creating a prefix requires a managed Wine runtime".into())
            })?;
            let wine = rt.wine_install()?;
            wine::init_prefix(&wine, &bottle.prefix_path, bottle.arch)?;
        } else {
            std::fs::create_dir_all(bottle.drive_c()).at(bottle.drive_c())?;
        }
        self.write_meta(&bottle)?;
        std::fs::create_dir_all(bottle.receipts_dir(&self.paths))
            .at(bottle.receipts_dir(&self.paths))?;
        Ok(bottle)
    }

    pub fn adopt(
        &self,
        options: AdoptBottleOptions,
        runtime: Option<&InstalledRuntime>,
    ) -> Result<Bottle> {
        validate_name(&options.name)?;
        if let Some(rt) = runtime {
            if rt.meta.arch != options.arch {
                return Err(Error::RuntimeArchMismatch {
                    runtime: rt.meta.name.clone(),
                    expected: options.arch.label().to_string(),
                    actual: rt.meta.arch.label().to_string(),
                });
            }
        }
        let prefix = options.prefix_path;
        if !prefix.is_dir() {
            return Err(Error::InvalidBottle(format!(
                "prefix directory does not exist: {}",
                prefix.display()
            )));
        }
        if !prefix.join("drive_c").is_dir() {
            return Err(Error::InvalidBottle(format!(
                "{} does not look like a Wine prefix (missing drive_c)",
                prefix.display()
            )));
        }
        self.paths.ensure()?;
        let slug = self.unique_slug(&options.name)?;
        let runtime_name = options
            .runtime
            .clone()
            .or_else(|| runtime.map(|rt| rt.meta.name.clone()));
        let bottle = Bottle {
            name: options.name.trim().to_string(),
            slug,
            arch: options.arch,
            windows_version: normalize_winver(&options.windows_version),
            prefix_path: prefix,
            created_at: now(),
            managed: false,
            dll_overrides: String::new(),
            runtime: runtime_name,
        };
        self.write_meta(&bottle)?;
        std::fs::create_dir_all(bottle.receipts_dir(&self.paths))
            .at(bottle.receipts_dir(&self.paths))?;
        Ok(bottle)
    }

    pub fn set_runtime(&self, name_or_slug: &str, runtime: Option<String>) -> Result<Bottle> {
        let mut bottle = self.get(name_or_slug)?;
        bottle.runtime = runtime;
        self.write_meta(&bottle)?;
        Ok(bottle)
    }

    pub fn write_meta(&self, bottle: &Bottle) -> Result<()> {
        let dir = bottle.meta_dir(&self.paths);
        std::fs::create_dir_all(&dir).at(&dir)?;
        let text = toml::to_string_pretty(bottle)
            .map_err(|e| Error::Other(format!("cannot serialize bottle: {e}")))?;
        write_atomic(&dir.join("bottle.toml"), text.as_bytes())
    }

    /// Removes WineCellar metadata. Never deletes an adopted external prefix.
    /// For managed bottles, `purge` also deletes the prefix directory.
    pub fn remove(&self, name_or_slug: &str, purge: bool) -> Result<Bottle> {
        let bottle = self.get(name_or_slug)?;
        let meta_dir = bottle.meta_dir(&self.paths);
        if bottle.is_managed(&self.paths) {
            if purge {
                std::fs::remove_dir_all(&meta_dir).at(&meta_dir)?;
            } else {
                std::fs::remove_file(meta_dir.join("bottle.toml"))
                    .at(meta_dir.join("bottle.toml"))?;
            }
        } else {
            // Adopted: only our metadata is removed. The prefix is untouched.
            let _ = purge;
            std::fs::remove_dir_all(&meta_dir).at(&meta_dir)?;
        }
        Ok(bottle)
    }

    fn unique_slug(&self, name: &str) -> Result<String> {
        let base = slugify(name);
        let mut candidate = base.clone();
        let mut n = 2;
        while self.paths.bottles().join(&candidate).exists() {
            candidate = format!("{base}-{n}");
            n += 1;
            if n > 999 {
                return Err(Error::InvalidBottle(
                    "too many bottles with the same name".into(),
                ));
            }
        }
        Ok(candidate)
    }
}

fn read_bottle(meta: &Path) -> Result<Bottle> {
    let text = std::fs::read_to_string(meta).at(meta)?;
    let mut bottle: Bottle = toml::from_str(&text)?;
    if bottle.slug.trim().is_empty() {
        bottle.slug = slugify(&bottle.name);
    }
    Ok(bottle)
}

fn validate_name(name: &str) -> Result<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(Error::InvalidBottle("name cannot be empty".into()));
    }
    if trimmed.len() > 64 {
        return Err(Error::InvalidBottle(
            "name is too long (max 64 chars)".into(),
        ));
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err(Error::InvalidBottle(
            "name contains illegal characters".into(),
        ));
    }
    Ok(())
}

pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if ch == '-' || ch == '_' || ch == '.' {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').trim_matches('.').to_string();
    if out.is_empty() {
        format!("bottle-{}", now_millis())
    } else {
        out
    }
}

fn normalize_winver(value: &str) -> String {
    let value = value.trim().to_ascii_lowercase();
    if value.is_empty() {
        "win10".into()
    } else {
        value
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, BottleStore) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::rooted(dir.path());
        (dir, BottleStore::new(paths))
    }

    #[test]
    fn create_writes_metadata_without_wine() {
        let (_dir, store) = store();
        let bottle = store
            .create(
                CreateBottleOptions {
                    name: "My Game".into(),
                    arch: WinArch::Win32,
                    windows_version: "win10".into(),
                    init_prefix: false,
                    runtime: None,
                },
                None,
            )
            .unwrap();
        assert_eq!(bottle.slug, "my-game");
        assert!(bottle.drive_c().is_dir());
        let loaded = store.get("my-game").unwrap();
        assert_eq!(loaded.name, "My Game");
    }

    #[test]
    fn adopt_external_prefix_is_not_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::rooted(dir.path().join("wc"));
        let store = BottleStore::new(paths);
        let external = dir.path().join("external");
        std::fs::create_dir_all(external.join("drive_c")).unwrap();
        store
            .adopt(
                AdoptBottleOptions {
                    name: "adopted".into(),
                    prefix_path: external.clone(),
                    arch: WinArch::Win32,
                    windows_version: "win10".into(),
                    runtime: None,
                },
                None,
            )
            .unwrap();
        store.remove("adopted", true).unwrap();
        assert!(external.join("drive_c").is_dir());
    }

    #[test]
    fn slugify_keeps_safe_ascii() {
        assert_eq!(slugify("Red Alert 2"), "red-alert-2");
        assert_eq!(slugify("红色警戒2"), "2");
        assert!(slugify("!!!").starts_with("bottle-"));
    }
}
