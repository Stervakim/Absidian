//! Build a local ABCN1 inbox from the verified subset of RDS5/ETPF streams.
//! No game process, SDK or GPU is needed. A zero limit only compares existing samples.
use anyhow::{Context, Result, ensure};
use larp_formats::texture::{Desc, Dimension, Layout, Swizzle};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MIB: usize = 1 << 20;
const MAX_INBOX: usize = 512 * MIB;
const BULK_BYTES: usize = 4096 * MIB;

fn destination(dir: PathBuf, mode: &str) -> Result<(PathBuf, usize, usize)> {
    if mode == "all" {
        return Ok((dir.join("bulk").join("incoming"), usize::MAX, BULK_BYTES));
    }
    let limit = mode.parse::<usize>()?;
    ensure!(limit <= 1024, "expected limit 0..1024 or all");
    Ok((dir, limit, MAX_INBOX))
}

fn word(f: &mut impl Read) -> Result<u32> {
    let mut bytes = [0; 4];
    f.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

struct Chunk {
    offset: u64,
    page: u32,
    pad: u64,
    codec: u32,
}

#[derive(Clone, Copy)]
struct Level {
    offset: u64,
    packed: usize,
    size: usize,
    format: u32,
    side: u32,
    element: u32,
}

// Whitelist layout signatures observed with SW_4KB_S in actual captures.
// This is deliberately not a general swizzle guess based on dimensions.
// Small levels can verify the initial captures but are never added to the inbox.
fn profile(x: u32, y: u32, z: u32, t: u32, delta: u32) -> Option<(u32, u32, u32)> {
    let w = (x & 0x3fff) + 1;
    let h = ((x >> 14) & 0x3fff) + 1;
    if w != h {
        return None;
    }
    let side = match (x >> 28, y, z >> 21, t, delta, w) {
        (6, 0x2200281 | 0x2200239, 0x103, 0, 3, 256)
        | (1, 0x1200298, 0, 0, 0, 256)
        | (1, 0x1200310, 0, 0, 0, 256)
        | (5, 0x3200283, 0x41, 0xb800d4, 3, 512)
        | (6, 0x2200283, 0x503, 0xb00106, 3, 1024) => 256,
        (5, 0x220031b, 0x482, 0x15000f5, 22, 512)
        | (5, 0x3200283, 0x41, 0xb800d4, 11, 512) => 512,
        (1, 0x1200268 | 0x1200310, 0, 0, 0, 128) => 128,
        _ => return None,
    };
    let format = (y >> 3) & 127;
    Some((side, format, if matches!(format, 71 | 80) { 8 } else { 16 }))
}

fn index(f: &mut (impl Read + Seek)) -> Result<Vec<Level>> {
    let len = f.seek(SeekFrom::End(0))?;
    f.rewind()?;
    ensure!(word(f)? == u32::from_le_bytes(*b"RDS5"), "expected RDS5");
    let n = word(f)?;
    ensure!((3..=250_000).contains(&n), "invalid index length");
    f.seek(SeekFrom::Start(24))?;
    let mut chunks = Vec::new();
    for _ in 1..n {
        let (a, b) = (word(f)?, word(f)?);
        chunks.push(Chunk {
            offset: u64::from(a & 0x3ffffff) * 256,
            page: ((b & 0xfffff) << 2) | (a >> 30),
            codec: (a >> 26) & 15,
            pad: u64::from(b >> 20),
        });
    }
    // The final pair points at EOF, not another compressed stream.
    ensure!(chunks.last().unwrap().offset == len, "bad EOF marker");
    for pair in chunks.windows(2) {
        ensure!(pair[0].page < pair[1].page && pair[0].offset + pair[0].pad < pair[1].offset,
                "invalid chunk bounds");
    }
    let base = (24 + u64::from(n - 1) * 8).next_multiple_of(256);
    f.seek(SeekFrom::Start(base))?;
    ensure!(word(f)? == u32::from_le_bytes(*b"ETPF") && word(f)? == 0x27a, "unsupported table");
    let count = word(f)?;
    word(f)?;
    ensure!(count > 0 && count < n && base + 16 + u64::from(count) * 16 <= chunks[0].offset,
            "invalid texture table");
    let mut records = Vec::new();
    for _ in 0..count {
        let (x, y, z, t) = (word(f)?, word(f)?, word(f)?, word(f)?);
        let start = chunks.binary_search_by_key(&(z & 0x1fffff), |c| c.page)
            .map_err(|_| anyhow::anyhow!("unknown texture start"))?;
        ensure!(start < chunks.len() - 1);
        records.push((start, x, y, z, t));
    }
    records.sort_unstable();
    let mut levels = Vec::new();
    for (i, &(start, x, y, z, t)) in records.iter().enumerate() {
        let end = records.get(i + 1).map_or(chunks.len() - 1, |r| r.0);
        ensure!(start < end, "duplicate start page");
        for j in start..end {
            let (c, next) = (&chunks[j], &chunks[j + 1]);
            if c.codec != 8 {
                continue;
            }
            let Some((side, format, element)) = profile(x, y, z, t, c.page - chunks[start].page)
            else { continue };
            let size = (side / 4).pow(2) * element;
            let packed = next.offset - c.offset - c.pad;
            if next.page - c.page == size / 4096 && packed <= u64::from(size) + 4096 {
                levels.push(Level {
                    offset: c.offset, packed: packed as usize, size: size as usize,
                    format, side, element,
                });
            }
        }
    }
    Ok(levels)
}

fn inflate(input: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut decoder = zlib_rs::Inflate::new(true, 15);
    let mut data = vec![0; size + 1];
    let status = decoder.decompress(input, &mut data, zlib_rs::InflateFlush::NoFlush);
    ensure!(matches!(status, Ok(zlib_rs::Status::StreamEnd))
            && decoder.total_in() == input.len() as u64 && decoder.total_out() == size as u64,
            "unexpected zlib payload");
    data.truncate(size);
    Ok(data)
}

fn sample(level: Level, tiled: &[u8]) -> Result<(blake3::Hash, Vec<u8>)> {
    let side = level.side;
    let layout = Layout::new(&Desc {
        dimension: Dimension::Tex2d, width: side, height: side, depth: 1, mips: 1,
        element_bytes: level.element, block: 4, samples: 1, swizzle: Swizzle(5),
    }).ok().context("unsupported layout")?;
    let m = &layout.mips[0];
    ensure!(layout.size == tiled.len() as u64 && m.tail.is_none() && m.pitch == m.width
        && m.rows == m.height && layout.addressable(), "padded or tail level");
    // Match mips_ntc::request and Shape::key, including the original tiled bytes.
    let mut hash = blake3::Hasher::new();
    hash.update(b"Absidian/BCn/1");
    for value in [level.format, side, side] {
        hash.update(&value.to_le_bytes());
    }
    let id = [
        u64::from(layout.desc.swizzle.0), u64::from(level.element), 4, layout.alignment,
        u64::from(layout.block[0]), u64::from(layout.block[1]), u64::from(layout.block[2]),
        u64::from(m.width), u64::from(m.height), u64::from(m.pitch), u64::from(m.rows),
        u64::from(m.depth_pitch),
    ];
    hash.update(&(id.len() as u64).to_le_bytes());
    for v in id {
        hash.update(&v.to_le_bytes());
    }
    let key = hash.update(tiled).finalize();
    let pitch = (side / 4 * level.element) as usize;
    let mut tight = vec![0; level.size];
    layout.detile(tiled, 0, 0, &mut tight, pitch, level.size).ok().context("detile")?;
    let mut check = vec![0; tiled.len()];
    layout.tile(&mut check, 0, 0, &tight, pitch, level.size).ok().context("retile")?;
    ensure!(check == tiled, "tile round trip failed");
    let mut output = format!("ABCN1 {} {side} {side} {}\n", level.format, blake3::hash(&tight)).into_bytes();
    output.extend_from_slice(&tight);
    Ok((key, output))
}

fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension(format!("part-{}", std::process::id()));
    let mut f = File::create_new(&temp)?;
    let result = (|| -> Result<()> {
        f.write_all(bytes)?;
        f.flush()?;
        drop(f);
        // Same filesystem. Atomic publication without replacing a concurrent capture.
        fs::hard_link(&temp, path)?;
        Ok(())
    })();
    fs::remove_file(temp)?;
    result
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(args.next().context("expected inbox, limit and archive paths")?);
    let mode = args.next().context("expected new sample limit")?;
    let (dir, limit, budget) = destination(dir, &mode.to_string_lossy())?;
    let bulk = limit == usize::MAX;
    let paths: Vec<_> = args.map(PathBuf::from).collect();
    ensure!(!paths.is_empty(), "expected archives");
    if limit > 0 {
        fs::create_dir_all(&dir)?;
    }
    let mut used = 0;
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if entry.path().extension().is_some_and(|s| s == "bc") {
            ensure!(entry.file_type()?.is_file(), "invalid inbox entry");
            used += entry.metadata()?.len().min(budget as u64 + 1) as usize;
        }
    }
    let mut seen = HashSet::new();
    let (mut added, mut verified, mut eligible) = (0, 0, 0);
    for path in paths {
        let mut f = std::io::BufReader::new(File::open(&path)?);
        let levels = index(&mut f).with_context(|| path.display().to_string())?;
        for level in levels {
            if limit != 0 && added >= limit {
                break;
            }
            if bulk && level.size < 32768 {
                continue;
            }
            eligible += 1;
            f.seek(SeekFrom::Start(level.offset))?;
            let mut input = vec![0; level.packed];
            f.read_exact(&mut input)?;
            let data = inflate(&input, level.size).with_context(|| format!("offset {}", level.offset))?;
            let (key, bytes) = sample(level, &data)?;
            if !seen.insert(key) {
                continue;
            }
            let dest = dir.join(format!("{key}.bc"));
            if dest.try_exists()? {
                ensure!(dest.symlink_metadata()?.is_file() && dest.metadata()?.len() == bytes.len() as u64
                        && fs::read(&dest)? == bytes, "existing sample differs for {key}");
                verified += 1;
                println!("verified {key} {} {}", path.display(), level.offset);
            } else if limit > 0 && level.size >= 32768 {
                if used + bytes.len() > budget {
                    ensure!(!bulk, "bulk inbox size limit reached, collection incomplete");
                    continue;
                }
                publish(&dest, &bytes)?;
                used += bytes.len();
                added += 1;
                println!("added {key} {} {}", path.display(), level.offset);
            }
        }
    }
    eprintln!("added={added} verified={verified} eligible={eligible} unique={} inbox_bytes={used}", seen.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bulk_never_uses_the_playback_inbox() {
        let root = PathBuf::from("ntc");
        let (dir, limit, budget) = destination(root.clone(), "all").unwrap();
        assert_eq!(dir, root.join("bulk").join("incoming"));
        assert!(limit > 33211 && budget > MAX_INBOX);
        assert!(destination(root.clone(), "1025").is_err());
        assert_eq!(destination(root.clone(), "0").unwrap(), (root, 0, MAX_INBOX));
    }

    #[test]
    fn reject_unknown_layouts_and_offsets() {
        let x = (6 << 28) | (255 << 14) | 255;
        assert_eq!(profile(x, 0x2200281, 0x103 << 21, 0, 3), Some((256, 80, 8)));
        assert!(profile(x, 0x2200281, 0x103 << 21, 0, 4).is_none());
        assert!(profile(x, 0x1200281, 0x103 << 21, 0, 3).is_none());
        assert!(profile(x - 1, 0x2200281, 0x103 << 21, 0, 3).is_none());
    }

    #[test]
    fn reject_short_table_and_wrong_magic() {
        for bytes in [b"RDS5\x03\0\0\0", b"XXXX\x03\0\0\0", b"RDS5\xff\xff\xff\xff"] {
            assert!(index(&mut std::io::Cursor::new(bytes)).is_err());
        }
    }

    #[test]
    fn require_exact_zlib_stream() {
        let raw = b"\x78\x9c\x4b\x4c\x4a\x06\x00\x02\x4d\x01\x27";
        assert_eq!(inflate(raw, 3).unwrap(), b"abc");
        assert!(inflate(raw, 2).is_err());
        assert!(inflate(raw, 4).is_err());
        assert!(inflate(&raw[..10], 3).is_err());
        assert!(inflate(&[raw.as_slice(), b"!"].concat(), 3).is_err());
    }
}
