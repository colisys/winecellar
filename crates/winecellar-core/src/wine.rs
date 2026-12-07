use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{Error, Result};
use crate::settings::WinArch;

/// A discovered Wine installation. We deliberately keep each loader separate:
/// on Debian/Ubuntu `/usr/bin/wine` is a wrapper that always prefers `wine64`
/// when present, which breaks 32-bit prefixes. WineCellar selects explicitly.
#[derive(Debug, Clone, Default)]
pub struct WineInstall {
    pub wine: Option<PathBuf>,
    pub wine32: Option<PathBuf>,
    pub wine64: Option<PathBuf>,
    pub winetricks: Option<PathBuf>,
    /// Root of a WineCellar-managed portable runtime. `None` means system Wine.
    pub root: Option<PathBuf>,
}

impl WineInstall {
    pub fn discover(custom: Option<&Path>) -> Self {
        if let Some(bin) = custom {
            return Self {
                wine: Some(bin.to_path_buf()),
                wine32: find_in_path("wine32"),
                wine64: find_in_path("wine64"),
                winetricks: find_in_path("winetricks"),
                root: None,
            };
        }
        Self {
            wine: find_in_path("wine"),
            wine32: find_in_path("wine32"),
            wine64: find_in_path("wine64"),
            winetricks: find_in_path("winetricks"),
            root: None,
        }
    }

    pub fn loader_for(&self, arch: WinArch) -> Result<PathBuf> {
        let fallback = |preferred: Option<PathBuf>| {
            preferred.or_else(|| {
                // A distro `wine` wrapper dispatches to the right loader; a
                // managed runtime must provide the matching loader itself.
                if self.root.is_none() {
                    self.wine.clone()
                } else {
                    None
                }
            })
        };
        let chosen = match arch {
            WinArch::Win32 => fallback(self.wine32.clone()),
            WinArch::Win64 => fallback(self.wine64.clone()),
        };
        chosen.ok_or_else(|| Error::ToolMissing(format!("wine loader for {}", arch.label())))
    }

    pub fn require_loader(&self, arch: WinArch) -> Result<PathBuf> {
        let loader = self.loader_for(arch)?;
        if !loader.exists() {
            return Err(Error::ToolMissing(format!(
                "wine loader {}",
                loader.display()
            )));
        }
        Ok(loader)
    }
}

pub fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

/// Build a `Command` with the correct Wine environment for a bottle.
pub fn wine_command(
    install: &WineInstall,
    prefix: &Path,
    arch: WinArch,
    dll_overrides: Option<&str>,
) -> Result<Command> {
    let loader = install.require_loader(arch)?;
    let mut cmd = Command::new(loader);
    cmd.env("WINEPREFIX", prefix)
        .env("WINEARCH", arch.id())
        .env("WINEDEBUG", "fixme-all")
        .env("WINEDLLOVERRIDES", dll_overrides.unwrap_or(""));
    if let Some(root) = &install.root {
        // Keep the whole Wine installation self-contained: its loaders, the
        // wineserver and the builtin DLL tree all come from the runtime.
        cmd.env_remove("WINELOADER").env_remove("WINESERVER");
        let bin = root.join("bin");
        let mut paths = vec![bin];
        if let Some(existing) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
        let lib_dirs = [
            root.join("lib"),
            root.join("lib64"),
            root.join("lib/wine"),
            root.join("lib64/wine"),
        ];
        let mut libs: Vec<PathBuf> = lib_dirs.into_iter().filter(|p| p.is_dir()).collect();
        if let Some(existing) = std::env::var_os("LD_LIBRARY_PATH") {
            libs.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(libs.iter()) {
            cmd.env("LD_LIBRARY_PATH", joined);
        }
        let dll_paths: Vec<PathBuf> = [root.join("lib/wine"), root.join("lib64/wine")]
            .into_iter()
            .filter(|p| p.is_dir())
            .collect();
        if !dll_paths.is_empty() {
            if let Ok(joined) = std::env::join_paths(dll_paths.iter()) {
                cmd.env("WINEDLLPATH", joined);
            }
        }
        cmd.env_remove("LD_PRELOAD");
    }
    Ok(cmd)
}

pub fn init_prefix(install: &WineInstall, prefix: &Path, arch: WinArch) -> Result<()> {
    std::fs::create_dir_all(prefix).map_err(|source| Error::Io {
        path: prefix.to_path_buf(),
        source,
    })?;
    let mut cmd = wine_command(install, prefix, arch, None)?;
    // A fresh prefix must not block on the Mono/Gecko installer dialogs.
    cmd.env("WINEDLLOVERRIDES", "mscoree,mshtml=");
    cmd.arg("wineboot").arg("-u");
    cmd.stdin(Stdio::null());
    let output = cmd.output().map_err(|e| Error::CommandFailed {
        program: "wineboot".into(),
        message: e.to_string(),
    })?;
    if !output.status.success() {
        return Err(Error::CommandFailed {
            program: "wineboot".into(),
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(())
}

pub fn regedit(install: &WineInstall, prefix: &Path, arch: WinArch, reg_file: &Path) -> Result<()> {
    let mut cmd = wine_command(install, prefix, arch, None)?;
    cmd.arg("regedit").arg("/S").arg(reg_file);
    cmd.stdin(Stdio::null());
    let output = cmd.output().map_err(|e| Error::CommandFailed {
        program: "regedit".into(),
        message: e.to_string(),
    })?;
    if !output.status.success() {
        return Err(Error::CommandFailed {
            program: "regedit".into(),
            message: format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )
            .trim()
            .to_string(),
        });
    }
    Ok(())
}

/// Build a Wine command that executes a Windows program (`cmd`, `winecfg`,
/// or an installed exe). Arguments are passed through untouched.
pub fn program_command(
    install: &WineInstall,
    prefix: &Path,
    arch: WinArch,
    dll_overrides: Option<&str>,
    program: &str,
) -> Result<Command> {
    let mut cmd = wine_command(install, prefix, arch, dll_overrides)?;
    cmd.arg(program);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_runtime_command_is_isolated() {
        use std::collections::HashMap;
        use std::ffi::{OsStr, OsString};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("runtime");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(root.join("lib/wine")).unwrap();
        std::fs::write(bin.join("wine"), "#!/bin/sh\n").unwrap();
        let install = WineInstall {
            wine: Some(bin.join("wine")),
            wine32: Some(bin.join("wine")),
            wine64: None,
            winetricks: None,
            root: Some(root.clone()),
        };
        let cmd = wine_command(
            &install,
            Path::new("/prefix"),
            WinArch::Win32,
            Some("ddraw=native"),
        )
        .unwrap();
        let envs: HashMap<OsString, Option<OsString>> = cmd
            .get_envs()
            .map(|(key, value)| (key.to_os_string(), value.map(|v| v.to_os_string())))
            .collect();
        assert_eq!(
            envs.get(OsStr::new("WINEDLLOVERRIDES")).unwrap(),
            &Some(OsString::from("ddraw=native"))
        );
        assert_eq!(envs.get(OsStr::new("LD_PRELOAD")), Some(&None));
        assert_eq!(envs.get(OsStr::new("WINELOADER")), Some(&None));
        assert_eq!(envs.get(OsStr::new("WINESERVER")), Some(&None));
        let path = envs
            .get(OsStr::new("PATH"))
            .and_then(|v| v.as_ref())
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert!(path.starts_with(&*bin.to_string_lossy()));
        let dll_path = envs
            .get(OsStr::new("WINEDLLPATH"))
            .and_then(|v| v.as_ref())
            .map(|v| v.to_string_lossy().to_string())
            .unwrap_or_default();
        assert!(dll_path.contains("runtime"));
    }

    #[test]
    fn missing_custom_binary_is_reported() {
        let install = WineInstall {
            wine: None,
            wine32: None,
            wine64: None,
            winetricks: None,
            root: None,
        };
        assert!(install.loader_for(WinArch::Win32).is_err());
    }
}
