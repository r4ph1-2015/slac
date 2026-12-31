use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "slac", version, about = "Simply Lossless Audio Compression")]
struct Cli { #[command(subcommand)] command: Commands }

#[derive(Subcommand)]
enum Commands {
    /// Compress any file into a .slac archive.
    Compress {
        input: PathBuf,
        /// Output archive path (defaults to INPUT.slac).
        #[arg(short, long)] output: Option<PathBuf>,
        /// Native SLAC dictionary search effort (1–22; higher may improve compression).
        #[arg(short, long, default_value_t = 22, value_parser = clap::value_parser!(i32).range(1..=22))]
        level: i32,
    },
    /// Restore the exact original bytes from a .slac archive.
    Decompress {
        input: PathBuf,
        /// Output path (defaults to the original filename stored in the archive).
        #[arg(short, long)] output: Option<PathBuf>,
        /// Allow overwriting an existing output file.
        #[arg(long)] force: bool,
    },
    /// Display metadata without decompressing.
    Inspect { input: PathBuf },
    /// Fully decompress and verify size and SHA-256 integrity.
    Verify { input: PathBuf },
}

fn write_output(path: &Path, bytes: &[u8], force: bool) -> Result<()> {
    if path.exists() && !force { bail!("output already exists: {} (use --force to overwrite)", path.display()); }
    fs::write(path, bytes).with_context(|| format!("could not write {}", path.display()))
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Commands::Compress { input, output, level } => {
            let bytes = fs::read(&input).with_context(|| format!("could not read {}", input.display()))?;
            let filename = input.file_name().and_then(|n| n.to_str()).context("input filename is not valid UTF-8")?;
            let archive = slac::compress_bytes(&bytes, filename, level)?;
            let output = output.unwrap_or_else(|| {
                let mut p = input.clone();
                p.set_file_name(format!("{}.slac", p.file_name().unwrap_or_default().to_string_lossy()));
                p
            });
            write_output(&output, &archive, false)?;
            let info = slac::inspect_archive(&archive)?;
            println!("Created: {}", output.display());
            println!("Original: {} bytes | Archive: {} bytes | Method: {}", info.original_size, archive.len(), info.method);
            if info.original_size > 0 {
                println!("Space saved: {:.1}%", 100.0 * (1.0 - archive.len() as f64 / info.original_size as f64));
            }
        }
        Commands::Decompress { input, output, force } => {
            let archive = fs::read(&input).with_context(|| format!("could not read {}", input.display()))?;
            let (filename, bytes) = slac::decompress_bytes(&archive)?;
            let output = output.unwrap_or_else(|| PathBuf::from(filename));
            write_output(&output, &bytes, force)?;
            println!("Restored: {} ({} bytes)", output.display(), bytes.len());
        }
        Commands::Inspect { input } => {
            let archive = fs::read(&input).with_context(|| format!("could not read {}", input.display()))?;
            let info = slac::inspect_archive(&archive)?;
            println!("SLAC format: 1.{}", if info.method == "legacy zstandard" { 0 } else { info.format_minor });
            println!("Original filename: {}", info.filename);
            println!("Original size: {} bytes", info.original_size);
            println!("Payload size: {} bytes", info.stored_size);
            println!("Compression: {}", info.method);
            println!("SHA-256: {}", info.sha256);
        }
        Commands::Verify { input } => {
            let archive = fs::read(&input).with_context(|| format!("could not read {}", input.display()))?;
            let info = slac::verify_archive(&archive)?;
            println!("OK: {} — SHA-256 and original size verified", info.filename);
        }
    }
    Ok(())
}
