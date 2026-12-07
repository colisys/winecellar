use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::{Error, IoContext, Result};
use crate::formula::{load_formula, LoadedFormula};
use crate::paths::Paths;
use crate::reporter::{Event, Reporter};
use crate::settings::write_atomic;

pub const DEFAULT_OFFICIAL_TAP_URL: &str = "https://github.com/colisys/winecellar-taps";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TapMeta {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub last_sync: Option<String>,
    #[serde(default)]
    pub revision: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct TapState {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    last_sync: Option<String>,
    #[serde(default)]
    revision: Option<String>,
}

const STATE_FILE: &str = ".winecellar-tap.toml";

#[derive(Debug, Clone)]
pub struct Tap {
    /// Directory name under Taps/; used for sync/remove operations.
    pub id: String,
    pub meta: TapMeta,
    pub path: PathBuf,
    pub builtin: bool,
}

impl Tap {
    pub fn url(&self) -> Option<&str> {
        self.meta.url.as_deref().or(self.meta.homepage.as_deref())
    }
}

#[derive(Debug, Clone)]
pub struct TapFormula {
    pub tap: String,
    pub loaded: LoadedFormula,
}

#[derive(Debug, Clone)]
pub struct TapStore {
    paths: Paths,
}

impl TapStore {
    pub fn new(paths: Paths) -> Self {
        Self { paths }
    }

    pub fn ensure_official(&self, reporter: &dyn Reporter) -> Result<()> {
        crate::official::install(&self.paths, reporter)
    }

    pub fn get(&self, name: &str) -> Result<Tap> {
        if !valid_tap_name(name) {
            return Err(Error::TapNotFound(name.to_string()));
        }
        let path = self.paths.taps().join(name);
        if !path.is_dir() {
            return Err(Error::TapNotFound(name.to_string()));
        }
        let meta = load_meta(&path, name)?;
        Ok(Tap {
            id: name.to_string(),
            builtin: name == "official",
            meta,
            path,
        })
    }

    pub fn list(&self) -> Result<Vec<Tap>> {
        let root = self.paths.taps();
        if !root.exists() {
            return Ok(Vec::new());
        }
        let mut taps = Vec::new();
        for entry in std::fs::read_dir(&root).at(&root)? {
            let entry = entry.at(&root)?;
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            if !path.is_dir() || !valid_tap_name(&name) {
                continue;
            }
            match load_meta(&path, &name) {
                Ok(meta) => taps.push(Tap {
                    id: name.clone(),
                    builtin: name == "official",
                    meta,
                    path,
                }),
                Err(err) => tracing::warn!("ignoring invalid tap {name}: {err}"),
            }
        }
        taps.sort_by(|a, b| {
            b.builtin
                .cmp(&a.builtin)
                .then_with(|| a.meta.name.cmp(&b.meta.name))
        });
        Ok(taps)
    }

    pub fn add_local(
        &self,
        source: &Path,
        name: Option<&str>,
        reporter: &dyn Reporter,
    ) -> Result<Tap> {
        let source = source
            .canonicalize()
            .map_err(|_| Error::TapNotFound(source.display().to_string()))?;
        if !is_tap(&source) {
            return Err(Error::Other(format!(
                "{} is not a tap (no formula folders)",
                source.display()
            )));
        }
        let tap_name = name
            .map(ToOwned::to_owned)
            .or_else(|| {
                source
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(ToOwned::to_owned)
            })
            .ok_or_else(|| Error::Other("cannot infer tap name".into()))?;
        if !valid_tap_name(&tap_name) {
            return Err(Error::Other(format!("invalid tap name: {tap_name}")));
        }
        let dest = self.paths.taps().join(&tap_name);
        if dest.exists() {
            return Err(Error::Other(format!("tap already exists: {tap_name}")));
        }
        std::fs::create_dir_all(self.paths.taps()).at(self.paths.taps())?;
        std::os::unix::fs::symlink(&source, &dest).map_err(|e| {
            Error::Other(format!(
                "cannot link tap {} -> {}: {e}",
                dest.display(),
                source.display()
            ))
        })?;
        reporter.report(Event::Log(format!(
            "linked tap {} -> {}",
            tap_name,
            source.display()
        )));
        let meta = TapMeta {
            name: tap_name.clone(),
            description: source.display().to_string(),
            homepage: None,
            url: None,
            branch: None,
            last_sync: None,
            revision: None,
        };
        Ok(Tap {
            id: tap_name.clone(),
            meta,
            path: dest,
            builtin: false,
        })
    }

    pub fn add_git(&self, url: &str, name: Option<&str>, reporter: &dyn Reporter) -> Result<Tap> {
        let tap_name = name
            .map(ToOwned::to_owned)
            .or_else(|| {
                url.trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .map(|s| s.trim_end_matches(".git").to_string())
            })
            .ok_or_else(|| Error::Other("cannot infer tap name from URL".into()))?;
        if !valid_tap_name(&tap_name) {
            return Err(Error::Other(format!("invalid tap name: {tap_name}")));
        }
        let dest = self.paths.taps().join(&tap_name);
        if dest.exists() {
            return Err(Error::Other(format!("tap already exists: {tap_name}")));
        }
        std::fs::create_dir_all(self.paths.taps()).at(self.paths.taps())?;
        reporter.report(Event::Log(format!("git clone {url} -> {}", dest.display())));
        let args = vec![
            "clone".to_string(),
            "--depth".to_string(),
            "1".to_string(),
            url.to_string(),
            dest.to_string_lossy().to_string(),
        ];
        if let Err(err) = self.run_git(&args, None, reporter) {
            if dest.exists() {
                let _ = std::fs::remove_dir_all(&dest);
            }
            return Err(err);
        }
        if !is_tap(&dest) {
            let _ = std::fs::remove_dir_all(&dest);
            return Err(Error::Other(format!(
                "{url} is not a tap (no formula folders)"
            )));
        }
        let mut meta = load_meta(&dest, &tap_name).unwrap_or(TapMeta {
            name: tap_name.clone(),
            description: url.to_string(),
            homepage: Some(url.to_string()),
            url: Some(url.to_string()),
            branch: None,
            last_sync: None,
            revision: None,
        });
        meta.url = Some(url.to_string());
        if meta.homepage.is_none() {
            meta.homepage = Some(url.to_string());
        }
        finish_sync(&dest, &mut meta);
        if !dest.join("tap.toml").exists() {
            write_public_meta(&dest, &meta)?;
        }
        write_state(&dest, &meta)?;
        Ok(Tap {
            id: tap_name,
            meta,
            path: dest,
            builtin: false,
        })
    }

    pub fn set_url(
        &self,
        name: &str,
        url: &str,
        branch: Option<&str>,
        reporter: &dyn Reporter,
    ) -> Result<Tap> {
        if url.trim().is_empty() {
            return Err(Error::Other("tap URL cannot be empty".into()));
        }
        let mut tap = self.get(name)?;
        tap.meta.url = Some(url.trim().to_string());
        tap.meta.homepage = Some(url.trim().to_string());
        if let Some(branch) = branch {
            tap.meta.branch = Some(branch.to_string());
        }
        write_state(&tap.path, &tap.meta)?;
        if tap.path.join(".git").is_dir() {
            let args = vec![
                "remote".to_string(),
                "set-url".to_string(),
                "origin".to_string(),
                url.trim().to_string(),
            ];
            self.run_git(&args, Some(&tap.path), reporter)?;
        }
        reporter.report(Event::Log(format!(
            "tap {} now points at {}",
            tap.meta.name, url
        )));
        Ok(tap)
    }

    pub fn sync(&self, name: &str, reporter: &dyn Reporter) -> Result<Tap> {
        let mut tap = self.get(name)?;
        let url = tap
            .meta
            .url
            .clone()
            .or_else(|| tap.meta.homepage.clone())
            .ok_or_else(|| Error::Other(format!("tap {name} has no URL")))?;
        let git_checkout = tap.path.join(".git").is_dir();
        let same_origin = if git_checkout {
            git_capture(
                &[
                    "remote".to_string(),
                    "get-url".to_string(),
                    "origin".to_string(),
                ],
                &tap.path,
            )
            .map(|origin| origin.trim().eq_ignore_ascii_case(url.trim()))
            .unwrap_or(false)
        } else {
            false
        };
        if git_checkout && (same_origin || !tap.builtin) {
            let remote = vec![
                "remote".to_string(),
                "set-url".to_string(),
                "origin".to_string(),
                url.clone(),
            ];
            self.run_git(&remote, Some(&tap.path), reporter)?;
            let pull = vec!["pull".to_string(), "--ff-only".to_string()];
            self.run_git(&pull, Some(&tap.path), reporter)?;
            tap.meta.url = Some(url);
            finish_sync(&tap.path, &mut tap.meta);
            write_state(&tap.path, &tap.meta)?;
            return Ok(tap);
        }
        if git_checkout {
            // The official URL changed; replace the checkout instead of trying
            // to pull an unrelated history.
            remove_path(&tap.path)?;
        }

        if !tap.builtin {
            return Err(Error::Other(format!(
                "tap {name} is not a git checkout; re-add it with a Git URL"
            )));
        }

        if url.trim().is_empty() {
            crate::official::install(&self.paths, reporter)?;
            return Err(Error::Other(
                "the official tap URL is not configured; set it in Settings first".into(),
            ));
        }
        let tmp = self
            .paths
            .taps()
            .join(format!(".official-sync-{}", std::process::id()));
        if tmp.exists() {
            remove_path(&tmp)?;
        }
        reporter.report(Event::Log(format!(
            "cloning official tap from {url} -> {}",
            tap.path.display()
        )));
        let mut args = vec!["clone".to_string(), "--depth".to_string(), "1".to_string()];
        if let Some(branch) = &tap.meta.branch {
            args.push("--branch".to_string());
            args.push(branch.clone());
        }
        args.push(url.clone());
        args.push(tmp.to_string_lossy().to_string());
        if let Err(err) = self.run_git(&args, None, reporter) {
            let _ = remove_path(&tmp);
            crate::official::install(&self.paths, reporter)?;
            let _ = write_state(&tap.path, &tap.meta);
            return Err(err);
        }
        if !is_tap(&tmp) {
            let _ = remove_path(&tmp);
            crate::official::install(&self.paths, reporter)?;
            let _ = write_state(&tap.path, &tap.meta);
            return Err(Error::Other(format!("{url} is not a tap")));
        }
        remove_path(&tap.path)?;
        std::fs::rename(&tmp, &tap.path).at(&tap.path)?;
        let mut meta = load_meta(&tap.path, "official")?;
        meta.name = "official".to_string();
        meta.url = Some(url);
        finish_sync(&tap.path, &mut meta);
        if !tap.path.join("tap.toml").exists() {
            write_public_meta(&tap.path, &meta)?;
        }
        write_state(&tap.path, &meta)?;
        tap.meta = meta;
        Ok(tap)
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        if name == "official" {
            return Err(Error::Other(
                "the official tap cannot be removed; change its URL instead".into(),
            ));
        }
        let path = self.paths.taps().join(name);
        if !path.exists() && std::fs::symlink_metadata(&path).is_err() {
            return Err(Error::TapNotFound(name.to_string()));
        }
        remove_path(&path)
    }

    pub fn formulas(&self) -> Result<Vec<TapFormula>> {
        let mut out = Vec::new();
        for tap in self.list()? {
            for path in formula_files(&tap.path)? {
                match load_formula(&path) {
                    Ok(loaded) => out.push(TapFormula {
                        tap: tap.meta.name.clone(),
                        loaded,
                    }),
                    Err(err) => {
                        tracing::warn!("ignoring invalid formula {}: {err}", path.display())
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            b.tap
                .eq("official")
                .cmp(&a.tap.eq("official"))
                .then_with(|| a.loaded.formula.name().cmp(b.loaded.formula.name()))
        });
        Ok(out)
    }

    pub fn find(&self, name: &str) -> Result<TapFormula> {
        let mut found: Option<TapFormula> = None;
        for entry in self.formulas()? {
            if entry.loaded.formula.name() == name {
                if entry.tap == "official" {
                    return Ok(entry);
                }
                if found.is_none() {
                    found = Some(entry);
                }
            }
        }
        found.ok_or_else(|| Error::FormulaNotFound(name.to_string()))
    }

    fn run_git(
        &self,
        args: &[String],
        cwd: Option<&Path>,
        reporter: &dyn Reporter,
    ) -> Result<String> {
        let mut command = Command::new("git");
        command.args(args).env("GIT_TERMINAL_PROMPT", "0");
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        let output = command.output().map_err(|e| Error::CommandFailed {
            program: "git".into(),
            message: e.to_string(),
        })?;
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if !line.trim().is_empty() {
                reporter.report(Event::Log(line.to_string()));
            }
        }
        for line in String::from_utf8_lossy(&output.stderr).lines() {
            if !line.trim().is_empty() {
                reporter.report(Event::Log(line.to_string()));
            }
        }
        if !output.status.success() {
            return Err(Error::CommandFailed {
                program: "git".into(),
                message: format!(
                    "git {} failed with {}: {}",
                    args.join(" "),
                    output.status,
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }
}

fn valid_tap_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn is_tap(root: &Path) -> bool {
    if !root.is_dir() {
        return false;
    }
    if root.join("Formula").is_dir() || root.join("formula").is_dir() {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "Formula" || name == "formula" {
            continue;
        }
        if formula_file_in_dir(&path).is_some() {
            return true;
        }
    }
    false
}

fn formula_files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if root.is_dir() {
        for entry in std::fs::read_dir(root).at(root)? {
            let entry = entry.at(root)?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "Formula" || name == "formula" {
                continue;
            }
            if let Some(file) = formula_file_in_dir(&path) {
                if seen.insert(file.clone()) {
                    files.push(file);
                }
            }
        }
    }

    // Legacy layout: a shared Formula/ directory with flat TOMLs and/or
    // one directory per formula.
    let legacy = if root.join("Formula").is_dir() {
        root.join("Formula")
    } else {
        root.join("formula")
    };
    if legacy.is_dir() {
        for entry in std::fs::read_dir(&legacy).at(&legacy)? {
            let entry = entry.at(&legacy)?;
            let path = entry.path();
            let file = if path.is_file() && is_toml(&path) {
                Some(path)
            } else if path.is_dir() {
                formula_file_in_dir(&path)
            } else {
                None
            };
            if let Some(file) = file {
                if seen.insert(file.clone()) {
                    files.push(file);
                }
            }
        }
    }
    Ok(files)
}

fn formula_file_in_dir(dir: &Path) -> Option<PathBuf> {
    let canonical = dir.join("formula.toml");
    if canonical.is_file() {
        return Some(canonical);
    }
    let mut candidates = Vec::new();
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if !path.is_file() || !is_toml(&path) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "tap.toml" || name == "runtimes.toml" {
            continue;
        }
        candidates.push(path);
    }
    if candidates.len() == 1 {
        candidates.pop()
    } else {
        None
    }
}

fn is_toml(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()) == Some("toml")
}

fn load_meta(path: &Path, fallback_name: &str) -> Result<TapMeta> {
    let meta_file = path.join("tap.toml");
    let mut meta = if meta_file.exists() {
        let text = std::fs::read_to_string(&meta_file).at(&meta_file)?;
        let mut meta: TapMeta = toml::from_str(&text)?;
        if meta.name.trim().is_empty() {
            meta.name = fallback_name.to_string();
        }
        meta
    } else {
        TapMeta {
            name: fallback_name.to_string(),
            description: path.display().to_string(),
            homepage: None,
            url: None,
            branch: None,
            last_sync: None,
            revision: None,
        }
    };
    let state_file = path.join(STATE_FILE);
    if state_file.exists() {
        if let Ok(text) = std::fs::read_to_string(&state_file) {
            match toml::from_str::<TapState>(&text) {
                Ok(state) => {
                    if state.url.is_some() {
                        meta.url = state.url;
                    }
                    if state.branch.is_some() {
                        meta.branch = state.branch;
                    }
                    if state.last_sync.is_some() {
                        meta.last_sync = state.last_sync;
                    }
                    if state.revision.is_some() {
                        meta.revision = state.revision;
                    }
                }
                Err(err) => {
                    tracing::warn!("ignoring invalid tap state {}: {err}", state_file.display())
                }
            }
        }
    }
    Ok(meta)
}

#[derive(Serialize)]
struct PublicTapMeta {
    name: String,
    description: String,
    homepage: Option<String>,
    url: Option<String>,
    branch: Option<String>,
}

fn write_public_meta(path: &Path, meta: &TapMeta) -> Result<()> {
    let public = PublicTapMeta {
        name: meta.name.clone(),
        description: meta.description.clone(),
        homepage: meta.homepage.clone(),
        url: meta.url.clone(),
        branch: meta.branch.clone(),
    };
    let text = toml::to_string_pretty(&public)
        .map_err(|e| Error::Other(format!("cannot serialize tap metadata: {e}")))?;
    write_atomic(&path.join("tap.toml"), text.as_bytes())
}

fn write_state(path: &Path, meta: &TapMeta) -> Result<()> {
    let state = TapState {
        url: meta.url.clone(),
        branch: meta.branch.clone(),
        last_sync: meta.last_sync.clone(),
        revision: meta.revision.clone(),
    };
    let text = toml::to_string_pretty(&state)
        .map_err(|e| Error::Other(format!("cannot serialize tap state: {e}")))?;
    write_atomic(&path.join(STATE_FILE), text.as_bytes())?;
    exclude_state_file(path);
    Ok(())
}

fn exclude_state_file(path: &Path) {
    let exclude = path.join(".git/info/exclude");
    if !exclude.exists() {
        return;
    }
    if let Ok(text) = std::fs::read_to_string(&exclude) {
        if !text.lines().any(|line| line.trim() == STATE_FILE) {
            let _ = std::fs::OpenOptions::new()
                .append(true)
                .open(&exclude)
                .and_then(|mut file| {
                    use std::io::Write;
                    writeln!(file, "{STATE_FILE}")
                });
        }
    }
}

fn finish_sync(path: &Path, meta: &mut TapMeta) {
    meta.last_sync = Some(Utc::now().to_rfc3339());
    meta.revision = git_capture(
        &[
            "rev-parse".to_string(),
            "--short".to_string(),
            "HEAD".to_string(),
        ],
        path,
    )
    .ok()
    .map(|text| text.trim().to_string())
    .filter(|text| !text.is_empty());
}

fn git_capture(args: &[String], cwd: &Path) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| Error::CommandFailed {
            program: "git".into(),
            message: e.to_string(),
        })?;
    if !output.status.success() {
        return Err(Error::CommandFailed {
            program: "git".into(),
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn remove_path(path: &Path) -> Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            std::fs::remove_file(path).at(path)?;
        } else if meta.is_dir() {
            std::fs::remove_dir_all(path).at(path)?;
        } else {
            std::fs::remove_file(path).at(path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_meta_roundtrips() {
        let meta = TapMeta {
            name: "official".into(),
            description: "Official".into(),
            homepage: Some("https://example.invalid/tap".into()),
            url: Some("https://example.invalid/tap".into()),
            branch: Some("main".into()),
            last_sync: None,
            revision: None,
        };
        let text = toml::to_string(&meta).unwrap();
        let parsed: TapMeta = toml::from_str(&text).unwrap();
        assert_eq!(parsed.url.as_deref(), Some("https://example.invalid/tap"));
        assert_eq!(parsed.branch.as_deref(), Some("main"));
    }

    #[test]
    fn official_cannot_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        let store = TapStore::new(Paths::rooted(dir.path()));
        assert!(store.remove("official").is_err());
    }

    #[test]
    fn rejects_unsafe_tap_names() {
        assert!(!valid_tap_name("../escape"));
        assert!(!valid_tap_name("a/b"));
        assert!(valid_tap_name("my-tap_1"));
    }

    #[test]
    fn git_tap_add_sync_updates_local_formula() {
        use crate::reporter::NoopReporter;
        use std::process::Command;

        fn git(cwd: &Path, args: &[&str]) {
            let status = Command::new("git")
                .args(args)
                .current_dir(cwd)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        }

        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join("Formula")).unwrap();
        std::fs::write(
            repo.join("tap.toml"),
            "name = \"demo-tap\"\ndescription = \"demo\"\n",
        )
        .unwrap();
        let formula = |version: &str| {
            format!(
                "[formula]\nname = \"demo\"\nversion = \"{version}\"\n\n[[source]]\nurl = \"https://example.com/a.bin\"\nsha256 = \"{}\"\n\n[[install.files]]\nfrom = \"a.bin\"\nto = \"drive_c/demo/a.bin\"\n",
                "a".repeat(64)
            )
        };
        std::fs::write(repo.join("Formula/demo.toml"), formula("1.0.0")).unwrap();
        git(&repo, &["init"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "init"]);

        let store = TapStore::new(Paths::rooted(dir.path().join("home")));
        let url = format!("file://{}", repo.display());
        let tap = store
            .add_git(&url, Some("demo-tap"), &NoopReporter)
            .unwrap();
        assert_eq!(tap.id, "demo-tap");
        assert_eq!(tap.meta.name, "demo-tap");
        let formulas = store.formulas().unwrap();
        assert_eq!(formulas.len(), 1);
        assert_eq!(formulas[0].loaded.formula.version(), "1.0.0");

        std::fs::write(repo.join("Formula/demo.toml"), formula("1.1.0")).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "bump"]);
        store.sync("demo-tap", &NoopReporter).unwrap();
        let formulas = store.formulas().unwrap();
        assert_eq!(formulas[0].loaded.formula.version(), "1.1.0");
    }

    #[test]
    fn top_level_formula_folders_are_discovered() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::rooted(dir.path());
        let tap = paths.taps().join("demo");
        std::fs::create_dir_all(tap.join("demo/assets")).unwrap();
        std::fs::write(
            tap.join("tap.toml"),
            "name = \"demo\"\ndescription = \"demo tap\"\n",
        )
        .unwrap();
        std::fs::write(
            tap.join("demo/formula.toml"),
            "[formula]\nname = \"demo\"\nversion = \"1.0.0\"\n\n\
             [[source]]\nurl = \"assets/a.bin\"\nsha256 = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n\n\
             [[install.files]]\nfrom = \"a.bin\"\nto = \"drive_c/demo/a.bin\"\n",
        )
        .unwrap();

        assert!(is_tap(&tap));
        let store = TapStore::new(paths);
        let formulas = store.formulas().unwrap();
        assert_eq!(formulas.len(), 1);
        assert_eq!(formulas[0].loaded.formula.name(), "demo");
        assert_eq!(formulas[0].loaded.dir, tap.join("demo"));
    }
}
