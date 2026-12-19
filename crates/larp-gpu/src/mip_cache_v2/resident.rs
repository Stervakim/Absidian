//! Single publisher, immutable RAM entries. A reader never waits for a file
//! or a lock. A rejected slot stays unavailable for the life of this store.
use super::{Digest, Stop, Store, TexturePlan, record};
use larp_formats::texture::Layout;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

const BUDGET: usize = 32 << 20;
// Leave room for mirrors of actually reused textures and in-session
// publications. Both share the original hard cap through reserve().
const RESTORE_LIMIT: usize = BUDGET * 3 / 4;
const EMPTY: usize = 256;
struct Entry {
    key: Digest,
    bytes: Vec<u8>,
    restored_hit: AtomicBool,
    mirror: OnceLock<Option<Mirror>>,
}
pub(super) struct Resident {
    slots: [OnceLock<Result<Entry, Stop>>; 256],
    aliases: [AtomicUsize; 256],
    used: AtomicUsize,
    pending: [AtomicBool; 256],
    queued_bytes: AtomicUsize,
    pub ready: AtomicBool,
}

impl Default for Resident {
    fn default() -> Self {
        Self {
            slots: [const { OnceLock::new() }; 256],
            aliases: [const { AtomicUsize::new(EMPTY) }; 256],
            used: AtomicUsize::new(0),
            pending: [const { AtomicBool::new(false) }; 256],
            queued_bytes: AtomicUsize::new(0),
            ready: AtomicBool::new(false),
        }
    }
}

impl Resident {
    fn reserve(&self, n: usize) -> bool {
        self.used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                v.checked_add(n).filter(|&v| v <= BUDGET)
            })
            .is_ok()
    }
    fn install(&self, key: Digest, bytes: Vec<u8>, restored_from_disk: bool) {
        self.slots[key[0] as usize].get_or_init(|| {
            if !self.reserve(bytes.capacity()) {
                return Err(Stop::Pressure);
            }
            Ok(Entry {
                key,
                bytes,
                restored_hit: AtomicBool::new(restored_from_disk),
                mirror: OnceLock::new(),
            })
        });
    }
    pub(super) fn submit(
        &self,
        writer: &super::Writer,
        plan: TexturePlan,
        bytes: Vec<u8>,
    ) -> Result<super::Used, Stop> {
        let id = plan.key[0] as usize;
        if self.pending[id].swap(true, Ordering::AcqRel) {
            return Err(Stop::Busy);
        }
        if self.slots[id].get().is_some()
            || self
                .queued_bytes
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                    v.checked_add(plan.len).filter(|&v| v <= 8 << 20)
                })
                .is_err()
        {
            self.pending[id].store(false, Ordering::Release);
            return Err(Stop::Busy);
        }
        let result = writer.try_submit(plan, bytes);
        if result.is_err() {
            self.finish(&plan);
        }
        result
    }
    pub(super) fn finish(&self, p: &TexturePlan) {
        self.queued_bytes.fetch_sub(p.len, Ordering::Relaxed);
        self.pending[p.key[0] as usize].store(false, Ordering::Release);
    }
    pub(super) fn lookup(&self, p: &TexturePlan) -> Result<Option<&[u8]>, Stop> {
        match self.slots[p.key[0] as usize].get() {
            None if self.pending[p.key[0] as usize].load(Ordering::Acquire) => Err(Stop::Busy),
            None => Ok(None),
            Some(Err(e)) => Err(*e),
            Some(Ok(e)) if e.key != p.key => Err(Stop::Occupied),
            Some(Ok(e)) if e.bytes.len() != p.len => Err(Stop::Corrupt),
            Some(Ok(e)) => Ok(Some(&e.bytes)),
        }
    }
    // Called only after these rows were used in a real fill, never on restore alone.
    pub(super) fn take_restored_hit(&self, p: &TexturePlan) -> bool {
        matches!(self.slots[p.key[0] as usize].get(),
            Some(Ok(entry)) if entry.key == p.key && entry.bytes.len() == p.len
                && entry.restored_hit.swap(false, Ordering::Relaxed))
    }
    // A selector is only a hint. Reuse requires equality of the complete
    // layout and every authored source byte, even on a selector collision.
    pub(super) fn fast(&self, layout: &Layout, input: &[u8], format: u32) -> Option<&[u8]> {
        let hint = selector(layout, input, format)?;
        let slot = self.aliases[hint].load(Ordering::Relaxed);
        let entry = self.slots.get(slot)?.get()?.as_ref().ok()?;
        let mirror = entry.mirror.get()?.as_ref()?;
        mirror
            .matches(layout, input, format)
            .then_some(entry.bytes.as_slice())
    }
    pub(super) fn remember(&self, p: &TexturePlan, layout: &Layout, input: &[u8], format: u32) {
        let slot = p.key[0] as usize;
        let Some(Ok(entry)) = self.slots[slot].get() else {
            return;
        };
        if entry.key != p.key || entry.bytes.len() != p.len {
            return;
        }
        let Some(hint) = selector(layout, input, format) else {
            return;
        };
        if entry.mirror.get().is_none() {
            // Build at most one mirror. Never block another reader on its initialization.
            if !self.reserve(p.len) {
                return;
            }
            let mirror = Mirror::new(layout, input, format, p.len);
            let extra = mirror.as_ref().map_or(0, |m| {
                m.ranges.capacity() * 8
                    + m.layout.mips.capacity() * size_of::<larp_formats::texture::Mip>()
                    + m.src.capacity()
                    - p.len
            });
            if !self.reserve(extra) {
                self.used.fetch_sub(p.len, Ordering::Relaxed);
                return;
            }
            let valid = mirror.is_some();
            if entry.mirror.set(mirror).is_err() || !valid {
                self.used.fetch_sub(p.len + extra, Ordering::Relaxed);
            }
        }
        if matches!(entry.mirror.get(), Some(Some(_))) {
            self.aliases[hint].store(slot, Ordering::Relaxed);
        }
    }
}

fn selector(layout: &Layout, input: &[u8], format: u32) -> Option<usize> {
    let d = layout.desc;
    let at = usize::try_from(layout.offset(0, 0, 0, 0).ok()?).ok()?;
    let head = u64::from_le_bytes(input.get(at..at.checked_add(8)?)?.try_into().ok()?);
    let mix = head ^ u64::from(d.width) ^ (u64::from(d.height) << 20) ^ (u64::from(format) << 40);
    Some((mix.wrapping_mul(0x9e3779b97f4a7c15) >> 56) as usize)
}

// Tiled source in physical order without padding. A dense image is one
// contiguous comparison. For irregular mips use a bounded list of active spans.
struct Mirror {
    layout: Layout,
    format: u32,
    ranges: Vec<(u32, u32)>,
    src: Vec<u8>,
}
impl Mirror {
    fn new(layout: &Layout, input: &[u8], format: u32, len: usize) -> Option<Self> {
        let size = usize::try_from(layout.size).ok()?;
        let input = input.get(..size)?;
        let mut ranges = Vec::new();
        let mut src = Vec::new();
        src.try_reserve_exact(len).ok()?;
        if len == size {
            src.extend_from_slice(input);
        } else {
            if size > super::LIMIT * 2 {
                return None;
            }
            let step = layout.desc.element_bytes as usize;
            let mut mask = vec![0u8; size];
            let ones = vec![1u8; len];
            for (i, m) in layout.mips.iter().enumerate() {
                let pitch = m.width as usize * step;
                layout
                    .tile(
                        &mut mask,
                        i as u32,
                        0,
                        &ones,
                        pitch,
                        pitch * m.height as usize,
                    )
                    .ok()?;
            }
            let mut first = None;
            for i in (0..=size).step_by(step) {
                if mask.get(i) == Some(&1) {
                    first.get_or_insert(i);
                } else if let Some(start) = first.take() {
                    if ranges.len() >= 1024 || src.len() + i - start > len {
                        return None;
                    }
                    ranges.push((start as u32, i as u32));
                    src.extend_from_slice(&input[start..i]);
                }
            }
        }
        if src.len() != len {
            return None;
        }
        Some(Self {
            layout: layout.clone(),
            format,
            ranges,
            src,
        })
    }
    fn matches(&self, layout: &Layout, input: &[u8], format: u32) -> bool {
        if self.format != format || self.layout != *layout || layout.size > input.len() as u64 {
            return false;
        }
        if self.ranges.is_empty() {
            return input.get(..self.src.len()) == Some(self.src.as_slice());
        }
        let mut at = 0;
        for &(start, end) in &self.ranges {
            let next = at + (end - start) as usize;
            if input[start as usize..end as usize] != self.src[at..next] {
                return false;
            }
            at = next;
        }
        true
    }
}

struct Candidate {
    key: Digest,
    len: usize,
    index: Vec<u8>,
    digest: Digest,
}

impl Store {
    fn candidate(&self, slot: usize) -> Result<Option<Candidate>, Stop> {
        let Some(index) = self.disk.read(&format!("{slot:02x}.idx"), record::INDEX)? else {
            return Ok(None);
        };
        let key: Digest = index[16..48].try_into().map_err(|_| Stop::Corrupt)?;
        if key[0] as usize != slot {
            return Err(Stop::Corrupt);
        }
        let len = usize::try_from(u64::from_le_bytes(index[56..64].try_into().unwrap()))
            .map_err(|_| Stop::Corrupt)?;
        let digest = record::checked_index(&index, &key, len)?;
        Ok(Some(Candidate { key, len, index, digest }))
    }

    fn restore_slot(&self, item: Candidate, limit: usize) -> Result<(), Stop> {
        let Candidate { key, len, index, digest } = item;
        if len > limit.saturating_sub(self.ram.used.load(Ordering::Relaxed)) {
            return Err(Stop::Pressure);
        }
        let bytes = self
            .disk
            .read(&format!("{:02x}.seg", key[0]), len)?
            .ok_or(Stop::Corrupt)?;
        record::checked_payload(&index, &bytes, digest)?;
        self.ram.install(key, bytes, true);
        Ok(())
    }

    pub(super) fn restore(&self) {
        self.restore_bounded(RESTORE_LIMIT);
    }

    fn restore_bounded(&self, limit: usize) {
        // This runs only on the writer. Read each index once, validate it
        // before sorting and never load a payload that cannot fit.
        let mut candidates = Vec::with_capacity(self.ram.slots.len());
        for (slot, cell) in self.ram.slots.iter().enumerate() {
            match self.candidate(slot) {
                Ok(Some(item)) => candidates.push(item),
                Ok(None) => {}
                Err(why) => {
                    let _ = cell.set(Err(why));
                }
            }
        }
        candidates.sort_unstable_by_key(|item| (item.len, item.key[0]));
        let mut loaded = 0usize;
        let mut deferred = 0usize;
        for item in candidates {
            let slot = item.key[0] as usize;
            match self.restore_slot(item, limit) {
                Ok(()) => loaded += 1,
                Err(why) => {
                    deferred += usize::from(why == Stop::Pressure);
                    let _ = self.ram.slots[slot].set(Err(why));
                }
            }
        }
        self.ram.ready.store(true, Ordering::Release);
        tracing::info!(
            target: "abcent::texture_cache_v2", loaded, deferred,
            resident_bytes = self.ram.used.load(Ordering::Relaxed),
            "Texture cache v2: restored BCn rows"
        );
    }

    pub(super) fn publish(&self, plan: &TexturePlan, bytes: Vec<u8>) -> Result<(), Stop> {
        self.put(plan, &bytes)?;
        self.ram.install(plan.key, bytes, false);
        Ok(())
    }
}

#[cfg(test)]
#[path = "resident_tests.rs"]
mod tests;
