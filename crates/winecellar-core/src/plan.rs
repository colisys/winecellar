use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Error, IoContext, Result};
use crate::formula::{is_safe_relative, Step, Trust};
use crate::reporter::{Event, Reporter};

pub fn execute_steps(
    steps: &[Step],
    build_dir: &Path,
    formula_dir: &Path,
    trust: Trust,
    reporter: &dyn Reporter,
) -> Result<()> {
    for (index, step) in steps.iter().enumerate() {
        reporter.report(Event::Phase {
            name: format!("build step {}/{}", index + 1, steps.len()),
            current: index + 1,
            total: steps.len(),
        });
        match step {
            Step::Run { argv, cwd, env } => {
                run_step(argv, cwd.as_deref(), env, build_dir, reporter)?
            }
            Step::Copy { from, to } => {
                let source = resolve_input(build_dir, formula_dir, from)?;
                let target = safe_join(build_dir, to)?;
                copy_path(&source, &target)?;
                reporter.report(Event::Log(format!(
                    "copy {} -> {}",
                    source.display(),
                    target.display()
                )));
            }
            Step::Mkdir { path } => {
                let target = safe_join(build_dir, path)?;
                std::fs::create_dir_all(&target).at(&target)?;
            }
            Step::WriteFile { to, contents } => {
                let target = safe_join(build_dir, to)?;
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).at(parent)?;
                }
                std::fs::write(&target, contents).at(&target)?;
                reporter.report(Event::Log(format!("wrote {}", target.display())));
            }
            Step::Shell { script } => {
                if trust != Trust::Shell {
                    return Err(Error::InvalidFormula(
                        "shell step requires formula.trust = \"shell\"".into(),
                    ));
                }
                let output = Command::new("sh")
                    .arg("-c")
                    .arg(script)
                    .current_dir(build_dir)
                    .output()
                    .map_err(|e| Error::CommandFailed {
                        program: "sh".into(),
                        message: e.to_string(),
                    })?;
                report_output(&output, reporter);
                if !output.status.success() {
                    return Err(Error::CommandFailed {
                        program: "sh -c".into(),
                        message: format!("exited with {}", output.status),
                    });
                }
            }
        }
    }
    Ok(())
}

fn run_step(
    argv: &[String],
    cwd: Option<&str>,
    env: &std::collections::BTreeMap<String, String>,
    build_dir: &Path,
    reporter: &dyn Reporter,
) -> Result<()> {
    let program = &argv[0];
    let (program_path, args) = if program.contains('/') {
        (safe_join(build_dir, program)?, &argv[1..])
    } else {
        (PathBuf::from(program), &argv[1..])
    };
    let workdir = match cwd {
        Some(cwd) => safe_join(build_dir, cwd)?,
        None => build_dir.to_path_buf(),
    };
    reporter.report(Event::Log(format!(
        "run {} {}",
        program_path.display(),
        args.join(" ")
    )));
    let mut cmd = Command::new(&program_path);
    cmd.args(args).current_dir(&workdir);
    for (key, value) in env {
        cmd.env(key, value);
    }
    let output = cmd.output().map_err(|e| Error::CommandFailed {
        program: program.clone(),
        message: e.to_string(),
    })?;
    report_output(&output, reporter);
    if !output.status.success() {
        return Err(Error::CommandFailed {
            program: program.clone(),
            message: format!("exited with {}", output.status),
        });
    }
    Ok(())
}

pub fn resolve_input(build_dir: &Path, formula_dir: &Path, rel: &str) -> Result<PathBuf> {
    if !is_safe_relative(rel) {
        return Err(Error::UnsafePath(PathBuf::from(rel)));
    }
    let in_build = build_dir.join(rel);
    if in_build.exists() {
        return Ok(in_build);
    }
    let in_formula = formula_dir.join(rel);
    if in_formula.exists() {
        return Ok(in_formula);
    }
    Err(Error::Other(format!(
        "input not found: {rel} (looked in {} and {})",
        build_dir.display(),
        formula_dir.display()
    )))
}

pub fn safe_join(base: &Path, rel: &str) -> Result<PathBuf> {
    if !is_safe_relative(rel) {
        return Err(Error::UnsafePath(PathBuf::from(rel)));
    }
    Ok(base.join(rel))
}

fn copy_path(source: &Path, target: &Path) -> Result<()> {
    if source.is_dir() {
        std::fs::create_dir_all(target).at(target)?;
        for entry in walkdir::WalkDir::new(source) {
            let entry = entry.map_err(|e| Error::Other(e.to_string()))?;
            let rel = entry
                .path()
                .strip_prefix(source)
                .map_err(|e| Error::Other(e.to_string()))?;
            let out = target.join(rel);
            if entry.file_type().is_dir() {
                std::fs::create_dir_all(&out).at(&out)?;
            } else {
                if let Some(parent) = out.parent() {
                    std::fs::create_dir_all(parent).at(parent)?;
                }
                std::fs::copy(entry.path(), &out).at(&out)?;
            }
        }
    } else {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).at(parent)?;
        }
        std::fs::copy(source, target).at(target)?;
    }
    Ok(())
}

fn report_output(output: &std::process::Output, reporter: &dyn Reporter) {
    for stream in [&output.stdout, &output.stderr] {
        for line in String::from_utf8_lossy(stream).lines() {
            if !line.trim().is_empty() {
                reporter.report(Event::Log(line.to_string()));
            }
        }
    }
}
