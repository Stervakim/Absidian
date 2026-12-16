//! RDS5/ETPF metadata shared by the archive extractor and the NTC coverage worker.
use anyhow::{Context, Result, ensure};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

fn word(f: &mut impl Read) -> Result<u32> {
    let mut bytes = [0; 4];
    f.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

pub struct Chunk {
    pub offset: u64,
    pub page: u32,
    pub pad: u64,
    pub codec: u32,
}

pub struct Table {
    pub chunks: Vec<Chunk>,
    pub records: Vec<(usize, u32, u32, u32, u32)>,
}
pub fn read(f: &mut (impl Read + Seek)) -> Result<Table> {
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
        ensure!(
            pair[0].page < pair[1].page && pair[0].offset + pair[0].pad < pair[1].offset,
            "invalid chunk bounds"
        );
    }
    let base = (24 + u64::from(n - 1) * 8).next_multiple_of(256);
    f.seek(SeekFrom::Start(base))?;
    ensure!(
        word(f)? == u32::from_le_bytes(*b"ETPF") && word(f)? == 0x27a,
        "unsupported table"
    );
    let count = word(f)?;
    word(f)?;
    ensure!(
        count > 0 && count < n && base + 16 + u64::from(count) * 16 <= chunks[0].offset,
        "invalid texture table"
    );
    let mut records = Vec::new();
    for _ in 0..count {
        let (x, y, z, t) = (word(f)?, word(f)?, word(f)?, word(f)?);
        let start = chunks
            .binary_search_by_key(&(z & 0x1fffff), |c| c.page)
            .map_err(|_| anyhow::anyhow!("unknown texture start"))?;
        ensure!(start < chunks.len() - 1);
        records.push((start, x, y, z, t));
    }
    records.sort_unstable();
    ensure!(
        records.windows(2).all(|p| p[0].0 < p[1].0),
        "duplicate start page"
    );
    Ok(Table { chunks, records })
}

pub fn reject_link(meta: &fs::Metadata) -> Result<()> {
    ensure!(!meta.is_symlink(), "symlink not permitted");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "reparse point not permitted"
        );
    }
    Ok(())
}

pub fn relative_name(game: &Path, path: &Path) -> Result<String> {
    let relative = path.strip_prefix(game)?;
    let mut parts = Vec::new();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            anyhow::bail!("invalid archive path");
        };
        let name = name.to_str().context("non-UTF8 archive path")?;
        ensure!(
            !name
                .chars()
                .any(|c| c.is_control() || r#":\/<>|?*""#.contains(c))
                && !name.ends_with(['.', ' ']),
            "unsafe archive name"
        );
        parts.push(name);
    }
    ensure!(
        parts.len() >= 2 && matches!(parts[0], "data" | "pack"),
        "archive outside data/pack"
    );
    Ok(parts.join("/"))
}

pub fn discover(game: &Path) -> Result<Vec<PathBuf>> {
    let mut dirs = vec![game.join("data"), game.join("pack")];
    let mut files = Vec::new();
    while let Some(dir) = dirs.pop() {
        let meta = dir.symlink_metadata()?;
        reject_link(&meta)?;
        ensure!(meta.is_dir(), "invalid archive directory");
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            let meta = path.symlink_metadata()?;
            reject_link(&meta)?;
            if meta.is_dir() {
                dirs.push(path);
            } else if path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("ttpf"))
            {
                ensure!(meta.is_file(), "invalid archive");
                relative_name(game, &path)?;
                files.push(path);
            }
        }
    }
    files.sort();
    ensure!(!files.is_empty(), "no TTPF archives in data/pack");
    Ok(files)
}
