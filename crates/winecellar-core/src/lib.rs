//! WineCellar core: wine prefix (bottle) management, formula/tap registry,
//! patch-based package builds, and desktop launchers.
//!
//! This crate is intentionally UI-free so the CLI and GPUI front-end share the
//! exact same behavior.

pub mod bottle;
pub mod context;
pub mod doctor;
pub mod error;
pub mod formula;
pub mod install;
pub mod launcher;
pub mod official;
pub mod patch;
pub mod paths;
pub mod plan;
pub mod receipt;
pub mod registry;
pub mod reporter;
pub mod runner;
pub mod runtime;
pub mod settings;
pub mod source;
pub mod tap;
pub mod wine;

pub use bottle::{AdoptBottleOptions, Bottle, BottleStore, CreateBottleOptions};
pub use context::Context;
pub use error::{Error, Result};
pub use formula::{Formula, LoadedFormula, Step, Trust};
pub use install::{InstallOptions, InstallReport, Installer, LibraryApp};
pub use paths::Paths;
pub use receipt::{AppRecord, FileRecord, Receipt};
pub use reporter::{
    ChannelReporter, Event, NoopReporter, Reporter, SharedReporter, StdoutReporter,
};
pub use runtime::{
    InstalledRuntime, RuntimeCatalogEntry, RuntimeMeta, RuntimeStore, RuntimeUpdate,
};
pub use settings::{Language, Settings, WinArch};
pub use tap::{Tap, TapFormula, TapMeta, TapStore, DEFAULT_OFFICIAL_TAP_URL};
pub use wine::WineInstall;
