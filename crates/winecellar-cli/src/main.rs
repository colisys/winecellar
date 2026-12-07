use std::path::PathBuf;
use std::str::FromStr;

use anyhow::{anyhow, Context as _, Result};
use clap::{Parser, Subcommand};
use winecellar_core::bottle::{AdoptBottleOptions, CreateBottleOptions};
use winecellar_core::{
    launcher, runner, Context, InstallOptions, Installer, Paths, RuntimeCatalogEntry, RuntimeStore,
    RuntimeUpdate, StdoutReporter, TapStore, WinArch,
};

#[derive(Parser)]
#[command(name = "winecellar", version, about = "A clean-room Wine manager")]
struct Cli {
    /// Override the data/config/cache root (useful for tests).
    #[arg(long, global = true, hide = true)]
    root: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check the local Wine/toolchain environment.
    Doctor,
    /// Manage Wine prefixes ("bottles").
    Bottle {
        #[command(subcommand)]
        command: BottleCommand,
    },
    /// Download and manage portable Wine runtimes.
    Runtime {
        #[command(subcommand)]
        command: RuntimeCommand,
    },
    /// Manage formula taps (software sources).
    Tap {
        #[command(subcommand)]
        command: TapCommand,
    },
    /// Inspect available formulas.
    Formula {
        #[command(subcommand)]
        command: FormulaCommand,
    },
    /// Install a formula into a bottle.
    Install {
        formula: String,
        #[arg(long)]
        bottle: String,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        allow_shell: bool,
    },
    /// Remove a formula from a bottle.
    Uninstall {
        formula: String,
        #[arg(long)]
        bottle: String,
    },
    /// List installed formulas in a bottle.
    List {
        #[arg(long)]
        bottle: String,
    },
    /// Launch an installed app.
    Run {
        #[arg(long)]
        bottle: String,
        #[arg(long)]
        app: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Desktop launcher maintenance.
    Desktop {
        #[command(subcommand)]
        command: DesktopCommand,
    },
    /// Open the GPUI front-end.
    Gui,
}

#[derive(Subcommand)]
enum BottleCommand {
    Create {
        name: String,
        #[arg(long, default_value = "win32")]
        arch: String,
        #[arg(long)]
        winver: Option<String>,
        /// Managed runtime name; defaults to the first installed runtime for the arch.
        #[arg(long)]
        runtime: Option<String>,
        /// Skip `wineboot -u` (metadata only; used by tests).
        #[arg(long, hide = true)]
        skip_wineboot: bool,
    },
    Adopt {
        name: String,
        #[arg(long)]
        prefix: PathBuf,
        #[arg(long, default_value = "win32")]
        arch: String,
        #[arg(long)]
        winver: Option<String>,
        #[arg(long)]
        runtime: Option<String>,
    },
    Rm {
        name: String,
        /// Also delete the prefix directory for managed bottles.
        #[arg(long)]
        purge: bool,
        #[arg(long)]
        yes: bool,
    },
    List,
    /// Run a Windows program inside a bottle.
    Run {
        name: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        program: Vec<String>,
    },
    Winecfg {
        name: String,
    },
    /// Bind a managed runtime to a bottle.
    SetRuntime {
        name: String,
        /// Runtime name (see `winecellar runtime list`).
        runtime: Option<String>,
        /// Remove the runtime binding.
        #[arg(long)]
        none: bool,
    },
}

#[derive(Subcommand)]
enum RuntimeCommand {
    /// List installed and downloadable runtimes.
    List,
    /// Install a runtime from the catalog or from a custom URL.
    Install {
        /// Catalog runtime name, e.g. wine-11.23-x86.
        name: Option<String>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        sha256: Option<String>,
        #[arg(long, default_value = "win32")]
        arch: String,
        #[arg(long)]
        version: Option<String>,
        #[arg(long)]
        label: Option<String>,
    },
    /// Remove an installed runtime.
    Rm {
        name: String,
        #[arg(long)]
        yes: bool,
    },
    /// Update one runtime (or all installed runtimes) from the catalog.
    Update {
        name: Option<String>,
        #[arg(long)]
        all: bool,
        /// Only check for updates; do not download or rebind anything.
        #[arg(long)]
        check: bool,
    },
}

#[derive(Subcommand)]
enum TapCommand {
    Add {
        source: String,
        #[arg(long)]
        name: Option<String>,
    },
    List,
    /// Pull a git-backed tap (or all taps) and refresh its local index.
    Sync {
        name: Option<String>,
        #[arg(long)]
        all: bool,
    },
    /// Change the URL of an existing tap (the official tap can be repointed).
    SetUrl {
        name: String,
        url: String,
    },
    Rm {
        name: String,
    },
}

#[derive(Subcommand)]
enum FormulaCommand {
    List {
        #[arg(long)]
        tap: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Show {
        name: String,
    },
    Search {
        query: String,
    },
}

#[derive(Subcommand)]
enum DesktopCommand {
    Sync {
        #[arg(long)]
        bottle: Option<String>,
    },
}

fn context(cli: &Cli) -> Result<Context> {
    match &cli.root {
        Some(root) => Ok(Context::load_at(Paths::rooted(root))?),
        None => Ok(Context::load()?),
    }
}

fn parse_arch(value: &str) -> Result<WinArch> {
    WinArch::from_str(value).map_err(|e| anyhow::anyhow!(e.to_string()))
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_target(false)
        .init();

    let cli = Cli::parse();
    if let Err(err) = run(cli) {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    let context = context(&cli)?;
    let reporter = StdoutReporter;

    match cli.command {
        Command::Doctor => {
            let checks = winecellar_core::doctor::run(&context.paths, &context.settings)?;
            for check in checks {
                println!(
                    "[{}] {:<22} {}",
                    if check.ok { "ok" } else { "!!" },
                    check.name,
                    check.detail
                );
            }
        }
        Command::Runtime { command } => {
            let store = RuntimeStore::new(context.paths.clone());
            match command {
                RuntimeCommand::List => {
                    let installed = store.list()?;
                    println!("installed runtimes:");
                    if installed.is_empty() {
                        println!("  (none)");
                    }
                    for rt in &installed {
                        println!(
                            "  {:<24} {:<8} {:<8} {}",
                            rt.meta.name,
                            rt.meta.version,
                            rt.meta.arch.label(),
                            rt.path.display()
                        );
                    }
                    println!("available runtimes:");
                    for entry in RuntimeStore::catalog()? {
                        let installed = installed.iter().any(|rt| rt.meta.name == entry.name);
                        println!(
                            "  {:<24} {:<8} {:<8} {:>6.1} MiB  {}{}",
                            entry.name,
                            entry.version,
                            entry.arch.label(),
                            entry.size as f64 / 1_048_576.0,
                            if installed { "installed" } else { "" },
                            if entry.notes.is_empty() {
                                String::new()
                            } else {
                                format!("  — {}", entry.notes)
                            }
                        );
                    }
                }
                RuntimeCommand::Install {
                    name,
                    url,
                    sha256,
                    arch,
                    version,
                    label,
                } => {
                    let rt = if let Some(name) = name {
                        if url.is_some() || sha256.is_some() {
                            anyhow::bail!(
                                "use either a catalog runtime name or --url/--sha256, not both"
                            );
                        }
                        store.install_catalog(&name, &reporter)?
                    } else {
                        let url = url.context("missing --url for a custom runtime")?;
                        let sha256 = sha256.context("missing --sha256 for a custom runtime")?;
                        let arch = parse_arch(&arch)?;
                        let name = label.unwrap_or_else(|| runtime_name_from_url(&url));
                        let entry = RuntimeCatalogEntry {
                            name,
                            version: version.unwrap_or_else(|| "custom".into()),
                            arch,
                            url,
                            sha256,
                            size: 0,
                            notes: String::new(),
                        };
                        store.install_entry(&entry, &reporter)?
                    };
                    println!(
                        "installed runtime {} ({}, {}) at {}",
                        rt.meta.name,
                        rt.meta.version,
                        rt.meta.arch.label(),
                        rt.path.display()
                    );
                }
                RuntimeCommand::Rm { name, yes } => {
                    if !yes {
                        anyhow::bail!("refusing to remove runtime {name:?} without --yes");
                    }
                    let rt = store.remove(&name)?;
                    println!(
                        "removed runtime {} from {}",
                        rt.meta.name,
                        rt.path.display()
                    );
                }
                RuntimeCommand::Update { name, all, check } => {
                    if name.is_some() && all {
                        anyhow::bail!("use either a runtime name or --all");
                    }
                    let targets = if all {
                        store
                            .list()?
                            .into_iter()
                            .map(|runtime| runtime.meta.name)
                            .collect::<Vec<_>>()
                    } else {
                        vec![name.ok_or_else(|| {
                            anyhow!("runtime name is required unless --all is used")
                        })?]
                    };
                    if targets.is_empty() {
                        println!("no runtimes are installed");
                    }
                    for target in targets {
                        if check {
                            let runtime = store.get(&target)?;
                            match runtime.check_remote_update()? {
                                Some(entry) => println!(
                                    "{}: update available -> {} ({})",
                                    runtime.meta.name, entry.name, entry.version
                                ),
                                None => println!(
                                    "{} is up to date ({})",
                                    runtime.meta.name, runtime.meta.version
                                ),
                            }
                            continue;
                        }
                        match store.update(&target, &reporter)? {
                            RuntimeUpdate::UpToDate(runtime) => {
                                println!(
                                    "{} is already up to date ({})",
                                    runtime.meta.name, runtime.meta.version
                                );
                            }
                            RuntimeUpdate::Updated { previous, current } => {
                                println!(
                                    "updated {} -> {} ({})",
                                    previous.meta.name, current.meta.name, current.meta.version
                                );
                            }
                        }
                    }
                }
            }
        }
        Command::Bottle { command } => {
            let store = context.bottles();
            match command {
                BottleCommand::Create {
                    name,
                    arch,
                    winver,
                    runtime,
                    skip_wineboot,
                } => {
                    let arch = parse_arch(&arch)?;
                    let runtime_name = match runtime {
                        Some(name) => Some(name),
                        None => context.default_runtime(arch)?.map(|rt| rt.meta.name),
                    };
                    let runtime_obj = match &runtime_name {
                        Some(name) => Some(context.runtimes().get(name)?),
                        None => None,
                    };
                    if !skip_wineboot && runtime_obj.is_none() {
                        anyhow::bail!(
                            "no managed Wine runtime for {}; install one first: winecellar runtime install wine-11.23-{}",
                            arch.label(),
                            if arch == WinArch::Win32 { "x86" } else { "amd64" }
                        );
                    }
                    let bottle = store.create(
                        CreateBottleOptions {
                            name,
                            arch,
                            windows_version: winver.unwrap_or_else(|| {
                                context.settings.default_windows_version.clone()
                            }),
                            init_prefix: !skip_wineboot,
                            runtime: runtime_name,
                        },
                        runtime_obj.as_ref(),
                    )?;
                    println!(
                        "created bottle {} ({}, {}, runtime={}, {})",
                        bottle.slug,
                        bottle.arch.id(),
                        bottle.windows_version,
                        bottle.runtime.as_deref().unwrap_or("none"),
                        bottle.prefix_path.display()
                    );
                }
                BottleCommand::Adopt {
                    name,
                    prefix,
                    arch,
                    winver,
                    runtime,
                } => {
                    let arch = parse_arch(&arch)?;
                    let runtime_name = match runtime {
                        Some(name) => Some(name),
                        None => context.default_runtime(arch)?.map(|rt| rt.meta.name),
                    };
                    let runtime_obj = match &runtime_name {
                        Some(name) => Some(context.runtimes().get(name)?),
                        None => None,
                    };
                    let bottle = store.adopt(
                        AdoptBottleOptions {
                            name,
                            prefix_path: prefix,
                            arch,
                            windows_version: winver.unwrap_or_else(|| {
                                context.settings.default_windows_version.clone()
                            }),
                            runtime: runtime_name,
                        },
                        runtime_obj.as_ref(),
                    )?;
                    println!(
                        "adopted bottle {} -> {} ({}, runtime={})",
                        bottle.slug,
                        bottle.prefix_path.display(),
                        bottle.arch.id(),
                        bottle.runtime.as_deref().unwrap_or("none")
                    );
                }
                BottleCommand::Rm { name, purge, yes } => {
                    if !yes {
                        anyhow::bail!("refusing to remove {name:?} without --yes");
                    }
                    let bottle = store.remove(&name, purge)?;
                    println!(
                        "removed bottle {} (prefix {})",
                        bottle.slug,
                        if purge { "deleted" } else { "left in place" }
                    );
                }
                BottleCommand::List => {
                    let bottles = store.list()?;
                    if bottles.is_empty() {
                        println!("no bottles");
                    }
                    for bottle in bottles {
                        let apps = winecellar_core::receipt::list(&context.paths, &bottle)?
                            .iter()
                            .map(|r| r.apps.len())
                            .sum::<usize>();
                        println!(
                            "{:<24} {:<6} {:<8} runtime={:<24} apps={:<3} {}",
                            bottle.slug,
                            bottle.arch.id(),
                            bottle.windows_version,
                            bottle.runtime.as_deref().unwrap_or("none"),
                            apps,
                            bottle.prefix_path.display()
                        );
                    }
                }
                BottleCommand::Run { name, program } => {
                    if program.is_empty() {
                        anyhow::bail!("usage: winecellar bottle run <name> -- <program> [args...]");
                    }
                    let bottle = store.get(&name)?;
                    let wine = context.wine_for_bottle(&bottle)?;
                    let mut cmd =
                        runner::build_program_command(&wine, &bottle, &program[0], &program[1..])?;
                    let status = cmd.status().context("failed to start wine")?;
                    std::process::exit(status.code().unwrap_or(1));
                }
                BottleCommand::Winecfg { name } => {
                    let bottle = store.get(&name)?;
                    let wine = context.wine_for_bottle(&bottle)?;
                    let mut cmd = runner::build_program_command(&wine, &bottle, "winecfg", &[])?;
                    let status = cmd.status().context("failed to start winecfg")?;
                    std::process::exit(status.code().unwrap_or(1));
                }
                BottleCommand::SetRuntime {
                    name,
                    runtime,
                    none,
                } => {
                    if none {
                        store.set_runtime(&name, None)?;
                        println!("cleared runtime for bottle {name}");
                    } else {
                        let runtime = runtime.context("provide a runtime name or use --none")?;
                        let rts = context.runtimes();
                        let rt = rts.get(&runtime)?;
                        let bottle = store.get(&name)?;
                        if rt.meta.arch != bottle.arch {
                            anyhow::bail!(
                                "runtime {} is {}, bottle {} is {}",
                                rt.meta.name,
                                rt.meta.arch.label(),
                                bottle.slug,
                                bottle.arch.label()
                            );
                        }
                        store.set_runtime(&name, Some(runtime.clone()))?;
                        println!("bound runtime {runtime} to bottle {}", bottle.slug);
                    }
                }
            }
        }
        Command::Tap { command } => {
            let store = TapStore::new(context.paths.clone());
            store.ensure_official(&reporter)?;
            match command {
                TapCommand::Add { source, name } => {
                    let tap = if source.starts_with("http://")
                        || source.starts_with("https://")
                        || source.starts_with("git@")
                        || source.starts_with("ssh://")
                        || source.starts_with("file://")
                        || source.starts_with("git://")
                        || source.ends_with(".git")
                    {
                        store.add_git(&source, name.as_deref(), &reporter)?
                    } else {
                        store.add_local(
                            std::path::Path::new(&source),
                            name.as_deref(),
                            &reporter,
                        )?
                    };
                    println!("added tap {} -> {}", tap.meta.name, tap.path.display());
                }
                TapCommand::List => {
                    for tap in store.list()? {
                        println!(
                            "{:<12} {:<12} {:<8} {:<44} {:<20} {}",
                            tap.id,
                            tap.meta.name,
                            if tap.builtin { "official" } else { "user" },
                            tap.url().unwrap_or("-"),
                            tap.meta.last_sync.as_deref().unwrap_or("-"),
                            tap.meta.revision.as_deref().unwrap_or("-"),
                        );
                    }
                }
                TapCommand::Sync { name, all } => {
                    if name.is_some() && all {
                        anyhow::bail!("use either a tap name or --all");
                    }
                    let targets = if all {
                        store
                            .list()?
                            .into_iter()
                            .filter(|tap| tap.url().is_some())
                            .map(|tap| tap.id)
                            .collect::<Vec<_>>()
                    } else {
                        vec![name
                            .ok_or_else(|| anyhow!("tap name is required unless --all is used"))?]
                    };
                    for target in targets {
                        let tap = store.sync(&target, &reporter)?;
                        println!(
                            "synced {} ({})",
                            tap.meta.name,
                            tap.meta.revision.as_deref().unwrap_or("unknown")
                        );
                    }
                }
                TapCommand::SetUrl { name, url } => {
                    let tap = store.set_url(&name, &url, None, &reporter)?;
                    println!("{} now points at {}", tap.meta.name, url);
                }
                TapCommand::Rm { name } => {
                    store.remove(&name)?;
                    println!("removed tap {name}");
                }
            }
        }
        Command::Formula { command } => {
            let store = TapStore::new(context.paths.clone());
            store.ensure_official(&reporter)?;
            match command {
                FormulaCommand::List { tap, json } => {
                    let mut formulas = store.formulas()?;
                    if let Some(tap) = &tap {
                        formulas.retain(|f| &f.tap == tap);
                    }
                    if json {
                        let rows: Vec<_> = formulas
                            .iter()
                            .map(|f| {
                                serde_json::json!({
                                    "tap": f.tap,
                                    "name": f.loaded.formula.name(),
                                    "version": f.loaded.formula.version(),
                                    "description": f.loaded.formula.formula.description,
                                })
                            })
                            .collect();
                        println!("{}", serde_json::to_string_pretty(&rows)?);
                    } else if formulas.is_empty() {
                        println!("no formulas");
                    } else {
                        for f in formulas {
                            println!(
                                "{:<24} {:<10} {:<10} {}",
                                f.loaded.formula.name(),
                                f.loaded.formula.version(),
                                f.tap,
                                f.loaded.formula.formula.description
                            );
                        }
                    }
                }
                FormulaCommand::Show { name } => {
                    let found = store.find(&name)?;
                    let text = toml::to_string_pretty(&found.loaded.formula)
                        .context("cannot serialize formula")?;
                    println!("# tap: {}", found.tap);
                    println!("# dir: {}", found.loaded.dir.display());
                    println!("{text}");
                }
                FormulaCommand::Search { query } => {
                    let query = query.to_lowercase();
                    for f in store.formulas()? {
                        let meta = &f.loaded.formula.formula;
                        if meta.name.to_lowercase().contains(&query)
                            || meta.description.to_lowercase().contains(&query)
                        {
                            println!(
                                "{:<24} {:<10} {}",
                                meta.name, meta.version, meta.description
                            );
                        }
                    }
                }
            }
        }
        Command::Install {
            formula,
            bottle,
            dry_run,
            force,
            allow_shell,
        } => {
            let installer = Installer::new(context.paths.clone(), context.settings.clone());
            let report = installer.install(
                InstallOptions {
                    formula,
                    bottle,
                    dry_run,
                    force,
                    allow_shell,
                },
                &reporter,
            )?;
            println!(
                "{} bottle {}",
                if dry_run { "planned" } else { "installed into" },
                report.bottle
            );
            for item in report.formulas {
                println!(
                    "  {:<24} {:<10} files={} apps={} {}",
                    item.name,
                    item.version,
                    item.files,
                    item.apps.len(),
                    if item.skipped { "(skipped)" } else { "" }
                );
                for app in item.apps {
                    println!("    launcher: {}", app.desktop_file.unwrap_or_default());
                }
            }
        }
        Command::Uninstall { formula, bottle } => {
            let installer = Installer::new(context.paths.clone(), context.settings.clone());
            installer.uninstall(&bottle, &formula, &reporter)?;
        }
        Command::List { bottle } => {
            let installer = Installer::new(context.paths.clone(), context.settings.clone());
            let receipts = installer.installed(&bottle)?;
            if receipts.is_empty() {
                println!("nothing installed in {bottle}");
            }
            for receipt in receipts {
                println!(
                    "{:<24} {:<10} files={} apps={}",
                    receipt.formula,
                    receipt.version,
                    receipt.file_count(),
                    receipt.apps.len()
                );
                for app in receipt.apps {
                    println!("  - {} ({})", app.name, app.id);
                }
            }
        }
        Command::Run { bottle, app, args } => {
            let store = context.bottles();
            let bottle = store.get(&bottle)?;
            let record = runner::find_app(&context.paths, &bottle, &app)?;
            let wine = context.wine_for_bottle(&bottle)?;
            let mut cmd = runner::build_app_command(&wine, &bottle, &record, &args)?;
            let status = cmd.status().context("failed to launch app")?;
            std::process::exit(status.code().unwrap_or(1));
        }
        Command::Desktop { command } => match command {
            DesktopCommand::Sync { bottle } => {
                let store = context.bottles();
                let bottles = if let Some(name) = bottle {
                    vec![store.get(&name)?]
                } else {
                    store.list()?
                };
                let count = launcher::sync_all(&context.paths, &bottles)?;
                println!("synced {count} desktop entries");
            }
        },
        Command::Gui => {
            let gui = find_gui_binary()?;
            let status = std::process::Command::new(gui)
                .status()
                .context("failed to open winecellar-gui")?;
            std::process::exit(status.code().unwrap_or(0));
        }
    }
    Ok(())
}

fn runtime_name_from_url(url: &str) -> String {
    let base = url.rsplit('/').next().unwrap_or("wine-runtime");
    for suffix in [".tar.xz", ".tar.gz", ".txz", ".tgz", ".tar"] {
        if let Some(name) = base.strip_suffix(suffix) {
            return name.to_string();
        }
    }
    base.to_string()
}

fn find_gui_binary() -> Result<PathBuf> {
    if let Ok(path) = std::env::var("WINE_CELLAR_GUI") {
        return Ok(PathBuf::from(path));
    }
    if let Some(path) = winecellar_core::wine::find_in_path("winecellar-gui") {
        return Ok(path);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("winecellar-gui");
            if candidate.exists() {
                return Ok(candidate);
            }
        }
    }
    anyhow::bail!("winecellar-gui not found; build it with `cargo build -p winecellar-gui`")
}
