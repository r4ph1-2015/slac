# SLAC 1.1

**Simply Lossless Audio Compression** is a byte-exact compressor and archive format. SLAC treats inputs as bytes and restores the exact original file.

## Native compression engine

SLAC 1.1 adds the native SLAC LZ codec, implemented in Rust rather than delegating compression to Zstandard:
- Hash-indexed sliding dictionary with a 65,535-byte backward window.
- Backward-reference matching with 4–259 byte match lengths.
- Compact grouped flag, literal, and match token stream.
- Compression levels 1–22 control dictionary search effort.
- Raw storage is selected if the encoded payload is not smaller.
- SHA-256 validates the exact restored bytes.

Zstandard remains a dependency only for reading legacy SLAC 1.0 archives. New archives use the native SLAC LZ method or raw storage.

## Build and use

```sh
cargo build --release
cargo test
slac compress music.wav --level 22
slac decompress music.wav.slac
slac inspect music.wav.slac
slac verify music.wav.slac
```

## Compatibility

SLAC 1.1 can read SLAC 1.0 raw and Zstandard archives. Older 1.0 decoders cannot read new native method-ID-2 archives.

## Compression limits

Lossless compression cannot guarantee 50× reduction for arbitrary files. Silence and repeated data can compress extremely well; noisy, encrypted, and already-compressed audio (MP3, AAC, FLAC, Opus, etc.) often cannot. SLAC never discards information or changes audio quality.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
```
