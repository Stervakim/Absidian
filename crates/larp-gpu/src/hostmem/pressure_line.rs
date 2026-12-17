//! Observational only. Event totals count attempts, not distinct textures.
//! The existing LARP_MEM_LOG switch gates increments and line emission.
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy)]
pub(crate) enum Early {
    QueueFull,
    UndrainedLimit,
}

pub(crate) struct EarlyCounts([AtomicU64; 2]);

impl EarlyCounts {
    pub(crate) const fn new() -> Self {
        Self([const { AtomicU64::new(0) }; 2])
    }

    pub(crate) fn note(&self, enabled: bool, why: Early) {
        if enabled {
            self.0[why as usize].fetch_add(1, Relaxed);
        }
    }

    pub(crate) fn totals(&self) -> [u64; 2] {
        self.0.each_ref().map(|count| count.load(Relaxed))
    }
}

/// DXGI node 0, bytes: current process usage / current OS budget. A zero
/// budget is a real reported value, not evidence that the query failed.
pub(crate) struct Segment(pub(crate) Option<[u64; 4]>);
impl fmt::Display for Segment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some([budget, used, ..]) => write!(f, "{used}/{budget}"),
            None => f.write_str("unknown"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_collection_and_unrelated_reasons_do_not_increment_totals() {
        let c = EarlyCounts::new();
        c.note(false, Early::QueueFull);
        c.note(false, Early::UndrainedLimit);
        c.note(true, Early::UndrainedLimit);
        c.note(true, Early::QueueFull);
        c.note(true, Early::QueueFull);
        assert_eq!(c.totals(), [2, 1]);
        assert_eq!(c.totals(), [2, 1], "reading must not consume counters");
    }

    #[test]
    fn missing_segment_is_not_zero_and_budget_is_not_usage() {
        assert_eq!(Segment(None).to_string(), "unknown");
        assert_eq!(Segment(Some([0, 0, 8, 3])).to_string(), "0/0");
        assert_eq!(Segment(Some([97, 134, 13, 2])).to_string(), "134/97");
    }
}
