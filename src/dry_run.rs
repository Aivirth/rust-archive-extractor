use anyhow::Result;

use crate::RunOutcome;
use crate::cli::Config;
use crate::extract::checksums;
use crate::model::{Candidate, Format, OutputKind, VerificationTier};
use crate::scan;

/// Read-only preview of the extraction plan.
pub fn run(config: &Config) -> Result<RunOutcome> {
    let scanned = scan::scan(&config.input, config.recursive);
    for warning in &scanned.warnings {
        eprintln!("  warning: {}: {}", warning.path.display(), warning.message);
    }
    if scanned.candidates.is_empty() {
        println!("No archives found");
        return Ok(RunOutcome::Clean);
    }

    println!(
        "{:<44} {:<10} {:<44} {:<13} DELETE",
        "ARCHIVE", "FORMAT", "OUTPUT", "VERIFY"
    );
    for candidate in &scanned.candidates {
        let output = match candidate.output_kind {
            OutputKind::Container => format!("{}/", candidate.output.display()),
            OutputKind::SingleFile => candidate.output.display().to_string(),
        };
        println!(
            "{:<44} {:<10} {:<44} {:<13} {}",
            candidate.source.display(),
            candidate.format.label(),
            output,
            candidate.tier().label(),
            deletion_eligibility(candidate, config.delete_source)
        );
        if let Some(error) = &candidate.plan_error {
            eprintln!("  note: {}: {error}", candidate.source.display());
        }
    }
    Ok(RunOutcome::Clean)
}

fn deletion_eligibility(candidate: &Candidate, delete_source: bool) -> &'static str {
    if candidate.plan_error.is_some() {
        return "no (unreadable)";
    }
    match candidate.format {
        Format::Xz | Format::Zstd | Format::TarXz | Format::TarZst
            if !checksums::has_stream_check(&candidate.source, candidate.format) =>
        {
            "no (unverified)"
        }
        _ => match candidate.format.tier() {
            VerificationTier::HeaderOnly => "no (header-only)",
            VerificationTier::None => "no (unverified)",
            VerificationTier::PerEntry | VerificationTier::PerStream => {
                if delete_source {
                    "yes"
                } else {
                    "no (will keep)"
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    fn candidate(format: Format, source: &str) -> Candidate {
        Candidate {
            source: PathBuf::from(source),
            format,
            output: PathBuf::from("/out"),
            output_kind: OutputKind::Container,
            plan_error: None,
        }
    }

    #[test]
    fn eligibility_follows_tier_and_flag() {
        let zip = candidate(Format::Zip, "/in/a.zip");
        assert_eq!(deletion_eligibility(&zip, true), "yes");
        assert_eq!(deletion_eligibility(&zip, false), "no (will keep)");

        let tar = candidate(Format::Tar, "/in/a.tar");
        assert_eq!(deletion_eligibility(&tar, true), "no (header-only)");
    }

    #[test]
    fn checksum_less_xz_is_unverified() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.xz");
        let stream = xz2::stream::Stream::new_easy_encoder(6, xz2::stream::Check::None).unwrap();
        let mut encoder = xz2::write::XzEncoder::new_stream(Vec::new(), stream);
        encoder.write_all(b"data").unwrap();
        std::fs::write(&path, encoder.finish().unwrap()).unwrap();

        let candidate = candidate(Format::Xz, path.to_str().unwrap());
        assert_eq!(deletion_eligibility(&candidate, true), "no (unverified)");
    }

    #[test]
    fn unreadable_plan_is_not_eligible() {
        let mut candidate = candidate(Format::Zip, "/in/a.zip");
        candidate.plan_error = Some("cannot read".to_string());
        assert_eq!(deletion_eligibility(&candidate, true), "no (unreadable)");
    }
}
