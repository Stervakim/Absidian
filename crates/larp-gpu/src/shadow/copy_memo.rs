//! Per-list buffer SRV lookup memo, inspired by Vodka #4043. A list's
//! recording ID changes on reset (even across threads). Never keep a strong
//! reference, cache a failure, or borrow the memo through an upload.
use std::cell::{Cell, RefCell};
use std::sync::{Arc, OnceLock, Weak};

use super::Shadow;

fn enabled(raw: Option<&str>) -> bool {
    raw.is_none_or(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "yes" | "true" | "on"))
}

thread_local! {
    static LIST: Cell<u64> = const { Cell::new(0) };
    static MEMO: RefCell<Memo<Shadow>> = const { RefCell::new(Memo::new()) };
}

pub(crate) struct Scope(Option<u64>);

impl Drop for Scope {
    fn drop(&mut self) {
        if let Some(previous) = self.0 {
            LIST.set(previous);
        }
    }
}

pub(crate) fn scope(list: u64) -> Scope {
    static ON: OnceLock<bool> = OnceLock::new();
    let on = *ON.get_or_init(|| {
        let on = enabled(std::env::var("LARP_COPY_MEMO").ok().as_deref());
        tracing::info!(enabled = on, "buffer SRV copy memo (LARP_COPY_MEMO)");
        on
    });
    Scope(on.then(|| LIST.replace(list)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Key {
    list: u64,
    opened: u64,
    seq: u64,
    frame: u64,
    address: u64,
    len: u64,
}

impl Key {
    pub(super) fn current(address: u64, len: u64, opened: u64) -> Option<Self> {
        let list = LIST.get();
        (list != 0).then(|| Self {
            list, opened, seq: crate::descriptor::stage::seq(), frame: crate::frame::current(), address, len,
        })
    }

    fn slot(self) -> usize {
        let mixed = self.address ^ (self.address >> 17) ^ self.len.rotate_left(29);
        (mixed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 58) as usize
    }

    pub(super) fn get(self) -> Option<Arc<Shadow>> {
        MEMO.with_borrow(|memo| memo.get(self, || {
            // Validate after the weak upgrade: another list may still own
            // an old copy after the mapping has been replaced.
            super::OPENED.load(super::Ordering::Acquire) == self.opened
                && crate::descriptor::stage::seq() == self.seq
                && crate::frame::current() == self.frame
        }))
    }

    /// The caller holds BUFFERS for reading. A writer may have intervened
    /// between the miss and the read lock, so never insert under a stale key.
    pub(super) fn remember(self, copy: &Arc<Shadow>) {
        if super::OPENED.load(super::Ordering::Acquire) == self.opened {
            MEMO.with_borrow_mut(|memo| memo.put(self, copy));
        }
    }
}

struct Memo<T>([Option<(Key, Weak<T>)>; 64]);

impl<T> Memo<T> {
    const fn new() -> Self {
        Self([const { None }; 64])
    }

    fn get(&self, key: Key, valid: impl FnOnce() -> bool) -> Option<Arc<T>> {
        let (saved, weak) = self.0[key.slot()].as_ref()?;
        if *saved != key {
            return None;
        }
        let copy = weak.upgrade()?;
        valid().then_some(copy)
    }

    fn put(&mut self, key: Key, copy: &Arc<T>) {
        self.0[key.slot()] = Some((key, Arc::downgrade(copy)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: Key = Key { list: 1, opened: 2, seq: 3, frame: 4, address: 0x1000, len: 256 };

    #[test]
    fn copy_memo_defaults_on_and_respects_override() {
        assert!(enabled(None));
        assert!(enabled(Some(" YES ")));
        for value in ["0", "false", "off", "invalid"] {
            assert!(!enabled(Some(value)));
        }
    }

    #[test]
    fn copy_memo_rejects_replaced_or_expired_targets() {
        let mut memo = Memo::new();
        let copy = Arc::new(1);
        memo.put(KEY, &copy);
        assert!(Arc::ptr_eq(&copy, &memo.get(KEY, || true).unwrap()));
        assert!(memo.get(KEY, || false).is_none());
        for other in [
            Key { list: 2, ..KEY }, Key { opened: 3, ..KEY },
            Key { seq: 4, ..KEY }, Key { frame: 5, ..KEY },
            Key { address: 0x2000, ..KEY }, Key { len: 128, ..KEY },
        ] {
            assert!(memo.get(other, || true).is_none());
        }
        assert_eq!(Arc::strong_count(&copy), 1);
        drop(copy);
        assert!(memo.get(KEY, || true).is_none());
    }

    #[test]
    fn copy_memo_collision_never_aliases_another_address() {
        let other = (1..10000).map(|address| Key { address, ..KEY })
            .find(|key| *key != KEY && key.slot() == KEY.slot()).unwrap();
        let mut memo = Memo::new();
        let a = Arc::new(1);
        let b = Arc::new(2);
        memo.put(KEY, &a);
        memo.put(other, &b);
        assert!(memo.get(KEY, || true).is_none());
        assert!(Arc::ptr_eq(&b, &memo.get(other, || true).unwrap()));
    }
}
