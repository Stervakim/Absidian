# SPDX-License-Identifier: GPL-3.0-or-later
"""Source-linked closure checks: normal host slot builders can't request alternate handles."""
from pathlib import Path
import re
import unittest

P = Path(__file__).resolve().parents[3] / "crates" / "larp-gpu" / "src"

def source(p):
    return (P / p).read_text()

class RealSlotScope(unittest.TestCase):
    def test_title_and_dynamic_builders_use_only_original_bound_views(self):
        h = source("descriptor/host.rs")
        self.assertIn("made_ready[index as usize].load", h)
        self.assertIn("pub(crate) fn copy_bundle(", h)
        self.assertIn("pub(crate) fn copy_slot(", h)
        self.assertIn("let Some(texture) = hosted.texture(", h)
        self.assertNotRegex(h, r"PendingNtcShadow|\.ntc_publication\b|native\.slot|_fresh_cpu_shadow")
        self.assertIn("make_event_found(at, found.take())", h)
        self.assertIn("kept: Some(texture.clone())", h)

    def test_only_the_dedicated_sampler_can_construct_the_native_borrow_permit(self):
        b = source("stable_ntc/bc4_output.rs")
        s = source("stable_ntc/sampler.rs")
        self.assertNotIn("fn owned_slot", b)
        self.assertRegex(b, r"pub\(in crate::stable_ntc\) fn sampler_slot<'a>\(.*?\n.*&'a super::super::sampler::PrivateSamplerPermit")
        self.assertRegex(s, r"pub\(super\) struct PrivateSamplerPermit\(\(\)\);")
        self.assertNotRegex(s, r"impl (Default|Clone|Copy) for PrivateSamplerPermit")
        self.assertIn("let permit = PrivateSamplerPermit(());", s)
        self.assertIn("CreateDescriptorHeap", s)

    def test_retained_review_can_invalidate_but_cannot_export_descriptor(self):
        p = source("stable_ntc/publication.rs")
        self.assertIn("pub(crate) fn invalidate(", p)
        self.assertNotRegex(p, r"struct Selection|fn selection\(|CPU_DESCRIPTOR_HANDLE|\.sampler_slot\(")
        self.assertIn("pub(in crate::stable_ntc) unsafe fn admit(", p)
        self.assertIn("distinct_from_title_original", p)

if __name__ == "__main__":
    unittest.main()
