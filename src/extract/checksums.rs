use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use crate::model::Format;

/// Whether a format has a usable end-of-stream check for this specific file.
pub fn has_stream_check(path: &Path, format: Format) -> bool {
    match format {
        Format::Gzip | Format::Bzip2 | Format::TarGz | Format::TarBz2 => true,
        Format::Xz | Format::TarXz => xz_check(path).is_some_and(|check| check != 0),
        Format::Zstd | Format::TarZst => zstd_content_checksum(path).unwrap_or(false),
        _ => true,
    }
}

/// Read the xz stream-flags check ID (0 = none, 1 = CRC32, 4 = CRC64, 10 = SHA-256).
pub fn xz_check(path: &Path) -> Option<u8> {
    let mut file = File::open(path).ok()?;
    let mut header = [0u8; 8];
    file.read_exact(&mut header).ok()?;
    if header[..6] != [0xfd, b'7', b'z', b'X', b'Z', 0x00] {
        return None;
    }
    let check = header[7];
    matches!(check, 0x00 | 0x01 | 0x04 | 0x0a).then_some(check)
}

/// Read the zstd frame-header descriptor and report the content-checksum flag.
///
/// Only the first frame is inspected. Skippable frames before it are skipped.
pub fn zstd_content_checksum(path: &Path) -> Option<bool> {
    let mut file = File::open(path).ok()?;
    for _ in 0..4 {
        let mut header = [0u8; 5];
        file.read_exact(&mut header).ok()?;
        if header[..4] == [0x28, 0xb5, 0x2f, 0xfd] {
            return Some(header[4] & 0x04 != 0);
        }
        if header[..4] == [0x50, 0x2a, 0x4d, 0x18] {
            // Skippable frame: 4-byte magic, 4-byte little-endian size, payload.
            let mut size_bytes = [0u8; 4];
            size_bytes[..4].copy_from_slice(&header[1..5]);
            let mut full_size = [0u8; 4];
            full_size[0] = header[4];
            file.read_exact(&mut full_size[1..]).ok()?;
            let size = u32::from_le_bytes(full_size) as u64;
            io::copy(&mut (&mut file).take(size), &mut io::sink()).ok()?;
            continue;
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_xz(path: &Path, check: xz2::stream::Check) {
        let file = File::create(path).unwrap();
        let stream = xz2::stream::Stream::new_easy_encoder(6, check).unwrap();
        let mut encoder = xz2::write::XzEncoder::new_stream(file, stream);
        encoder.write_all(b"hello xz").unwrap();
        encoder.finish().unwrap();
    }

    #[test]
    fn detects_xz_checks() {
        let dir = tempfile::tempdir().unwrap();
        let crc = dir.path().join("crc.xz");
        write_xz(&crc, xz2::stream::Check::Crc64);
        assert_eq!(xz_check(&crc), Some(0x04));

        let none = dir.path().join("none.xz");
        write_xz(&none, xz2::stream::Check::None);
        assert_eq!(xz_check(&none), Some(0x00));
        assert!(!has_stream_check(&none, Format::Xz));
        assert!(has_stream_check(&crc, Format::Xz));
    }

    #[test]
    fn detects_zstd_content_checksum() {
        use zstd::stream::write::Encoder;
        let dir = tempfile::tempdir().unwrap();

        let with = dir.path().join("with.zst");
        let file = File::create(&with).unwrap();
        let mut encoder = Encoder::new(file, 3).unwrap();
        encoder.include_checksum(true).unwrap();
        encoder.write_all(b"hello zstd").unwrap();
        encoder.finish().unwrap();
        assert_eq!(zstd_content_checksum(&with), Some(true));

        let without = dir.path().join("without.zst");
        let file = File::create(&without).unwrap();
        let mut encoder = Encoder::new(file, 3).unwrap();
        encoder.include_checksum(false).unwrap();
        encoder.write_all(b"hello zstd").unwrap();
        encoder.finish().unwrap();
        assert_eq!(zstd_content_checksum(&without), Some(false));
    }

    #[test]
    fn unknown_files_have_no_check() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x");
        std::fs::write(&path, b"nope").unwrap();
        assert_eq!(xz_check(&path), None);
        assert_eq!(zstd_content_checksum(&path), None);
    }
}
