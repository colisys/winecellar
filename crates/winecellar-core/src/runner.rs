use std::process::Command;

use crate::bottle::Bottle;
use crate::error::{Error, Result};
use crate::launcher::windows_path_to_unix;
use crate::paths::Paths;
use crate::receipt::{self, AppRecord};
use crate::settings::Settings;
use crate::wine::{self, WineInstall};

pub fn find_app(paths: &Paths, bottle: &Bottle, app_id: &str) -> Result<AppRecord> {
    for receipt in receipt::list(paths, bottle)? {
        for app in receipt.apps {
            if app.id == app_id {
                return Ok(app);
            }
        }
    }
    Err(Error::Other(format!(
        "app {app_id:?} is not installed in bottle {}",
        bottle.slug
    )))
}

pub fn build_app_command(
    wine: &WineInstall,
    bottle: &Bottle,
    app: &AppRecord,
    extra_args: &[String],
) -> Result<Command> {
    let overrides = if bottle.dll_overrides.trim().is_empty() {
        None
    } else {
        Some(bottle.dll_overrides.as_str())
    };
    let mut cmd =
        wine::program_command(wine, &bottle.prefix_path, bottle.arch, overrides, &app.exe)?;
    for arg in app.args.iter().chain(extra_args.iter()) {
        cmd.arg(arg);
    }
    if let Some(dir) = &app.working_dir {
        if let Some(unix) = windows_path_to_unix(&bottle.prefix_path, dir) {
            if unix.is_dir() {
                cmd.current_dir(unix);
            }
        }
    }
    for (key, value) in &app.env {
        cmd.env(key, value);
    }
    Ok(cmd)
}

pub fn build_program_command(
    wine: &WineInstall,
    bottle: &Bottle,
    program: &str,
    args: &[String],
) -> Result<Command> {
    let overrides = if bottle.dll_overrides.trim().is_empty() {
        None
    } else {
        Some(bottle.dll_overrides.as_str())
    };
    let mut cmd =
        wine::program_command(wine, &bottle.prefix_path, bottle.arch, overrides, program)?;
    for arg in args {
        cmd.arg(arg);
    }
    Ok(cmd)
}

pub fn settings_wine(settings: &Settings) -> WineInstall {
    WineInstall::discover(settings.wine_bin.as_deref())
}
