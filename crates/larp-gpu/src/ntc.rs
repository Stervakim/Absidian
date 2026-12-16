//! RTXNTC inference on load. The game's render thread never starts a process,
//! waits for a decode, opens a file or reads back mapped upload memory.
//! A pack is local, trusted input produced by tools/ntc/pack.py.
use anyhow::{Context, Result, ensure};

mod archive_table;
pub mod coverage;
mod indexed;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const MIB: usize = 1 << 20;
// Capture and playback have separate budgets. Never launch thousands of
// decoders during Play, even if the user collected a large reference set.
const PRELOAD_LIMIT: usize = 64;
const SESSION_LIMIT: usize = 1024;
const MIN_CAPTURE: usize = 32 * 1024;
const INBOX_BYTES: usize = 512 * MIB;
const INDEX_LIMIT: usize = 16_384;
const RESIDENT: usize = 64 * MIB;
type Key = blake3::Hash;
type Blocks = Arc<[u8]>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    format: i32,
    width: u32,
    height: u32,
}
impl Shape {
    fn bc(self) -> Option<(&'static str, u32, usize)> {
        Some(match self.format {
            70..=72 => ("bc1", 71, 8),
            76..=78 => ("bc3", 77, 16),
            79..=80 => ("bc4", 80, 8),
            82..=83 => ("bc5", 83, 16),
            97..=99 => ("bc7", 98, 16),
            _ => return None,
        })
    }
    fn len(self) -> Option<usize> {
        if ![self.width, self.height]
            .iter()
            .all(|n| (128..=4096).contains(n))
        {
            return None;
        }
        let size =
            self.width.div_ceil(4) as usize * self.height.div_ceil(4) as usize * self.bc()?.2;
        (size <= 4 * MIB).then_some(size)
    }
    fn key(self, source: &[u8], layout: &[u64]) -> Key {
        let mut h = blake3::Hasher::new();
        h.update(b"Absidian/BCn/1");
        h.update(&self.format.to_le_bytes())
            .update(&self.width.to_le_bytes())
            .update(&self.height.to_le_bytes());
        h.update(&(layout.len() as u64).to_le_bytes());
        for v in layout {
            h.update(&v.to_le_bytes());
        }
        h.update(source).finalize()
    }
}
struct Sample {
    key: Key,
    shape: Shape,
    data: Vec<u8>,
}
struct CaptureBudget {
    known: HashSet<Key>,
    added: usize,
    bytes: usize,
}
impl CaptureBudget {
    fn from_dir(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let mut budget = Self { known: HashSet::new(), added: 0, bytes: 0 };
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("bc") {
                continue;
            }
            if !entry.file_type()?.is_file() {
                continue;
            }
            budget.bytes = budget.bytes.saturating_add(entry.metadata()?.len() as usize);
            if let Some(key) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| Key::from_hex(s).ok()) {
                budget.known.insert(key);
            }
            if budget.bytes >= INBOX_BYTES || budget.known.len() >= INDEX_LIMIT {
                budget.bytes = INBOX_BYTES;
                break;
            }
        }
        Ok(budget)
    }
    fn room(&self, len: usize) -> bool {
        len >= MIN_CAPTURE && self.added < SESSION_LIMIT
            && self.bytes.saturating_add(len).saturating_add(128) <= INBOX_BYTES
    }
}
type PendingSample = Box<dyn FnOnce() -> Option<Sample> + Send>;
struct Capture {
    tx: mpsc::SyncSender<PendingSample>,
    budget: Mutex<CaptureBudget>,
}
impl Capture {
    fn enqueue(&self, shape: Shape, len: usize, source: &[u8], layout_id: &[u64],
        lookup_key: Option<Key>, job: impl FnOnce(Key) -> PendingSample) {
        if len < MIN_CAPTURE { return; }
        let Ok(mut budget) = self.budget.try_lock() else { return };
        if !budget.room(len) { return; }
        let key = lookup_key.unwrap_or_else(|| shape.key(source, layout_id));
        if budget.known.contains(&key) { return; }
        // Never block a streaming worker on disk, detiling, or a full queue.
        // Reserve only accepted work. A busy queue can retry on another read.
        if self.tx.try_send(job(key)).is_ok() {
            budget.known.insert(key);
            budget.added += 1;
            budget.bytes += len + 128;
            if budget.added == SESSION_LIMIT || !budget.room(MIN_CAPTURE) {
                tracing::info!(queued=budget.added, reserved=budget.bytes, "NTC: collection limit reached");
            }
        }
    }
}
struct Ready {
    shape: Shape,
    blocks: Blocks,
}
type Table = HashMap<Key, Ready>;
enum Mode {
    Off,
    Collect(Capture),
    On(Option<Capture>),
    Indexed,
}
static MODE: OnceLock<Mode> = OnceLock::new();
static READY: OnceLock<Table> = OnceLock::new();
static REQUESTS: AtomicU64 = AtomicU64::new(0);
static WRITTEN: AtomicU64 = AtomicU64::new(0);
static EXISTING: AtomicU64 = AtomicU64::new(0);
static MATCHES: AtomicU64 = AtomicU64::new(0);
static PUBLISHED: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);
static LAST: AtomicU64 = AtomicU64::new(u64::MAX);

fn root() -> Result<PathBuf> {
    Ok(std::env::current_exe()?
        .parent()
        .context("missing engine directory")?
        .join("ntc"))
}
fn save_sample(base: &Path, s: Sample) -> Result<bool> {
    let dir = base.join("incoming");
    fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("{}.bc", s.key));
    let Shape {
        format,
        width,
        height,
    } = s.shape;
    let header = format!(
        "ABCN1 {format} {width} {height} {}\n",
        blake3::hash(&s.data)
    );
    if dest.exists() {
        let bytes = read(&dest, header.len() + s.data.len())?;
        ensure!(
            bytes.strip_prefix(header.as_bytes()) == Some(s.data.as_slice()),
            "existing sample differs"
        );
        return Ok(false);
    }
    let temp = dest.with_extension(format!("tmp-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)?;
    file.write_all(header.as_bytes())?;
    file.write_all(&s.data)?;
    file.flush()?;
    drop(file);
    fs::rename(temp, dest)?;
    Ok(true)
}
fn collector(base: PathBuf, diagnostic: bool) -> Result<Capture> {
    let budget = if diagnostic {
        // The check intentionally re-reads an existing fixture to compare it.
        CaptureBudget { known: HashSet::new(), added: 0, bytes: 0 }
    } else {
        CaptureBudget::from_dir(&base.join("incoming"))?
    };
    let (tx, rx) = mpsc::sync_channel::<PendingSample>(4);
    thread::Builder::new().name("ntc-collect".into()).spawn(move || {
        for job in rx {
            let result = job().context("invalid tiled capture").and_then(|s| save_sample(&base, s));
            match result {
                Ok(true) => { WRITTEN.fetch_add(1, Relaxed); }
                Ok(false) => { EXISTING.fetch_add(1, Relaxed); }
                Err(e) => {
                    FAILED.fetch_add(1, Relaxed);
                    tracing::warn!(%e,"NTC sample write failed");
                }
            }
        }
    })?;
    tracing::info!(known=budget.known.len(), incoming_bytes=budget.bytes,
        max_new=SESSION_LIMIT, min_bytes=MIN_CAPTURE, "NTC: background collection enabled");
    Ok(Capture { tx, budget: Mutex::new(budget) })
}
fn start(setting: &str, diagnostic: bool) -> Result<Mode> {
    match setting {
        "collect" => Ok(Mode::Collect(collector(root()?, diagnostic)?)),
        "on" => {
            let base = root()?;
            if std::env::var("ABSIDIAN_NTC_INDEXED").as_deref() == Ok("1") {
                thread::Builder::new().name("ntc-index".into()).spawn(move || {
                    if let Err(e) = indexed::worker(&base) {
                        FAILED.fetch_add(1, Relaxed);
                        tracing::warn!(error=%format!("{e:#}"), "NTC: index unavailable, retaining original");
                        let _ = READY.set(Table::new());
                    }
                })?;
                return Ok(Mode::Indexed);
            }
            let collect = if !diagnostic && base.join("collect-on.flag").is_file() {
                match collector(base.clone(), false) {
                    Ok(c) => Some(c),
                    Err(e) => {
                        tracing::warn!(%e, "NTC: collection unavailable, continuing playback");
                        None
                    }
                }
            } else {
                None
            };
            thread::Builder::new().name("ntc-decode".into()).spawn(move || {
                let started = Instant::now();
                let table = sdk(&base).and_then(|cli| preload(&base, &cli, None)).unwrap_or_else(|e| {
                    FAILED.fetch_add(1, Relaxed);
                    tracing::warn!(error=%format!("{e:#}"),"NTC: unavailable, retaining original BCn");
                    Table::new()
                });
                tracing::info!(ready=table.len(), elapsed_ms=started.elapsed().as_millis() as u64, "NTC: preload complete");
                let _ = READY.set(table);
            })?;
            Ok(Mode::On(collect))
        }
        _ => Ok(Mode::Off),
    }
}
pub fn initialize() {
    MODE.get_or_init(|| {
        start(&std::env::var("ABSIDIAN_NTC").unwrap_or_default(), false).unwrap_or_else(|e| {
            tracing::warn!(%e,"NTC disabled");
            Mode::Off
        })
    });
}
pub(crate) fn enabled() -> bool {
    matches!(MODE.get(), Some(Mode::Collect(_) | Mode::On(_) | Mode::Indexed))
}
fn lookup_or_collect(
    mode: &Mode, table: Option<&Table>, shape: Shape, source: &[u8], layout_id: &[u64],
    make_job: impl FnOnce(Key, usize) -> PendingSample,
) -> Option<Blocks> {
    let size = shape.len()?;
    if source.len() < size || source.len() > 8 * MIB { return None; }
    let mut lookup_key = None;
    let capture = match mode {
        Mode::Off => return None,
        Mode::Collect(c) => c,
        Mode::Indexed => return indexed::lookup(table, shape, size, source, layout_id, make_job),
        Mode::On(c) => {
            if let Some(table) = table && table.values().any(|entry| entry.shape == shape) {
                let key = shape.key(source, layout_id);
                if let Some(entry) = table.get(&key)
                    && entry.shape == shape && entry.blocks.len() == size
                {
                    return Some(entry.blocks.clone());
                }
                lookup_key = Some(key);
            }
            c.as_ref()?
        }
    };
    capture.enqueue(shape, size, source, layout_id, lookup_key, |key| make_job(key, size));
    None
}

pub(crate) fn request<D>(
    format: i32, width: u32, height: u32, source: &[u8], layout_id: &[u64],
    prepare: impl FnOnce() -> D,
) -> Option<Blocks>
where D: FnOnce(&[u8], &mut [u8]) -> bool + Send + 'static {
    let shape = Shape { format, width, height };
    REQUESTS.fetch_add(1, Relaxed);
    let result = lookup_or_collect(MODE.get()?, READY.get(), shape, source, layout_id, |key, len| {
        let detile = prepare();
        let owned = source.to_vec();
        Box::new(move || {
            let mut data = vec![0; len];
            if !detile(&owned, &mut data) { return None; }
            Some(Sample {key, shape, data})
        })
    });
    if result.is_some() { MATCHES.fetch_add(1, Relaxed); }
    result
}
pub(crate) fn published(bytes: usize) {
    PUBLISHED.fetch_add(1, Relaxed);
    BYTES.fetch_add(bytes as u64, Relaxed);
}
pub(crate) fn report() {
    if !enabled() {
        return;
    }
    let requested = REQUESTS.load(Relaxed);
    let matched = MATCHES.load(Relaxed);
    let published = PUBLISHED.load(Relaxed);
    let errors = FAILED.load(Relaxed);
    let captured = WRITTEN.load(Relaxed);
    let version = requested + published + captured + errors;
    if LAST.swap(version, Relaxed) == version {
        return;
    }
    tracing::info!(
        requested,
        matched,
        published,
        captured,
        errors,
        original = requested.saturating_sub(matched),
        bytes = BYTES.load(Relaxed),
        ready = READY.get().map_or(0, Table::len),
        "NTC: cumulative streamed mip statistics"
    );
}

struct Meta {
    shape: Shape,
    compressed: Key,
    decoded: Key,
}
fn parse(s: &str) -> Result<Meta> {
    let f: Vec<_> = s.split_ascii_whitespace().collect();
    ensure!(f.len() == 7 && f[0] == "ANTC1", "invalid manifest");
    let shape = Shape {
        format: f[1].parse()?,
        width: f[2].parse()?,
        height: f[3].parse()?,
    };
    ensure!(shape.len().is_some(), "unsupported shape");
    ensure!(
        (35.0..=100.0).contains(&f[6].parse::<f64>()?),
        "PSNR below threshold"
    );
    Ok(Meta {
        shape,
        compressed: Key::from_hex(f[4])?,
        decoded: Key::from_hex(f[5])?,
    })
}
fn read(path: &Path, max: usize) -> Result<Vec<u8>> {
    let f = File::open(path)?;
    let len = f.metadata()?.len();
    ensure!(len > 0 && len <= max as u64, "file outside size limit");
    let mut bytes = Vec::with_capacity(len as usize);
    f.take(len + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == len, "changed during read");
    Ok(bytes)
}
fn dds<'a>(meta: &Meta, bytes: &'a [u8]) -> Result<&'a [u8]> {
    let shape = meta.shape;
    ensure!(
        bytes.len() == 148 + shape.len().context("shape")?,
        "bad DDS payload length"
    );
    let u = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    ensure!(
        &bytes[..4] == b"DDS " && u(4) == 124 && u(76) == 32 && &bytes[84..88] == b"DX10",
        "bad DDS header"
    );
    ensure!(
        u(12) == shape.height
            && u(16) == shape.width
            && u(24) == 1
            && u(28) == 1
            && u(132) == 3
            && u(136) == 0
            && u(140) == 1,
        "unexpected surface geometry"
    );
    let (_, dxgi, _) = shape.bc().context("unsupported BC")?;
    ensure!(
        u(128) == dxgi || (matches!(dxgi, 71 | 77 | 98) && u(128) == dxgi + 1),
        "unexpected BC type"
    );
    let payload = &bytes[148..];
    ensure!(
        blake3::hash(payload) == meta.decoded,
        "transcode differs from validated output"
    );
    Ok(payload)
}

fn sdk(base: &Path) -> Result<PathBuf> {
    let sdk = base.join("sdk");
    // BLAKE3 of the Windows x64 0.10.1 beta release. Never take a command
    // path from a texture, a manifest or PATH.
    for (name, digest) in [
        (
            "ntc-cli.exe",
            "563ecb2b81adf54373bcad646f83cd86f6383d5af0a867e0c49f440e42e4c829",
        ),
        (
            "libntc.dll",
            "40d592b4648a695fa8d0484278eb1d0e1563879bfe768143fe41d79724607c1e",
        ),
        (
            "dstorage.dll",
            "ffd0cb79c13e9e945e02419abc64890b5607f22e41aa36b53e5150bdad1bc790",
        ),
        (
            "dstoragecore.dll",
            "b1a2ad9079e43f1ca140a38b646b9228449d6fcb93e65976e20f49f4e7519231",
        ),
    ] {
        ensure!(
            blake3::hash(&read(&sdk.join(name), 16 * MIB)?) == Key::from_hex(digest)?,
            "unexpected SDK {name}"
        );
    }
    Ok(sdk.join("ntc-cli.exe"))
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        for name in ["source.ntc", "surface.dds"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}
fn decode(cli: &Path, base: &Path, dir: &Path, key: Key, meta: &Meta) -> Result<Blocks> {
    let src = read(&dir.join(format!("{key}.ntc")), 8 * MIB)?;
    ensure!(blake3::hash(&src) == meta.compressed, "corrupt NTC");
    let dir = base.join(format!("tmp-{}-{key}", std::process::id()));
    fs::create_dir(&dir)?;
    let tmp = Scratch(dir);
    let input = tmp.0.join("source.ntc");
    fs::write(&input, &src)?;
    let mut cmd = Command::new(cli);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .current_dir(cli.parent().context("SDK folder")?)
        .args(["--vk", "--no-coopVec", "--no-dithering", "--loadCompressed"])
        .arg(input)
        .args([
            "--bcFormat",
            meta.shape.bc().context("format")?.0,
            "--saveImages",
        ])
        .arg(&tmp.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let t = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                ensure!(status.success(), "NTC process {status}");
                break;
            }
            Ok(None) if t.elapsed() < Duration::from_secs(12) => {
                thread::sleep(Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("NTC process exceeded deadline");
            }
        }
    }
    let bytes = read(&tmp.0.join("surface.dds"), 4 * MIB + 148)?;
    let result = dds(meta, &bytes)?;
    tracing::info!(%key,ntc_bytes=src.len(),bcn_bytes=result.len(),decode_ms=t.elapsed().as_millis() as u64,"NTC: validated GPU decode");
    Ok(Arc::from(result))
}
fn preload(base: &Path, cli: &Path, indexed: Option<&indexed::Demand>) -> Result<Table> {
    let dir = base.join("pack");
    let mut items = Vec::new();
    for entry in fs::read_dir(&dir)
        .context("no prepared NTC pack")?
        .take(4096)
    {
        let path = entry?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("meta") {
            continue;
        }
        if let Some(key) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| Key::from_hex(s).ok())
        {
            if indexed.is_none_or(|d| d.allows(key)) {
                items.push((path, key));
            }
        }
    }
    ensure!(indexed.is_some() || !items.is_empty(), "no NTC entries");
    items.sort_by(|a, b| a.0.cmp(&b.0));
    let mut table = Table::new();
    let mut used = 0;
    let start = Instant::now();
    for (path, key) in items.into_iter().take(PRELOAD_LIMIT) {
        if start.elapsed() > Duration::from_secs(60) {
            tracing::warn!("NTC: preload time limit");
            break;
        }
        let result = (|| -> Result<()> {
            let meta = parse(std::str::from_utf8(&read(&path, 512)?)?)?;
            let size = meta.shape.len().context("bad shape")?;
            if used + size > RESIDENT {
                return Ok(());
            }
            let blocks = decode(cli, base, &dir, key, &meta)?;
            table.insert(
                key,
                Ready {
                    shape: meta.shape,
                    blocks,
                },
            );
            used += size;
            Ok(())
        })();
        if let Err(e) = result {
            if let Some(d) = indexed { d.repair(base, key); }
            FAILED.fetch_add(1, Relaxed);
            tracing::warn!(%key,error=%format!("{e:#}"),"NTC: rejected entry, retaining original");
        }
    }
    Ok(table)
}

/// A diagnostic run gets a fresh process just like a real play session.
pub fn exercise(collect: bool) -> Result<()> {
    let mode = start(if collect { "collect" } else { "on" }, true)?;
    MODE.set(mode)
        .map_err(|_| anyhow::anyhow!("NTC already initialized"))?;
    let t = Instant::now();
    if !collect {
        while READY.get().is_none() {
            ensure!(
                t.elapsed() < Duration::from_secs(80),
                "NTC startup timed out"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
    crate::mips::ntc_fixture(collect)?;
    if collect {
        while WRITTEN.load(Relaxed) == 0
            && EXISTING.load(Relaxed) == 0
            && FAILED.load(Relaxed) == 0
            && t.elapsed() < Duration::from_secs(4)
        {
            thread::sleep(Duration::from_millis(10));
        }
        ensure!(
            WRITTEN.load(Relaxed) + EXISTING.load(Relaxed) == 1,
            "sample was not written or verified"
        );
    }
    report();
    println!(
        "NTC check passed: captured={} existing={} published={} bytes={} elapsed_ms={}",
        WRITTEN.load(Relaxed),
        EXISTING.load(Relaxed),
        PUBLISHED.load(Relaxed),
        BYTES.load(Relaxed),
        t.elapsed().as_millis()
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_includes_layout_size_and_color_space() {
        let a = Shape {
            format: 71,
            width: 512,
            height: 512,
        };
        let k = a.key(b"abc", &[9, 2]);
        assert_ne!(k, a.key(b"abc", &[2, 9]));
        assert_ne!(k, a.key(b"abd", &[9, 2]));
        assert_ne!(k, Shape { format: 72, ..a }.key(b"abc", &[9, 2]));
        assert_ne!(k, Shape { width: 128, ..a }.key(b"abc", &[9, 2]));
        for shape in [
            Shape { format: 81, ..a },
            Shape { width: 0, ..a },
            Shape {
                width: 4096,
                height: 4096,
                ..a
            },
        ] {
            assert!(shape.len().is_none());
        }
    }
    #[test]
    fn bad_metadata_never_reaches_decoder() {
        let h = blake3::hash(b"payload");
        for bad in [
            "ANTC2 71 512 512",
            "ANTC1 999 512 512",
            "ANTC1 71 0 512",
            "ANTC1 71 512 4294967296",
        ] {
            assert!(parse(&format!("{bad} {h} {h} 45")).is_err());
        }
        for bad in ["34.999", "NaN", "inf", "101", "38 extra"] {
            assert!(parse(&format!("ANTC1 71 512 512 {h} {h} {bad}")).is_err());
        }
        assert!(parse(&format!("ANTC1 71 512 512 {h} {h} 35")).is_ok());
    }
    #[test]
    fn only_the_validated_bcn_can_be_used() {
        let mut b = vec![0u8; 148 + 8192];
        b[0..4].copy_from_slice(b"DDS ");
        b[84..88].copy_from_slice(b"DX10");
        for (off, v) in [
            (4, 124u32),
            (12, 128),
            (16, 128),
            (24, 1),
            (28, 1),
            (76, 32),
            (128, 71),
            (132, 3),
            (140, 1),
        ] {
            b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
        let h = blake3::hash(&b[148..]);
        let m = parse(&format!("ANTC1 71 128 128 {h} {h} 40")).unwrap();
        assert_eq!(dds(&m, &b).unwrap().len(), 8192);
        for at in [0, 4, 12, 16, 24, 28, 76, 84, 128, 132, 136, 140, 148] {
            b[at] ^= 4;
            assert!(dds(&m, &b).is_err());
            b[at] ^= 4;
        }
        assert!(dds(&m, &b[..147]).is_err());
    }

    fn capture_limits() -> (Mode, mpsc::Receiver<PendingSample>) {
        let (tx, rx) = mpsc::sync_channel(1);
        let budget = CaptureBudget { known: HashSet::new(), added: 0, bytes: 0 };
        (Mode::On(Some(Capture { tx, budget: Mutex::new(budget) })), rx)
    }

    #[test]
    fn simultaneous_playback_and_collection_respect_duplicates_size_and_limits() {
        let (mode, rx) = capture_limits();
        let shape = Shape { format: 80, width: 256, height: 256 };
        let source = vec![1; MIN_CAPTURE];
        let key = shape.key(&source, &[0]);
        let blocks = Arc::<[u8]>::from(vec![2; MIN_CAPTURE]);
        let table = Table::from([(key, Ready { shape, blocks: blocks.clone() })]);
        let found = lookup_or_collect(&mode, Some(&table), shape, &source, &[0], |_,_| panic!("hit re-collected"));
        assert!(Arc::ptr_eq(&found.unwrap(), &blocks));
        let tiny = Shape { width: 128, ..shape };
        assert!(lookup_or_collect(&mode, None, tiny, &source, &[], |_,_| panic!("small sample")).is_none());
        for i in 1..=SESSION_LIMIT as u64 {
            let miss = lookup_or_collect(&mode, Some(&table), shape, &source, &[i], |_,_| Box::new(|| None));
            assert!(miss.is_none());
            assert!(rx.try_recv().is_ok());
            lookup_or_collect(&mode, None, shape, &source, &[i], |_,_| panic!("duplicate"));
        }
        lookup_or_collect(&mode, None, shape, &source, &[99999], |_,_| panic!("over limit"));
        let Mode::On(Some(c)) = &mode else { unreachable!() };
        assert_eq!(c.budget.lock().unwrap().added, 1024);
        assert!(lookup_or_collect(&mode, Some(&table), shape, &source, &[0], |_,_| panic!()).is_some());
    }

    #[test]
    fn saturation_does_not_consume_quota_and_disk_cap_stops_new_work() {
        let (mode, rx) = capture_limits();
        let Mode::On(Some(c)) = &mode else { unreachable!() };
        let shape = Shape { format: 83, width: 256, height: 128 };
        let source = vec![7; MIN_CAPTURE];
        let push = |n| c.enqueue(shape, MIN_CAPTURE, &source, &[n], None, |_| Box::new(|| None));
        push(1);
        push(2);
        assert_eq!(c.budget.lock().unwrap().added, 1);
        assert!(rx.try_recv().is_ok());
        push(2);
        assert_eq!(c.budget.lock().unwrap().added, 2);
        assert!(rx.try_recv().is_ok());
        c.budget.lock().unwrap().bytes = INBOX_BYTES - MIN_CAPTURE;
        push(3);
        assert!(rx.try_recv().is_err());
    }
}
