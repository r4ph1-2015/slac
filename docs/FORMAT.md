# SLAC 1.0 Binary Format

All multibyte integers are unsigned big-endian.

## Layout

| Field | Length | Description |
|---|---:|---|
| Magic | 4 bytes | ASCII `SLAC` |
| Major version | 1 byte | `1` |
| Minor version | 1 byte | `0` |
| Method | 1 byte | `0` raw, `1` Zstandard |
| Reserved | 1 byte | Must be zero |
| Original size | 8 bytes | Exact original byte count |
| Filename length | 4 bytes | UTF-8 filename byte count |
| SHA-256 | 32 bytes | Digest of original file bytes |
| Filename | Variable | UTF-8 basename, not a path |
| Payload | Variable | Raw bytes or one Zstandard frame |

The fixed header is 52 bytes. The filename follows it, then the payload.

## Methods

- **0 — Raw:** payload is the original file bytes.
- **1 — Zstandard:** payload is a Zstandard frame containing the original bytes.

A compressor should use Zstandard only when its payload is strictly smaller than the original. Otherwise it should use method 0.

## Integrity

SHA-256 is calculated over the exact original bytes, before compression. A decoder must check both the decompressed byte count and SHA-256 digest before reporting success.

## Validation

A decoder must reject incorrect magic, unsupported versions, unknown methods, non-zero reserved byte, invalid filename lengths or UTF-8, truncated headers or filenames, decoded-size mismatches, and SHA-256 mismatches.

Filename values are basenames only. A decoder must not treat the stored filename as a directory path; callers choose the output directory.

## Compatibility

The format version is **1.0**. Version fields describe the container format, not a sequence of application milestones. Incompatible future formats must not be mislabeled as 1.0.
