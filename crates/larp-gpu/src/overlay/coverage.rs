//! An independent NTC collection card. The worker only changes it on a new sample.
use super::places;
use larp_overlay::Notice;
use std::sync::Mutex;

static LAST: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// Called by the coverage worker, never from a texture request.
pub fn show_ntc_coverage(covered: u32, total: u32) {
    if total == 0 || covered > total {
        hide_ntc_coverage();
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *last != Some((covered, total)) {
        places::show_coverage(Notice::TextureCoverage { covered, total });
        *last = Some((covered, total));
    }
}

/// Remove the coverage panel without touching the other overlays.
pub fn hide_ntc_coverage() {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.take().is_some() {
        places::hide_coverage();
    }
}
