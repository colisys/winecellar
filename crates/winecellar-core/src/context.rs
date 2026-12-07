use crate::bottle::{Bottle, BottleStore};
use crate::error::Result;
use crate::paths::Paths;
use crate::runtime::{self, InstalledRuntime, RuntimeStore};
use crate::settings::{Settings, WinArch};
use crate::tap::TapStore;
use crate::wine::WineInstall;

/// Shared application context used by both the CLI and the GPUI front-end.
#[derive(Debug, Clone)]
pub struct Context {
    pub paths: Paths,
    pub settings: Settings,
    pub wine: WineInstall,
}

impl Context {
    pub fn load() -> Result<Self> {
        Self::load_at(Paths::discover()?)
    }

    pub fn load_at(paths: Paths) -> Result<Self> {
        paths.ensure()?;
        let settings = Settings::load(&paths)?;
        let wine = WineInstall::discover(settings.wine_bin.as_deref());
        Ok(Self {
            paths,
            settings,
            wine,
        })
    }

    pub fn bottles(&self) -> BottleStore {
        BottleStore::new(self.paths.clone())
    }

    pub fn taps(&self) -> TapStore {
        TapStore::new(self.paths.clone())
    }

    pub fn runtimes(&self) -> RuntimeStore {
        RuntimeStore::new(self.paths.clone())
    }

    pub fn wine_for_bottle(&self, bottle: &Bottle) -> Result<WineInstall> {
        runtime::resolve_wine(&self.paths, &self.settings, bottle)
    }

    pub fn default_runtime(&self, arch: WinArch) -> Result<Option<InstalledRuntime>> {
        self.runtimes().find_for_arch(arch)
    }
}
