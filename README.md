# SLAC 1.2

**Simply Lossless Audio Compression** is a byte-exact compressor and archive format. SLAC treats inputs as bytes and restores the exact original file.

## Native compression engine

SLAC 1.2 adds a byte-exact PCM WAV predictor in front of the native SLAC LZ codec. SLAC 1.1 archives remain readable. The codec is implemented in Rust rather than delegating new compression to Zstandard:
- Hash-indexed sliding dictionary with a 65,535-byte backward window.
- Backward-reference matching with 4–259 byte match lengths.
- Compact grouped flag, literal, and match token stream.
- Compression levels 1–22 control dictionary search effort.
- Conventional RIFF/WAVE integer PCM (8/16/24/32-bit) gets per-channel first-order prediction before LZ encoding; all original WAV chunks are retained byte-for-byte.
- MP3, M4A/AAC, and other inputs use the generic native byte codec and raw fallback. Already-compressed audio may not shrink.
- Raw storage is selected if the encoded payload is not smaller.
- SHA-256 validates the exact restored bytes.

Zstandard remains a dependency only for reading legacy SLAC 1.0 archives. New archives use native SLAC LZ, PCM-predicted SLAC LZ, or raw storage.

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

SLAC 1.2 reads SLAC 1.0 and 1.1 archives. Older decoders cannot read SLAC 1.2 method-ID-3 PCM archives.

## Compression limits

Lossless compression cannot guarantee 50× reduction for arbitrary files. WAV support is limited to conventional integer-PCM RIFF/WAVE; compressed WAV codecs and extensible/non-PCM formats use the generic byte codec. Silence and repeated data can compress extremely well; noisy, encrypted, and already-compressed audio (MP3, AAC, FLAC, Opus, etc.) often cannot. SLAC never discards information or changes audio quality.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
```
