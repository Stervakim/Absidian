//! Reuse initialized file and inflate buffers (adapted from eyyun's
//! larpcity/larp #1544). Archive reads and decoded store hits use the same
//! slot. Both slots together retain at most the old store reader's allowance.

use std::cell::RefCell;
use std::collections::TryReserveError;
use std::ops::{Deref, DerefMut};

pub(super) const RETAIN_CAP: usize = 8 << 20;

#[derive(Clone, Copy)]
enum Slot {
    Read,
    Intermediate,
}

thread_local! {
    static IDLE: RefCell<[Vec<u8>; 2]> = const { RefCell::new([Vec::new(), Vec::new()]) };
}

/// A request owns its bytes until its last use, including on decoder replay.
/// The vector keeps its initialized high-water mark. Only the current prefix
/// is visible, and file reads must fill it completely before it can be used.
pub(super) struct Scratch {
    bytes: Vec<u8>,
    len: usize,
    slot: Slot,
}

impl Scratch {
    pub(super) fn read(len: usize) -> Result<Self, TryReserveError> {
        Self::take(Slot::Read, len)
    }

    pub(super) fn intermediate(len: usize) -> Result<Self, TryReserveError> {
        Self::take(Slot::Intermediate, len)
    }

    /// Only the two synchronous memory-source inflate paths have no other
    /// scratch stage before this output is consumed and dropped. When the
    /// idle read rules out retaining a fresh intermediate, borrow that read
    /// instead. Return it to its original slot, preserving both capacities.
    /// Never apply this to buffered sources or general nested intermediates.
    pub(super) fn inflate_output(
        source: &super::SourceBytes<'_>,
        len: usize,
    ) -> Result<Self, TryReserveError> {
        if matches!(source, super::SourceBytes::Memory(_))
            && (1..=RETAIN_CAP).contains(&len)
            && let Some(bytes) = IDLE.with_borrow_mut(|idle| {
                let read = &mut idle[Slot::Read as usize];
                (read.len() >= len && len + read.capacity() > RETAIN_CAP)
                    .then(|| std::mem::take(read))
            })
        {
            return Ok(Self {
                bytes,
                len,
                slot: Slot::Read,
            });
        }
        Self::intermediate(len)
    }

    fn take(slot: Slot, len: usize) -> Result<Self, TryReserveError> {
        let mut bytes = if (1..=RETAIN_CAP).contains(&len) {
            IDLE.with_borrow_mut(|idle| {
                let index = slot as usize;
                if len + idle[1 - index].capacity() <= RETAIN_CAP {
                    std::mem::take(&mut idle[index])
                } else if matches!(slot, Slot::Read) && idle[Slot::Intermediate as usize].len() >= len {
                    // A previous two-stage decode may occupy the entire allowance.
                    // Let ordinary reads reuse that idle allocation. A live decode
                    // always owns its bytes and cannot be displaced here.
                    std::mem::take(&mut idle[Slot::Intermediate as usize])
                } else {
                    Vec::new()
                }
            })
        } else {
            Vec::new()
        };
        if bytes.len() < len {
            bytes.try_reserve_exact(len - bytes.len())?;
            bytes.resize(len, 0);
        }
        Ok(Self { bytes, len, slot })
    }

    pub(super) fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }
}

impl Deref for Scratch {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl DerefMut for Scratch {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.bytes[..self.len]
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let cap = self.bytes.capacity();
        if !(1..=RETAIN_CAP).contains(&cap) {
            return;
        }
        let _ = IDLE.try_with(|cell| {
            let Ok(mut idle) = cell.try_borrow_mut() else {
                return;
            };
            let slot = self.slot as usize;
            if cap > idle[slot].capacity() && cap + idle[1 - slot].capacity() <= RETAIN_CAP {
                idle[slot] = std::mem::take(&mut self.bytes);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simultaneous_stages_expose_only_their_prefix_and_reuse_initialized_bytes() {
        let mut source = Scratch::read(8192).unwrap();
        source.fill(0x2a);
        let mut packed = Scratch::intermediate(16384).unwrap();
        packed.fill(0x7a);
        packed.truncate(12);
        assert_eq!(&*packed, &[0x7a; 12]);
        assert_eq!(&*source, &[0x2a; 8192]);
        let addresses = (source.as_ptr(), packed.as_ptr());
        drop((source, packed));
        let source = Scratch::read(4).unwrap();
        let packed = Scratch::intermediate(512).unwrap();
        assert_eq!((source.as_ptr(), packed.as_ptr()), addresses);
        assert_eq!(&*source, &[0x2a; 4]);
        assert_eq!(&*packed, &[0x7a; 512]);
    }

    #[test]
    fn a_large_idle_intermediate_becomes_the_read_buffer() {
        let packed = Scratch::intermediate(RETAIN_CAP).unwrap();
        let at = packed.as_ptr();
        drop(packed);
        for _ in 0..3 {
            let source = Scratch::read(1 << 20).unwrap();
            assert_eq!(source.as_ptr(), at);
            assert_eq!(source.len(), 1 << 20);
        }
        IDLE.with_borrow(|idle| assert_eq!(idle.iter().map(Vec::capacity).sum::<usize>(), RETAIN_CAP));
    }

    #[test]
    fn two_stages_share_one_retention_limit_and_outliers_leave_warm_storage_intact() {
        let source = Scratch::read(RETAIN_CAP / 2).unwrap();
        let at = source.as_ptr();
        drop(source);
        drop(Scratch::intermediate(RETAIN_CAP / 2).unwrap());
        drop(Scratch::read(RETAIN_CAP / 2 + 1).unwrap());
        drop(Scratch::intermediate(RETAIN_CAP / 2 + 1).unwrap());
        drop(Scratch::read(RETAIN_CAP + 1).unwrap());
        IDLE.with_borrow(|idle| {
            assert!(idle.iter().map(Vec::capacity).sum::<usize>() <= RETAIN_CAP)
        });
        assert_eq!(Scratch::read(1).unwrap().as_ptr(), at);
    }

    #[test]
    fn memory_inflate_borrows_a_full_idle_read_but_buffered_sources_do_not() {
        use super::super::SourceBytes;

        let mut read = Scratch::read(RETAIN_CAP).unwrap();
        read.fill(0x5a);
        let at = read.as_ptr();
        drop(read);
        let source = SourceBytes::Memory(&[1, 2]);
        for _ in 0..3 {
            let packed = Scratch::inflate_output(&source, 65536).unwrap();
            assert_eq!(packed.as_ptr(), at);
            assert_eq!(packed.len(), 65536);
            assert_eq!(packed[65535], 0x5a);
        }
        // An oversized file leaves the idle read slot intact. This is
        // nevertheless a file decode, not the standalone memory path.
        let file = SourceBytes::Buffered(Scratch::read(RETAIN_CAP + 1).unwrap());
        let other = Scratch::inflate_output(&file, 65536).unwrap();
        assert_ne!(other.as_ptr(), at);
        assert_eq!(Scratch::read(1).unwrap().as_ptr(), at);
    }

    #[test]
    fn memory_inflate_returns_both_idle_slots_in_place() {
        let mib = 1 << 20;
        let large = Scratch::read(6 * mib).unwrap();
        let small = Scratch::intermediate(2 * mib).unwrap();
        let (large_at, small_at) = (large.as_ptr(), small.as_ptr());
        drop((large, small));
        let source = super::super::SourceBytes::Memory(&[1, 2]);
        let loan = Scratch::inflate_output(&source, 4 * mib).unwrap();
        assert_eq!(loan.as_ptr(), large_at);
        drop(loan);
        IDLE.with_borrow(|idle| {
            assert_eq!(idle[Slot::Read as usize].as_ptr(), large_at);
            assert_eq!(idle[Slot::Intermediate as usize].as_ptr(), small_at);
        });
    }

    #[test]
    fn nested_intermediates_do_not_displace_an_idle_read() {
        let read = Scratch::read(RETAIN_CAP).unwrap();
        let at = read.as_ptr();
        drop(read);
        let mut outer = Scratch::intermediate(1 << 20).unwrap();
        outer.fill(0x5a);
        let mut inner = Scratch::intermediate(7 << 20).unwrap();
        inner.fill(0xcc);
        drop(inner);
        assert!(outer.iter().all(|&b| b == 0x5a));
        drop(outer);
        IDLE.with_borrow(|idle| {
            assert_eq!(idle[Slot::Read as usize].as_ptr(), at);
            assert_eq!(idle[Slot::Intermediate as usize].capacity(), 0);
        });
    }

    #[test]
    fn an_intermediate_does_not_make_a_later_nested_read_allocate() {
        let read = Scratch::read(RETAIN_CAP).unwrap();
        let at = read.as_ptr();
        drop(read);
        let outer = Scratch::intermediate(1 << 20).unwrap();
        let inner = Scratch::read(7 << 20).unwrap();
        assert_eq!(inner.as_ptr(), at);
        assert_ne!(outer.as_ptr(), inner.as_ptr());
        drop(inner);
        drop(outer);
    }

    #[test]
    fn read_promoted_from_intermediate_can_grow_after_a_two_stage_read() {
        let mib = 1 << 20;
        let small = Scratch::read(2 * mib).unwrap();
        let large = Scratch::intermediate(6 * mib).unwrap();
        let large_at = large.as_ptr();
        drop((small, large));
        let promoted = Scratch::read(4 * mib).unwrap();
        assert_eq!(promoted.as_ptr(), large_at);
        drop(promoted);
        // Keeping the former 2 MiB read in the second slot would prevent
        // every later 7 MiB read from being retained under the shared cap.
        drop(Scratch::read(7 * mib).unwrap());
        IDLE.with_borrow(|idle| {
            assert!(idle[Slot::Read as usize].len() >= 7 * mib);
            assert_eq!(idle[Slot::Intermediate as usize].capacity(), 0);
        });
    }
}
