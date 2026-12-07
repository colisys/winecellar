use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Error, Result};
use crate::formula::is_safe_relative;
use crate::reporter::{Event, Reporter};

pub fn apply_patches(
    build_dir: &Path,
    formula_dir: &Path,
    series: &[String],
    reporter: &dyn Reporter,
) -> Result<()> {
    if series.is_empty() {
        return Ok(());
    }
    if crate::wine::find_in_path("patch").is_none() {
        return Err(Error::ToolMissing("patch".into()));
    }
    for pattern in series {
        if !is_safe_relative(pattern) {
            return Err(Error::UnsafePath(PathBuf::from(pattern)));
        }
        let abs_pattern = formula_dir.join(pattern);
        let mut matches: Vec<PathBuf> = if pattern.contains(['*', '?', '[']) {
            let text = abs_pattern.to_string_lossy().to_string();
            glob::glob(&text)
                .map_err(|e| Error::Other(format!("bad patch glob {pattern}: {e}")))?
                .filter_map(|r| r.ok())
                .collect()
        } else {
            vec![abs_pattern]
        };
        matches.sort();
        if matches.is_empty() {
            return Err(Error::Other(format!(
                "patch pattern matched nothing: {pattern}"
            )));
        }
        for patch in matches {
            if !patch.is_file() {
                return Err(Error::Other(format!(
                    "patch not found: {}",
                    patch.display()
                )));
            }
            reporter.report(Event::Log(format!("apply patch {}", patch.display())));
            let patch_output = Command::new("patch")
                .arg("-p1")
                .arg("--batch")
                .arg("--forward")
                .arg("-i")
                .arg(&patch)
                .current_dir(build_dir)
                .output()
                .map_err(|e| Error::CommandFailed {
                    program: "patch".into(),
                    message: e.to_string(),
                })?;
            if patch_output.status.success() {
                report_lines(&patch_output, reporter);
                continue;
            }
            report_lines(&patch_output, reporter);
            // Some patches are git-format-patch files; try git apply as a
            // fallback when the tool is available.
            if crate::wine::find_in_path("git").is_some() {
                reporter.report(Event::Log("patch failed, retrying with git apply".into()));
                let git_output = Command::new("git")
                    .args(["apply", "--whitespace=nowarn"])
                    .arg(&patch)
                    .current_dir(build_dir)
                    .output()
                    .map_err(|e| Error::CommandFailed {
                        program: "git".into(),
                        message: e.to_string(),
                    })?;
                if git_output.status.success() {
                    report_lines(&git_output, reporter);
                    continue;
                }
                report_lines(&git_output, reporter);
            }
            return Err(Error::CommandFailed {
                program: "patch".into(),
                message: format!("failed to apply {}", patch.display()),
            });
        }
    }
    Ok(())
}

fn report_lines(output: &std::process::Output, reporter: &dyn Reporter) {
    for stream in [&output.stdout, &output.stderr] {
        for line in String::from_utf8_lossy(stream).lines() {
            if !line.trim().is_empty() {
                reporter.report(Event::Log(line.to_string()));
            }
        }
    }
}
