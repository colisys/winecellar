use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::{Error, IoContext, Result};
use crate::formula::{ExtractMode, Source};
use crate::reporter::{Event, Reporter};

#[derive(Debug, Clone)]
pub struct SourceFetcher {
    cache_dir: PathBuf,
}

impl SourceFetcher {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self { cache_dir }
    }

    pub fn fetch(
        &self,
        source: &Source,
        base_dir: Option<&Path>,
        reporter: &dyn Reporter,
    ) -> Result<PathBuf> {
        std::fs::create_dir_all(&self.cache_dir).at(&self.cache_dir)?;
        let filename = source_filename(source);
        let key = if source.sha256.is_empty() {
            "local".to_string()
        } else {
            source.sha256.to_ascii_lowercase()
        };
        let cached = self.cache_dir.join(key).join(&filename);
        if let Some(parent) = cached.parent() {
            std::fs::create_dir_all(parent).at(parent)?;
        }
        if cached.is_file() {
            if source.sha256.is_empty() {
                reporter.report(Event::Log(format!("using cached {}", cached.display())));
                return Ok(cached);
            }
            let actual = sha256_file(&cached)?;
            if actual.eq_ignore_ascii_case(&source.sha256) {
                reporter.report(Event::Log(format!("using cached {}", cached.display())));
                return Ok(cached);
            }
            reporter.report(Event::Log(format!(
                "cached checksum mismatch, re-downloading {}",
                filename
            )));
            let _ = std::fs::remove_file(&cached);
        }

        reporter.report(Event::Log(format!("download {}", source.url)));
        let tmp = cached.with_extension("part");
        if let Some(local) = local_path(&source.url, base_dir) {
            std::fs::copy(&local, &tmp).at(&local)?;
        } else {
            download_http(&source.url, &tmp)?;
        }

        if !source.sha256.is_empty() {
            let actual = sha256_file(&tmp)?;
            if !actual.eq_ignore_ascii_case(&source.sha256) {
                let _ = std::fs::remove_file(&tmp);
                return Err(Error::ChecksumMismatch {
                    path: tmp,
                    expected: source.sha256.clone(),
                    actual,
                });
            }
            reporter.report(Event::Log(format!("sha256 ok {actual}")));
        }
        std::fs::rename(&tmp, &cached).at(&cached)?;
        Ok(cached)
    }

    /// Extract a cached source into `dest`. Returns the list of top-level files
    /// written (for logging / dry-run output).
    pub fn extract(
        &self,
        archive: &Path,
        dest: &Path,
        mode: ExtractMode,
        reporter: &dyn Reporter,
    ) -> Result<Vec<PathBuf>> {
        std::fs::create_dir_all(dest).at(dest)?;
        let name = archive
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("source")
            .to_string();
        let lower = name.to_ascii_lowercase();
        let effective = match mode {
            ExtractMode::File => ExtractMode::File,
            ExtractMode::Archive => ExtractMode::Archive,
            ExtractMode::Auto => {
                if lower.ends_with(".zip")
                    || lower.ends_with(".tar.gz")
                    || lower.ends_with(".tgz")
                    || lower.ends_with(".tar.xz")
                    || lower.ends_with(".txz")
                    || lower.ends_with(".tar")
                {
                    ExtractMode::Archive
                } else {
                    ExtractMode::File
                }
            }
        };

        if effective == ExtractMode::File {
            let target = dest.join(&name);
            std::fs::copy(archive, &target).at(&target)?;
            reporter.report(Event::Log(format!("extracted file {}", target.display())));
            return Ok(vec![target]);
        }

        reporter.report(Event::Log(format!("extract {}", archive.display())));
        let written = if lower.ends_with(".zip") {
            extract_zip(archive, dest)?
        } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
            let decoder = flate2::read::GzDecoder::new(File::open(archive).at(archive)?);
            extract_tar(decoder, dest)?
        } else if lower.ends_with(".tar.xz") || lower.ends_with(".txz") {
            let decoder = xz2::read::XzDecoder::new(File::open(archive).at(archive)?);
            extract_tar(decoder, dest)?
        } else if lower.ends_with(".tar") {
            extract_tar(File::open(archive).at(archive)?, dest)?
        } else {
            return Err(Error::Other(format!(
                "cannot extract {}: unsupported archive type",
                archive.display()
            )));
        };
        Ok(written)
    }
}

fn source_filename(source: &Source) -> String {
    if let Some(name) = &source.filename {
        return sanitize_filename(name);
    }
    let url = source.url.split(['?', '#']).next().unwrap_or(&source.url);
    let base = url.rsplit('/').next().unwrap_or("source");
    if base.is_empty() {
        "source".into()
    } else {
        sanitize_filename(base)
    }
}

fn sanitize_filename(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("source");
    base.chars()
        .map(|c| {
            if c.is_control() || c == '/' || c == '\\' {
                '_'
            } else {
                c
            }
        })
        .collect()
}

fn local_path(url: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(rest) = url.strip_prefix("file://") {
        return Some(PathBuf::from(rest));
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        return None;
    }
    let path = PathBuf::from(url);
    if path.is_absolute() {
        return Some(path);
    }
    if let Some(base) = base_dir {
        let candidate = base.join(&path);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    if path.exists() {
        Some(path)
    } else {
        None
    }
}

fn download_http(url: &str, dest: &Path) -> Result<()> {
    let response = ureq::get(url).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => Error::Download(format!("{url}: HTTP {code}")),
        ureq::Error::Transport(t) => Error::Download(format!("{url}: {t}")),
    })?;
    let mut reader = response.into_reader();
    let mut file = File::create(dest).at(dest)?;
    std::io::copy(&mut reader, &mut file).map_err(|e| Error::Download(format!("{url}: {e}")))?;
    file.flush().at(dest)?;
    Ok(())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).at(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).at(path)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn extract_zip(archive: &Path, dest: &Path) -> Result<Vec<PathBuf>> {
    let file = File::open(archive).at(archive)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| Error::Other(format!("invalid zip {}: {e}", archive.display())))?;
    let mut written = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| Error::Other(format!("zip entry {i}: {e}")))?;
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            return Err(Error::Other(format!(
                "zip entry escapes destination: {}",
                entry.name()
            )));
        };
        let out = dest.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).at(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).at(parent)?;
            }
            let mut f = File::create(&out).at(&out)?;
            std::io::copy(&mut entry, &mut f).at(&out)?;
            written.push(out);
        }
    }
    Ok(written)
}

fn extract_tar<R: Read>(reader: R, dest: &Path) -> Result<Vec<PathBuf>> {
    let mut archive = tar::Archive::new(reader);
    let mut written = Vec::new();
    for entry in archive
        .entries()
        .map_err(|e| Error::Other(format!("invalid tar: {e}")))?
    {
        let mut entry = entry.map_err(|e| Error::Other(format!("tar entry: {e}")))?;
        let path = entry
            .path()
            .map_err(|e| Error::Other(format!("tar path: {e}")))?
            .to_path_buf();
        if !is_safe_archive_path(&path) {
            return Err(Error::Other(format!(
                "tar entry escapes destination: {}",
                path.display()
            )));
        }
        let out = dest.join(&path);
        let is_dir = entry.header().entry_type().is_dir();
        entry
            .unpack_in(dest)
            .map_err(|e| Error::Other(format!("tar unpack {}: {e}", path.display())))?;
        if !is_dir {
            written.push(out);
        }
    }
    Ok(written)
}

fn is_safe_archive_path(path: &Path) -> bool {
    let mut depth = 0i32;
    for component in path.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_archive_paths_are_rejected() {
        assert!(!is_safe_archive_path(Path::new("../etc/passwd")));
        assert!(!is_safe_archive_path(Path::new("/etc/passwd")));
        assert!(is_safe_archive_path(Path::new("pkg/file.txt")));
    }

    #[test]
    fn filename_sanitized() {
        assert_eq!(sanitize_filename("../a/b.bin"), "b.bin");
        assert_eq!(sanitize_filename("a.bin"), "a.bin");
    }
}
