use std::fs;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use clap::Parser;

/// Extract every archive in a folder, skipping corrupt entries and resuming
/// safely on the next run.
#[derive(Debug, Parser)]
#[command(name = "archive-extractor", version, about)]
pub struct Cli {
    /// Folder to scan for archives (default: current folder)
    #[arg(default_value = ".", hide_default_value = true)]
    pub input: PathBuf,

    /// Scan subdirectories (default: top level only)
    #[arg(short, long)]
    pub recursive: bool,

    /// Re-extract entries even when a matching file exists
    #[arg(long)]
    pub overwrite: bool,

    /// Delete each source after a clean extraction
    #[arg(long)]
    pub delete_source: bool,

    /// Parallel archives, N >= 1 (default: min(4, CPUs))
    #[arg(short = 'j', long, value_name = "N", value_parser = parse_jobs)]
    pub jobs: Option<NonZeroUsize>,

    /// Line-oriented output instead of the TUI
    #[arg(long)]
    pub no_tui: bool,

    /// Write one JSON object per archive to PATH (JSONL)
    #[arg(long, value_name = "PATH", conflicts_with = "dry_run")]
    pub report: Option<PathBuf>,

    /// Show what would be done; write nothing
    #[arg(long, conflicts_with = "report")]
    pub dry_run: bool,
}

impl Cli {
    /// Validate the arguments that need filesystem access and resolve defaults.
    pub fn into_config(self) -> anyhow::Result<Config> {
        let input = resolve_folder(&self.input)?;
        let jobs = self.jobs.unwrap_or_else(default_jobs);
        Ok(Config {
            input,
            recursive: self.recursive,
            overwrite: self.overwrite,
            delete_source: self.delete_source,
            jobs,
            no_tui: self.no_tui,
            report: self.report,
            dry_run: self.dry_run,
        })
    }
}

/// Validate an input folder and return its absolute, canonical path.
///
/// Shared by startup validation and the TUI's change-root prompt.
pub fn resolve_folder(input: &Path) -> anyhow::Result<PathBuf> {
    let metadata = fs::metadata(input)
        .with_context(|| format!("cannot access input folder {}", input.display()))?;
    if !metadata.is_dir() {
        bail!("input is not a directory: {}", input.display());
    }
    input
        .canonicalize()
        .with_context(|| format!("cannot resolve input folder {}", input.display()))
}

/// Validate a typed input folder, expanding a leading `~` first.
///
/// Used by the TUI Setup screen, where the folder is typed rather than passed
/// by the shell.
pub fn resolve_input(text: &str) -> anyhow::Result<PathBuf> {
    resolve_folder(&expand_tilde(text))
}

/// Expand a leading `~` so typed folders behave like shell input.
pub fn expand_tilde(text: &str) -> PathBuf {
    if let Some(home) = home_dir() {
        if text == "~" {
            return home;
        }
        if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
            return home.join(rest);
        }
    }
    PathBuf::from(text)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Resolved options for one run.
#[derive(Debug, Clone)]
pub struct Config {
    pub input: PathBuf,
    pub recursive: bool,
    pub overwrite: bool,
    pub delete_source: bool,
    pub jobs: NonZeroUsize,
    pub no_tui: bool,
    pub report: Option<PathBuf>,
    pub dry_run: bool,
}

fn parse_jobs(value: &str) -> Result<NonZeroUsize, String> {
    let parsed: usize = value
        .parse()
        .map_err(|_| format!("invalid job count {value:?}: expected a positive integer"))?;
    NonZeroUsize::new(parsed).ok_or_else(|| "invalid job count 0: expected at least 1".to_string())
}

pub fn default_jobs() -> NonZeroUsize {
    let cpus = std::thread::available_parallelism()
        .map(NonZeroUsize::get)
        .unwrap_or(1);
    NonZeroUsize::new(cpus.min(4)).expect("min(4, cpus) is at least one")
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("archive-extractor").chain(args.iter().copied()))
    }

    #[test]
    fn input_defaults_to_current_folder() {
        let cli = parse(&[]).expect("valid");
        assert_eq!(cli.input, PathBuf::from("."));
    }

    #[test]
    fn parses_defaults() {
        let cli = parse(&["/tmp"]).expect("valid");
        assert_eq!(cli.input, PathBuf::from("/tmp"));
        assert!(!cli.recursive);
        assert!(!cli.overwrite);
        assert!(!cli.delete_source);
        assert!(!cli.no_tui);
        assert!(!cli.dry_run);
        assert!(cli.report.is_none());
        assert!(cli.jobs.is_none());
    }

    #[test]
    fn parses_every_flag() {
        let cli = parse(&[
            "--recursive",
            "--overwrite",
            "--delete-source",
            "--jobs",
            "8",
            "--no-tui",
            "--report",
            "out.jsonl",
            "/tmp",
        ])
        .expect("valid");
        assert!(cli.recursive);
        assert!(cli.overwrite);
        assert!(cli.delete_source);
        assert!(cli.no_tui);
        assert_eq!(cli.jobs.map(NonZeroUsize::get), Some(8));
        assert_eq!(
            cli.report.as_deref(),
            Some(std::path::Path::new("out.jsonl"))
        );
    }

    #[test]
    fn short_flags_work() {
        let cli = parse(&["-r", "-j", "2", "/tmp"]).expect("valid");
        assert!(cli.recursive);
        assert_eq!(cli.jobs.map(NonZeroUsize::get), Some(2));
    }

    #[test]
    fn jobs_zero_is_rejected() {
        let error = parse(&["--jobs", "0", "/tmp"]).expect_err("zero jobs");
        assert!(error.to_string().contains("at least 1"));
    }

    #[test]
    fn report_and_dry_run_conflict() {
        let error = parse(&["--dry-run", "--report", "x.jsonl", "/tmp"]).expect_err("conflict");
        assert!(error.to_string().contains("cannot be used with"));
    }

    #[test]
    fn missing_input_is_rejected_by_validation() {
        let cli = parse(&["/definitely/not/a/directory"]).expect("parses");
        let error = cli.into_config().expect_err("must fail");
        assert!(error.to_string().contains("cannot access input folder"));
    }

    #[test]
    fn file_input_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("plain.txt");
        std::fs::write(&file, b"x").expect("write");
        let cli = parse(&[file.to_str().expect("utf8")]).expect("parses");
        let error = cli.into_config().expect_err("must fail");
        assert!(error.to_string().contains("not a directory"));
    }

    #[test]
    fn default_jobs_is_bounded() {
        let jobs = default_jobs().get();
        assert!((1..=4).contains(&jobs));
    }
}
