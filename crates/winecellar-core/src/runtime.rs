use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::bottle::{Bottle, BottleStore};
use crate::error::{Error, IoContext, Result};
use crate::formula::{ExtractMode, Source};
use crate::paths::Paths;
use crate::reporter::{Event, Reporter};
use crate::settings::{write_atomic, Settings, WinArch};
use crate::source::SourceFetcher;
use crate::wine::WineInstall;

const CATALOG: &str = include_str!("../../../taps/official/runtimes.toml");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeCatalogEntry {
    pub name: String,
    pub version: String,
    pub arch: WinArch,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeMeta {
    pub name: String,
    pub version: String,
    pub arch: WinArch,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub installed_at: String,
}

#[derive(Debug, Clone)]
pub struct InstalledRuntime {
    pub meta: RuntimeMeta,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub enum RuntimeUpdate {
    UpToDate(InstalledRuntime),
    Updated {
        previous: InstalledRuntime,
        current: InstalledRuntime,
    },
}

impl InstalledRuntime {
    pub fn available_update(&self) -> Result<Option<RuntimeCatalogEntry>> {
        Ok(find_update_in_catalog(
            &self.meta,
            &RuntimeStore::catalog()?,
        ))
    }

    pub fn check_remote_update(&self) -> Result<Option<RuntimeCatalogEntry>> {
        Ok(find_update_in_catalog(
            &self.meta,
            &RuntimeStore::remote_catalog()?,
        ))
    }

    pub fn wine_install(&self) -> Result<WineInstall> {
        if !self.path.is_dir() {
            return Err(Error::RuntimeNotFound(self.meta.name.clone()));
        }
        let bin = self.path.join("bin");
        let wine = bin.join("wine");
        let wine64 = bin.join("wine64");
        if !wine.is_file() && !wine64.is_file() {
            return Err(Error::InvalidRuntime(format!(
                "{} has no bin/wine or bin/wine64",
                self.path.display()
            )));
        }
        let wine_exists = wine.is_file().then_some(wine.clone());
        let wine64_exists = wine64.is_file().then_some(wine64);
        let wine = wine_exists.clone().or_else(|| wine64_exists.clone());
        let (wine32, wine64) = match self.meta.arch {
            WinArch::Win32 => (wine_exists, wine64_exists),
            WinArch::Win64 => (None, wine64_exists.or(wine_exists)),
        };
        Ok(WineInstall {
            wine,
            wine32,
            wine64,
            winetricks: crate::wine::find_in_path("winetricks"),
            root: Some(self.path.clone()),
        })
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeStore {
    paths: Paths,
}

impl RuntimeStore {
    pub fn new(paths: Paths) -> Self {
        Self { paths }
    }

    pub fn root(&self) -> PathBuf {
        self.paths.data.join("Runtimes/wine")
    }

    pub fn catalog() -> Result<Vec<RuntimeCatalogEntry>> {
        #[derive(Deserialize)]
        struct CatalogFile {
            runtime: Vec<RuntimeCatalogEntry>,
        }
        let file: CatalogFile = toml::from_str(CATALOG)
            .map_err(|e| Error::Other(format!("invalid embedded runtime catalog: {e}")))?;
        Ok(file.runtime)
    }

    pub fn remote_catalog() -> Result<Vec<RuntimeCatalogEntry>> {
        let url = mirror_url(
            "https://github.com/Kron4ek/Wine-Builds/releases/latest/download/sha256sums.txt",
        );
        let response = ureq::get(&url)
            .set("User-Agent", "WineCellar")
            .call()
            .map_err(|e| Error::Other(format!("update check failed: {e}")))?;
        let text = response
            .into_string()
            .map_err(|e| Error::Other(format!("update check failed: {e}")))?;
        Ok(parse_remote_catalog(&text))
    }

    pub fn list(&self) -> Result<Vec<InstalledRuntime>> {
        let root = self.root();
        if !root.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&root).at(&root)? {
            let entry = entry.at(&root)?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("toml") {
                continue;
            }
            let text = std::fs::read_to_string(&path).at(&path)?;
            let meta: RuntimeMeta = match toml::from_str(&text) {
                Ok(meta) => meta,
                Err(err) => {
                    tracing::warn!(
                        "ignoring invalid runtime metadata {}: {err}",
                        path.display()
                    );
                    continue;
                }
            };
            let dir = root.join(&meta.name);
            if dir.is_dir() {
                out.push(InstalledRuntime { meta, path: dir });
            }
        }
        out.sort_by(|a, b| a.meta.name.cmp(&b.meta.name));
        Ok(out)
    }

    pub fn get(&self, name: &str) -> Result<InstalledRuntime> {
        self.list()?
            .into_iter()
            .find(|rt| rt.meta.name == name)
            .ok_or_else(|| Error::RuntimeNotFound(name.to_string()))
    }

    pub fn find_for_arch(&self, arch: WinArch) -> Result<Option<InstalledRuntime>> {
        let mut matches: Vec<_> = self
            .list()?
            .into_iter()
            .filter(|rt| rt.meta.arch == arch)
            .collect();
        matches.sort_by(|a, b| a.meta.name.cmp(&b.meta.name));
        Ok(matches.into_iter().next())
    }

    pub fn install_catalog(&self, name: &str, reporter: &dyn Reporter) -> Result<InstalledRuntime> {
        let entry = Self::catalog()?
            .into_iter()
            .find(|entry| entry.name == name)
            .ok_or_else(|| Error::RuntimeNotFound(name.to_string()))?;
        self.install_entry(&entry, reporter)
    }

    pub fn install_entry(
        &self,
        entry: &RuntimeCatalogEntry,
        reporter: &dyn Reporter,
    ) -> Result<InstalledRuntime> {
        validate_runtime_name(&entry.name)?;
        if entry.sha256.len() != 64 {
            return Err(Error::InvalidRuntime(format!(
                "runtime {} must declare a 64-character sha256",
                entry.name
            )));
        }
        self.paths.ensure()?;
        let dest = self.root().join(&entry.name);
        if dest.exists() {
            return Err(Error::InvalidRuntime(format!(
                "runtime {} is already installed at {}",
                entry.name,
                dest.display()
            )));
        }

        let tmp = self.paths.builds().join(format!("runtime-{}", entry.name));
        if tmp.exists() {
            std::fs::remove_dir_all(&tmp).at(&tmp)?;
        }
        std::fs::create_dir_all(&tmp).at(&tmp)?;

        reporter.report(Event::Phase {
            name: format!("download {}", entry.name),
            current: 1,
            total: 3,
        });
        let url = mirror_url(&entry.url);
        let filename = entry
            .url
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("wine.tar.xz")
            .to_string();
        let source = Source {
            url,
            sha256: entry.sha256.clone(),
            filename: Some(filename),
            extract: ExtractMode::Archive,
        };
        let fetcher = SourceFetcher::new(self.paths.downloads());
        let archive = fetcher.fetch(&source, None, reporter)?;

        reporter.report(Event::Phase {
            name: format!("extract {}", entry.name),
            current: 2,
            total: 3,
        });
        let extracted = tmp.join("extracted");
        std::fs::create_dir_all(&extracted).at(&extracted)?;
        fetcher.extract(&archive, &extracted, ExtractMode::Archive, reporter)?;
        let payload = single_top_dir(&extracted)?;
        if !payload.join("bin/wine").is_file() && !payload.join("bin/wine64").is_file() {
            return Err(Error::InvalidRuntime(format!(
                "{} does not contain bin/wine or bin/wine64",
                entry.name
            )));
        }

        reporter.report(Event::Phase {
            name: format!("install {}", entry.name),
            current: 3,
            total: 3,
        });
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).at(parent)?;
        }
        if std::fs::rename(&payload, &dest).is_err() {
            copy_tree(&payload, &dest)?;
        }
        let meta = RuntimeMeta {
            name: entry.name.clone(),
            version: entry.version.clone(),
            arch: entry.arch,
            url: entry.url.clone(),
            sha256: entry.sha256.clone(),
            size: entry.size,
            installed_at: chrono::Utc::now().to_rfc3339(),
        };
        let meta_path = self.root().join(format!("{}.toml", entry.name));
        write_atomic(
            &meta_path,
            toml::to_string_pretty(&meta)
                .map_err(|e| Error::Other(format!("cannot serialize runtime metadata: {e}")))?
                .as_bytes(),
        )?;
        let _ = std::fs::remove_dir_all(&tmp);
        reporter.report(Event::Log(format!(
            "runtime {} installed at {}",
            entry.name,
            dest.display()
        )));
        Ok(InstalledRuntime { meta, path: dest })
    }

    pub fn update(&self, name: &str, reporter: &dyn Reporter) -> Result<RuntimeUpdate> {
        let previous = self.get(name)?;
        let catalog = match Self::remote_catalog() {
            Ok(catalog) if !catalog.is_empty() => catalog,
            Ok(_) => {
                reporter.report(Event::Log(
                    "update check returned no runtimes; using the embedded catalog".into(),
                ));
                Self::catalog()?
            }
            Err(err) => {
                reporter.report(Event::Log(format!(
                    "update check failed: {err}; using the embedded catalog"
                )));
                Self::catalog()?
            }
        };
        let Some(entry) = find_update_in_catalog(&previous.meta, &catalog) else {
            return Ok(RuntimeUpdate::UpToDate(previous));
        };
        reporter.report(Event::Log(format!(
            "updating runtime {} -> {}",
            previous.meta.name, entry.name
        )));
        let current = match self.get(&entry.name) {
            Ok(runtime) => runtime,
            Err(Error::RuntimeNotFound(_)) => self.install_entry(&entry, reporter)?,
            Err(err) => return Err(err),
        };

        let bottles = BottleStore::new(self.paths.clone());
        for bottle in bottles.list()? {
            if bottle.runtime.as_deref() == Some(name) {
                reporter.report(Event::Log(format!(
                    "rebinding bottle {} to {}",
                    bottle.name, entry.name
                )));
                bottles.set_runtime(&bottle.name, Some(entry.name.clone()))?;
            }
        }

        if let Err(err) = self.remove(name) {
            reporter.report(Event::Log(format!(
                "previous runtime {} was left in place: {err}",
                previous.meta.name
            )));
        }
        Ok(RuntimeUpdate::Updated { previous, current })
    }

    pub fn remove(&self, name: &str) -> Result<InstalledRuntime> {
        let runtime = self.get(name)?;
        let bottles = BottleStore::new(self.paths.clone()).list()?;
        if let Some(bottle) = bottles
            .iter()
            .find(|bottle| bottle.runtime.as_deref() == Some(name))
        {
            return Err(Error::InvalidRuntime(format!(
                "runtime {name} is still bound to bottle {}; rebind it first",
                bottle.name
            )));
        }
        std::fs::remove_dir_all(&runtime.path).at(&runtime.path)?;
        let meta = self.root().join(format!("{}.toml", name));
        if meta.exists() {
            std::fs::remove_file(&meta).at(&meta)?;
        }
        Ok(runtime)
    }
}

pub fn resolve_wine(paths: &Paths, settings: &Settings, bottle: &Bottle) -> Result<WineInstall> {
    if let Some(name) = &bottle.runtime {
        let runtime = RuntimeStore::new(paths.clone()).get(name)?;
        if runtime.meta.arch != bottle.arch {
            return Err(Error::RuntimeArchMismatch {
                runtime: runtime.meta.name.clone(),
                expected: bottle.arch.label().to_string(),
                actual: runtime.meta.arch.label().to_string(),
            });
        }
        return runtime.wine_install();
    }
    if settings.allow_system_wine {
        let wine = WineInstall::discover(settings.wine_bin.as_deref());
        wine.require_loader(bottle.arch)?;
        return Ok(wine);
    }
    Err(Error::NoRuntimeForBottle {
        bottle: bottle.slug.clone(),
        arch: bottle.arch.label().to_string(),
    })
}

fn validate_runtime_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(Error::InvalidRuntime(format!(
            "invalid runtime name {name:?}"
        )));
    }
    Ok(())
}

/// Allow users in slow networks to prefix GitHub release URLs with a mirror.
/// Example: WINE_CELLAR_GITHUB_MIRROR=https://gh-proxy.com/
fn mirror_url(url: &str) -> String {
    let Ok(prefix) = std::env::var("WINE_CELLAR_GITHUB_MIRROR") else {
        return url.to_string();
    };
    let prefix = prefix.trim();
    if prefix.is_empty() || !url.starts_with("https://github.com/") {
        return url.to_string();
    }
    format!("{}/{}", prefix.trim_end_matches('/'), url)
}

fn single_top_dir(root: &Path) -> Result<PathBuf> {
    let mut dirs = Vec::new();
    let mut loose_files = 0usize;
    for entry in std::fs::read_dir(root).at(root)? {
        let entry = entry.at(root)?;
        if entry.file_type().at(&entry.path())?.is_dir() {
            dirs.push(entry.path());
        } else {
            loose_files += 1;
        }
    }
    if dirs.len() == 1 && loose_files == 0 {
        Ok(dirs.remove(0))
    } else {
        Ok(root.to_path_buf())
    }
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).at(to)?;
    for entry in WalkDir::new(from).into_iter() {
        let entry = entry.map_err(|e| Error::Other(format!("cannot copy runtime tree: {e}")))?;
        let rel = entry
            .path()
            .strip_prefix(from)
            .map_err(|e| Error::Other(format!("cannot copy runtime tree: {e}")))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let dest = to.join(rel);
        let file_type = entry.file_type();
        if file_type.is_dir() {
            std::fs::create_dir_all(&dest).at(&dest)?;
        } else if file_type.is_symlink() {
            let target = std::fs::read_link(entry.path()).at(entry.path())?;
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).at(parent)?;
            }
            let _ = std::fs::remove_file(&dest);
            std::os::unix::fs::symlink(target, &dest).at(&dest)?;
        } else {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).at(parent)?;
            }
            std::fs::copy(entry.path(), &dest).at(&dest)?;
        }
    }
    Ok(())
}

fn parse_remote_catalog(text: &str) -> Vec<RuntimeCatalogEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(sha) = parts.next() else { continue };
        let Some(raw_name) = parts.next() else {
            continue;
        };
        let file = raw_name.trim_start_matches('*');
        if sha.len() != 64 || !file.starts_with("wine-") || !file.ends_with(".tar.xz") {
            continue;
        }
        let Some(name) = file.strip_suffix(".tar.xz") else {
            continue;
        };
        let Some(stem) = name.strip_prefix("wine-") else {
            continue;
        };
        let (version, suffix) = if let Some(version) = stem.strip_suffix("-amd64-wow64") {
            (version, "amd64-wow64")
        } else if let Some(version) = stem.strip_suffix("-amd64") {
            (version, "amd64")
        } else if let Some(version) = stem.strip_suffix("-x86") {
            (version, "x86")
        } else {
            continue;
        };
        let arch = if suffix == "x86" {
            WinArch::Win32
        } else {
            WinArch::Win64
        };
        let notes = match suffix {
            "x86" => "32-bit Wine for win32 prefixes",
            "amd64" => "64-bit Wine for win64 prefixes",
            _ => "64-bit Wine with WoW64; can run 32-bit applications in a 64-bit prefix",
        };
        out.push(RuntimeCatalogEntry {
            name: name.to_string(),
            version: version.to_string(),
            arch,
            url: format!(
                "https://github.com/Kron4ek/Wine-Builds/releases/download/{version}/{file}"
            ),
            sha256: sha.to_string(),
            size: 0,
            notes: notes.to_string(),
        });
    }
    out
}

fn version_key(version: &str) -> Vec<u64> {
    version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

fn family_key(name: &str, version: &str) -> String {
    name.replace(&format!("-{version}"), "")
}

fn find_update_in_catalog(
    installed: &RuntimeMeta,
    catalog: &[RuntimeCatalogEntry],
) -> Option<RuntimeCatalogEntry> {
    let family = family_key(&installed.name, &installed.version);
    let current = version_key(&installed.version);
    catalog
        .iter()
        .filter(|entry| entry.arch == installed.arch)
        .filter(|entry| family_key(&entry.name, &entry.version) == family)
        .filter(|entry| version_key(&entry.version) > current)
        .max_by(|a, b| version_key(&a.version).cmp(&version_key(&b.version)))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_is_valid() {
        let catalog = RuntimeStore::catalog().unwrap();
        assert!(catalog.iter().any(|r| r.arch == WinArch::Win32));
        assert!(catalog.iter().any(|r| r.arch == WinArch::Win64));
        for entry in catalog {
            assert_eq!(entry.sha256.len(), 64, "{}", entry.name);
            assert!(entry.url.contains("wine"));
        }
    }

    #[test]
    fn fake_runtime_is_listed_and_converted() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::rooted(dir.path());
        let store = RuntimeStore::new(paths.clone());
        let rt_dir = store.root().join("wine-test-x86");
        std::fs::create_dir_all(rt_dir.join("bin")).unwrap();
        std::fs::write(rt_dir.join("bin/wine"), "#!/bin/sh\n").unwrap();
        let meta = RuntimeMeta {
            name: "wine-test-x86".into(),
            version: "1".into(),
            arch: WinArch::Win32,
            url: "https://example.invalid/wine.tar.xz".into(),
            sha256: "a".repeat(64),
            size: 1,
            installed_at: "now".into(),
        };
        std::fs::create_dir_all(store.root()).unwrap();
        std::fs::write(
            store.root().join("wine-test-x86.toml"),
            toml::to_string(&meta).unwrap(),
        )
        .unwrap();
        let listed = store.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].meta.name, "wine-test-x86");
        let install = listed[0].wine_install().unwrap();
        assert!(install.root.is_some());
        assert!(install.loader_for(WinArch::Win32).is_ok());
    }

    #[test]
    fn finds_newer_runtime_in_same_family() {
        let entry = |name: &str, version: &str, arch: WinArch| RuntimeCatalogEntry {
            name: name.into(),
            version: version.into(),
            arch,
            url: format!("https://example.invalid/{name}.tar.xz"),
            sha256: "c".repeat(64),
            size: 1,
            notes: String::new(),
        };
        let installed = RuntimeMeta {
            name: "wine-11.23-x86".into(),
            version: "11.23".into(),
            arch: WinArch::Win32,
            url: String::new(),
            sha256: "d".repeat(64),
            size: 1,
            installed_at: "now".into(),
        };
        let catalog = vec![
            entry("wine-11.22-x86", "11.22", WinArch::Win32),
            entry("wine-11.23-x86", "11.23", WinArch::Win32),
            entry("wine-11.24-x86", "11.24", WinArch::Win32),
            entry("wine-11.24-amd64", "11.24", WinArch::Win64),
        ];
        let update = find_update_in_catalog(&installed, &catalog).unwrap();
        assert_eq!(update.name, "wine-11.24-x86");

        let latest = RuntimeMeta {
            name: "wine-11.24-x86".into(),
            version: "11.24".into(),
            ..installed
        };
        assert!(find_update_in_catalog(&latest, &catalog).is_none());
    }

    #[test]
    fn parses_remote_sha256sums() {
        let hash_a = "a".repeat(64);
        let hash_b = "b".repeat(64);
        let hash_c = "c".repeat(64);
        let text = format!(
            "{hash_a}  wine-11.24-x86.tar.xz\n{hash_b}  wine-11.24-amd64.tar.xz\n{hash_c}  wine-11.24-amd64-wow64.tar.xz\n"
        );
        let catalog = parse_remote_catalog(&text);
        assert_eq!(catalog.len(), 3);
        assert_eq!(catalog[0].name, "wine-11.24-x86");
        assert_eq!(catalog[0].version, "11.24");
        assert_eq!(catalog[0].arch, WinArch::Win32);
        assert!(catalog[0].url.contains("/download/11.24/"));
        assert_eq!(catalog[2].name, "wine-11.24-amd64-wow64");
        assert_eq!(catalog[2].arch, WinArch::Win64);
    }

    #[test]
    fn fake_win64_runtime_exposes_wine64() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::rooted(dir.path());
        let store = RuntimeStore::new(paths);
        let rt_dir = store.root().join("wine-test-amd64");
        std::fs::create_dir_all(rt_dir.join("bin")).unwrap();
        std::fs::write(rt_dir.join("bin/wine"), "#!/bin/sh\n").unwrap();
        std::fs::write(rt_dir.join("bin/wine64"), "#!/bin/sh\n").unwrap();
        let meta = RuntimeMeta {
            name: "wine-test-amd64".into(),
            version: "1".into(),
            arch: WinArch::Win64,
            url: "https://example.invalid/wine.tar.xz".into(),
            sha256: "b".repeat(64),
            size: 1,
            installed_at: "now".into(),
        };
        std::fs::create_dir_all(store.root()).unwrap();
        std::fs::write(
            store.root().join("wine-test-amd64.toml"),
            toml::to_string(&meta).unwrap(),
        )
        .unwrap();
        let listed = store.list().unwrap();
        let install = listed[0].wine_install().unwrap();
        assert!(install.loader_for(WinArch::Win64).is_ok());
        assert!(install.loader_for(WinArch::Win32).is_err());
    }
}
