# SPDX-License-Identifier: GPL-3.0-or-later
"""Source-linked checks, not dispatch or shader authority."""
from pathlib import Path
import unittest

P = Path(__file__).resolve().parents[3] / "crates/larp-gpu/src"

def source(p):
    return (P / p).read_text()

class OrdinaryCow(unittest.TestCase):
    def test_only_new_unloaded_copy_successor_carries_the_source(self):
        h = source("texevents.rs")
        m = source("mips.rs")
        fresh = h.split("pub(crate) fn for_handle(", 1)[1].split("pub(crate) fn for_loaded(", 1)[0]
        self.assertIn("made.ordinary_snapshot = Some(Box::default());", fresh)
        self.assertIn("ordinary_snapshot: None,", h.split("pub(crate) fn moved(", 1)[1])
        self.assertIn("Op::Copy { from: old.clone(), into: hosted.clone()", m)
        self.assertIn("if r.loaded.is_none()", m.split("pub(crate) fn object_asked(", 1)[1])

    def test_exact_capture_and_execute_anchors_are_not_just_resource_ready(self):
        m = source("mips.rs")
        landed = m.split("pub fn landed(", 1)[1].split("/// The subresource", 1)[0]
        self.assertLess(landed.index("mip_native_custody::exact_change"), landed.index("p.capture("))
        self.assertLess(landed.index("p.capture("), landed.index("queue([upload]);"))
        self.assertIn("d.done.as_slice() == [(0, 0)]", landed)
        sent = m.split("pub(crate) fn sent(", 1)[1].split("pub fn level_image", 1)[0]
        self.assertIn("Arc::ptr_eq(shown, owner)", sent)
        self.assertIn("p.executed(*handle)", sent)

    def test_current_record_binds_the_original_only_and_not_persistent_slots(self):
        stage = source("descriptor/stage.rs")
        r = stage.split("pub(crate) fn pin_ordinary_original(", 1)[1].split("/// What a record", 1)[0]
        self.assertIn("kept.staged.resource.as_ref()", r)
        self.assertIn("lookup_ordinary_version(&kept.view)", r)
        self.assertIn("source.matches_retained_original", r)
        self.assertIn("candidate.is_current(list, live, r)", r)
        self.assertNotRegex(r, r"CopyDescriptors|publish_slot|CreateShaderResourceView|ReadyBc4")
        self.assertNotIn("pin_ordinary_original(", source("draw.rs")) # no shared bindless/promoted callers
        h = source("texevents.rs")
        self.assertIn("Arc::ptr_eq(&again.hosted, &self.hosted)", h)
        self.assertIn("again.serial == self.serial", h)

if __name__ == "__main__":
    unittest.main()
