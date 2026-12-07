use crate::error::Result;
use crate::paths::Paths;
use crate::runtime::RuntimeStore;
use crate::settings::Settings;
use crate::wine::{self, WineInstall};

#[derive(Debug, Clone)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

pub fn run(paths: &Paths, settings: &Settings) -> Result<Vec<Check>> {
    let wine = WineInstall::discover(settings.wine_bin.as_deref());
    let mut checks = Vec::new();

    for (label, path) in [
        ("system wine", wine.wine.as_ref()),
        ("system wine32", wine.wine32.as_ref()),
        ("system wine64", wine.wine64.as_ref()),
        ("winetricks", wine.winetricks.as_ref()),
    ] {
        checks.push(match path {
            Some(path) => Check {
                name: label.into(),
                ok: true,
                detail: path.display().to_string(),
            },
            None => Check {
                name: label.into(),
                ok: label == "winetricks",
                detail: if label == "winetricks" {
                    "not installed (optional)".into()
                } else {
                    "not found in PATH".into()
                },
            },
        });
    }

    checks.push(Check {
        name: "system wine fallback".into(),
        ok: settings.allow_system_wine,
        detail: if settings.allow_system_wine {
            "enabled".into()
        } else {
            "disabled (bottles require a managed runtime)".into()
        },
    });

    match RuntimeStore::new(paths.clone()).list() {
        Ok(runtimes) => checks.push(Check {
            name: "managed runtimes".into(),
            ok: !runtimes.is_empty(),
            detail: if runtimes.is_empty() {
                "none installed".into()
            } else {
                runtimes
                    .iter()
                    .map(|rt| {
                        format!(
                            "{} ({}, {})",
                            rt.meta.name,
                            rt.meta.version,
                            rt.meta.arch.label()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        }),
        Err(err) => checks.push(Check {
            name: "managed runtimes".into(),
            ok: false,
            detail: err.to_string(),
        }),
    }

    for tool in [
        "patch",
        "git",
        "update-desktop-database",
        "desktop-file-validate",
    ] {
        let found = wine::find_in_path(tool);
        checks.push(Check {
            name: tool.into(),
            ok: found.is_some()
                || matches!(tool, "update-desktop-database" | "desktop-file-validate"),
            detail: found
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "not installed (optional)".into()),
        });
    }

    checks.push(Check {
        name: "vulkan".into(),
        ok: wine::find_in_path("vulkaninfo").is_some(),
        detail: wine::find_in_path("vulkaninfo")
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "vulkaninfo not found".into()),
    });

    checks.push(Check {
        name: "display".into(),
        ok: std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some(),
        detail: match std::env::var("DISPLAY") {
            Ok(display) => format!("DISPLAY={display}"),
            Err(_) => "no DISPLAY/WAYLAND_DISPLAY".into(),
        },
    });

    match paths.ensure() {
        Ok(()) => checks.push(Check {
            name: "data dirs".into(),
            ok: true,
            detail: paths.data.display().to_string(),
        }),
        Err(err) => checks.push(Check {
            name: "data dirs".into(),
            ok: false,
            detail: err.to_string(),
        }),
    }

    Ok(checks)
}
