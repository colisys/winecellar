use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("TOML error: {0}")]
    Toml(#[from] toml::de::Error),

    #[error("invalid formula: {0}")]
    InvalidFormula(String),

    #[error("invalid bottle: {0}")]
    InvalidBottle(String),

    #[error("bottle not found: {0}")]
    BottleNotFound(String),

    #[error("formula not found: {0}")]
    FormulaNotFound(String),

    #[error("tap not found: {0}")]
    TapNotFound(String),

    #[error("runtime not found: {0}")]
    RuntimeNotFound(String),

    #[error("invalid runtime: {0}")]
    InvalidRuntime(String),

    #[error("runtime {runtime} is {actual}, but the bottle needs {expected}")]
    RuntimeArchMismatch {
        runtime: String,
        expected: String,
        actual: String,
    },

    #[error(
        "bottle {bottle} ({arch}) has no managed Wine runtime; install one and bind it with `winecellar bottle set-runtime {bottle} <runtime>`"
    )]
    NoRuntimeForBottle { bottle: String, arch: String },

    #[error("dependency cycle: {0}")]
    DependencyCycle(String),

    #[error("download failed: {0}")]
    Download(String),

    #[error("checksum mismatch for {path}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },

    #[error("required tool not found: {0}")]
    ToolMissing(String),

    #[error("command failed ({program}): {message}")]
    CommandFailed { program: String, message: String },

    #[error("unsafe path rejected: {0}")]
    UnsafePath(PathBuf),

    #[error("operation cancelled")]
    Cancelled,

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<std::io::Error> for Error {
    fn from(source: std::io::Error) -> Self {
        Error::Other(source.to_string())
    }
}

pub trait IoContext<T> {
    fn at(self, path: impl Into<PathBuf>) -> Result<T>;
}

impl<T> IoContext<T> for std::io::Result<T> {
    fn at(self, path: impl Into<PathBuf>) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.into(),
            source,
        })
    }
}
