use std::path::{Path, PathBuf};

use crate::bottle::Bottle;
use crate::error::{IoContext, Result};
use crate::formula::Launcher;
use crate::paths::Paths;
use crate::receipt::{self, AppRecord};
use crate::reporter::{Event, Reporter};
use crate::settings::write_atomic;

pub fn desktop_filename(bottle_slug: &str, app_id: &str) -> String {
    format!(
        "winecellar-{}-{}.desktop",
        receipt::sanitize_id(bottle_slug),
        receipt::sanitize_id(app_id)
    )
}

pub fn desktop_path(paths: &Paths, bottle_slug: &str, app_id: &str) -> PathBuf {
    paths
        .applications()
        .join(desktop_filename(bottle_slug, app_id))
}

pub fn write_launcher(
    paths: &Paths,
    bottle: &Bottle,
    formula_name: &str,
    formula_dir: &Path,
    launcher: &Launcher,
    reporter: &dyn Reporter,
) -> Result<AppRecord> {
    paths.ensure()?;
    let mut icon_path: Option<String> = None;
    if let Some(icon) = &launcher.icon {
        let source = formula_dir.join(icon);
        if source.is_file() {
            let icons_dir = bottle.icons_dir(paths);
            std::fs::create_dir_all(&icons_dir).at(&icons_dir)?;
            let ext = source
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("png")
                .to_string();
            let dest = icons_dir.join(format!("{}.{}", receipt::sanitize_id(&launcher.id), ext));
            std::fs::copy(&source, &dest).at(&dest)?;
            icon_path = Some(dest.to_string_lossy().to_string());
        } else {
            reporter.report(Event::Log(format!(
                "launcher icon not found: {}",
                source.display()
            )));
        }
    }

    let app = AppRecord {
        id: launcher.id.clone(),
        name: launcher.name.clone(),
        name_zh: launcher.name_zh.clone(),
        exe: launcher.exe.clone(),
        args: launcher.args.clone(),
        working_dir: launcher.working_dir.clone(),
        env: launcher.env.clone(),
        icon: icon_path,
        categories: if launcher.categories.is_empty() {
            vec!["Game".into()]
        } else {
            launcher.categories.clone()
        },
        startup_wm_class: launcher.startup_wm_class.clone(),
        desktop_file: None,
    };

    let file = desktop_path(paths, &bottle.slug, &app.id);
    let desktop = render_desktop(bottle, &app)?;
    write_atomic(&file, desktop.as_bytes())?;
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::metadata(&file) {
        let mut perms = meta.permissions();
        perms.set_mode(0o755);
        let _ = std::fs::set_permissions(&file, perms);
    }
    reporter.report(Event::Log(format!(
        "launcher {} ({})",
        file.display(),
        formula_name
    )));

    let mut app = app;
    app.desktop_file = Some(file.to_string_lossy().to_string());
    Ok(app)
}

pub fn render_desktop(bottle: &Bottle, app: &AppRecord) -> Result<String> {
    let cli = cli_command();
    let exec = format!(
        "{} run --bottle {} --app {}",
        quote_exec(&cli.to_string_lossy()),
        quote_exec(&bottle.slug),
        quote_exec(&app.id)
    );
    let icon = app
        .icon
        .clone()
        .unwrap_or_else(|| "application-x-executable".to_string());
    let mut out = String::new();
    out.push_str("[Desktop Entry]\n");
    out.push_str("Type=Application\n");
    out.push_str("Version=1.0\n");
    out.push_str(&format!("Name={}\n", desktop_value(&app.name)));
    if let Some(zh) = &app.name_zh {
        out.push_str(&format!("Name[zh_CN]={}\n", desktop_value(zh)));
    }
    out.push_str("Comment=Installed with WineCellar\n");
    out.push_str(&format!("Exec={exec}\n"));
    out.push_str(&format!("TryExec={}\n", quote_exec(&cli.to_string_lossy())));
    let working_dir = app
        .working_dir
        .as_deref()
        .and_then(|dir| windows_path_to_unix(&bottle.prefix_path, dir))
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| bottle.drive_c());
    out.push_str(&format!("Path={}\n", working_dir.display()));
    out.push_str(&format!("Icon={}\n", desktop_value(&icon)));
    out.push_str("Terminal=false\n");
    let categories = app.categories.join(";");
    out.push_str(&format!(
        "Categories={};\n",
        categories.trim_end_matches(';')
    ));
    if let Some(class) = &app.startup_wm_class {
        out.push_str(&format!("StartupWMClass={}\n", desktop_value(class)));
    }
    out.push_str(&format!("X-WineCellar-Bottle={}\n", bottle.slug));
    out.push_str(&format!("X-WineCellar-App={}\n", app.id));
    Ok(out)
}

pub fn remove_launcher_files(paths: &Paths, app: &AppRecord) -> Result<()> {
    if let Some(file) = &app.desktop_file {
        let file = PathBuf::from(file);
        if file.exists() {
            std::fs::remove_file(&file).at(&file)?;
        }
    }
    if let Some(icon) = &app.icon {
        let icon = PathBuf::from(icon);
        if icon.exists() {
            let _ = std::fs::remove_file(&icon);
        }
    }
    let _ = paths;
    Ok(())
}

/// Regenerate every `.desktop` file from the stored receipts. Useful after
/// moving the data dir or reinstalling the CLI.
pub fn sync_all(paths: &Paths, bottles: &[Bottle]) -> Result<usize> {
    let mut count = 0;
    for bottle in bottles {
        for receipt in crate::receipt::list(paths, bottle)? {
            for app in &receipt.apps {
                let file = desktop_path(paths, &bottle.slug, &app.id);
                let text = render_desktop(bottle, app)?;
                write_atomic(&file, text.as_bytes())?;
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(&file) {
                    let mut perms = meta.permissions();
                    perms.set_mode(0o755);
                    let _ = std::fs::set_permissions(&file, perms);
                }
                count += 1;
            }
        }
    }
    if count > 0 {
        if let Some(tool) = crate::wine::find_in_path("update-desktop-database") {
            let _ = std::process::Command::new(tool)
                .arg(paths.applications())
                .status();
        }
    }
    Ok(count)
}

/// Convert `C:\Games\Foo` to `<prefix>/drive_c/Games/Foo`.
pub fn windows_path_to_unix(prefix: &Path, win_path: &str) -> Option<PathBuf> {
    let bytes = win_path.as_bytes();
    if bytes.len() >= 3 && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/') {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = win_path[3..].replace('\\', "/");
        return Some(prefix.join(format!("drive_{drive}")).join(rest));
    }
    None
}

pub fn cli_command() -> PathBuf {
    if let Ok(path) = std::env::var("WINE_CELLAR_CLI") {
        return PathBuf::from(path);
    }
    if let Some(path) = crate::wine::find_in_path("winecellar") {
        return path;
    }
    if let Ok(exe) = std::env::current_exe() {
        if exe.file_stem().and_then(|s| s.to_str()) == Some("winecellar") {
            return exe;
        }
        if let Some(dir) = exe.parent() {
            let debug = dir.join("winecellar");
            if debug.exists() {
                return debug;
            }
        }
    }
    PathBuf::from("winecellar")
}

fn quote_exec(value: &str) -> String {
    if !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | ':' | '='))
    {
        return value.to_string();
    }
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$");
    format!("\"{escaped}\"")
}

fn desktop_value(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::WinArch;

    fn bottle() -> Bottle {
        Bottle {
            name: "Test".into(),
            slug: "test".into(),
            arch: WinArch::Win32,
            windows_version: "win10".into(),
            prefix_path: PathBuf::from("/tmp/prefix"),
            created_at: "now".into(),
            managed: true,
            dll_overrides: String::new(),
            runtime: None,
        }
    }

    #[test]
    fn windows_paths_convert() {
        let p = windows_path_to_unix(Path::new("/prefix"), "C:\\Games\\Foo");
        assert_eq!(p.unwrap(), PathBuf::from("/prefix/drive_c/Games/Foo"));
    }

    #[test]
    fn desktop_contains_launcher_command() {
        let app = AppRecord {
            id: "ra2".into(),
            name: "Red Alert 2".into(),
            name_zh: Some("红色警戒 2".into()),
            exe: "C:\\game.exe".into(),
            args: vec![],
            working_dir: None,
            env: Default::default(),
            icon: None,
            categories: vec!["Game".into()],
            startup_wm_class: Some("game.exe".into()),
            desktop_file: None,
        };
        let text = render_desktop(&bottle(), &app).unwrap();
        assert!(text.contains("Name[zh_CN]=红色警戒 2"));
        assert!(text.contains("run --bottle test --app ra2"));
        assert!(text.contains("StartupWMClass=game.exe"));
    }
}
