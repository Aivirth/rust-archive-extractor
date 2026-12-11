use std::fs;
use std::io::Write;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::Command;

use archive_extractor::cli::Config;
use archive_extractor::{RunOutcome, run};
use serde_json::Value;

fn config(input: &Path) -> Config {
    Config {
        input: input.to_path_buf(),
        recursive: false,
        overwrite: false,
        delete_source: false,
        jobs: NonZeroUsize::new(1).unwrap(),
        no_tui: true,
        report: None,
        dry_run: false,
    }
}

fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
    use zip::CompressionMethod;
    use zip::write::{SimpleFileOptions, ZipWriter};
    let file = fs::File::create(path).unwrap();
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .unix_permissions(0o644);
    for (name, data) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
}

fn make_tar(path: &Path, entries: &[(&str, &[u8])]) {
    let file = fs::File::create(path).unwrap();
    let mut builder = tar::Builder::new(file);
    for (name, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(1_600_000_000);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_cksum();
        builder.append_data(&mut header, *name, *data).unwrap();
    }
    builder.finish().unwrap();
}

fn make_7z(path: &Path, entries: &[(&str, &[u8])]) {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
    use std::io::Cursor;
    let mut writer = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    for (name, data) in entries {
        writer
            .push_archive_entry(
                ArchiveEntry::new_file(name),
                Some(Cursor::new(data.to_vec())),
            )
            .unwrap();
    }
    let bytes = writer.finish().unwrap().into_inner();
    fs::write(path, bytes).unwrap();
}

fn make_gzip(path: &Path, data: &[u8]) {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    fs::write(path, encoder.finish().unwrap()).unwrap();
}

fn make_xz(path: &Path, data: &[u8], check: xz2::stream::Check) {
    let stream = xz2::stream::Stream::new_easy_encoder(6, check).unwrap();
    let mut encoder = xz2::write::XzEncoder::new_stream(Vec::new(), stream);
    encoder.write_all(data).unwrap();
    fs::write(path, encoder.finish().unwrap()).unwrap();
}

fn corrupt_payload(path: &Path, needle: &[u8]) {
    let mut bytes = fs::read(path).unwrap();
    let position = bytes
        .windows(needle.len())
        .position(|window| window == needle)
        .expect("payload marker");
    bytes[position] ^= 0xff;
    fs::write(path, bytes).unwrap();
}

fn tree(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let file_type = entry.file_type().unwrap();
            result.push(path.clone());
            if file_type.is_dir() {
                stack.push(path);
            }
        }
    }
    result.sort();
    result
}

#[test]
fn mixed_folder_extracts_good_archives_and_keeps_bad_sources() {
    let dir = tempfile::tempdir().unwrap();
    make_zip(&dir.path().join("good.zip"), &[("a.txt", b"alpha")]);
    make_zip(&dir.path().join("bad.zip"), &[("bad.txt", b"bad payload")]);
    corrupt_payload(&dir.path().join("bad.zip"), b"bad payload");
    make_tar(&dir.path().join("plain.tar"), &[("b.txt", b"beta")]);
    make_gzip(&dir.path().join("notes.txt.gz"), b"gamma");

    let outcome = run(&config(dir.path())).unwrap();
    assert_eq!(outcome, RunOutcome::Issues);
    assert_eq!(fs::read(dir.path().join("good/a.txt")).unwrap(), b"alpha");
    assert_eq!(fs::read(dir.path().join("plain/b.txt")).unwrap(), b"beta");
    assert_eq!(fs::read(dir.path().join("notes.txt")).unwrap(), b"gamma");
    assert!(!dir.path().join("bad/bad.txt").exists());
    assert!(dir.path().join("good.zip").exists());
    assert!(dir.path().join("bad.zip").exists());
    assert!(dir.path().join("plain.tar").exists());
}

#[test]
fn corrupt_7z_and_rar_do_not_stop_later_archives() {
    let dir = tempfile::tempdir().unwrap();
    make_7z(
        &dir.path().join("broken.7z"),
        &[("a.txt", b"seven payload")],
    );
    let bytes = fs::read(dir.path().join("broken.7z")).unwrap();
    fs::write(
        dir.path().join("broken.7z"),
        &bytes[..bytes.len().saturating_sub(8)],
    )
    .unwrap();

    let mut rar =
        fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rar/solid.rar"))
            .unwrap();
    let position = rar.len() / 2;
    rar[position] ^= 0xff;
    fs::write(dir.path().join("broken.rar"), rar).unwrap();

    make_zip(&dir.path().join("zz-good.zip"), &[("ok.txt", b"ok")]);
    let outcome = run(&config(dir.path())).unwrap();
    assert_eq!(outcome, RunOutcome::Issues);
    assert_eq!(fs::read(dir.path().join("zz-good/ok.txt")).unwrap(), b"ok");
    assert!(dir.path().join("broken.7z").exists());
    assert!(dir.path().join("broken.rar").exists());
}

#[test]
fn checksum_less_xz_source_is_never_deleted() {
    let dir = tempfile::tempdir().unwrap();
    make_xz(
        &dir.path().join("data.txt.xz"),
        b"payload",
        xz2::stream::Check::None,
    );
    let mut options = config(dir.path());
    options.delete_source = true;
    let outcome = run(&options).unwrap();
    assert_eq!(outcome, RunOutcome::Issues);
    assert!(dir.path().join("data.txt.xz").exists());
    assert_eq!(fs::read(dir.path().join("data.txt")).unwrap(), b"payload");
}

#[test]
fn delete_source_removes_only_clean_sources() {
    let dir = tempfile::tempdir().unwrap();
    make_zip(&dir.path().join("good.zip"), &[("a.txt", b"alpha")]);
    make_zip(&dir.path().join("bad.zip"), &[("bad.txt", b"bad payload")]);
    corrupt_payload(&dir.path().join("bad.zip"), b"bad payload");
    make_tar(&dir.path().join("plain.tar"), &[("b.txt", b"beta")]);
    make_gzip(&dir.path().join("notes.txt.gz"), b"gamma");

    let mut options = config(dir.path());
    options.delete_source = true;
    let outcome = run(&options).unwrap();
    assert_eq!(outcome, RunOutcome::Issues);
    assert!(!dir.path().join("good.zip").exists());
    assert!(!dir.path().join("notes.txt.gz").exists());
    assert!(dir.path().join("bad.zip").exists());
    assert!(dir.path().join("plain.tar").exists());
}

#[test]
fn report_is_valid_jsonl_with_expected_statuses() {
    let dir = tempfile::tempdir().unwrap();
    make_zip(&dir.path().join("good.zip"), &[("a.txt", b"alpha")]);
    make_zip(
        &dir.path().join("bad.zip"),
        &[("good-entry.txt", b"good"), ("bad.txt", b"bad payload")],
    );
    corrupt_payload(&dir.path().join("bad.zip"), b"bad payload");
    make_tar(&dir.path().join("plain.tar"), &[("b.txt", b"beta")]);

    let report = dir.path().join("reports/run.jsonl");
    let mut options = config(dir.path());
    options.report = Some(report.clone());
    run(&options).unwrap();

    let text = fs::read_to_string(&report).unwrap();
    let records: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(records.len(), 3);
    let status = |name: &str| {
        records
            .iter()
            .find(|record| record["archive"].as_str().unwrap().ends_with(name))
            .unwrap()["status"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(status("good.zip"), "clean");
    assert_eq!(status("bad.zip"), "partial");
    assert_eq!(status("plain.tar"), "partial");

    let plain = records
        .iter()
        .find(|record| record["archive"].as_str().unwrap().ends_with("plain.tar"))
        .unwrap();
    assert_eq!(plain["verification_tier"], "header-only");
    assert_eq!(plain["verification_complete"], false);
    assert_eq!(plain["entries_skipped"], 0);
}

#[test]
fn four_workers_extract_a_mixed_batch() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..8 {
        let name = format!("archive{index}.zip");
        let contents = format!("contents {index}");
        make_zip(
            &dir.path().join(&name),
            &[("file.txt", contents.as_bytes())],
        );
    }
    make_7z(&dir.path().join("extra.7z"), &[("seven.txt", b"seven")]);

    let mut options = config(dir.path());
    options.jobs = NonZeroUsize::new(4).unwrap();
    let outcome = run(&options).unwrap();
    assert_eq!(outcome, RunOutcome::Clean);
    for index in 0..8 {
        assert_eq!(
            fs::read(dir.path().join(format!("archive{index}/file.txt"))).unwrap(),
            format!("contents {index}").as_bytes()
        );
    }
    assert_eq!(
        fs::read(dir.path().join("extra/seven.txt")).unwrap(),
        b"seven"
    );
}

#[test]
fn collisions_use_disambiguated_outputs() {
    let dir = tempfile::tempdir().unwrap();
    make_zip(&dir.path().join("photos.zip"), &[("from-zip.txt", b"zip")]);
    make_7z(&dir.path().join("photos.7z"), &[("from-7z.txt", b"seven")]);
    let outcome = run(&config(dir.path())).unwrap();
    assert_eq!(outcome, RunOutcome::Clean);
    assert_eq!(
        fs::read(dir.path().join("photos.zip.extracted/from-zip.txt")).unwrap(),
        b"zip"
    );
    assert_eq!(
        fs::read(dir.path().join("photos.7z.extracted/from-7z.txt")).unwrap(),
        b"seven"
    );
    assert!(!dir.path().join("photos").exists());
}

#[test]
fn resume_trusts_matching_size_and_overwrite_restores() {
    let dir = tempfile::tempdir().unwrap();
    make_zip(&dir.path().join("data.zip"), &[("a.txt", b"original")]);
    run(&config(dir.path())).unwrap();

    fs::write(dir.path().join("data/a.txt"), b"tampered").unwrap();
    run(&config(dir.path())).unwrap();
    assert_eq!(
        fs::read(dir.path().join("data/a.txt")).unwrap(),
        b"tampered"
    );

    let mut options = config(dir.path());
    options.overwrite = true;
    run(&options).unwrap();
    assert_eq!(
        fs::read(dir.path().join("data/a.txt")).unwrap(),
        b"original"
    );
}

#[test]
fn dry_run_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    make_zip(&dir.path().join("good.zip"), &[("a.txt", b"alpha")]);
    make_tar(&dir.path().join("plain.tar"), &[("b.txt", b"beta")]);
    make_gzip(&dir.path().join("notes.txt.gz"), b"gamma");
    let before = tree(dir.path());

    let mut options = config(dir.path());
    options.dry_run = true;
    options.delete_source = true;
    let outcome = run(&options).unwrap();
    assert_eq!(outcome, RunOutcome::Clean);
    assert_eq!(before, tree(dir.path()));
}

#[test]
fn binary_open_report_failure_is_fatal() {
    let binary = env!("CARGO_BIN_EXE_archive-extractor");
    let dir = tempfile::tempdir().unwrap();
    make_zip(&dir.path().join("good.zip"), &[("a.txt", b"alpha")]);
    let report_dir = dir.path().join("report-is-a-directory");
    fs::create_dir(&report_dir).unwrap();
    let output = Command::new(binary)
        .args(["--no-tui", "--report"])
        .arg(&report_dir)
        .arg(dir.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
}

#[cfg(unix)]
#[test]
fn delete_failure_is_reported_and_exits_one() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    make_zip(&dir.path().join("good.zip"), &[("a.txt", b"alpha")]);
    run(&config(dir.path())).unwrap();

    let parent = dir.path().to_path_buf();
    let original = fs::metadata(&parent).unwrap().permissions();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o555)).unwrap();

    let mut options = config(dir.path());
    options.delete_source = true;
    let outcome = run(&options).unwrap();

    fs::set_permissions(&parent, original).unwrap();
    assert_eq!(outcome, RunOutcome::Issues);
    assert!(dir.path().join("good.zip").exists());
}

#[test]
fn binary_without_no_tui_uses_headless_when_pipes_are_not_ttys() {
    let binary = env!("CARGO_BIN_EXE_archive-extractor");
    let dir = tempfile::tempdir().unwrap();
    make_zip(&dir.path().join("good.zip"), &[("a.txt", b"alpha")]);
    let output = Command::new(binary).arg(dir.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("good.zip"), "{stdout}");
    assert!(stdout.contains("clean"), "{stdout}");
}

#[test]
fn binary_exit_codes_cover_clean_issues_and_fatal() {
    let binary = env!("CARGO_BIN_EXE_archive-extractor");

    let clean = tempfile::tempdir().unwrap();
    make_zip(&clean.path().join("good.zip"), &[("a.txt", b"alpha")]);
    let output = Command::new(binary)
        .args(["--no-tui"])
        .arg(clean.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");

    let issues = tempfile::tempdir().unwrap();
    make_zip(
        &issues.path().join("bad.zip"),
        &[("bad.txt", b"bad payload")],
    );
    corrupt_payload(&issues.path().join("bad.zip"), b"bad payload");
    let output = Command::new(binary)
        .args(["--no-tui"])
        .arg(issues.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");

    let output = Command::new(binary)
        .args(["--no-tui", "/definitely/not/a/directory"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));

    let output = Command::new(binary)
        .args(["--dry-run", "--report", "x.jsonl"])
        .arg(clean.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
}
