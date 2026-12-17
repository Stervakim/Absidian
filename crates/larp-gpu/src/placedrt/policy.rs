//! Absidian policy for the opt-in port of VODKA #3352; independent of the driver.
use std::ffi::OsStr;
use std::sync::{Mutex, MutexGuard};

/// Never queue behind a GPU wait or re-enter this private critical section.
pub(super) fn try_slot<T>(slot: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    slot.try_lock().ok()
}

pub(super) fn opt_in(raw: Option<&OsStr>) -> bool {
    raw == Some(OsStr::new("1"))
}

pub(super) fn heap_size(plain: (u64, u64), cast: Option<(u64, u64)>) -> Option<(u64, u64)> {
    let valid = |(size, align): (u64, u64)| size > 0 && size != u64::MAX && align.is_power_of_two();
    if !valid(plain) || cast.is_some_and(|c| !valid(c)) {
        return None;
    }
    let (size, align) = cast.map_or(plain, |(s, a)| (plain.0.max(s), plain.1.max(a)));
    let align = align.max(64 << 10);
    Some((size.checked_next_multiple_of(align)?, align))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Completion { Removed, Pending, Complete }

pub(super) fn completion(done: u64, goal: u64) -> Completion {
    if done == u64::MAX { Completion::Removed } else if done < goal { Completion::Pending } else { Completion::Complete }
}

pub(super) fn next_signal(previous: u64) -> Option<u64> {
    previous.checked_add(1).filter(|&v| v < u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_or_reentrant_request_falls_back_without_poisoning_future_attempts() {
        let slot = Mutex::new(0);
        let mut first = try_slot(&slot).unwrap();
        assert!(try_slot(&slot).is_none());
        *first = 1;
        drop(first);
        assert_eq!(*try_slot(&slot).unwrap(), 1);
    }
    #[test]
    fn only_exact_one_is_opt_in() {
        for input in [None, Some(""), Some("0"), Some("true"), Some("yes"), Some(" 1"), Some("typo")] {
            assert!(!opt_in(input.map(OsStr::new)));
        }
        assert!(opt_in(Some(OsStr::new("1"))));
    }
    #[test]
    fn accurate_alloc_size_and_refuse_overflow_or_invalid_query() {
        let k = 64 << 10;
        assert_eq!(heap_size((1, 4096), None), Some((k, k)));
        assert_eq!(heap_size((k, k), Some((k + 1, k))), Some((2 * k, k)));
        assert_eq!(heap_size((2 * k, k), Some((k, 4 << 20))), Some((4 << 20, 4 << 20)));
        for pair in [(0, k), (k, 0), (k, 3), (u64::MAX - 1, k), (u64::MAX, k)] {
            assert_eq!(heap_size(pair, None), None);
            assert_eq!(heap_size((k, k), Some(pair)), None);
        }
    }
    #[test]
    fn short_or_removed_fence_never_allows_publication_or_reuse() {
        assert_eq!(completion(2, 3), Completion::Pending);
        assert_eq!(completion(u64::MAX, 3), Completion::Removed);
        assert_eq!(completion(3, 3), Completion::Complete);
        assert_eq!(completion(4, 3), Completion::Complete);
        assert_eq!(next_signal(0), Some(1));
        assert_eq!(next_signal(u64::MAX - 1), None);
        assert_eq!(next_signal(u64::MAX), None);
    }
}
