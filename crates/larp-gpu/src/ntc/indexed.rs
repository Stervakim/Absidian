//! Optional pre-approved playback. Exactly one worker owns both startup
//! preload and later SDK requests. The streaming side only does a hash,
//! a read-only membership test and a try-lock/try-send.
use super::*;
use std::collections::VecDeque;

const MAX_KEYS: usize = 1 << 20;
const QUEUE: usize = 16;
const REFILL_DELAY: Duration = Duration::from_secs(60);

struct Index(Vec<Key>);

impl Index {
    fn parse(text: &str) -> Result<Self> {
        let mut keys = Vec::new();
        for line in text.lines() {
            ensure!(
                keys.len() < MAX_KEYS && line.len() == 64
                    && line.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
                "invalid ready-v1 index"
            );
            keys.push(Key::from_hex(line)?);
        }
        ensure!(!keys.is_empty(), "empty ready-v1 index");
        keys.sort_unstable_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        keys.dedup();
        Ok(Self(keys))
    }

    fn allows(&self, key: Key) -> bool {
        self.0.binary_search_by(|k| k.as_bytes().cmp(key.as_bytes())).is_ok()
    }
}

#[derive(Default)]
struct Cache {
    entries: Table,
    bytes: usize,
    fifo: VecDeque<Key>,
    pending: HashSet<Key>,
    rejected: HashSet<Key>,
    evicted: HashMap<Key, Instant>,
}

impl Cache {
    // The single worker reserves room before decoding. A live upload holds
    // its own Arc, so skip pinned entries instead of undercounting them.
    fn reserve(&mut self, size: usize, now: Instant) -> bool {
        self.evicted.retain(|_, t| now.duration_since(*t) < REFILL_DELAY);
        for _ in 0..self.fifo.len() {
            if self.bytes + size <= RESIDENT { break; }
            let Some(old) = self.fifo.pop_front() else { break };
            if Arc::strong_count(&self.entries[&old].blocks) > 1 {
                self.fifo.push_back(old);
                continue;
            }
            if let Some(entry) = self.entries.remove(&old) {
                self.bytes -= entry.blocks.len();
                self.evicted.insert(old, now);
            }
        }
        self.bytes + size <= RESIDENT
    }

    fn finish(&mut self, key: Key, entry: Ready) {
        self.pending.remove(&key);
        self.bytes += entry.blocks.len();
        self.entries.insert(key, entry);
        self.fifo.push_back(key);
    }
}

type Job = (Key, Shape);

struct Demand {
    approved: Index,
    cache: Mutex<Cache>,
    tx: mpsc::SyncSender<Job>,
    collect: Option<Capture>,
}

impl Demand {
    fn request(&self, key: Key, shape: Shape, size: usize, table: Option<&Table>) -> Option<Blocks> {
        if !self.approved.allows(key) { return None; }
        if let Some(entry) = table.and_then(|t| t.get(&key)) {
            return (entry.shape == shape && entry.blocks.len() == size).then(|| entry.blocks.clone());
        }
        let mut cache = self.cache.try_lock().ok()?;
        if let Some(entry) = cache.entries.get(&key) {
            return (entry.shape == shape && entry.blocks.len() == size).then(|| entry.blocks.clone());
        }
        if cache.pending.contains(&key) || cache.rejected.contains(&key)
            || cache.evicted.get(&key).is_some_and(|time| time.elapsed() < REFILL_DELAY)
        {
            return None;
        }
        if self.tx.try_send((key, shape)).is_ok() {
            cache.pending.insert(key);
        }
        None
    }

    fn load(&self, cli: &Path, base: &Path, key: Key, shape: Shape) -> Result<()> {
        // A request made while preload was running may already be satisfied.
        let size = shape.len().context("invalid indexed shape")?;
        {
            let mut cache = self.cache.lock().map_err(|_| anyhow::anyhow!("cache poisoned"))?;
            if READY.get().is_some_and(|t| t.contains_key(&key)) || cache.rejected.contains(&key) {
                cache.pending.remove(&key);
                return Ok(());
            }
            if !cache.reserve(size, Instant::now()) {
                cache.pending.remove(&key);
                return Ok(());
            }
        }
        let dir = pair_dir(base, key).context("missing indexed pair")?;
        let meta = parse(std::str::from_utf8(&read(&dir.join(format!("{key}.meta")), 512)?)?)?;
        ensure!(meta.shape == shape, "indexed surface mismatch");
        let blocks = decode(cli, base, &dir, key, &meta)?;
        let mut cache = self.cache.lock().map_err(|_| anyhow::anyhow!("cache poisoned"))?;
        cache.finish(key, Ready { shape, blocks });
        tracing::info!(%key, resident=cache.entries.len(), bytes=cache.bytes, "NTC: indexed mip ready");
        Ok(())
    }

    fn reject(&self, key: Key) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.pending.remove(&key);
            cache.rejected.insert(key);
        }
    }
}

fn pair_dir(base: &Path, key: Key) -> Option<PathBuf> {
    [base.join("pack"), base.join("bulk/pack")].into_iter().find(|dir| {
        dir.join(format!("{key}.meta")).is_file() && dir.join(format!("{key}.ntc")).is_file()
    })
}

static DEMAND: OnceLock<Demand> = OnceLock::new();

pub(super) fn lookup(
    table: Option<&Table>, shape: Shape, size: usize, source: &[u8], layout_id: &[u64],
    make_job: impl FnOnce(Key, usize) -> PendingSample,
) -> Option<Blocks> {
    let demand = DEMAND.get()?;
    let key = shape.key(source, layout_id);
    if demand.approved.allows(key) {
        return demand.request(key, shape, size, table);
    }
    demand.collect.as_ref()?.enqueue(shape, size, source, layout_id, Some(key), |key| make_job(key, size));
    None
}

pub(super) fn approved(key: Key) -> bool {
    DEMAND.get().is_some_and(|d| d.approved.allows(key))
}

pub(super) fn reject(key: Key) {
    if let Some(d) = DEMAND.get() { d.reject(key); }
}

pub(super) fn worker(base: &Path) -> Result<()> {
    let bytes = read(&base.join("ready-v1.txt"), MAX_KEYS * 66)?;
    let approved = Index::parse(std::str::from_utf8(&bytes)?)?;
    drop(bytes);
    let cli = sdk(base)?;
    let (tx, rx) = mpsc::sync_channel(QUEUE);
    let collect = if base.join("collect-on.flag").is_file() {
        collector(base.to_owned(), false).map_err(|e| {
            tracing::warn!(%e, "NTC: collection unavailable, continuing playback");
        }).ok()
    } else {
        None
    };
    tracing::info!(approved=approved.0.len(), "NTC: indexed playback");
    let demand = DEMAND.get_or_init(|| Demand { approved, cache: Mutex::default(), tx, collect });
    let started = Instant::now();
    let table = preload(base, &cli, true).unwrap_or_else(|e| {
        tracing::warn!(%e, "NTC: active pack unavailable, continuing on demand");
        Table::new()
    });
    tracing::info!(ready=table.len(), elapsed_ms=started.elapsed().as_millis() as u64,
        "NTC: preload complete");
    let _ = READY.set(table);
    for (key, shape) in rx {
        if let Err(e) = demand.load(&cli, base, key, shape) {
            demand.reject(key);
            FAILED.fetch_add(1, Relaxed);
            tracing::warn!(%key, error=%format!("{e:#}"), "NTC: rejected indexed mip, retaining original");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPE: Shape = Shape { format: 80, width: 256, height: 256 };

    fn key(i: u32) -> Key {
        blake3::hash(&i.to_le_bytes())
    }

    fn setup() -> (Demand, mpsc::Receiver<Job>) {
        let text = (0..100).rev().map(|n| format!("{}\n", key(n))).collect::<String>();
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        (Demand {
            approved: Index::parse(&text).unwrap(),
            cache: Mutex::default(),
            tx,
            collect: None,
        }, rx)
    }

    #[test]
    fn index_parses_only_whole_lowercase_keys() {
        let k = key(1).to_string();
        let approved = Index::parse(&format!("{k}\r\n{k}\n")).unwrap();
        assert_eq!(approved.0.len(), 1);
        assert!(approved.allows(key(1)));
        for bad in ["", " ", &k[..63], &k.to_uppercase(), &format!("{k} \n"),
            &format!("{k}\n\n"), &format!("{k}\n../"), &"g".repeat(64)] {
            assert!(Index::parse(bad).is_err());
        }
    }

    #[test]
    fn bulk_miss_queues_once_then_matches_exact_shape_and_key() {
        let (d, rx) = setup();
        let k = key(99);
        let size = SHAPE.len().unwrap();
        for _ in 0..5 { assert!(d.request(k, SHAPE, size, None).is_none()); }
        assert_eq!(rx.try_recv().unwrap(), (k, SHAPE));
        assert!(rx.try_recv().is_err());
        let blocks: Blocks = vec![1; size].into();
        d.cache.lock().unwrap().finish(k, Ready { shape: SHAPE, blocks: blocks.clone() });
        let result = d.request(k, SHAPE, size, None).unwrap();
        assert!(Arc::ptr_eq(&blocks, &result));
        assert!(d.request(k, Shape { format: 71, ..SHAPE }, size, None).is_none());
        let table = Table::from([(key(100), Ready { shape: SHAPE, blocks })]);
        assert!(d.request(key(100), SHAPE, size, Some(&table)).is_none());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn queue_full_contention_and_decoder_failure_never_wait_or_spin() {
        let (d, rx) = setup();
        let ask = |n| assert!(d.request(key(n), SHAPE, SHAPE.len().unwrap(), None).is_none());
        let locked = d.cache.lock().unwrap();
        ask(1);
        assert!(rx.try_recv().is_err());
        drop(locked);
        for n in 0..=QUEUE { ask(n as u32); }
        assert_eq!(d.cache.lock().unwrap().pending.len(), QUEUE);
        assert_eq!(rx.try_iter().count(), QUEUE);
        ask(QUEUE as u32);
        assert_eq!(rx.try_recv().unwrap().0, key(QUEUE as u32));
        d.reject(key(QUEUE as u32));
        ask(QUEUE as u32);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn eviction_accounts_for_live_uploads_and_throttles_reloads() {
        let (d, rx) = setup();
        let size = SHAPE.len().unwrap();
        let hold: Blocks = vec![0; size].into();
        let mut cache = d.cache.lock().unwrap();
        // Simulate other resident data to exercise the actual capacity boundary.
        cache.bytes = RESIDENT - size;
        cache.finish(key(0), Ready { shape: SHAPE, blocks: hold.clone() });
        assert!(!cache.reserve(size, Instant::now()));
        assert_eq!(cache.bytes, RESIDENT);
        drop(hold);
        assert!(cache.reserve(size, Instant::now()));
        assert_eq!(cache.bytes, RESIDENT - size);
        drop(cache);
        assert!(d.request(key(0), SHAPE, size, None).is_none());
        assert!(rx.try_recv().is_err());
        d.cache.lock().unwrap().evicted.insert(key(0), Instant::now() - REFILL_DELAY);
        assert!(d.request(key(0), SHAPE, size, None).is_none());
        assert_eq!(rx.try_recv().unwrap().0, key(0));
    }
}
