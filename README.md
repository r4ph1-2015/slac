# SLAC 1.0

**Simply Lossless Audio Compression** is a byte-preserving file compressor. It can package MP3, WAV, FLAC, M4A, AAC, OGG, Opus, AIFF, and other files without decoding or re-encoding them.

> SLAC guarantees exact restoration, not a guaranteed reduction in size. Already-compressed audio may not compress further. SLAC stores input uncompressed whenever Zstandard would make the payload larger.

## Build

Requires Rust and Cargo.

```sh
cargo build --release
```

The executable is `target/release/slac`.

## Usage

```sh
slac compress music.mp3
slac compress recording.wav --level 22
slac compress music.m4a --output archive.slac
slac decompress music.mp3.slac
slac decompress archive.slac --output restored.mp3
slac inspect archive.slac
slac verify archive.slac
```

Compression defaults to Zstandard level 22, prioritizing the smallest lossless result over compression speed. Use `--level 1` through `--level 22` to choose a different speed/size tradeoff. Decompression refuses to overwrite an existing file unless `--force` is supplied.

## Design

- The container is independent of audio codecs: any input is treated as bytes.
- Zstandard is attempted; raw storage is selected if compression is not smaller.
- SHA-256 verifies that decompressed bytes match the original.
- The original filename is stored in the archive.
- The format header identifies **SLAC 1.0**. The version is fixed at 1.0.

See [docs/FORMAT.md](docs/FORMAT.md) for the binary format.

## Limitation

Lossless compression cannot guarantee a particular compression ratio. MP3, AAC/M4A and FLAC are already compressed formats; results depend on the input. A 50× reduction or a 50 KB output target cannot be guaranteed for arbitrary audio or files. SLAC never removes audio data or changes codec quality.

## Development

```sh
cargo test
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
```

See [LICENSE](LICENSE).
