pub mod cli;
pub mod dry_run;
pub mod engine;
pub mod events;
pub mod extract;
pub mod headless;
pub mod model;
pub mod naming;
pub mod report;
pub mod scan;
pub mod tui;

use anyhow::Result;

pub use cli::Config;

/// The result of a completed run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    /// Every archive was clean, or there was nothing to do.
    Clean,
    /// At least one archive was partial or failed, a source deletion failed,
    /// or the run was interrupted.
    Issues,
}

impl RunOutcome {
    pub fn exit_code(self) -> u8 {
        match self {
            Self::Clean => 0,
            Self::Issues => 1,
        }
    }
}

/// Run the extractor. A fatal error is returned as `Err` and maps to exit code 2.
pub fn run(config: &Config) -> Result<RunOutcome> {
    if !config.dry_run && !config.no_tui && tui::available() {
        tui::run(config)
    } else {
        engine::run(config)
    }
}
