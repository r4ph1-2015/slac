//! SLAC native byte-exact compression engine.
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};

pub const MAGIC: &[u8; 4] = b"SLAC";
pub const FORMAT_MAJOR: u8 = 1;
pub const FORMAT_MINOR: u8 = 2;
const HEADER: usize = 52;
const MAX_NAME: usize = 65_535;
const RAW: u8 = 0;
const LEGACY_ZSTD: u8 = 1;
const NATIVE_LZ: u8 = 2;
const PCM_LZ: u8 = 3;
const MIN_MATCH: usize = 4;
const MAX_MATCH: usize = 259;
const WINDOW: usize = 65_535;
const HASH_SIZE: usize = 65_536;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveInfo {
    pub filename: String, pub original_size: u64, pub stored_size: u64, pub format_minor: u8,
    pub method: &'static str, pub sha256: String,
}
fn digest(data: &[u8]) -> [u8; 32] { Sha256::digest(data).into() }
fn hex(data: &[u8]) -> String { data.iter().map(|b| format!("{b:02x}")).collect() }
#[inline]
fn hash3(d: &[u8], p: usize) -> usize {
    let x = ((d[p] as u32) << 16) | ((d[p+1] as u32) << 8) | d[p+2] as u32;
    (x.wrapping_mul(2_654_435_761) as usize >> 16) & (HASH_SIZE - 1)
}

// Locate a conventional RIFF/WAVE integer-PCM data chunk. The original file
// is transformed in-place, so every header and ancillary chunk remains intact.
fn pcm_wav_data(data: &[u8]) -> Result<(usize, usize, usize, usize)> {
    ensure!(data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WAVE",
        "not a RIFF/WAVE file");
    let mut p = 12usize;
    let mut pcm: Option<(usize, usize, usize)> = None;
    let mut audio: Option<(usize, usize)> = None;
    while p.checked_add(8).is_some_and(|end| end <= data.len()) {
        let id = &data[p..p + 4];
        let len = u32::from_le_bytes(data[p + 4..p + 8].try_into().unwrap()) as usize;
        let start = p.checked_add(8).context("WAV chunk offset overflow")?;
        let end = start.checked_add(len).context("WAV chunk size overflow")?;
        ensure!(end <= data.len(), "truncated WAV chunk");
        if id == b"fmt " {
            ensure!(len >= 16, "invalid WAV fmt chunk");
            let format = u16::from_le_bytes(data[start..start + 2].try_into().unwrap());
            let channels = u16::from_le_bytes(data[start + 2..start + 4].try_into().unwrap()) as usize;
            let bits = u16::from_le_bytes(data[start + 14..start + 16].try_into().unwrap()) as usize;
            ensure!(format == 1, "WAV predictor currently supports integer PCM only");
            ensure!(channels > 0 && matches!(bits, 8 | 16 | 24 | 32),
                "unsupported WAV PCM channel count or bit depth");
            pcm = Some((channels, bits / 8, bits));
        } else if id == b"data" {
            audio = Some((start, len));
        }
        p = end.checked_add(len & 1).context("WAV chunk padding overflow")?;
    }
    let (channels, bytes_per_sample, bits) = pcm.context("WAV fmt chunk not found")?;
    let (offset, len) = audio.context("WAV data chunk not found")?;
    let block = channels.checked_mul(bytes_per_sample).context("WAV block alignment overflow")?;
    ensure!(block > 0 && len % block == 0, "WAV PCM data is not frame-aligned");
    Ok((offset, len, channels, bits))
}

// First-order per-channel modular prediction. This is byte-exact for 8/16/24/32-bit
// PCM and leaves all WAV metadata and non-audio chunks untouched.
fn transform_pcm_wav(data: &mut [u8], inverse: bool) -> Result<()> {
    let (offset, len, channels, bits) = pcm_wav_data(data)?;
    let bytes = bits / 8;
    let mask = if bits == 32 { u32::MAX as u64 } else { (1u64 << bits) - 1 };
    let frames = len / (channels * bytes);
    let mut previous = vec![0u64; channels];
    for frame in 0..frames {
        for channel in 0..channels {
            let at = offset + frame * channels * bytes + channel * bytes;
            let mut value = 0u64;
            for j in 0..bytes { value |= (data[at + j] as u64) << (j * 8); }
            let original = if inverse { value.wrapping_add(previous[channel]) & mask } else { value };
            let encoded = if inverse { original } else { value.wrapping_sub(previous[channel]) & mask };
            for j in 0..bytes { data[at + j] = (encoded >> (j * 8)) as u8; }
            previous[channel] = original;
        }
    }
    Ok(())
}

// Native SLAC stream: each flag byte describes up to eight tokens. A clear
// bit is a literal. A set bit is distance:u16 BE and (length - 4):u8.
fn encode(data: &[u8], effort: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut head = vec![usize::MAX; HASH_SIZE];
    let mut prev = vec![usize::MAX; data.len()];
    let mut pos = 0;
    while pos < data.len() {
        let flag_pos = out.len(); out.push(0);
        let mut flags = 0u8;
        for bit in 0..8 {
            if pos >= data.len() { break; }
            let mut best_len = 0; let mut best_dist = 0;
            if pos + MIN_MATCH <= data.len() {
                let mut candidate = head[hash3(data, pos)];
                let mut searched = 0;
                while candidate != usize::MAX && pos - candidate <= WINDOW && searched < effort {
                    let limit = MAX_MATCH.min(data.len() - pos);
                    let mut n = 0;
                    while n < limit && data[candidate+n] == data[pos+n] { n += 1; }
                    if n >= MIN_MATCH && n > best_len {
                        best_len = n; best_dist = pos - candidate;
                        if n == limit { break; }
                    }
                    candidate = prev[candidate]; searched += 1;
                }
            }
            if best_len >= MIN_MATCH {
                flags |= 1 << bit;
                out.extend_from_slice(&(best_dist as u16).to_be_bytes());
                out.push((best_len - MIN_MATCH) as u8);
                let end = pos + best_len;
                while pos < end {
                    if pos + 2 < data.len() { let h=hash3(data,pos); prev[pos]=head[h]; head[h]=pos; }
                    pos += 1;
                }
            } else {
                out.push(data[pos]);
                if pos + 2 < data.len() { let h=hash3(data,pos); prev[pos]=head[h]; head[h]=pos; }
                pos += 1;
            }
        }
        out[flag_pos] = flags;
    }
    out
}
fn decode(data: &[u8], expected: usize) -> Result<Vec<u8>> {
    let mut out=Vec::with_capacity(expected.min(16*1024*1024)); let mut p=0;
    while out.len()<expected {
        ensure!(p<data.len(),"truncated SLAC flags");
        let flags=data[p]; p+=1;
        for bit in 0..8 {
            if out.len()==expected { break; }
            ensure!(p<data.len(),"truncated SLAC token");
            if flags & (1<<bit)==0 { out.push(data[p]); p+=1; }
            else {
                ensure!(p+3<=data.len(),"truncated SLAC match");
                let distance=u16::from_be_bytes([data[p],data[p+1]]) as usize;
                let length=data[p+2] as usize+MIN_MATCH; p+=3;
                ensure!(distance>0 && distance<=out.len(),"invalid SLAC match distance");
                ensure!(out.len().checked_add(length).is_some_and(|n|n<=expected),"SLAC match exceeds output size");
                for _ in 0..length { let b=out[out.len()-distance]; out.push(b); }
            }
        }
    }
    ensure!(p==data.len(),"trailing bytes in SLAC payload");
    Ok(out)
}
pub fn compress_bytes(input: &[u8], filename: &str, level: i32) -> Result<Vec<u8>> {
    ensure!((1..=22).contains(&level),"level must be between 1 and 22");
    let name=filename.as_bytes();
    ensure!(!name.is_empty() && name.len()<=MAX_NAME,"invalid filename length");
    ensure!(!filename.contains('/') && !filename.contains('\\') && filename!="." && filename!=".." && !name.contains(&0),"filename must be a safe basename");
    let effort=match level {1..=3=>4,4..=7=>8,8..=12=>16,13..=17=>32,_=>64};
    let packed=encode(input,effort);
    let mut method = RAW;
    let mut payload: &[u8] = input;
    if packed.len() < payload.len() { method = NATIVE_LZ; payload = &packed; }
    if input.starts_with(b"RIFF") && input.get(8..12) == Some(b"WAVE") {
        let mut predicted = input.to_vec();
        if transform_pcm_wav(&mut predicted, false).is_ok() {
            let pcm_packed = encode(&predicted, effort);
            if pcm_packed.len() < payload.len() {
                method = PCM_LZ;
                // Keep the transformed bytes alive until the archive is assembled.
                let mut out=Vec::with_capacity(HEADER+name.len()+pcm_packed.len());
                out.extend_from_slice(MAGIC); out.extend_from_slice(&[FORMAT_MAJOR,FORMAT_MINOR,method,0]);
                out.extend_from_slice(&(input.len() as u64).to_be_bytes());
                out.extend_from_slice(&(name.len() as u32).to_be_bytes());
                out.extend_from_slice(&digest(input)); out.extend_from_slice(name); out.extend_from_slice(&pcm_packed);
                return Ok(out);
            }
        }
    }
    let mut out=Vec::with_capacity(HEADER+name.len()+payload.len());
    out.extend_from_slice(MAGIC); out.extend_from_slice(&[FORMAT_MAJOR,FORMAT_MINOR,method,0]);
    out.extend_from_slice(&(input.len() as u64).to_be_bytes());
    out.extend_from_slice(&(name.len() as u32).to_be_bytes());
    out.extend_from_slice(&digest(input)); out.extend_from_slice(name); out.extend_from_slice(payload);
    Ok(out)
}
fn parse(a:&[u8])->Result<(ArchiveInfo,u8,usize,[u8;32])>{
    ensure!(a.len()>=HEADER,"file is too small to be a SLAC archive");
    ensure!(&a[..4]==MAGIC,"not a SLAC file"); ensure!(a[4]==FORMAT_MAJOR,"unsupported SLAC major version");
    ensure!(a[5]<=FORMAT_MINOR,"unsupported SLAC minor version");
    let method=a[6]; ensure!(method<=PCM_LZ,"unsupported compression method");
    ensure!(a[7]==0,"invalid reserved header byte");
    let size=u64::from_be_bytes(a[8..16].try_into().unwrap());
    let n=u32::from_be_bytes(a[16..20].try_into().unwrap()) as usize;
    ensure!(n>0 && n<=MAX_NAME,"invalid filename length");
    let hash:[u8;32]=a[20..52].try_into().unwrap(); let off=HEADER.checked_add(n).context("header overflow")?;
    ensure!(off<=a.len(),"truncated filename");
    let filename=std::str::from_utf8(&a[HEADER..off]).context("filename is not UTF-8")?.to_owned();
    ensure!(!filename.contains('/') && !filename.contains('\\') && filename!="." && filename!=".." && !filename.as_bytes().contains(&0),"unsafe archive filename");
    let info=ArchiveInfo{filename,original_size:size,stored_size:(a.len()-off) as u64, format_minor:a[5],
        method:match method{RAW=>"raw",LEGACY_ZSTD=>"legacy zstandard",NATIVE_LZ=>"SLAC LZ",_=>"SLAC PCM + LZ"},sha256:hex(&hash)};
    Ok((info,method,off,hash))
}
pub fn inspect_archive(a:&[u8])->Result<ArchiveInfo>{Ok(parse(a)?.0)}
pub fn decompress_bytes(a:&[u8])->Result<(String,Vec<u8>)>{
    let (info,method,off,want)=parse(a)?; let payload=&a[off..];
    let size=usize::try_from(info.original_size).context("file too large for this platform")?;
    let out=match method{
        RAW=>{ensure!(payload.len()==size,"raw payload size mismatch");payload.to_vec()},
        LEGACY_ZSTD=>{let dec=zstd::stream::read::Decoder::new(Cursor::new(payload)).context("invalid legacy Zstandard payload")?;
            let mut limited=dec.take(info.original_size.saturating_add(1));let mut v=Vec::with_capacity(size.min(16*1024*1024));
            limited.read_to_end(&mut v).context("legacy decompression failed")?;v},
        NATIVE_LZ=>decode(payload,size)?,
        PCM_LZ=>{let mut v=decode(payload,size)?;transform_pcm_wav(&mut v,true)?;v},
        _=>bail!("unsupported compression method")
    };
    ensure!(out.len()==size,"decoded size mismatch");
    ensure!(digest(&out)==want,"SHA-256 verification failed: archive is corrupted");
    Ok((info.filename,out))
}
pub fn verify_archive(a:&[u8])->Result<ArchiveInfo>{decompress_bytes(a)?;inspect_archive(a)}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn exact_round_trip(){
        let samples:Vec<Vec<u8>>=vec![b"small".to_vec(),vec![b'A';200_000],(0..100_000).map(|i|(i%251) as u8).collect(),vec![]];
        for data in samples {let a=compress_bytes(&data,"sample.wav",22).unwrap();let (n,b)=decompress_bytes(&a).unwrap();assert_eq!(n,"sample.wav");assert_eq!(b,data);verify_archive(&a).unwrap();}
    }
    #[test] fn repetition_compresses(){
        let a=compress_bytes(&vec![b'x';200_000],"repeat.bin",22).unwrap();
        assert!(a.len()<5_000);assert_eq!(inspect_archive(&a).unwrap().method,"SLAC LZ");
    }
    #[test] fn pcm_wav_predictor_round_trip() {
        // Minimal stereo 16-bit PCM WAV with a predictable ramp and silence.
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&[0; 4]);
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&176_400u32.to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        let mut samples = Vec::new();
        for i in 0..20_000i16 {
            samples.extend_from_slice(&i.to_le_bytes());
            samples.extend_from_slice(&(-i).to_le_bytes());
        }
        wav.extend_from_slice(&(samples.len() as u32).to_le_bytes());
        wav.extend_from_slice(&samples);
        let riff_size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&riff_size.to_le_bytes());
        let archive = compress_bytes(&wav, "test.wav", 22).unwrap();
        let (_, restored) = decompress_bytes(&archive).unwrap();
        assert_eq!(restored, wav);
    }
    #[test] fn rejects_corruption(){
        let mut a=compress_bytes(&vec![7;10_000],"a.bin",3).unwrap();*a.last_mut().unwrap()^=1;assert!(decompress_bytes(&a).is_err());
    }
}
