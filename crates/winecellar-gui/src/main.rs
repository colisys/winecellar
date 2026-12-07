mod i18n;

use std::time::Duration;

use crossbeam_channel::{Receiver, TryRecvError};
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme, Disableable, Selectable, Sizable, Theme, ThemeMode,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use winecellar_core::{
    doctor, launcher, runner, AdoptBottleOptions, Bottle, Context as WineCellarContext,
    CreateBottleOptions, Event, InstallOptions, InstalledRuntime, Installer, Language, LibraryApp,
    NoopReporter, Reporter, RuntimeCatalogEntry, RuntimeStore, RuntimeUpdate, Tap, TapFormula,
    WinArch, DEFAULT_OFFICIAL_TAP_URL,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Library,
    Bottles,
    Formulas,
    Runtimes,
    Activity,
    Settings,
}

impl View {
    fn key(self) -> &'static str {
        match self {
            View::Library => "nav.library",
            View::Bottles => "nav.bottles",
            View::Formulas => "nav.formulas",
            View::Runtimes => "nav.runtimes",
            View::Activity => "nav.activity",
            View::Settings => "nav.settings",
        }
    }
}

enum JobEvent {
    Core(Event),
    Done { ok: bool, message: String },
}

struct GuiReporter {
    tx: crossbeam_channel::Sender<JobEvent>,
}

impl Reporter for GuiReporter {
    fn report(&self, event: Event) {
        let _ = self.tx.send(JobEvent::Core(event));
    }
}

pub struct AppState {
    ctx: Option<WineCellarContext>,
    startup_error: Option<String>,
    lang: Language,
    view: View,
    bottles: Vec<Bottle>,
    apps: Vec<LibraryApp>,
    formulas: Vec<TapFormula>,
    runtimes: Vec<InstalledRuntime>,
    runtime_catalog: Vec<RuntimeCatalogEntry>,
    taps: Vec<Tap>,
    selected_bottle: Option<String>,
    logs: Vec<String>,
    last_message: Option<String>,
    job_rx: Option<Receiver<JobEvent>>,
    busy: bool,
    bottle_name: Entity<InputState>,
    adopt_path: Entity<InputState>,
    search: Entity<InputState>,
    tap_url: Entity<InputState>,
    official_tap_url: Entity<InputState>,
    search_query: String,
}

impl AppState {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (ctx, startup_error) = match WineCellarContext::load() {
            Ok(ctx) => (Some(ctx), None),
            Err(err) => (None, Some(format!("{err:#}"))),
        };
        let lang = ctx
            .as_ref()
            .map(|ctx| ctx.settings.language)
            .unwrap_or_default();
        let lang_copy = lang;
        let official_url = ctx
            .as_ref()
            .and_then(|ctx| {
                let taps = ctx.taps();
                let _ = taps.ensure_official(&NoopReporter);
                taps.list().ok()
            })
            .and_then(|taps| taps.into_iter().find(|tap| tap.meta.name == "official"))
            .and_then(|tap| tap.meta.url)
            .unwrap_or_else(|| DEFAULT_OFFICIAL_TAP_URL.to_string());
        let bottle_name = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t(lang_copy, "bottles.name_placeholder"))
        });
        let adopt_path = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t(lang_copy, "bottles.path_placeholder"))
        });
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t(lang_copy, "formulas.search_placeholder"))
        });
        let tap_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t(lang_copy, "settings.repo_url_placeholder"))
        });
        let official_tap_url = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(official_url)
                .placeholder(i18n::t(lang_copy, "settings.repo_url_placeholder"))
        });

        let mut this = Self {
            ctx,
            startup_error,
            lang,
            view: View::Library,
            bottles: Vec::new(),
            apps: Vec::new(),
            formulas: Vec::new(),
            runtimes: Vec::new(),
            runtime_catalog: Vec::new(),
            taps: Vec::new(),
            selected_bottle: None,
            logs: Vec::new(),
            last_message: None,
            job_rx: None,
            busy: false,
            bottle_name,
            adopt_path,
            search,
            tap_url,
            official_tap_url,
            search_query: String::new(),
        };
        this.refresh(cx);
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(ctx) = &self.ctx else {
            return;
        };
        let store = ctx.bottles();
        self.bottles = store.list().unwrap_or_default();
        let installer = Installer::new(ctx.paths.clone(), ctx.settings.clone());
        self.apps = installer.library().unwrap_or_default();
        let taps = ctx.taps();
        let _ = taps.ensure_official(&NoopReporter);
        self.taps = taps.list().unwrap_or_default();
        self.formulas = taps.formulas().unwrap_or_default();
        self.runtimes = ctx.runtimes().list().unwrap_or_default();
        self.runtime_catalog = RuntimeStore::catalog().unwrap_or_default();
        let selection_valid = self
            .selected_bottle
            .as_ref()
            .map(|slug| self.bottles.iter().any(|bottle| &bottle.slug == slug))
            .unwrap_or(false);
        if !selection_valid {
            self.selected_bottle = self.bottles.first().map(|bottle| bottle.slug.clone());
        }
        let _ = cx;
    }

    fn toggle_language(&mut self, cx: &mut Context<Self>) {
        self.set_language(cx, self.lang.toggle());
    }

    fn set_language(&mut self, cx: &mut Context<Self>, language: Language) {
        self.lang = language;
        if let Some(ctx) = &mut self.ctx {
            let paths = ctx.paths.clone();
            ctx.settings.language = language;
            let _ = ctx.settings.save(&paths);
        }
        cx.notify();
    }

    fn set_default_arch(&mut self, cx: &mut Context<Self>, arch: WinArch) {
        if let Some(ctx) = &mut self.ctx {
            let paths = ctx.paths.clone();
            ctx.settings.default_arch = arch;
            let _ = ctx.settings.save(&paths);
        }
        cx.notify();
    }

    fn set_system_wine(&mut self, cx: &mut Context<Self>, allow: bool) {
        if let Some(ctx) = &mut self.ctx {
            let paths = ctx.paths.clone();
            ctx.settings.allow_system_wine = allow;
            let _ = ctx.settings.save(&paths);
        }
        cx.notify();
    }

    fn push_log(&mut self, line: impl Into<String>) {
        self.logs.push(line.into());
        if self.logs.len() > 2000 {
            let drain = self.logs.len() - 2000;
            self.logs.drain(0..drain);
        }
    }

    fn spawn_job<F>(&mut self, cx: &mut Context<Self>, label: String, work: F)
    where
        F: FnOnce(&dyn Reporter) -> winecellar_core::Result<String> + Send + 'static,
    {
        if self.busy {
            self.push_log("a job is already running");
            cx.notify();
            return;
        }
        let (tx, rx) = crossbeam_channel::unbounded();
        self.job_rx = Some(rx);
        self.busy = true;
        self.view = View::Activity;
        self.last_message = Some(label.clone());
        self.push_log(format!("==> {label}"));
        std::thread::spawn(move || {
            let reporter = GuiReporter { tx: tx.clone() };
            let result = work(&reporter);
            let (ok, message) = match result {
                Ok(message) => (true, message),
                Err(err) => (false, format!("error: {err:#}")),
            };
            let _ = tx.send(JobEvent::Done { ok, message });
        });
        self.spawn_poller(cx);
        cx.notify();
    }

    fn spawn_poller(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            smol::Timer::after(Duration::from_millis(120)).await;
            let result = this.update(cx, |this, cx| {
                this.drain_jobs(cx);
                !this.busy
            });
            match result {
                Ok(true) | Err(_) => break,
                Ok(false) => {}
            }
        })
        .detach();
    }

    fn drain_jobs(&mut self, cx: &mut Context<Self>) {
        let mut events = Vec::new();
        let mut finished = None;
        if let Some(rx) = &self.job_rx {
            loop {
                match rx.try_recv() {
                    Ok(JobEvent::Core(event)) => events.push(event),
                    Ok(JobEvent::Done { ok, message }) => {
                        finished = Some((ok, message));
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = Some((false, "error: job channel disconnected".into()));
                        break;
                    }
                }
            }
        }
        for event in events {
            match event {
                Event::Log(line) => self.push_log(line),
                Event::Plan(line) => self.push_log(format!("  {line}")),
                Event::Phase {
                    name,
                    current,
                    total,
                } => {
                    self.push_log(format!("==> [{current}/{total}] {name}"));
                }
            }
        }
        if let Some((ok, message)) = finished {
            self.busy = false;
            self.job_rx = None;
            self.last_message = Some(message.clone());
            self.push_log(message);
            if ok {
                self.refresh(cx);
            }
        }
        cx.notify();
    }

    fn create_bottle(&mut self, cx: &mut Context<Self>) {
        let name = self.bottle_name.read(cx).value().to_string();
        if name.trim().is_empty() {
            self.push_log("error: bottle name is empty");
            cx.notify();
            return;
        }
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        let arch = ctx.settings.default_arch;
        let runtime = match ctx.default_runtime(arch) {
            Ok(Some(rt)) => rt,
            Ok(None) => {
                self.push_log(format!(
                    "error: no managed Wine runtime for {}; install one on the Runtimes page",
                    arch.label()
                ));
                self.view = View::Runtimes;
                self.last_message = Some(i18n::t(self.lang, "runtimes.none_hint"));
                cx.notify();
                return;
            }
            Err(err) => {
                self.push_log(format!("error: {err:#}"));
                cx.notify();
                return;
            }
        };
        let label = format!("create bottle {name}");
        self.spawn_job(cx, label, move |_reporter| {
            let store = ctx.bottles();
            let bottle = store.create(
                CreateBottleOptions {
                    name,
                    arch,
                    windows_version: ctx.settings.default_windows_version.clone(),
                    init_prefix: true,
                    runtime: Some(runtime.meta.name.clone()),
                },
                Some(&runtime),
            )?;
            Ok(format!(
                "created bottle {} at {}",
                bottle.slug,
                bottle.prefix_path.display()
            ))
        });
    }

    fn adopt_bottle(&mut self, cx: &mut Context<Self>) {
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        let path = self.adopt_path.read(cx).value().to_string();
        if path.trim().is_empty() {
            self.push_log("error: prefix path is empty");
            cx.notify();
            return;
        }
        let arch = ctx.settings.default_arch;
        let runtime = ctx.default_runtime(arch).ok().flatten();
        let runtime_name = runtime.as_ref().map(|rt| rt.meta.name.clone());
        let result = ctx.bottles().adopt(
            AdoptBottleOptions {
                name: std::path::Path::new(path.trim())
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("adopted")
                    .to_string(),
                prefix_path: std::path::PathBuf::from(path.trim()),
                arch,
                windows_version: ctx.settings.default_windows_version.clone(),
                runtime: runtime_name,
            },
            runtime.as_ref(),
        );
        match result {
            Ok(bottle) => self.push_log(format!(
                "adopted bottle {} -> {} (runtime={})",
                bottle.slug,
                bottle.prefix_path.display(),
                bottle.runtime.as_deref().unwrap_or("none")
            )),
            Err(err) => self.push_log(format!("error: {err:#}")),
        }
        self.refresh(cx);
        cx.notify();
    }

    fn remove_bottle(&mut self, cx: &mut Context<Self>, slug: String) {
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        self.spawn_job(cx, format!("remove bottle {slug}"), move |_reporter| {
            ctx.bottles().remove(&slug, false)?;
            Ok(format!("removed bottle {slug} metadata"))
        });
    }

    fn install_formula(&mut self, cx: &mut Context<Self>, formula: String, dry_run: bool) {
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        let Some(bottle) = self.selected_bottle.clone() else {
            self.push_log("error: select a bottle first");
            cx.notify();
            return;
        };
        let installer = Installer::new(ctx.paths.clone(), ctx.settings.clone());
        let label = format!(
            "{} {} into {}",
            if dry_run { "preview" } else { "install" },
            formula,
            bottle
        );
        self.spawn_job(cx, label, move |reporter| {
            let report = installer.install(
                InstallOptions {
                    formula,
                    bottle,
                    dry_run,
                    force: false,
                    allow_shell: false,
                },
                reporter,
            )?;
            Ok(format!(
                "{} {} formula(s)",
                if dry_run { "planned" } else { "installed" },
                report.formulas.len()
            ))
        });
    }

    fn uninstall_formula(&mut self, cx: &mut Context<Self>, bottle: String, formula: String) {
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        let installer = Installer::new(ctx.paths.clone(), ctx.settings.clone());
        self.spawn_job(cx, format!("uninstall {formula}"), move |reporter| {
            installer.uninstall(&bottle, &formula, reporter)?;
            Ok(format!("uninstalled {formula}"))
        });
    }

    fn run_app(&mut self, cx: &mut Context<Self>, bottle_slug: String, app_id: String) {
        if let Some(ctx) = &self.ctx {
            let result = (|| -> winecellar_core::Result<()> {
                let bottle = ctx.bottles().get(&bottle_slug)?;
                let app = runner::find_app(&ctx.paths, &bottle, &app_id)?;
                let wine = ctx.wine_for_bottle(&bottle)?;
                let mut command = runner::build_app_command(&wine, &bottle, &app, &[])?;
                command.spawn()?;
                Ok(())
            })();
            match result {
                Ok(()) => self.push_log(format!("launched {app_id} in {bottle_slug}")),
                Err(err) => {
                    self.push_log(format!("error: {err:#}"));
                    if matches!(err, winecellar_core::Error::NoRuntimeForBottle { .. }) {
                        self.view = View::Runtimes;
                        self.last_message = Some(i18n::t(self.lang, "runtimes.none_hint"));
                    }
                }
            }
        }
        cx.notify();
    }

    fn winecfg(&mut self, cx: &mut Context<Self>, bottle_slug: String) {
        if let Some(ctx) = &self.ctx {
            let result = (|| -> winecellar_core::Result<()> {
                let bottle = ctx.bottles().get(&bottle_slug)?;
                let wine = ctx.wine_for_bottle(&bottle)?;
                let mut command = runner::build_program_command(&wine, &bottle, "winecfg", &[])?;
                command.spawn()?;
                Ok(())
            })();
            match result {
                Ok(()) => self.push_log(format!("opened winecfg for {bottle_slug}")),
                Err(err) => {
                    self.push_log(format!("error: {err:#}"));
                    if matches!(err, winecellar_core::Error::NoRuntimeForBottle { .. }) {
                        self.view = View::Runtimes;
                        self.last_message = Some(i18n::t(self.lang, "runtimes.none_hint"));
                    }
                }
            }
        }
        cx.notify();
    }

    fn install_runtime(&mut self, cx: &mut Context<Self>, name: String) {
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        let store = RuntimeStore::new(ctx.paths.clone());
        self.spawn_job(cx, format!("install runtime {name}"), move |reporter| {
            let runtime = store.install_catalog(&name, reporter)?;
            Ok(format!(
                "installed runtime {} at {}",
                runtime.meta.name,
                runtime.path.display()
            ))
        });
    }

    fn update_runtime(&mut self, cx: &mut Context<Self>, name: String) {
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        let store = RuntimeStore::new(ctx.paths.clone());
        self.spawn_job(
            cx,
            format!("update runtime {name}"),
            move |reporter| match store.update(&name, reporter)? {
                RuntimeUpdate::UpToDate(runtime) => Ok(format!(
                    "{} is already up to date ({})",
                    runtime.meta.name, runtime.meta.version
                )),
                RuntimeUpdate::Updated { previous, current } => Ok(format!(
                    "updated {} -> {}",
                    previous.meta.name, current.meta.name
                )),
            },
        );
    }

    fn remove_runtime(&mut self, cx: &mut Context<Self>, name: String) {
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        if let Some(bottle) = self
            .bottles
            .iter()
            .find(|bottle| bottle.runtime.as_deref() == Some(name.as_str()))
        {
            self.push_log(format!(
                "error: runtime {name} is still bound to bottle {}; rebind it first",
                bottle.slug
            ));
            self.last_message = Some(format!("runtime {name} is in use"));
            cx.notify();
            return;
        }
        let store = RuntimeStore::new(ctx.paths.clone());
        self.spawn_job(cx, format!("remove runtime {name}"), move |_reporter| {
            store.remove(&name)?;
            Ok(format!("removed runtime {name}"))
        });
    }

    fn bind_runtime(&mut self, cx: &mut Context<Self>, bottle_slug: String, runtime_name: String) {
        let Some(ctx) = &self.ctx else {
            return;
        };
        let result = (|| -> winecellar_core::Result<()> {
            let bottle = ctx.bottles().get(&bottle_slug)?;
            let runtime = ctx.runtimes().get(&runtime_name)?;
            if runtime.meta.arch != bottle.arch {
                return Err(winecellar_core::Error::RuntimeArchMismatch {
                    runtime: runtime.meta.name,
                    expected: bottle.arch.label().to_string(),
                    actual: runtime.meta.arch.label().to_string(),
                });
            }
            ctx.bottles()
                .set_runtime(&bottle_slug, Some(runtime_name.clone()))?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.push_log(format!("bound runtime {runtime_name} to {bottle_slug}"));
                self.last_message = Some(format!("{bottle_slug} → {runtime_name}"));
            }
            Err(err) => self.push_log(format!("error: {err:#}")),
        }
        self.refresh(cx);
        cx.notify();
    }

    fn clear_runtime(&mut self, cx: &mut Context<Self>, bottle_slug: String) {
        if let Some(ctx) = &self.ctx {
            match ctx.bottles().set_runtime(&bottle_slug, None) {
                Ok(_) => self.push_log(format!("cleared runtime for {bottle_slug}")),
                Err(err) => self.push_log(format!("error: {err:#}")),
            }
        }
        self.refresh(cx);
        cx.notify();
    }

    fn open_folder(&mut self, cx: &mut Context<Self>, path: std::path::PathBuf) {
        match std::process::Command::new("xdg-open").arg(&path).spawn() {
            Ok(_) => self.push_log(format!("opened {}", path.display())),
            Err(err) => self.push_log(format!("error: {err}")),
        }
        cx.notify();
    }

    fn sync_desktop(&mut self, cx: &mut Context<Self>) {
        if let Some(ctx) = &self.ctx {
            match launcher::sync_all(&ctx.paths, &self.bottles) {
                Ok(count) => self.push_log(format!("synced {count} desktop entries")),
                Err(err) => self.push_log(format!("error: {err:#}")),
            }
        }
        cx.notify();
    }

    fn save_official_tap(&mut self, cx: &mut Context<Self>) {
        let url = self.official_tap_url.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.push_log("error: official tap URL cannot be empty");
            cx.notify();
            return;
        }
        if let Some(ctx) = &self.ctx {
            match ctx.taps().set_url("official", &url, None, &NoopReporter) {
                Ok(_) => {
                    self.push_log(format!("official tap URL set to {url}"));
                    self.last_message = Some(format!("official tap → {url}"));
                }
                Err(err) => self.push_log(format!("error: {err:#}")),
            }
        }
        self.refresh(cx);
        cx.notify();
    }

    fn sync_official_tap(&mut self, cx: &mut Context<Self>) {
        let url = self.official_tap_url.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.push_log("error: official tap URL cannot be empty");
            cx.notify();
            return;
        }
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        let taps = ctx.taps();
        self.spawn_job(cx, "sync official tap".to_string(), move |reporter| {
            taps.set_url("official", &url, None, reporter)?;
            let tap = taps.sync("official", reporter)?;
            Ok(format!(
                "synced official tap ({})",
                tap.meta.revision.as_deref().unwrap_or("unknown")
            ))
        });
    }

    fn add_tap(&mut self, cx: &mut Context<Self>) {
        let url = self.tap_url.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.push_log("error: repository URL cannot be empty");
            cx.notify();
            return;
        }
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        let taps = ctx.taps();
        self.spawn_job(cx, format!("add tap {url}"), move |reporter| {
            let tap = taps.add_git(&url, None, reporter)?;
            Ok(format!(
                "added tap {}; open Formulas to search it",
                tap.meta.name
            ))
        });
    }

    fn sync_tap(&mut self, cx: &mut Context<Self>, name: String) {
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        let taps = ctx.taps();
        self.spawn_job(cx, format!("sync tap {name}"), move |reporter| {
            let tap = taps.sync(&name, reporter)?;
            Ok(format!(
                "synced {} ({})",
                tap.meta.name,
                tap.meta.revision.as_deref().unwrap_or("unknown")
            ))
        });
    }

    fn remove_tap(&mut self, cx: &mut Context<Self>, name: String) {
        if name == "official" {
            self.push_log("error: the official tap cannot be removed; change its URL instead");
            cx.notify();
            return;
        }
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        let taps = ctx.taps();
        self.spawn_job(cx, format!("remove tap {name}"), move |_reporter| {
            taps.remove(&name)?;
            Ok(format!("removed tap {name}"))
        });
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        match WineCellarContext::load() {
            Ok(ctx) => {
                self.lang = ctx.settings.language;
                self.ctx = Some(ctx);
                self.startup_error = None;
                self.refresh(cx);
            }
            Err(err) => self.startup_error = Some(format!("{err:#}")),
        }
        cx.notify();
    }

    fn view_button(&self, lang: Language, view: View, cx: &mut Context<Self>) -> AnyElement {
        let active = self.view == view;
        let button = if active {
            Button::new(format!("nav-{:?}", view)).primary()
        } else {
            Button::new(format!("nav-{:?}", view)).ghost()
        };
        button
            .selected(active)
            .label(i18n::t(lang, view.key()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.view = view;
                cx.notify();
            }))
            .into_any_element()
    }

    fn sidebar(&self, lang: Language, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .w(px(220.))
            .min_w(px(220.))
            .flex_shrink_0()
            .h_full()
            .p_3()
            .gap_1()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().sidebar_foreground)
            .border_color(cx.theme().border)
            .child(div().h(px(3.)).w_full().bg(cx.theme().primary))
            .child(
                div()
                    .px_2()
                    .py_3()
                    .child(
                        div()
                            .text_xl()
                            .text_color(cx.theme().foreground)
                            .child(i18n::t(lang, "app.title")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(i18n::t(lang, "app.subtitle")),
                    ),
            )
            .child(self.view_button(lang, View::Library, cx))
            .child(self.view_button(lang, View::Bottles, cx))
            .child(self.view_button(lang, View::Formulas, cx))
            .child(self.view_button(lang, View::Runtimes, cx))
            .child(self.view_button(lang, View::Activity, cx))
            .child(self.view_button(lang, View::Settings, cx))
            .child(div().flex_1())
            .child(
                v_flex()
                    .gap_1()
                    .px_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{}: {}  ·  {}: {}",
                                i18n::t(lang, "nav.bottles"),
                                self.bottles.len(),
                                i18n::t(lang, "nav.runtimes"),
                                self.runtimes.len()
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if self.busy {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(if self.busy {
                                i18n::t(lang, "activity.running")
                            } else {
                                i18n::t(lang, "activity.idle")
                            }),
                    ),
            )
            .into_any_element()
    }

    fn topbar(&self, lang: Language, cx: &mut Context<Self>) -> AnyElement {
        let subtitle = if self.busy {
            i18n::t(lang, "activity.running")
        } else {
            self.last_message
                .clone()
                .unwrap_or_else(|| i18n::t(lang, "app.subtitle"))
        };
        h_flex()
            .h(px(64.))
            .px_5()
            .items_center()
            .justify_between()
            .bg(cx.theme().title_bar)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .text_color(cx.theme().foreground)
                            .child(i18n::t(lang, self.view.key())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(subtitle),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(px(8.)).h(px(8.)).bg(if self.busy {
                        cx.theme().primary
                    } else {
                        cx.theme().success
                    }))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(if self.busy {
                                i18n::t(lang, "activity.running")
                            } else {
                                i18n::t(lang, "activity.idle")
                            }),
                    )
                    .child(
                        Button::new("lang")
                            .ghost()
                            .label(self.lang.label())
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_language(cx))),
                    )
                    .child(
                        Button::new("refresh")
                            .ghost()
                            .label(i18n::t(lang, "common.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh(cx);
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn content(&mut self, lang: Language, cx: &mut Context<Self>) -> AnyElement {
        let body = match self.view {
            View::Library => self.library(lang, cx),
            View::Bottles => self.bottles_view(lang, cx),
            View::Formulas => self.formulas_view(lang, cx),
            View::Runtimes => self.runtimes_view(lang, cx),
            View::Activity => self.activity_view(lang, cx),
            View::Settings => self.settings_view(lang, cx),
        };
        div()
            .id("winecellar-content")
            .flex_1()
            .min_w(px(0.))
            .overflow_y_scroll()
            .p_5()
            .child(body)
            .into_any_element()
    }

    fn library(&self, lang: Language, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex()
            .gap_3()
            .child(div().text_xl().child(i18n::t(lang, "library.title")));
        if self.apps.is_empty() {
            list = list.child(
                div()
                    .p_6()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t(lang, "library.empty")),
            );
        } else {
            let rows: Vec<AnyElement> = self
                .apps
                .iter()
                .enumerate()
                .map(|(index, app)| self.app_row(lang, index, app, cx))
                .collect();
            list = list.child(v_flex().gap_2().children(rows));
        }
        list.into_any_element()
    }

    fn app_row(
        &self,
        lang: Language,
        index: usize,
        app: &LibraryApp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bottle_slug = app.bottle.slug.clone();
        let app_id = app.app.id.clone();
        let formula = app.formula.clone();
        let initial = app.app.name.chars().next().unwrap_or('?').to_string();
        let bottle_for_run = bottle_slug.clone();
        let bottle_for_cfg = bottle_slug.clone();
        let bottle_for_un = bottle_slug.clone();
        h_flex()
            .items_center()
            .gap_3()
            .p_3()
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .w(px(44.))
                    .h(px(44.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(cx.theme().primary)
                    .text_color(cx.theme().primary_foreground)
                    .text_lg()
                    .child(initial),
            )
            .child(
                v_flex()
                    .flex_1()
                    .child(div().text_base().child(app.app.name.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} {} · {} · {}",
                                i18n::t(lang, "common.bottle"),
                                app.bottle.slug,
                                formula,
                                app.version
                            )),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(format!("run-{index}"))
                            .primary()
                            .small()
                            .label(i18n::t(lang, "common.run"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.run_app(cx, bottle_for_run.clone(), app_id.clone())
                            })),
                    )
                    .child(
                        Button::new(format!("cfg-{index}"))
                            .small()
                            .label(i18n::t(lang, "common.winecfg"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.winecfg(cx, bottle_for_cfg.clone())
                            })),
                    )
                    .child(
                        Button::new(format!("un-{index}"))
                            .small()
                            .danger()
                            .label(i18n::t(lang, "common.uninstall"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.uninstall_formula(cx, bottle_for_un.clone(), formula.clone())
                            })),
                    ),
            )
            .into_any_element()
    }

    fn bottles_view(&self, lang: Language, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex()
            .gap_3()
            .child(div().text_xl().child(i18n::t(lang, "bottles.title")))
            .child(
                v_flex()
                    .gap_2()
                    .p_3()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(div().text_sm().child(i18n::t(lang, "bottles.new")))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().w(px(280.)).child(Input::new(&self.bottle_name)))
                            .child(
                                Button::new("create-bottle")
                                    .primary()
                                    .label(i18n::t(lang, "common.create"))
                                    .on_click(cx.listener(|this, _, _, cx| this.create_bottle(cx))),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .p_3()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(div().text_sm().child(i18n::t(lang, "bottles.adopt")))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().w(px(420.)).child(Input::new(&self.adopt_path)))
                            .child(
                                Button::new("adopt-bottle")
                                    .label(i18n::t(lang, "common.adopt"))
                                    .on_click(cx.listener(|this, _, _, cx| this.adopt_bottle(cx))),
                            ),
                    ),
            );

        if self.bottles.is_empty() {
            list = list.child(
                div()
                    .p_6()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t(lang, "bottles.empty")),
            );
        } else {
            let rows: Vec<AnyElement> = self
                .bottles
                .iter()
                .enumerate()
                .map(|(index, bottle)| {
                    let apps = self
                        .apps
                        .iter()
                        .filter(|app| app.bottle.slug == bottle.slug)
                        .count();
                    let slug_cfg = bottle.slug.clone();
                    let slug_rm = bottle.slug.clone();
                    let slug_use = bottle.slug.clone();
                    let path = bottle.prefix_path.clone();
                    let selected = self.selected_bottle.as_deref() == Some(&bottle.slug);
                    let runtime_names: Vec<String> = self
                        .runtimes
                        .iter()
                        .filter(|rt| rt.meta.arch == bottle.arch)
                        .map(|rt| rt.meta.name.clone())
                        .collect();
                    let current_runtime = bottle.runtime.clone();
                    let mut runtime_picker = h_flex().gap_1().items_center();
                    if runtime_names.is_empty() {
                        runtime_picker = runtime_picker
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(i18n::t(lang, "runtimes.none_short")),
                            )
                            .child(
                                Button::new(format!("goto-runtimes-{index}"))
                                    .small()
                                    .label(i18n::t(lang, "runtimes.install"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.view = View::Runtimes;
                                        cx.notify();
                                    })),
                            );
                    } else {
                        for (rt_index, name) in runtime_names.iter().enumerate() {
                            let selected_rt = current_runtime.as_deref() == Some(name.as_str());
                            let slug = bottle.slug.clone();
                            let name_clone = name.clone();
                            runtime_picker = runtime_picker.child(
                                Button::new(format!("rt-{index}-{rt_index}"))
                                    .small()
                                    .selected(selected_rt)
                                    .label(name.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.bind_runtime(cx, slug.clone(), name_clone.clone())
                                    })),
                            );
                        }
                        if current_runtime.is_some() {
                            let slug = bottle.slug.clone();
                            runtime_picker = runtime_picker.child(
                                Button::new(format!("rt-clear-{index}"))
                                    .small()
                                    .ghost()
                                    .label(i18n::t(lang, "runtimes.clear"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.clear_runtime(cx, slug.clone())
                                    })),
                            );
                        }
                    }
                    h_flex()
                        .items_center()
                        .gap_3()
                        .p_3()
                        .bg(cx.theme().popover)
                        .border_1()
                        .border_color(if selected {
                            cx.theme().primary
                        } else {
                            cx.theme().border
                        })
                        .child(
                            v_flex()
                                .flex_1()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(div().text_base().child(bottle.name.clone()))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(if bottle.managed {
                                                    i18n::t(lang, "common.managed")
                                                } else {
                                                    i18n::t(lang, "common.adopted")
                                                }),
                                        )
                                        .child(if selected {
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().primary)
                                                .child(i18n::t(lang, "formulas.current_target"))
                                                .into_any_element()
                                        } else {
                                            div().into_any_element()
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{} {} · {} · {} {} · {} {}",
                                            bottle.slug,
                                            bottle.arch.id(),
                                            bottle.windows_version,
                                            apps,
                                            i18n::t(lang, "bottles.apps"),
                                            bottle.prefix_path.display(),
                                            ""
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!(
                                                    "{}: {}",
                                                    i18n::t(lang, "runtimes.label"),
                                                    current_runtime.as_deref().unwrap_or("none")
                                                )),
                                        )
                                        .child(runtime_picker),
                                ),
                        )
                        .child(
                            (if selected {
                                Button::new(format!("use-{index}")).primary()
                            } else {
                                Button::new(format!("use-{index}"))
                            })
                            .small()
                            .label(if selected {
                                i18n::t(lang, "formulas.current_target")
                            } else {
                                i18n::t(lang, "formulas.set_target")
                            })
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.selected_bottle = Some(slug_use.clone());
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            Button::new(format!("bcfg-{index}"))
                                .small()
                                .label(i18n::t(lang, "common.winecfg"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.winecfg(cx, slug_cfg.clone())
                                })),
                        )
                        .child(
                            Button::new(format!("folder-{index}"))
                                .small()
                                .label(i18n::t(lang, "common.folder"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_folder(cx, path.clone())
                                })),
                        )
                        .child(
                            Button::new(format!("brm-{index}"))
                                .small()
                                .danger()
                                .label(i18n::t(lang, "common.remove"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_bottle(cx, slug_rm.clone())
                                })),
                        )
                        .into_any_element()
                })
                .collect();
            list = list.child(v_flex().gap_2().children(rows));
        }
        list.into_any_element()
    }

    fn formulas_view(&self, lang: Language, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex()
            .gap_3()
            .child(div().text_xl().child(i18n::t(lang, "formulas.title")));

        let mut picker = v_flex().gap_2().child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_sm()
                        .child(i18n::t(lang, "formulas.install_target")),
                )
                .child(if let Some(target) = &self.selected_bottle {
                    div()
                        .text_sm()
                        .text_color(cx.theme().primary)
                        .child(target.clone())
                        .into_any_element()
                } else {
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(i18n::t(lang, "formulas.no_target"))
                        .into_any_element()
                }),
        );
        let mut picker_buttons = h_flex().gap_2().items_center();
        if self.bottles.is_empty() {
            picker_buttons = picker_buttons.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t(lang, "formulas.no_bottles")),
            );
        } else {
            for (index, bottle) in self.bottles.iter().enumerate() {
                let selected = self.selected_bottle.as_deref() == Some(&bottle.slug);
                let slug = bottle.slug.clone();
                let marker = if selected { "●" } else { "○" };
                let button = if selected {
                    Button::new(format!("pick-{index}")).primary()
                } else {
                    Button::new(format!("pick-{index}")).ghost()
                };
                picker_buttons = picker_buttons.child(
                    button
                        .small()
                        .label(format!("{marker} {}", bottle.slug))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_bottle = Some(slug.clone());
                            cx.notify();
                        })),
                );
            }
        }
        picker = picker.child(picker_buttons);
        list = list.child(picker);

        list = list.child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().w(px(320.)).child(Input::new(&self.search)))
                .child(
                    Button::new("search-formulas")
                        .small()
                        .label(i18n::t(lang, "common.search"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.search_query = this.search.read(cx).value().to_lowercase();
                            cx.notify();
                        })),
                ),
        );
        list = list.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(i18n::t(lang, "formulas.preview_hint")),
        );

        let query = self.search_query.clone();
        let formulas: Vec<&TapFormula> = self
            .formulas
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || entry.loaded.formula.name().to_lowercase().contains(&query)
                    || entry
                        .loaded
                        .formula
                        .formula
                        .description
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();

        if formulas.is_empty() {
            list = list.child(
                div()
                    .p_6()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t(lang, "formulas.empty")),
            );
        } else {
            let rows: Vec<AnyElement> = formulas
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    let formula = &entry.loaded.formula;
                    let name = formula.name().to_string();
                    let name_dry = name.clone();
                    let can_install = self.selected_bottle.is_some() && !self.busy;
                    let description = formula.formula.description.clone();
                    let meta = format!(
                        "{} {} · {} · {} {} · {} {} · {} {}",
                        i18n::t(lang, "common.version"),
                        formula.version(),
                        entry.tap,
                        formula.sources.len(),
                        i18n::t(lang, "formulas.source"),
                        formula.patches.series.len(),
                        i18n::t(lang, "formulas.patches"),
                        formula.build.steps.len(),
                        i18n::t(lang, "formulas.steps"),
                    );
                    v_flex()
                        .gap_2()
                        .p_3()
                        .bg(cx.theme().popover)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .child(div().text_base().child(name.clone()))
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(description),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(meta),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(
                                            Button::new(format!("install-{index}"))
                                                .primary()
                                                .small()
                                                .disabled(!can_install)
                                                .label(i18n::t(lang, "common.install"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.install_formula(cx, name.clone(), false)
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("dry-{index}"))
                                                .small()
                                                .disabled(!can_install)
                                                .label(i18n::t(lang, "common.dry_run"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.install_formula(cx, name_dry.clone(), true)
                                                })),
                                        ),
                                ),
                        )
                        .into_any_element()
                })
                .collect();
            list = list.child(v_flex().gap_2().children(rows));
        }

        list.into_any_element()
    }

    fn runtimes_view(&self, lang: Language, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xl().child(i18n::t(lang, "runtimes.title")))
                    .child(
                        Button::new("refresh-runtimes")
                            .small()
                            .label(i18n::t(lang, "common.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh(cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t(lang, "runtimes.hint")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t(lang, "runtimes.mirror_hint")),
            )
            .child(div().text_lg().child(i18n::t(lang, "runtimes.installed")));

        if self.runtimes.is_empty() {
            list = list.child(
                div()
                    .p_6()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t(lang, "runtimes.none")),
            );
        } else {
            let rows: Vec<AnyElement> = self
                .runtimes
                .iter()
                .enumerate()
                .map(|(index, runtime)| {
                    let name = runtime.meta.name.clone();
                    let name_rm = name.clone();
                    let name_update = name.clone();
                    let update = runtime.available_update().ok().flatten();
                    let has_update = update.is_some();
                    let update_label = match &update {
                        Some(entry) => {
                            format!("{} {}", i18n::t(lang, "runtimes.update"), entry.version)
                        }
                        None => i18n::t(lang, "runtimes.update"),
                    };
                    let arch_badge = if runtime.meta.arch == WinArch::Win32 {
                        "32"
                    } else {
                        "64"
                    };
                    h_flex()
                        .items_center()
                        .gap_3()
                        .p_3()
                        .bg(cx.theme().popover)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .w(px(40.))
                                .h(px(40.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(cx.theme().primary)
                                .text_color(cx.theme().primary_foreground)
                                .text_sm()
                                .child(arch_badge.to_string()),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .child(div().text_base().child(name.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{} · {} · {}",
                                            runtime.meta.version,
                                            runtime.meta.arch.label(),
                                            runtime.path.display()
                                        )),
                                ),
                        )
                        .child(
                            (if has_update {
                                Button::new(format!("runtime-update-{index}")).primary()
                            } else {
                                Button::new(format!("runtime-update-{index}"))
                            })
                            .small()
                            .disabled(self.busy)
                            .label(update_label)
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.update_runtime(cx, name_update.clone()),
                            )),
                        )
                        .child(
                            Button::new(format!("runtime-rm-{index}"))
                                .small()
                                .danger()
                                .label(i18n::t(lang, "common.remove"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_runtime(cx, name_rm.clone())
                                })),
                        )
                        .into_any_element()
                })
                .collect();
            list = list.child(v_flex().gap_2().children(rows));
        }

        list = list.child(div().text_lg().child(i18n::t(lang, "runtimes.available")));
        let rows: Vec<AnyElement> = self
            .runtime_catalog
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let installed = self.runtimes.iter().any(|rt| rt.meta.name == entry.name);
                let name = entry.name.clone();
                h_flex()
                    .items_center()
                    .gap_3()
                    .p_3()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .flex_1()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().text_base().child(entry.name.clone()))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "{} · {} · {:.1} MiB",
                                                entry.version,
                                                entry.arch.label(),
                                                entry.size as f64 / 1_048_576.0
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(entry.notes.clone()),
                            ),
                    )
                    .child(if installed {
                        div()
                            .text_sm()
                            .text_color(cx.theme().success)
                            .child(i18n::t(lang, "runtimes.installed_badge"))
                            .into_any_element()
                    } else {
                        Button::new(format!("runtime-install-{index}"))
                            .primary()
                            .small()
                            .disabled(self.busy)
                            .label(i18n::t(lang, "runtimes.install"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.install_runtime(cx, name.clone())
                            }))
                            .into_any_element()
                    })
                    .into_any_element()
            })
            .collect();
        list = list.child(v_flex().gap_2().children(rows));
        list.into_any_element()
    }

    fn activity_view(&self, lang: Language, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xl().child(i18n::t(lang, "activity.title")))
                    .child(
                        Button::new("clear-logs")
                            .small()
                            .label(i18n::t(lang, "common.clear"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.logs.clear();
                                cx.notify();
                            })),
                    ),
            )
            .child({
                let mut status = v_flex().gap_1().child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(if self.busy {
                            i18n::t(lang, "activity.running")
                        } else {
                            i18n::t(lang, "activity.idle")
                        }),
                );
                if let Some(message) = &self.last_message {
                    status = status.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().foreground)
                            .child(message.clone()),
                    );
                }
                status
            });

        if self.logs.is_empty() {
            list = list.child(
                div()
                    .p_6()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t(lang, "activity.empty")),
            );
        } else {
            let lines: Vec<AnyElement> = self
                .logs
                .iter()
                .map(|line| div().text_xs().child(soft_wrap(line)).into_any_element())
                .collect();
            list = list.child(
                v_flex()
                    .gap_1()
                    .p_3()
                    .w_full()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(cx.theme().border)
                    .children(lines),
            );
        }
        list.into_any_element()
    }

    fn settings_view(&self, lang: Language, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex()
            .gap_4()
            .child(div().text_xl().child(i18n::t(lang, "settings.title")));

        if let Some(ctx) = &self.ctx {
            list = list.child(div().text_lg().child(i18n::t(lang, "settings.appearance")));

            let border = cx.theme().border;
            let muted = cx.theme().muted_foreground;
            let mut appearance = v_flex()
                .bg(cx.theme().popover)
                .border_1()
                .border_color(border);

            let language = h_flex()
                .gap_1()
                .items_center()
                .child(
                    (if self.lang == Language::ZhCn {
                        Button::new("settings-lang-zh").primary()
                    } else {
                        Button::new("settings-lang-zh").ghost()
                    })
                    .small()
                    .label("中文")
                    .on_click(cx.listener(|this, _, _, cx| this.set_language(cx, Language::ZhCn))),
                )
                .child(
                    (if self.lang == Language::En {
                        Button::new("settings-lang-en").primary()
                    } else {
                        Button::new("settings-lang-en").ghost()
                    })
                    .small()
                    .label("English")
                    .on_click(cx.listener(|this, _, _, cx| this.set_language(cx, Language::En))),
                );
            appearance = appearance.child(setting_row(
                i18n::t(lang, "settings.language"),
                i18n::t(lang, "settings.language_hint"),
                language.into_any_element(),
                muted,
                border,
                false,
            ));

            let arch = h_flex()
                .gap_1()
                .items_center()
                .child(
                    (if ctx.settings.default_arch == WinArch::Win32 {
                        Button::new("settings-arch-32").primary()
                    } else {
                        Button::new("settings-arch-32").ghost()
                    })
                    .small()
                    .label("32-bit")
                    .on_click(
                        cx.listener(|this, _, _, cx| this.set_default_arch(cx, WinArch::Win32)),
                    ),
                )
                .child(
                    (if ctx.settings.default_arch == WinArch::Win64 {
                        Button::new("settings-arch-64").primary()
                    } else {
                        Button::new("settings-arch-64").ghost()
                    })
                    .small()
                    .label("64-bit")
                    .on_click(
                        cx.listener(|this, _, _, cx| this.set_default_arch(cx, WinArch::Win64)),
                    ),
                );
            appearance = appearance.child(setting_row(
                i18n::t(lang, "settings.default_arch"),
                i18n::t(lang, "settings.arch_hint"),
                arch.into_any_element(),
                muted,
                border,
                false,
            ));

            appearance = appearance.child(setting_row(
                i18n::t(lang, "settings.default_winver"),
                i18n::t(lang, "settings.winver_hint"),
                div()
                    .text_sm()
                    .text_color(cx.theme().foreground)
                    .child(ctx.settings.default_windows_version.clone())
                    .into_any_element(),
                muted,
                border,
                false,
            ));

            let system_wine = h_flex()
                .gap_1()
                .items_center()
                .child(
                    (if !ctx.settings.allow_system_wine {
                        Button::new("settings-syswine-off").primary()
                    } else {
                        Button::new("settings-syswine-off").ghost()
                    })
                    .small()
                    .label(i18n::t(lang, "common.disabled"))
                    .on_click(cx.listener(|this, _, _, cx| this.set_system_wine(cx, false))),
                )
                .child(
                    (if ctx.settings.allow_system_wine {
                        Button::new("settings-syswine-on").primary()
                    } else {
                        Button::new("settings-syswine-on").ghost()
                    })
                    .small()
                    .label(i18n::t(lang, "common.enabled"))
                    .on_click(cx.listener(|this, _, _, cx| this.set_system_wine(cx, true))),
                );
            appearance = appearance.child(setting_row(
                i18n::t(lang, "settings.system_wine"),
                i18n::t(lang, "settings.system_wine_hint"),
                system_wine.into_any_element(),
                muted,
                border,
                true,
            ));

            list = list.child(appearance);
            list = list.child(div().text_lg().child(i18n::t(lang, "settings.paths")));

            let mut paths = v_flex()
                .bg(cx.theme().popover)
                .border_1()
                .border_color(border);
            paths = paths.child(setting_row(
                i18n::t(lang, "settings.data_dir"),
                ctx.paths.data.display().to_string(),
                div().into_any_element(),
                muted,
                border,
                false,
            ));
            paths = paths.child(setting_row(
                i18n::t(lang, "settings.config_file"),
                ctx.paths.settings_file().display().to_string(),
                div().into_any_element(),
                muted,
                border,
                false,
            ));
            paths = paths.child(setting_row(
                i18n::t(lang, "settings.cache_dir"),
                ctx.paths.cache.display().to_string(),
                div().into_any_element(),
                muted,
                border,
                false,
            ));
            paths = paths.child(setting_row(
                i18n::t(lang, "settings.desktop_launchers"),
                i18n::t(lang, "settings.desktop_launchers_hint"),
                Button::new("sync-desktop")
                    .small()
                    .label(i18n::t(lang, "settings.sync_now"))
                    .on_click(cx.listener(|this, _, _, cx| this.sync_desktop(cx)))
                    .into_any_element(),
                muted,
                border,
                true,
            ));
            list = list.child(paths);

            list = list.child(div().text_lg().child(i18n::t(lang, "settings.repos")));
            list = list.child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(i18n::t(lang, "settings.repos_hint")),
            );
            let mut repos = v_flex()
                .bg(cx.theme().popover)
                .border_1()
                .border_color(border);
            let official_info = self
                .taps
                .iter()
                .find(|tap| tap.builtin)
                .map(|tap| {
                    format!(
                        "{}: {} · {}: {}",
                        i18n::t(lang, "settings.last_sync"),
                        tap.meta.last_sync.as_deref().unwrap_or("-"),
                        i18n::t(lang, "settings.revision"),
                        tap.meta.revision.as_deref().unwrap_or("-")
                    )
                })
                .unwrap_or_else(|| i18n::t(lang, "settings.last_sync_empty"));
            repos = repos.child(
                v_flex()
                    .gap_2()
                    .p_4()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .child(i18n::t(lang, "settings.official_repo")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(i18n::t(lang, "settings.official_repo_hint")),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("save-official-tap")
                                            .small()
                                            .label(i18n::t(lang, "settings.save"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_official_tap(cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("sync-official-tap")
                                            .small()
                                            .primary()
                                            .disabled(self.busy)
                                            .label(i18n::t(lang, "settings.sync"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.sync_official_tap(cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().w(px(520.)).child(Input::new(&self.official_tap_url)))
                            .child(div().text_xs().text_color(muted).child(official_info)),
                    ),
            );
            repos = repos.child(
                v_flex()
                    .gap_2()
                    .p_4()
                    .border_b_1()
                    .border_color(border)
                    .child(div().text_sm().child(i18n::t(lang, "settings.add_repo")))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().w(px(520.)).child(Input::new(&self.tap_url)))
                            .child(
                                Button::new("add-tap")
                                    .small()
                                    .label(i18n::t(lang, "settings.add_repo_button"))
                                    .on_click(cx.listener(|this, _, _, cx| this.add_tap(cx))),
                            ),
                    ),
            );
            let custom_taps: Vec<&Tap> = self.taps.iter().filter(|tap| !tap.builtin).collect();
            if custom_taps.is_empty() {
                repos = repos.child(
                    div()
                        .p_4()
                        .text_xs()
                        .text_color(muted)
                        .child(i18n::t(lang, "settings.no_custom_repos")),
                );
            } else {
                for (index, tap) in custom_taps.iter().enumerate() {
                    let name = tap.meta.name.clone();
                    let id_sync = tap.id.clone();
                    let id_rm = tap.id.clone();
                    let detail = format!(
                        "{} · {}: {} · {}: {}",
                        tap.url().unwrap_or("-"),
                        i18n::t(lang, "settings.last_sync"),
                        tap.meta.last_sync.as_deref().unwrap_or("-"),
                        i18n::t(lang, "settings.revision"),
                        tap.meta.revision.as_deref().unwrap_or("-")
                    );
                    repos = repos.child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .p_4()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                v_flex()
                                    .gap_1()
                                    .flex_1()
                                    .child(div().text_sm().child(name.clone()))
                                    .child(div().text_xs().text_color(muted).child(detail)),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new(format!("sync-tap-{index}"))
                                            .small()
                                            .disabled(self.busy)
                                            .label(i18n::t(lang, "settings.sync"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.sync_tap(cx, id_sync.clone())
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("remove-tap-{index}"))
                                            .small()
                                            .danger()
                                            .label(i18n::t(lang, "common.remove"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.remove_tap(cx, id_rm.clone())
                                            })),
                                    ),
                            ),
                    );
                }
            }
            list = list.child(repos);

            list = list.child(div().text_lg().child(i18n::t(lang, "settings.doctor")));
            list = list.child(
                v_flex()
                    .gap_1()
                    .p_4()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(border)
                    .children(
                        doctor::run(&ctx.paths, &ctx.settings)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|check| {
                                div()
                                    .text_xs()
                                    .text_color(if check.ok {
                                        cx.theme().foreground
                                    } else {
                                        cx.theme().danger
                                    })
                                    .child(format!(
                                        "[{}] {:<22} {}",
                                        if check.ok { "ok" } else { "!!" },
                                        check.name,
                                        check.detail
                                    ))
                                    .into_any_element()
                            }),
                    ),
            );
        }

        list.into_any_element()
    }

    fn error_view(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().text_xl().child(i18n::t(self.lang, "error.title")))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.startup_error.clone().unwrap_or_default()),
            )
            .child(
                Button::new("retry")
                    .primary()
                    .label(i18n::t(self.lang, "common.refresh"))
                    .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
            )
            .into_any_element()
    }
}

impl Render for AppState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.startup_error.is_some() {
            return self.error_view(cx);
        }
        let lang = self.lang;
        let sidebar = self.sidebar(lang, cx);
        let topbar = self.topbar(lang, cx);
        let content = self.content(lang, cx);
        div()
            .flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(sidebar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .child(topbar)
                    .child(content),
            )
            .into_any_element()
    }
}

fn setting_row(
    label: String,
    description: String,
    control: AnyElement,
    muted: Hsla,
    border: Hsla,
    last: bool,
) -> AnyElement {
    h_flex()
        .justify_between()
        .items_center()
        .gap_4()
        .p_4()
        .when(!last, |this| this.border_b_1().border_color(border))
        .child(
            v_flex()
                .gap_1()
                .flex_1()
                .child(div().text_sm().child(label))
                .child(div().text_xs().text_color(muted).child(description)),
        )
        .child(control)
        .into_any_element()
}

fn soft_wrap(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + line.len() / 8);
    for ch in line.chars() {
        out.push(ch);
        if matches!(ch, '/' | '?' | '&' | '=' | ';' | ',' | '-' | '_') {
            out.push('\u{200B}');
        }
    }
    out
}

fn apply_palette(cx: &mut App) {
    Theme::update(cx, |theme| {
        let c = &mut theme.colors;
        c.background = rgb(0x120d0c).into();
        c.foreground = rgb(0xf3e8df).into();
        c.muted = rgb(0x2a1d18).into();
        c.muted_foreground = rgb(0xbca99f).into();
        c.border = rgb(0x3a2a24).into();

        c.popover = rgb(0x1d1412).into();
        c.popover_foreground = rgb(0xf3e8df).into();
        c.sidebar = rgb(0x17100e).into();
        c.sidebar_foreground = rgb(0xeaddd3).into();
        c.sidebar_border = rgb(0x2c1f1b).into();
        c.sidebar_accent = rgb(0x2b1a17).into();
        c.sidebar_accent_foreground = rgb(0xffd9a8).into();
        c.sidebar_primary = rgb(0xb23a48).into();
        c.sidebar_primary_foreground = rgb(0xfff4ec).into();

        c.primary = rgb(0xb23a48).into();
        c.primary_hover = rgb(0xc94a59).into();
        c.primary_active = rgb(0x8e2b37).into();
        c.primary_foreground = rgb(0xfff4ec).into();
        c.accent = rgb(0x35201c).into();
        c.accent_foreground = rgb(0xffe9cc).into();

        c.button = rgb(0x271c18).into();
        c.button_hover = rgb(0x33231e).into();
        c.button_active = rgb(0x1e1512).into();
        c.button_foreground = rgb(0xf3e8df).into();
        c.button_primary = rgb(0xb23a48).into();
        c.button_primary_hover = rgb(0xc94a59).into();
        c.button_primary_active = rgb(0x8e2b37).into();
        c.button_primary_foreground = rgb(0xfff4ec).into();

        c.danger = rgb(0xd64550).into();
        c.danger_hover = rgb(0xe85a64).into();
        c.danger_active = rgb(0xb5343e).into();
        c.danger_foreground = rgb(0xfff2f2).into();
        c.success = rgb(0x5ea97a).into();
        c.success_foreground = rgb(0xf2fff7).into();
        c.warning = rgb(0xd9a441).into();
        c.warning_foreground = rgb(0x221a0b).into();
        c.link = rgb(0xe0a458).into();
        c.link_hover = rgb(0xf2be72).into();
        c.link_active = rgb(0xc98a3e).into();

        c.input = rgb(0x2a1d18).into();
        c.caret = rgb(0xe0a458).into();
        c.selection = rgb(0x4a2a2e).into();
        c.ring = rgb(0xb23a48).into();
        c.drag_border = rgb(0xb23a48).into();
        c.drop_target = rgb(0x3a2520).into();

        c.list = rgb(0x17100e).into();
        c.list_even = rgb(0x1b1311).into();
        c.list_hover = rgb(0x241713).into();
        c.list_active = rgb(0x33201c).into();
        c.list_active_border = rgb(0xb23a48).into();
        c.list_head = rgb(0x1d1412).into();
        c.list_highlight_foreground = rgb(0xffe9cc).into();

        c.tab_bar = rgb(0x17100e).into();
        c.tab = rgb(0x201613).into();
        c.tab_active = rgb(0x2e1e1a).into();
        c.tab_foreground = rgb(0xcdbbaf).into();
        c.tab_active_foreground = rgb(0xffe9cc).into();
        c.title_bar = rgb(0x17100e).into();
        c.title_bar_border = rgb(0x2c1f1b).into();
        c.status_bar = rgb(0x17100e).into();
        c.status_bar_border = rgb(0x2c1f1b).into();
        c.window_border = rgb(0x3a2a24).into();

        c.scrollbar = rgb(0x2a1d19).into();
        c.scrollbar_thumb = rgb(0x4a342d).into();
        c.scrollbar_thumb_hover = rgb(0x63453a).into();
        c.progress_bar = rgb(0xb23a48).into();
        c.skeleton = rgb(0x2a1d18).into();
        c.group_box = rgb(0x1d1412).into();
        c.group_box_foreground = rgb(0xf3e8df).into();

        theme.radius = px(8.);
        theme.radius_lg = px(12.);
        theme.window_radius = px(12.);
        theme.font_size = px(15.);
        theme.mono_font_size = px(13.);
        theme.shadow = true;
    });
}

fn main() {
    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    app.run(move |cx| {
        gpui_kit::init(cx);
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1180.), px(770.)), cx)),
            ..Default::default()
        };
        gpui_kit::open_window(window_options, cx, |window, cx| {
            window.set_window_title("WineCellar");
            Theme::change(ThemeMode::Dark, Some(window), cx);
            apply_palette(cx);
            cx.new(|cx| AppState::new(window, cx))
        })
        .expect("failed to open WineCellar window");
    });
}
