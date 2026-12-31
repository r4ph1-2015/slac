//! SLAC 1.0 — Simply Lossless Audio Compression.
//! Stores exact original bytes; it never decodes or re-encodes audio.

use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};

pub const MAGIC: &[u8; 4] = b"SLAC";
pub const FORMAT_MAJOR: u8 = 1;
pub const FORMAT_MINOR: u8 = 0;
const FIXED_HEADER_LEN: usize = 52;
const MAX_FILENAME_BYTES: usize = 65_535;
const METHOD_RAW: u8 = 0;
const METHOD_ZSTD: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveInfo {
    pub filename: String,
    pub original_size: u64,
    pub stored_size: u64,
    pub method: &'static str,
    pub sha256: String,
}

fn sha256(data: &[u8]) -> [u8; 32] { Sha256::digest(data).into() }
fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

/// Compress bytes; raw storage is selected if Zstandard is not smaller.
pub fn compress_bytes(input: &[u8], filename: &str, level: i32) -> Result<Vec<u8>> {
    let name = filename.as_bytes();
    ensure!(!name.is_empty(), "filename cannot be empty");
    ensure!(name.len() <= MAX_FILENAME_BYTES, "filename is too long");
    ensure!(!filename.contains('/') && !filename.contains('\\') && filename != "." && filename != ".." && !filename.as_bytes().contains(&0), "filename must be a safe basename");
    let compressed = zstd::stream::encode_all(Cursor::new(input), level)
        .context("Zstandard compression failed")?;
    let (method, payload) = if compressed.len() < input.len() {
        (METHOD_ZSTD, compressed.as_slice())
    } else { (METHOD_RAW, input) };

    let original_size = u64::try_from(input.len()).context("input is too large")?;
    let name_len = u32::try_from(name.len()).context("filename is too long")?;
    let mut out = Vec::with_capacity(FIXED_HEADER_LEN + name.len() + payload.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&[FORMAT_MAJOR, FORMAT_MINOR, method, 0]);
    out.extend_from_slice(&original_size.to_be_bytes());
    out.extend_from_slice(&name_len.to_be_bytes());
    out.extend_from_slice(&sha256(input));
    out.extend_from_slice(name);
    out.extend_from_slice(payload);
    Ok(out)
}

fn parse_header(archive: &[u8]) -> Result<(ArchiveInfo, u8, usize, [u8; 32])> {
    ensure!(archive.len() >= FIXED_HEADER_LEN, "file is too small to be a SLAC archive");
    ensure!(&archive[..4] == MAGIC, "not a SLAC file (invalid magic bytes)");
    ensure!(archive[4] == FORMAT_MAJOR, "unsupported SLAC major version: {}", archive[4]);
    ensure!(archive[5] == FORMAT_MINOR, "unsupported SLAC minor version: {}", archive[5]);
    let method = archive[6];
    ensure!(method == METHOD_RAW || method == METHOD_ZSTD, "unsupported compression method: {method}");
    ensure!(archive[7] == 0, "invalid reserved header byte");
    let original_size = u64::from_be_bytes(archive[8..16].try_into().unwrap());
    let name_len = u32::from_be_bytes(archive[16..20].try_into().unwrap()) as usize;
    ensure!(name_len > 0 && name_len <= MAX_FILENAME_BYTES, "invalid filename length");
    let digest: [u8; 32] = archive[20..52].try_into().unwrap();
    let payload_offset = FIXED_HEADER_LEN.checked_add(name_len).context("header length overflow")?;
    ensure!(payload_offset <= archive.len(), "truncated SLAC filename");
    let filename = std::str::from_utf8(&archive[FIXED_HEADER_LEN..payload_offset])
        .context("SLAC filename is not valid UTF-8")?.to_owned();
    ensure!(!filename.contains('/') && !filename.contains('\\') && filename != "." && filename != ".." && !filename.as_bytes().contains(&0), "archive filename is not a safe basename");
    let info = ArchiveInfo {
        filename, original_size, stored_size: (archive.len() - payload_offset) as u64,
        method: if method == METHOD_RAW { "raw" } else { "zstandard" },
        sha256: hex(&digest),
    };
    Ok((info, method, payload_offset, digest))
}

/// Read archive metadata without decompressing its payload.
pub fn inspect_archive(archive: &[u8]) -> Result<ArchiveInfo> {
    let (info, _, _, _) = parse_header(archive)?;
    Ok(info)
}

/// Decompress and verify both declared size and SHA-256.
pub fn decompress_bytes(archive: &[u8]) -> Result<(String, Vec<u8>)> {
    let (info, method, offset, expected_digest) = parse_header(archive)?;
    let payload = &archive[offset..];
    let expected_len = usize::try_from(info.original_size).context("original file is too large for this platform")?;
    let output = match method {
        METHOD_RAW => payload.to_vec(),
        METHOD_ZSTD => {
            let decoder = zstd::stream::read::Decoder::new(Cursor::new(payload))
                .context("invalid Zstandard payload")?;
            let mut limited = decoder.take(info.original_size.saturating_add(1));
            let mut decoded = Vec::with_capacity(expected_len.min(16 * 1024 * 1024));
            limited.read_to_end(&mut decoded).context("Zstandard decompression failed")?;
            decoded
        }
        _ => bail!("unsupported compression method"),
    };
    ensure!(output.len() == expected_len, "size mismatch: expected {} bytes, decoded {}",
        info.original_size, output.len());
    ensure!(sha256(&output) == expected_digest, "SHA-256 verification failed: archive is corrupted");
    Ok((info.filename, output))
}

/// Fully decompress and verify an archive.
pub fn verify_archive(archive: &[u8]) -> Result<ArchiveInfo> {
    decompress_bytes(archive)?;
    inspect_archive(archive)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_and_compressed_round_trip() {
        let small = b"tiny".to_vec();
        let repetitive = vec![b'a'; 200_000];
        for data in [&small, &repetitive] {
            let archive = compress_bytes(data, "sample.wav", 3).unwrap();
            let (name, restored) = decompress_bytes(&archive).unwrap();
            assert_eq!(name, "sample.wav");
            assert_eq!(&restored, data);
            verify_archive(&archive).unwrap();
        }
    }
    #[test]
    fn rejects_bad_magic_and_corruption() {
        let mut archive = compress_bytes(b"hello world", "a.mp3", 3).unwrap();
        archive[0] = b'X';
        assert!(decompress_bytes(&archive).is_err());
        let mut archive = compress_bytes(&vec![7; 10_000], "a.mp3", 3).unwrap();
        *archive.last_mut().unwrap() ^= 1;
        assert!(decompress_bytes(&archive).is_err());
    }
    #[test]
    fn supports_empty_files() {
        let archive = compress_bytes(b"", "empty.m4a", 3).unwrap();
        let (name, bytes) = decompress_bytes(&archive).unwrap();
        assert_eq!(name, "empty.m4a");
        assert!(bytes.is_empty());
    }
}
