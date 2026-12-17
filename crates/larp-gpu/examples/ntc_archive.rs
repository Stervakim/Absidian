//! Build a local ABCN1 inbox from the verified subset of RDS5/ETPF streams.
//! No game process, SDK or GPU is needed. A zero limit only compares existing samples.
use anyhow::{Context, Result, ensure};
use larp_formats::texture::{Desc, Dimension, Layout, Swizzle};
use std::collections::HashMap;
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

#[path = "../src/ntc/archive_table.rs"]
mod archive_table;
use archive_table::{discover, relative_name, reject_link};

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
    let archive_table::Table { chunks, records } = archive_table::read(f)?;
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

// Index rows are reconstructed from local archives. Never resolve a path from
// an old index, or trust that an existing sample still matches its filename.
fn checked_dir(path: &Path, create: bool) -> Result<PathBuf> {
    ensure!(!path.as_os_str().is_empty() &&
            !path.components().any(|c| matches!(c, std::path::Component::ParentDir)),
            "expected a directory without parent traversal");
    let path = std::path::absolute(path)?;
    for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if create && !dir.try_exists()? {
            fs::create_dir(dir)?;
        }
        let meta = dir.symlink_metadata()?;
        reject_link(&meta)?;
        ensure!(meta.is_dir(), "expected directory {}", dir.display());
    }
    Ok(path)
}


fn index_header(game: &Path) -> Result<String> {
    let exe = game.join("game_scarlett_master.exe");
    let meta = exe.symlink_metadata()?;
    reject_link(&meta)?;
    ensure!(meta.is_file() && meta.len() > 0, "invalid game executable");
    let mut h = blake3::Hasher::new();
    h.update_reader(File::open(exe)?)?;
    Ok(format!("ANTCINDEX1\t{}\t4000\t2.0\t35\n", h.finalize()))
}

fn install_index(path: &Path, content: &[u8]) -> Result<()> {
    match path.symlink_metadata() {
        Ok(meta) => {
            reject_link(&meta)?;
            ensure!(meta.is_file(), "invalid index path");
            if meta.len() == content.len() as u64 && fs::read(path)? == content {
                return Ok(());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let temp = path.with_extension(format!("part-{}", std::process::id()));
    let mut file = File::create_new(&temp)?;
    let result = (|| -> Result<()> {
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

type Selection = HashMap<blake3::Hash, blake3::Hash>;

fn selection(path: &Path) -> Result<Selection> {
    let meta = path.symlink_metadata()?;
    reject_link(&meta)?;
    ensure!(meta.is_file() && (64..=64 * (1 << 20)).contains(&meta.len()) && meta.len() % 64 == 0,
            "invalid requested hash pairs");
    let bytes = fs::read(path)?;
    ensure!(bytes.len() as u64 == meta.len());
    let mut keys = Selection::new();
    for row in bytes.chunks_exact(64) {
        let key = blake3::Hash::from_bytes(row[..32].try_into()?);
        let digest = blake3::Hash::from_bytes(row[32..].try_into()?);
        ensure!(keys.insert(key, digest).is_none(), "duplicate requested key");
    }
    Ok(keys)
}

fn build_index(root: PathBuf, game: PathBuf, client: bool) -> Result<()> {
    let game = checked_dir(&game, false)?;
    let paths = discover(&game)?;
    let header = index_header(&game)?;
    let root = checked_dir(&root, true)?;
    let (dir, limit, budget) = destination(root.clone(), "all")?;
    let dir = checked_dir(&dir, true)?;
    let mut rows = header.clone();
    let selected = client.then(|| selection(&root.join("requested-v1.bin"))).transpose()?;
    collect(dir, limit, budget, &paths, Some((&game, &mut rows)), selected.as_ref())?;
    ensure!(rows.len() > header.len(), "no supported textures");
    ensure!(index_header(&game)? == header, "game executable changed during indexing");
    install_index(&root.join("textures-v1.tsv"), rows.as_bytes())
}

#[cfg(all(windows, feature = "v8-texture-cache-v2-bcn"))]
fn warm_v2(game: &Path, log: &Path) -> Result<()> {
    use larp_gpu::texture_cache_v2_warm::{PROOF, Seed};
    use std::collections::HashSet;
    const LOG_LIMIT: u64 = 16 * 1024 * 1024;
    const SCAN_LIMIT: usize = 4096;
    const READ_LIMIT: usize = 192 * MIB;

    ensure!(game.is_absolute() && log.is_absolute(), "expected absolute paths");
    let game = checked_dir(game, false)?;
    let parent = checked_dir(log.parent().context("missing log parent")?, false)?;
    let log = parent.join(log.file_name().context("missing log filename")?);
    let meta = log.symlink_metadata()?;
    reject_link(&meta)?;
    ensure!(meta.is_file(), "not a regular previous engine log");
    let mut stream = File::open(log)?;
    stream.seek(SeekFrom::Start(meta.len().saturating_sub(LOG_LIMIT)))?;
    let mut bytes = vec![];
    stream.take(LOG_LIMIT).read_to_end(&mut bytes)?;
    let proofs: HashSet<_> = String::from_utf8_lossy(&bytes).lines().rev()
        .filter_map(|line| {
            let (_, key) = line.split_once(PROOF)?;
            Some(*blake3::Hash::from_hex(key.trim()).ok()?.as_bytes())
        }).take(256).collect();
    if proofs.is_empty() {
        println!("CAV2-WARM written=0 existing=0 skipped=0 status=no-proof");
        anyhow::bail!("no eligible runtime Texture Cache v2 proof in the previous engine log");
    }

    let header = index_header(&game)?;
    let hash = header.split('\t').nth(1).context("missing title digest")?;
    let mut seed = Seed::new(*blake3::Hash::from_hex(hash)?.as_bytes(), proofs);
    let mut attempts = 0;
    let mut read = 0;
    // The existing archive whitelist proves layout and bounds only. Only an
    // exact runtime recipe/key match can consume one private cache slot.
    'archives: for path in discover(&game)? {
        reject_link(&path.symlink_metadata()?)?;
        let mut archive = std::io::BufReader::new(File::open(&path)?);
        for level in index(&mut archive)? {
            if seed.full() || attempts >= SCAN_LIMIT || read + level.packed > READ_LIMIT {
                break 'archives;
            }
            attempts += 1;
            read += level.packed;
            archive.seek(SeekFrom::Start(level.offset))?;
            let mut input = vec![0; level.packed];
            archive.read_exact(&mut input)?;
            let Ok(raw) = inflate(&input, level.size) else {
                seed.stats.skipped += 1;
                continue;
            };
            let Ok(layout) = Layout::new(&Desc {
                dimension: Dimension::Tex2d, width: level.side, height: level.side,
                depth: 1, mips: 1, element_bytes: level.element, block: 4, samples: 1,
                swizzle: Swizzle(5),
            }) else {
                seed.stats.skipped += 1;
                continue;
            };
            if layout.size == raw.len() as u64 {
                if let Some(key) = seed.consider(&layout, &raw, level.format)? {
                    println!("CAV2-SEED-WRITTEN v1 {}", blake3::Hash::from(key));
                }
            } else {
                seed.stats.skipped += 1;
            }
        }
    }
    let stats = seed.stats;
    let valid = stats.written + stats.existing > 0;
    println!("CAV2-WARM written={} existing={} skipped={} status={}",
        stats.written, stats.existing, stats.skipped, if valid { "ready" } else { "no-proof" });
    ensure!(valid, "no verified same-title CAV2 entries within the source and slot budget");
    Ok(())
}

#[cfg(not(all(windows, feature = "v8-texture-cache-v2-bcn")))]
fn warm_v2(_: &Path, _: &Path) -> Result<()> {
    println!("CAV2-WARM written=0 existing=0 skipped=0 status=no-proof");
    anyhow::bail!("Texture Cache v2 is unavailable in this helper build")
}

fn main() -> Result<()> {
    std::hint::black_box(concat!("VODKA-BUILD-ID:", env!("CAV2_HELPER_BUILD_ID"), ";"));
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(args.next().context("expected inbox, limit and archive paths")?);
    if dir == Path::new("warm-v2") {
        let game = PathBuf::from(args.next().context("expected game directory")?);
        let log = PathBuf::from(args.next().context("expected previous engine log")?);
        ensure!(args.next().is_none(), "expected game directory and previous engine log only");
        return warm_v2(&game, &log);
    }
    let mode = args.next().context("expected new sample limit")?;
    if mode == "index" || mode == "client" {
        let game = PathBuf::from(args.next().context("expected game directory")?);
        ensure!(args.next().is_none(), "expected only one game directory");
        return build_index(dir, game, mode == "client");
    }
    let (dir, limit, budget) = destination(dir, &mode.to_string_lossy())?;
    let paths: Vec<_> = args.map(PathBuf::from).collect();
    collect(dir, limit, budget, &paths, None, None)
}

fn collect(
    dir: PathBuf,
    limit: usize,
    budget: usize,
    paths: &[PathBuf],
    mut manifest: Option<(&Path, &mut String)>,
    selected: Option<&Selection>,
) -> Result<()> {
    let bulk = limit == usize::MAX;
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
    let mut seen = HashMap::new();
    let (mut added, mut verified, mut eligible) = (0, 0, 0);
    for (number, path) in paths.iter().enumerate() {
        let name = if let Some((game, _)) = &manifest {
            reject_link(&path.symlink_metadata()?)?;
            relative_name(game, path)?
        } else {
            String::new()
        };
        let mut f = std::io::BufReader::new(File::open(path)?);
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
            let digest = manifest.as_ref().map(|_| blake3::hash(&bytes));
            if let Some(allowed) = selected {
                if allowed.get(&key).copied() != digest {
                    continue;
                }
            }
            if let Some(previous) = seen.insert(key, digest) {
                ensure!(previous == digest, "inconsistent duplicate sample for {key}");
                continue;
            }
            let dest = dir.join(format!("{key}.bc"));
            if dest.try_exists()? {
                reject_link(&dest.symlink_metadata()?)?;
                ensure!(dest.symlink_metadata()?.is_file() && dest.metadata()?.len() == bytes.len() as u64
                        && fs::read(&dest)? == bytes, "existing sample differs for {key}");
                verified += 1;
                if manifest.is_none() {
                    println!("verified {key} {} {}", path.display(), level.offset);
                }
            } else if limit > 0 && level.size >= 32768 {
                if used + bytes.len() > budget {
                    ensure!(!bulk, "bulk inbox size limit reached, collection incomplete");
                    continue;
                }
                publish(&dest, &bytes)?;
                used += bytes.len();
                added += 1;
                if manifest.is_none() {
                    println!("added {key} {} {}", path.display(), level.offset);
                }
            }
            if let (Some((_, rows)), Some(digest)) = (&mut manifest, digest) {
                use std::fmt::Write as _;
                writeln!(rows, "{key}\t{digest}\t{name}\t{}\t{}", level.offset, level.packed)?;
            }
        }
        if manifest.is_some() {
            let mut out = std::io::stdout().lock();
            writeln!(out, "INDEX {} {}", number + 1, paths.len())?;
            out.flush()?;
        }
    }
    eprintln!("added={added} verified={verified} eligible={eligible} unique={} inbox_bytes={used}", seen.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_portable_archive_paths() {
        let game = Path::new("game");
        assert_eq!(relative_name(game, &game.join("data/test/a.ttpf")).unwrap(), "data/test/a.ttpf");
        for bad in ["../data/a.ttpf", "data/../a.ttpf", "other/a.ttpf", "pack/a\tb.ttpf",
                    "pack/ads:stream.ttpf", "data/aux./file.ttpf"] {
            assert!(relative_name(game, &game.join(bad)).is_err());
        }
    }

    fn fixture() -> Vec<u8> {
        // A 256-square BC7 level. The zlib payload expands to 65,536 zeros.
        let mut archive = vec![0u8; 4096 + 256];
        for (offset, value) in [
            (0, u32::from_le_bytes(*b"RDS5")), (4, 3), (8, 17 * 4096),
            (24, 0x60000010), (28, (256 - 84) << 20), (32, 0x60000011), (36, 4),
            (256, u32::from_le_bytes(*b"ETPF")), (260, 0x27a), (264, 1),
            (272, 0x103fc0ff), (276, 0x1200310), (280, 1),
        ] {
            archive[offset..offset+4].copy_from_slice(&value.to_le_bytes());
        }
        archive[4096..4112].copy_from_slice(&[120,156,237,193,1,1,0,0,0,128,144,254,175,238,8,10]);
        archive[4175..4180].copy_from_slice(&[106,0,15,0,1]);
        archive
    }

    #[test]
    fn rebuilds_index_and_missing_samples_without_overwriting_corruption() -> Result<()> {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
        let base = std::env::temp_dir().join(format!("ntc-test-{}-{stamp}", std::process::id()));
        fs::create_dir(&base)?;
        let game = base.join("game");
        let root = base.join("ntc");
        let index = root.join("textures-v1.tsv");
        let run = || build_index(root.clone(), game.clone(), false);
        fs::create_dir_all(game.join("data"))?;
        fs::create_dir_all(game.join("pack/sub"))?;
        let exe = game.join("game_scarlett_master.exe");
        fs::write(&exe, b"v1")?;
        fs::write(game.join("data/a.ttpf"), fixture())?;
        fs::write(game.join("pack/sub/b.TTPF"), fixture())?;
        run()?;
        let text = fs::read_to_string(&index)?;
        assert!(!text.contains('\r'));
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], format!("ANTCINDEX1\t{}\t4000\t2.0\t35", blake3::hash(b"v1")));
        let fields: Vec<_> = lines[1].split('\t').collect();
        assert_eq!(&fields[2..], &["data/a.ttpf", "4096", "84"]);
        let bc = root.join("bulk/incoming").join(format!("{}.bc", fields[0]));
        let expected = fs::read(&bc)?;
        let requested = root.join("requested-v1.bin");
        fs::write(&requested, [0; 64])?;
        assert!(build_index(root.clone(), game.clone(), true).is_err());
        let mut pair = blake3::Hash::from_hex(fields[0])?.as_bytes().to_vec();
        pair.extend_from_slice(blake3::Hash::from_hex(fields[1])?.as_bytes());
        fs::write(&requested, &pair)?;
        build_index(root.clone(), game.clone(), true)?;
        assert_eq!(fs::read_to_string(&index)?, text);
        fs::write(&requested, [0; 128])?;
        assert!(selection(&requested).is_err());
        assert_eq!(fields[1], blake3::hash(&expected).to_string());
        fs::remove_file(&bc)?;
        fs::write(&index, b"invalid")?;
        run()?;
        assert_eq!(fs::read(&bc)?, expected);
        assert_eq!(fs::read_to_string(&index)?, text);
        fs::write(&exe, b"v2")?;
        fs::remove_file(game.join("data/a.ttpf"))?;
        run()?;
        let rebuilt = fs::read_to_string(&index)?;
        assert!(rebuilt.starts_with(&index_header(&game)?));
        assert!(rebuilt.contains("\tpack/sub/b.TTPF\t"));
        fs::write(&bc, b"damaged")?;
        assert!(run().is_err());
        assert_eq!(fs::read(&bc)?, b"damaged");
        assert_eq!(fs::read_to_string(index)?, rebuilt);
        fs::remove_dir_all(&base)?;
        Ok(())
    }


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
