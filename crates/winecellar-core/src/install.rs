use std::path::PathBuf;

use crate::bottle::{Bottle, BottleStore};
use crate::error::{Error, IoContext, Result};
use crate::formula::{is_safe_relative, Formula, RegistryEntry};
use crate::launcher;
use crate::paths::Paths;
use crate::plan;
use crate::receipt::{self, AppRecord, FileRecord, Receipt};
use crate::reporter::{Event, Reporter};
use crate::settings::Settings;
use crate::source::{sha256_file, SourceFetcher};
use crate::tap::{TapFormula, TapStore};
use crate::{patch, registry, runtime};

#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub formula: String,
    pub bottle: String,
    pub dry_run: bool,
    pub force: bool,
    /// Required for formulas declaring `trust = "shell"`.
    pub allow_shell: bool,
}

#[derive(Debug, Clone)]
pub struct InstalledFormula {
    pub name: String,
    pub version: String,
    pub files: usize,
    pub apps: Vec<AppRecord>,
    pub skipped: bool,
}

#[derive(Debug, Clone)]
pub struct InstallReport {
    pub bottle: String,
    pub formulas: Vec<InstalledFormula>,
}

#[derive(Debug, Clone)]
pub struct LibraryApp {
    pub bottle: Bottle,
    pub formula: String,
    pub version: String,
    pub app: AppRecord,
}

#[derive(Debug, Clone)]
pub struct Installer {
    paths: Paths,
    settings: Settings,
}

impl Installer {
    pub fn new(paths: Paths, settings: Settings) -> Self {
        Self { paths, settings }
    }

    pub fn install(
        &self,
        options: InstallOptions,
        reporter: &dyn Reporter,
    ) -> Result<InstallReport> {
        let taps = TapStore::new(self.paths.clone());
        taps.ensure_official(reporter)?;
        let bottle = BottleStore::new(self.paths.clone()).get(&options.bottle)?;

        let mut chain = Vec::new();
        let mut stack = Vec::new();
        resolve_formula(&taps, &options.formula, &mut chain, &mut stack)?;

        let mut report = InstallReport {
            bottle: bottle.slug.clone(),
            formulas: Vec::new(),
        };

        for entry in chain {
            let formula = &entry.loaded.formula;
            if formula.formula.trust == crate::formula::Trust::Shell && !options.allow_shell {
                return Err(Error::InvalidFormula(format!(
                    "{} contains shell build steps; re-run with --allow-shell after reviewing it",
                    formula.name()
                )));
            }
            if options.dry_run {
                self.report_plan(&bottle, &entry, reporter)?;
                report.formulas.push(InstalledFormula {
                    name: formula.name().to_string(),
                    version: formula.version().to_string(),
                    files: formula.install.files.len(),
                    apps: Vec::new(),
                    skipped: false,
                });
                continue;
            }
            let already = receipt::load(&self.paths, &bottle, formula.name())?;
            if already.is_some() && !options.force {
                reporter.report(Event::Log(format!(
                    "skip {} {} (already installed; use --force to reinstall)",
                    formula.name(),
                    formula.version()
                )));
                report.formulas.push(InstalledFormula {
                    name: formula.name().to_string(),
                    version: formula.version().to_string(),
                    files: 0,
                    apps: Vec::new(),
                    skipped: true,
                });
                continue;
            }

            let installed = self.install_one(&bottle, &entry, reporter)?;
            report.formulas.push(installed);
        }
        if options.dry_run {
            reporter.report(Event::Log(format!(
                "preview complete (no changes were made): {} formula(s)",
                report.formulas.len()
            )));
        }
        Ok(report)
    }

    fn install_one(
        &self,
        bottle: &Bottle,
        entry: &TapFormula,
        reporter: &dyn Reporter,
    ) -> Result<InstalledFormula> {
        let formula = &entry.loaded.formula;
        reporter.report(Event::Phase {
            name: format!("install {} {}", formula.name(), formula.version()),
            current: 1,
            total: 1,
        });

        let build_root = self.paths.builds().join(format!(
            "{}-{}",
            sanitize(formula.name()),
            sanitize(formula.version())
        ));
        if build_root.exists() {
            std::fs::remove_dir_all(&build_root).at(&build_root)?;
        }
        let src = build_root.join("src");
        std::fs::create_dir_all(&src).at(&src)?;

        let fetcher = SourceFetcher::new(self.paths.downloads());
        for source in &formula.sources {
            let archive = fetcher.fetch(source, Some(&entry.loaded.dir), reporter)?;
            fetcher.extract(&archive, &src, source.extract, reporter)?;
        }

        patch::apply_patches(&src, &entry.loaded.dir, &formula.patches.series, reporter)?;
        plan::execute_steps(
            &formula.build.steps,
            &src,
            &entry.loaded.dir,
            formula.formula.trust,
            reporter,
        )?;

        let mut files = Vec::new();
        for wanted in &formula.install.files {
            let source = match plan::resolve_input(&src, &entry.loaded.dir, &wanted.from) {
                Ok(path) => path,
                Err(err) if wanted.optional => {
                    reporter.report(Event::Log(format!(
                        "optional input missing, skipped: {} ({err})",
                        wanted.from
                    )));
                    continue;
                }
                Err(err) => return Err(err),
            };
            let dest = install_path(bottle, &wanted.to)?;
            if !source.is_file() {
                return Err(Error::Other(format!(
                    "install source is not a file: {}",
                    source.display()
                )));
            }
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).at(parent)?;
            }
            std::fs::copy(&source, &dest).at(&dest)?;
            let digest = sha256_file(&dest)?;
            let size = std::fs::metadata(&dest).at(&dest)?.len();
            reporter.report(Event::Log(format!(
                "installed {} -> {}",
                wanted.from,
                dest.display()
            )));
            files.push(FileRecord {
                path: normalize_relative(&wanted.to),
                sha256: digest,
                size,
            });
        }

        if !formula.install.registry.is_empty() {
            let wine = runtime::resolve_wine(&self.paths, &self.settings, bottle)?;
            registry::apply_registry(
                &wine,
                &bottle.prefix_path,
                bottle.arch,
                &formula.install.registry,
                &src,
            )?;
        }

        let mut apps = Vec::new();
        if let Some(launcher_spec) = &formula.launcher {
            if let Some(unix) =
                launcher::windows_path_to_unix(&bottle.prefix_path, &launcher_spec.exe)
            {
                if !unix.exists() {
                    reporter.report(Event::Log(format!(
                        "warning: launcher target does not exist yet: {}",
                        unix.display()
                    )));
                }
            }
            let app = launcher::write_launcher(
                &self.paths,
                bottle,
                formula.name(),
                &entry.loaded.dir,
                launcher_spec,
                reporter,
            )?;
            apps.push(app);
        }

        let receipt = Receipt {
            formula: formula.name().to_string(),
            version: formula.version().to_string(),
            installed_at: chrono::Utc::now().to_rfc3339(),
            files,
            registry: formula.install.registry.clone(),
            apps: apps.clone(),
        };
        receipt::save(&self.paths, bottle, &receipt)?;

        if self.settings.sync_desktop {
            sync_desktop_database(&self.paths);
        }

        Ok(InstalledFormula {
            name: formula.name().to_string(),
            version: formula.version().to_string(),
            files: receipt.files.len(),
            apps,
            skipped: false,
        })
    }

    fn report_plan(
        &self,
        bottle: &Bottle,
        entry: &TapFormula,
        reporter: &dyn Reporter,
    ) -> Result<()> {
        let formula = &entry.loaded.formula;
        reporter.report(Event::Plan(format!(
            "formula {} {} ({})",
            formula.name(),
            formula.version(),
            entry.tap
        )));
        let runtime_label = bottle.runtime.as_deref().unwrap_or_else(|| {
            if self.settings.allow_system_wine {
                "system Wine (fallback)"
            } else {
                "(none)"
            }
        });
        reporter.report(Event::Plan(format!("  runtime {runtime_label}")));
        if !formula.install.registry.is_empty()
            && bottle.runtime.is_none()
            && !self.settings.allow_system_wine
        {
            reporter.report(Event::Plan(
                "  warning: registry writes need a managed runtime bound to this bottle"
                    .to_string(),
            ));
        }
        for source in &formula.sources {
            reporter.report(Event::Plan(format!(
                "  source {} sha256={} extract={:?}",
                source.url, source.sha256, source.extract
            )));
        }
        for patch in &formula.patches.series {
            reporter.report(Event::Plan(format!("  patch {patch}")));
        }
        for (index, step) in formula.build.steps.iter().enumerate() {
            reporter.report(Event::Plan(format!(
                "  build step {}: {}",
                index + 1,
                describe_step(step)
            )));
        }
        for file in &formula.install.files {
            let dest = install_path(bottle, &file.to)?;
            reporter.report(Event::Plan(format!(
                "  install {} -> {}",
                file.from,
                dest.display()
            )));
        }
        for reg in &formula.install.registry {
            reporter.report(Event::Plan(format!(
                "  registry [{}] {}={}",
                reg.key, reg.name, reg.value
            )));
        }
        if let Some(launcher) = &formula.launcher {
            reporter.report(Event::Plan(format!(
                "  launcher {} -> {}",
                launcher.name, launcher.exe
            )));
            reporter.report(Event::Plan(format!(
                "  desktop file {}",
                launcher::desktop_path(&self.paths, &bottle.slug, &launcher.id).display()
            )));
        }
        Ok(())
    }

    pub fn uninstall(
        &self,
        bottle_name: &str,
        formula: &str,
        reporter: &dyn Reporter,
    ) -> Result<()> {
        let bottle = BottleStore::new(self.paths.clone()).get(bottle_name)?;
        let receipt = receipt::load(&self.paths, &bottle, formula)?
            .ok_or_else(|| Error::FormulaNotFound(formula.to_string()))?;
        for file in &receipt.files {
            let path = install_path(&bottle, &file.path)?;
            if path.exists() {
                std::fs::remove_file(&path).at(&path)?;
                reporter.report(Event::Log(format!("removed {}", path.display())));
            }
        }
        for app in &receipt.apps {
            launcher::remove_launcher_files(&self.paths, app)?;
        }
        receipt::remove(&self.paths, &bottle, formula)?;
        reporter.report(Event::Log(format!(
            "uninstalled {} from {}",
            formula, bottle.slug
        )));
        Ok(())
    }

    pub fn installed(&self, bottle_name: &str) -> Result<Vec<Receipt>> {
        let bottle = BottleStore::new(self.paths.clone()).get(bottle_name)?;
        receipt::list(&self.paths, &bottle)
    }

    pub fn library(&self) -> Result<Vec<LibraryApp>> {
        let bottles = BottleStore::new(self.paths.clone()).list()?;
        let mut apps = Vec::new();
        for bottle in bottles {
            for receipt in receipt::list(&self.paths, &bottle)? {
                for app in receipt.apps.clone() {
                    apps.push(LibraryApp {
                        bottle: bottle.clone(),
                        formula: receipt.formula.clone(),
                        version: receipt.version.clone(),
                        app,
                    });
                }
            }
        }
        apps.sort_by(|a, b| a.app.name.to_lowercase().cmp(&b.app.name.to_lowercase()));
        Ok(apps)
    }
}

fn resolve_formula(
    taps: &TapStore,
    name: &str,
    out: &mut Vec<TapFormula>,
    stack: &mut Vec<String>,
) -> Result<()> {
    if out.iter().any(|entry| entry.loaded.formula.name() == name) {
        return Ok(());
    }
    if stack.iter().any(|entry| entry == name) {
        let mut chain = stack.clone();
        chain.push(name.to_string());
        return Err(Error::DependencyCycle(chain.join(" -> ")));
    }
    let found = taps.find(name)?;
    stack.push(name.to_string());
    for dep in &found.loaded.formula.formula.depends_on {
        resolve_formula(taps, dep, out, stack)?;
    }
    stack.pop();
    out.push(found);
    Ok(())
}

pub fn install_path(bottle: &Bottle, relative: &str) -> Result<PathBuf> {
    if !is_safe_relative(relative) {
        return Err(Error::UnsafePath(PathBuf::from(relative)));
    }
    // Install targets are absolute from drive_c; never allow `..` even when it
    // would lexically stay inside the prefix.
    if std::path::Path::new(relative)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(Error::UnsafePath(PathBuf::from(relative)));
    }
    let normalized = normalize_relative(relative);
    let lower = normalized.to_ascii_lowercase();
    if !lower.starts_with("drive_c/") && lower != "drive_c" {
        return Err(Error::UnsafePath(PathBuf::from(relative)));
    }
    let dest = bottle.prefix_path.join(&normalized);
    let prefix = bottle
        .prefix_path
        .canonicalize()
        .unwrap_or_else(|_| bottle.prefix_path.clone());
    let parent = dest.parent().unwrap_or(&dest);
    if parent.exists() {
        let canonical_parent = parent.canonicalize().at(parent)?;
        if !canonical_parent.starts_with(&prefix) {
            return Err(Error::UnsafePath(dest));
        }
    } else if !dest.starts_with(&bottle.prefix_path) {
        return Err(Error::UnsafePath(dest));
    }
    Ok(dest)
}

fn normalize_relative(relative: &str) -> String {
    relative
        .replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("/")
}

fn sanitize(value: &str) -> String {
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

fn describe_step(step: &crate::formula::Step) -> String {
    use crate::formula::Step;
    match step {
        Step::Run { argv, .. } => format!("run {}", argv.join(" ")),
        Step::Copy { from, to } => format!("copy {from} -> {to}"),
        Step::Mkdir { path } => format!("mkdir {path}"),
        Step::WriteFile { to, .. } => format!("write {to}"),
        Step::Shell { script } => format!("shell {script}"),
    }
}

pub fn sync_desktop_database(paths: &Paths) {
    if let Some(tool) = crate::wine::find_in_path("update-desktop-database") {
        let _ = std::process::Command::new(tool)
            .arg(paths.applications())
            .status();
    }
}

pub fn registry_preview(entries: &[RegistryEntry]) -> String {
    registry::build_reg_text(entries)
}

pub fn formula_targets(bottle: &Bottle, formula: &Formula) -> Result<Vec<(String, PathBuf)>> {
    formula
        .install
        .files
        .iter()
        .map(|file| Ok((file.from.clone(), install_path(bottle, &file.to)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_path_stays_inside_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let bottle = Bottle {
            name: "t".into(),
            slug: "t".into(),
            arch: crate::settings::WinArch::Win32,
            windows_version: "win10".into(),
            prefix_path: dir.path().to_path_buf(),
            created_at: "now".into(),
            managed: true,
            dll_overrides: String::new(),
            runtime: None,
        };
        std::fs::create_dir_all(dir.path().join("drive_c")).unwrap();
        let ok = install_path(&bottle, "drive_c/Game/a.dll").unwrap();
        assert!(ok.starts_with(dir.path()));
        assert!(install_path(&bottle, "drive_c/../../etc/passwd").is_err());
        assert!(install_path(&bottle, "/etc/passwd").is_err());
        assert!(install_path(&bottle, "drive_c/../x").is_err());
    }

    #[test]
    fn resolve_dependencies_detects_cycles() {
        // Covered indirectly by formula validation; this keeps the helper honest.
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::rooted(dir.path());
        let taps = TapStore::new(paths);
        let mut out = Vec::new();
        let mut stack = vec!["a".to_string(), "b".to_string()];
        let err = resolve_formula(&taps, "a", &mut out, &mut stack).unwrap_err();
        assert!(matches!(err, Error::DependencyCycle(_)));
    }
}
