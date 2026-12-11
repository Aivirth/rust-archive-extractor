use std::process::ExitCode;

use archive_extractor::cli::Cli;
use clap::Parser;

fn main() -> ExitCode {
    let config = match Cli::parse().into_config() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("archive-extractor: {error:#}");
            return ExitCode::from(2);
        }
    };

    match archive_extractor::run(&config) {
        Ok(outcome) => ExitCode::from(outcome.exit_code()),
        Err(error) => {
            eprintln!("archive-extractor: {error:#}");
            ExitCode::from(2)
        }
    }
}
