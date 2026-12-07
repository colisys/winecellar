use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, IoContext, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Formula {
    pub formula: FormulaMeta,
    #[serde(default, rename = "source")]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub patches: Patches,
    #[serde(default)]
    pub build: Build,
    #[serde(default)]
    pub install: Install,
    #[serde(default)]
    pub launcher: Option<Launcher>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormulaMeta {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// `none` (default) forbids shell steps; `shell` allows them after the
    /// front-end asks for confirmation.
    #[serde(default)]
    pub trust: Trust,
    /// Development-only escape hatch; production formulas must carry a sha256.
    #[serde(default)]
    pub allow_checksumless: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Trust {
    #[default]
    None,
    Shell,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub extract: ExtractMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ExtractMode {
    #[default]
    Auto,
    File,
    Archive,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Patches {
    #[serde(default)]
    pub series: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Build {
    #[serde(default)]
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Run {
        argv: Vec<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Copy {
        from: String,
        to: String,
    },
    Mkdir {
        path: String,
    },
    WriteFile {
        to: String,
        contents: String,
    },
    Shell {
        script: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Install {
    #[serde(default)]
    pub files: Vec<InstallFile>,
    #[serde(default)]
    pub registry: Vec<RegistryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallFile {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryEntry {
    pub key: String,
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub value_type: RegistryValueType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RegistryValueType {
    #[default]
    String,
    Dword,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Launcher {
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
    pub icon: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub startup_wm_class: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct LoadedFormula {
    pub formula: Formula,
    /// Directory containing the formula file and its patches/assets.
    pub dir: PathBuf,
}

impl Formula {
    pub fn name(&self) -> &str {
        &self.formula.name
    }

    pub fn version(&self) -> &str {
        &self.formula.version
    }

    pub fn validate(&self) -> Result<()> {
        validate_formula_name(&self.formula.name)?;
        if self.formula.version.trim().is_empty() {
            return Err(Error::InvalidFormula("version cannot be empty".into()));
        }
        if self.formula.name.trim().is_empty() {
            return Err(Error::InvalidFormula("name cannot be empty".into()));
        }
        if self.sources.is_empty() {
            return Err(Error::InvalidFormula(
                "at least one [[source]] is required".into(),
            ));
        }
        for source in &self.sources {
            if source.url.trim().is_empty() {
                return Err(Error::InvalidFormula("source.url cannot be empty".into()));
            }
            if !self.formula.allow_checksumless {
                if source.sha256.len() != 64
                    || !source.sha256.chars().all(|c| c.is_ascii_hexdigit())
                {
                    return Err(Error::InvalidFormula(format!(
                        "source.sha256 must be 64 hex characters (formula {})",
                        self.formula.name
                    )));
                }
            }
        }
        for patch in &self.patches.series {
            if !is_safe_relative(patch) {
                return Err(Error::InvalidFormula(format!("unsafe patch path: {patch}")));
            }
        }
        for step in &self.build.steps {
            match step {
                Step::Run { argv, cwd, .. } => {
                    if argv.is_empty() {
                        return Err(Error::InvalidFormula(
                            "run step needs a non-empty argv".into(),
                        ));
                    }
                    if let Some(cwd) = cwd {
                        if !is_safe_relative(cwd) {
                            return Err(Error::InvalidFormula(format!("unsafe step cwd: {cwd}")));
                        }
                    }
                }
                Step::Copy { from, to } => {
                    if !is_safe_relative(from) || !is_safe_relative(to) {
                        return Err(Error::InvalidFormula("unsafe copy step path".into()));
                    }
                }
                Step::Mkdir { path } => {
                    if !is_safe_relative(path) {
                        return Err(Error::InvalidFormula(format!("unsafe mkdir path: {path}")));
                    }
                }
                Step::WriteFile { to, .. } => {
                    if !is_safe_relative(to) {
                        return Err(Error::InvalidFormula(format!("unsafe write path: {to}")));
                    }
                }
                Step::Shell { .. } => {
                    if self.formula.trust != Trust::Shell {
                        return Err(Error::InvalidFormula(
                            "shell step requires formula.trust = \"shell\"".into(),
                        ));
                    }
                }
            }
        }
        for file in &self.install.files {
            if !is_safe_relative(&file.from) {
                return Err(Error::InvalidFormula(format!(
                    "unsafe install.from: {}",
                    file.from
                )));
            }
            validate_install_target(&file.to)?;
        }
        for entry in &self.install.registry {
            if entry.key.trim().is_empty() || entry.name.trim().is_empty() {
                return Err(Error::InvalidFormula(
                    "registry key/name cannot be empty".into(),
                ));
            }
        }
        if let Some(launcher) = &self.launcher {
            validate_launcher(launcher)?;
        }
        Ok(())
    }
}

pub fn load_formula(path: &Path) -> Result<LoadedFormula> {
    let text = std::fs::read_to_string(path).at(path)?;
    let formula: Formula = toml::from_str(&text)?;
    formula.validate()?;
    Ok(LoadedFormula {
        formula,
        dir: path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf(),
    })
}

fn validate_formula_name(name: &str) -> Result<()> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err(Error::InvalidFormula("name cannot be empty".into()));
    };
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return Err(Error::InvalidFormula(
            "formula name must start with a lowercase letter or digit".into(),
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
    {
        return Err(Error::InvalidFormula(
            "formula name may only contain lowercase letters, digits, '.', '-', '_'".into(),
        ));
    }
    Ok(())
}

pub fn is_safe_relative(path: &str) -> bool {
    let path = Path::new(path);
    if path.is_absolute() {
        return false;
    }
    let mut depth = 0usize;
    for component in path.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

fn validate_install_target(target: &str) -> Result<()> {
    if !is_safe_relative(target) {
        return Err(Error::InvalidFormula(format!(
            "install target must be a relative path inside the prefix: {target}"
        )));
    }
    let lower = target.replace('\\', "/").to_ascii_lowercase();
    if !lower.starts_with("drive_c/") && lower != "drive_c" {
        return Err(Error::InvalidFormula(format!(
            "install target must live under drive_c/: {target}"
        )));
    }
    Ok(())
}

fn is_windows_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    path.starts_with("\\\\")
}

fn validate_launcher(launcher: &Launcher) -> Result<()> {
    if !is_safe_relative(&launcher.id) || launcher.id.is_empty() {
        return Err(Error::InvalidFormula(format!(
            "launcher.id must be a simple relative id: {}",
            launcher.id
        )));
    }
    if launcher.name.trim().is_empty() {
        return Err(Error::InvalidFormula(
            "launcher.name cannot be empty".into(),
        ));
    }
    if !is_windows_absolute(&launcher.exe) {
        return Err(Error::InvalidFormula(format!(
            "launcher.exe must be a Windows absolute path: {}",
            launcher.exe
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal() -> Formula {
        toml::from_str(
            r#"
[formula]
name = "demo"
version = "1.0.0"

[[source]]
url = "https://example.com/a.bin"
sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"

[[install.files]]
from = "a.bin"
to = "drive_c/demo/a.bin"
"#,
        )
        .unwrap()
    }

    #[test]
    fn minimal_formula_is_valid() {
        minimal().validate().unwrap();
    }

    #[test]
    fn rejects_escaping_install_target() {
        let mut f = minimal();
        f.install.files[0].to = "drive_c/../../etc/passwd".into();
        assert!(f.validate().is_err());
    }

    #[test]
    fn rejects_shell_without_trust() {
        let mut f = minimal();
        f.build.steps.push(Step::Shell {
            script: "rm -rf /".into(),
        });
        assert!(f.validate().is_err());
        f.formula.trust = Trust::Shell;
        f.validate().unwrap();
    }

    #[test]
    fn rejects_missing_checksum() {
        let mut f = minimal();
        f.sources[0].sha256.clear();
        assert!(f.validate().is_err());
        f.formula.allow_checksumless = true;
        f.validate().unwrap();
    }
}
