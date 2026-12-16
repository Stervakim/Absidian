//! NTC source coverage. Count ETPF records, not mip files, training jobs or
//! cache hits. Only this worker touches disk; present receives two integers.
use super::archive_table::{self, reject_link};
use anyhow::{Result, ensure};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SNAPSHOT: &str = "coverage-v1.json";
const HEADER: u64 = 48;
const RECORD: usize = 72;
const MAGIC: &[u8; 16] = b"larp dstorage\0\0\0";

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Counts {
    total: u32,
    covered: u32,
    complete: u32,
    archives: u32,
}

impl Counts {
    fn json(self) -> String {
        format!(
            "{{\"version\":1,\"total\":{},\"covered\":{},\"complete\":{},\"archives\":{}}}\n",
            self.total, self.covered, self.complete, self.archives
        )
    }
    fn publish(self, root: &Path) -> Result<()> {
        fs::create_dir_all(root)?;
        reject_link(&root.symlink_metadata()?)?;
        let temp = root.join(format!(".coverage-{}.tmp", std::process::id()));
        let mut out = File::create_new(&temp)?;
        let result = (|| {
            out.write_all(self.json().as_bytes())?;
            drop(out);
            fs::rename(&temp, root.join(SNAPSHOT))
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        Ok(result?)
    }
}

struct Block {
    offset: u64,
    packed: u32,
    texture: u32,
    codec: u32,
}
struct Archive {
    blocks: Vec<Block>,
    seen: Vec<bool>,
}
#[derive(Default)]
struct Catalog {
    counts: Counts,
    files: Vec<Archive>,
    // The title path hash, size and NT write time from dstorage::store::Key.
    dst: HashMap<(u64, u64, u64), usize>,
    remaining: Vec<u32>,
    // Each collected texture loses its "first observation" flag only once.
    seen: Vec<bool>,
}

fn fnv(name: &str) -> u64 {
    name.as_bytes().iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl Catalog {
    fn load(game: &Path, root: &Path, hash: &str) -> Result<Self> {
        let mut cat = Self::default();
        let mut names = HashMap::new();
        for path in archive_table::discover(game)? {
            let name = archive_table::relative_name(game, &path)?.to_lowercase();
            let file = File::open(&path)?;
            let info = file.metadata()?;
            let table = archive_table::read(&mut BufReader::new(file))?;
            let id = cat.files.len();
            ensure!(
                names.insert(name.clone(), id).is_none(),
                "ambiguous archive"
            );
            let title = name.replace('/', "\\");
            for path in [
                format!("g:\\.\\{title}"),
                format!("g:\\{title}"),
                title,
                name,
            ] {
                let key = (fnv(&path), info.file_size(), info.last_write_time());
                ensure!(
                    cat.dst.insert(key, id).is_none_or(|old| old == id),
                    "ambiguous cache key"
                );
            }
            cat.add(table)?;
        }
        cat.seed(root, hash, &names)?;
        Ok(cat)
    }
    fn add(&mut self, table: archive_table::Table) -> Result<()> {
        let archive_table::Table { chunks, records } = table;
        let mut blocks = Vec::with_capacity(chunks.len() - 1);
        for (i, &(first, ..)) in records.iter().enumerate() {
            let end = records.get(i + 1).map_or(chunks.len() - 1, |r| r.0);
            let texture = u32::try_from(self.remaining.len())?;
            self.remaining.push(u32::try_from(end - first)?);
            self.seen.push(false);
            for j in first..end {
                let c = &chunks[j];
                let packed = u32::try_from(chunks[j + 1].offset - c.offset - c.pad)?;
                blocks.push(Block {
                    offset: c.offset,
                    packed,
                    texture,
                    codec: c.codec,
                });
            }
        }
        self.files.push(Archive {
            seen: vec![false; blocks.len()],
            blocks,
        });
        self.counts.total = u32::try_from(self.remaining.len())?;
        self.counts.archives = u32::try_from(self.files.len())?;
        Ok(())
    }
    fn mark(&mut self, file: usize, offset: u64, packed: u32, codec: Option<u32>) {
        let a = &mut self.files[file];
        let Ok(i) = a.blocks.binary_search_by_key(&offset, |b| b.offset) else {
            return;
        };
        if a.blocks[i].packed != packed
            || a.seen[i]
            || codec.is_some_and(|id| id != a.blocks[i].codec)
        {
            return;
        }
        a.seen[i] = true;
        let id = a.blocks[i].texture as usize;
        if !self.seen[id] {
            self.seen[id] = true;
            self.counts.covered += 1;
        }
        self.remaining[id] -= 1;
        if self.remaining[id] == 0 {
            self.counts.complete += 1;
        }
    }
    // Never open paths supplied by an index. Match against the game's own
    // table and the actual local inbox, excluding stale or foreign manifests.
    fn seed(&mut self, root: &Path, hash: &str, names: &HashMap<String, usize>) -> Result<()> {
        let path = root.join("textures-v1.tsv");
        let dir = root.join("bulk/incoming");
        if !path.is_file() || !dir.is_dir() {
            return Ok(());
        }
        reject_link(&path.symlink_metadata()?)?;
        reject_link(&dir.symlink_metadata()?)?;
        let mut lines = BufReader::new(File::open(path)?.take(256 << 20)).lines();
        let Some(header) = lines.next().transpose()? else {
            return Ok(());
        };
        if header.split('\t').take(2).ne(["ANTCINDEX1", hash]) {
            return Ok(());
        }
        let mut keys = HashSet::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            if let Some(key) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".bc"))
                && let Ok(id) = blake3::Hash::from_hex(key)
            {
                keys.insert(id);
            }
        }
        for row in lines {
            let row = row?;
            let mut fields = row.split('\t');
            let (Some(key), Some(digest), Some(name), Some(at), Some(size), None) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) else {
                continue;
            };
            if let (Ok(key), Ok(_), Some(&id), Ok(off), Ok(n)) = (
                blake3::Hash::from_hex(key),
                blake3::Hash::from_hex(digest),
                names.get(&name.to_lowercase()),
                at.parse(),
                size.parse(),
            ) && keys.contains(&key)
            {
                self.mark(id, off, n, None);
            }
        }
        Ok(())
    }
    // This counts indexed source coverage only. As in the game's startup
    // scan, verify the record CRC and file bounds without reading GB of data.
    fn record(&mut self, row: &[u8; RECORD], data_len: u64) {
        let small = |i: usize| u32::from_le_bytes(row[i..i + 4].try_into().unwrap());
        let big = |i: usize| u64::from_le_bytes(row[i..i + 8].try_into().unwrap());
        if zlib_rs::crc32::crc32(0, &row[..68]) != small(68) {
            return;
        }
        let pos = big(48);
        let size = small(60);
        let name = small(56);
        if pos < HEADER
            || !(1..=2048).contains(&name)
            || size == 0
            || size != small(40)
            || pos.saturating_add(56 + u64::from(name) + u64::from(size)) > data_len
            // The low flag is ZLIB. Bits 1..4 identify the BC format,
            // including BC6. Verify it against the actual RDS5 entry.
            || !(1..=7).contains(&(small(44) >> 1))
        {
            return;
        }
        if let Some(&id) = self.dst.get(&(big(0), big(8), big(16))) {
            self.mark(id, big(24), small(32), Some(small(44) >> 1));
        }
    }
}

// The writer appends only complete records. Leave a torn tail for the next poll.
// A reset invalidates all cache-derived counts; reload the static seed as well.
#[derive(Default)]
struct Tail {
    header: Option<[u8; 48]>,
    cursor: u64,
}

impl Tail {
    fn poll(&mut self, ds: &Path, catalog: &mut Catalog) -> Result<()> {
        let path = ds.join("index.bin");
        let data = ds.join("data.bin");
        if !path.try_exists()? || !data.try_exists()? {
            ensure!(self.header.is_none(), "DirectStorage cache reset");
            return Ok(());
        }
        let mut f = File::open(path)?;
        let mut data = File::open(data)?;
        let len = f.metadata()?.len();
        let data_len = data.metadata()?.len();
        ensure!(
            len >= HEADER && data_len >= HEADER && len >= self.cursor,
            "incomplete DirectStorage header"
        );
        if self.cursor == len {
            return Ok(());
        }
        let mut header = [0; 48];
        let mut other = [0; 48];
        f.read_exact(&mut header)?;
        data.read_exact(&mut other)?;
        ensure!(
            &header[..16] == MAGIC && header == other && self.header.is_none_or(|h| h == header),
            "DirectStorage index changed"
        );
        self.header = Some(header);
        self.cursor = self.cursor.max(HEADER);
        f.seek(SeekFrom::Start(self.cursor))?;
        let mut buf = vec![0u8; RECORD * 1024];
        while len - self.cursor >= RECORD as u64 {
            let count = ((len - self.cursor) / RECORD as u64).min(1024) as usize;
            let block = &mut buf[..count * RECORD];
            f.read_exact(block)?;
            for row in block.chunks_exact(RECORD) {
                catalog.record(row.try_into().unwrap(), data_len);
            }
            self.cursor += block.len() as u64;
        }
        Ok(())
    }
}

/// One-shot refresh for diagnostics. No training, GPU or game process needed.
pub fn refresh(game: &Path, ds: &Path) -> Result<()> {
    let root = super::root()?;
    let mut hash = blake3::Hasher::new();
    hash.update_reader(File::open(game.join("game_scarlett_master.exe"))?)?;
    let mut cat = Catalog::load(game, &root, &hash.finalize().to_hex())?;
    Tail::default().poll(ds, &mut cat)?;
    cat.counts.publish(&root)?;
    print!("{}", cat.counts.json());
    Ok(())
}

fn requested(hud: Option<&str>, mode: Option<&str>) -> Option<bool> {
    match hud {
        Some("1") => Some(true),
        Some("0") => Some(false),
        None if matches!(mode, Some("on" | "collect")) => Some(true),
        _ => None,
    }
}

pub fn start(game: PathBuf, ds: PathBuf, hash: String) {
    let Some(show) = requested(
        std::env::var("ABSIDIAN_NTC_HUD").ok().as_deref(),
        std::env::var("ABSIDIAN_NTC").ok().as_deref(),
    ) else {
        return;
    };
    let Ok(root) = super::root() else { return };
    let worker = std::thread::Builder::new()
        .name("ntc-coverage".into())
        .spawn(move || {
            let mut warned = false;
            loop {
                let mut catalog = match Catalog::load(&game, &root, &hash) {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::warn!(%e,"NTC coverage: unavailable");
                        return;
                    }
                };
                let mut tail = Tail::default();
                let mut previous = None;
                loop {
                    if let Err(e) = tail.poll(&ds, &mut catalog) {
                        if !warned {
                            tracing::warn!(%e,"NTC coverage: cache unavailable, retrying");
                            warned = true;
                        }
                        if show {
                            crate::overlay::hide_ntc_coverage();
                        }
                        std::thread::sleep(Duration::from_secs(10));
                        break;
                    }
                    let counts = catalog.counts;
                    if previous != Some(counts) {
                        if show {
                            crate::overlay::show_ntc_coverage(counts.covered, counts.total);
                        }
                        if previous.is_none() {
                            tracing::info!(
                                covered = counts.covered,
                                total = counts.total,
                                complete = counts.complete,
                                show,
                                "NTC coverage: archive textures"
                            );
                        }
                        match counts.publish(&root) {
                            Ok(()) => {
                                previous = Some(counts);
                                warned = false;
                            }
                            Err(e) if !warned => {
                                tracing::warn!(%e,"NTC coverage: could not publish snapshot");
                                warned = true;
                            }
                            Err(_) => {}
                        }
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        });
    if let Err(e) = worker {
        tracing::warn!(%e,"NTC coverage: worker unavailable");
    }
}

#[cfg(test)]
#[path = "coverage_tests.rs"]
mod tests;
