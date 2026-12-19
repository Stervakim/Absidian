use super::{Digest, Store, TexturePlan, local_cache, prepare_rows, recipe};
use larp_formats::texture::Layout;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub const PROOF: &str = "CAV2-WARM-PROOF v1 ";
const MAX_SEEDS: usize = 12;

// One digest per bucket, at most 64 per process. No asset paths or contents.
pub(super) fn receipt(key: Digest) {
    static SEEN: AtomicU64 = AtomicU64::new(0);
    let flag = 1u64 << (key[0] % 64);
    if SEEN.fetch_or(flag, Relaxed) & flag == 0 {
        tracing::info!(target: "abcent::texture_cache_v2", "{PROOF}{}", blake3::Hash::from(key));
    }
}

pub(super) fn restored_hit(key: Digest) {
    tracing::info!(target: "abcent::texture_cache_v2", "CAV2-DISK-HIT-USED v1 {}", blake3::Hash::from(key));
}

#[derive(Default)]
pub struct Stats {
    pub written: usize,
    pub existing: usize,
    pub skipped: usize,
}

#[derive(Default)]
struct Slots {
    attempted: HashSet<u8>,
}
impl Slots {
    fn take(&mut self, slot: u8) -> bool {
        !self.full() && self.attempted.insert(slot)
    }
    fn full(&self) -> bool {
        self.attempted.len() >= MAX_SEEDS
    }
}

pub struct Seed {
    recipe: Digest,
    proofs: HashSet<Digest>,
    store: Option<Store>,
    slots: Slots,
    pub stats: Stats,
}

impl Seed {
    pub fn new(title: Digest, proofs: HashSet<Digest>) -> Self {
        Self { recipe: recipe(title), proofs, store: None, slots: Slots::default(), stats: Stats::default() }
    }
    pub fn full(&self) -> bool {
        self.slots.full()
    }
    fn proven(&self, layout: &Layout, raw: &[u8], format: u32) -> Option<(TexturePlan, Vec<u8>)> {
        (layout.desc.mips == 1).then_some(())?;
        let (plan, packed) = prepare_rows(layout, raw, format, self.recipe)?;
        self.proofs.contains(&plan.key).then_some((plan, packed))
    }
    pub fn consider(&mut self, layout: &Layout, raw: &[u8], format: u32) -> anyhow::Result<Option<[u8; 32]>> {
        if self.full() || layout.desc.mips != 1 {
            return Ok(None);
        }
        let Some((plan, packed)) = self.proven(layout, raw, format) else {
            self.stats.skipped += 1;
            return Ok(None);
        };
        if !self.slots.take(plan.key[0]) {
            self.stats.skipped += 1;
            return Ok(None);
        }
        if self.store.is_none() {
            self.store = Some(local_cache(self.recipe).map_err(|why| anyhow::anyhow!("CAV2 store: {}", why.code()))?);
        }
        let store = self.store.as_ref().unwrap();
        match store.lookup(&plan) {
            Ok(Some(bytes)) if bytes == packed => self.stats.existing += 1,
            Ok(None) => match store.put(&plan, &packed) {
                Ok(()) => {
                    self.stats.written += 1;
                    return Ok(Some(plan.key));
                }
                Err(_) => self.stats.skipped += 1,
            },
            _ => self.stats.skipped += 1,
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use larp_formats::texture::{Desc, Dimension, Swizzle};

    #[test]
    fn exact_runtime_proof_and_slot_budget() {
        let layout = Layout::new(&Desc {
            dimension: Dimension::Tex2d, width: 256, height: 256, depth: 1,
            mips: 1, element_bytes: 8, block: 4, samples: 1, swizzle: Swizzle(5),
        }).unwrap();
        let data = vec![37; layout.size as usize];
        let (p, bytes) = prepare_rows(&layout, &data, 80, recipe([1; 32])).unwrap();
        let (other, _) = prepare_rows(&layout, &data, 80, recipe([2; 32])).unwrap();
        let proof = HashSet::from([p.key]);
        let exact = Seed::new([1; 32], proof.clone());
        let (offline, offline_rows) = exact.proven(&layout, &data, 80).unwrap();
        assert_eq!(offline.key, p.key);
        assert_eq!(offline_rows, bytes);
        assert!(exact.proven(&layout, &data, 71).is_none());
        let mut seed = Seed::new([2; 32], proof);
        assert_eq!(seed.consider(&layout, &data, 80).unwrap(), None);
        assert_ne!(other.key, p.key);
        assert!(bytes.iter().all(|&b| b == 37));
        assert!(seed.store.is_none());
        assert_eq!(seed.stats.skipped, 1);
        for slot in 0..MAX_SEEDS as u8 {
            assert!(seed.slots.take(slot));
            assert!(!seed.slots.take(slot));
        }
        assert!(!seed.slots.take(255));
    }
}
