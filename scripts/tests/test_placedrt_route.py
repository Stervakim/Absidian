"""Portable integration guards; actual allocation and driver cost require the D3D12 hardware test."""
import unittest
from pathlib import Path

SRC = Path(__file__).resolve().parents[2] / "crates/larp-gpu/src"

class PlacedRtIntegration(unittest.TestCase):
    def test_candidate_remains_after_alias_pool_and_before_committed_fallback(self):
        resource = (SRC / "resource.rs").read_text().split("fn host_texture(", 1)[1]
        self.assertIn("crate::placedrt::make(", resource)
        self.assertLess(resource.index("crate::poolheap::Where::Tiled"), resource.index("crate::placedrt::make("))
        self.assertLess(resource.index("crate::placedrt::make("), resource.index("device.CreateCommittedResource3("))
        self.assertIn("Some((t, casts.into_boxed_slice()))", resource)
    def test_switch_does_not_invalidate_warm_pipeline_cache(self):
        manifest = (SRC / "pipeline/manifest.rs").read_text().split("const RUNTIME_ONLY:")[1].split("];")[0]
        self.assertIn('"LARP_COMMITTED_RT_PLACED_TEST"', manifest)
    def test_no_default_enable_or_unbounded_wait(self):
        self.assertTrue((SRC / "placedrt.rs").is_file())
        rt = (SRC / "placedrt.rs").read_text()
        self.assertIn("policy::opt_in", rt)
        self.assertIn("WaitForSingleObject(", rt)
        self.assertNotIn("SetEventOnCompletion(self.value, HANDLE::default())", rt)

    def test_alias_ranges_excluded_even_when_shared_placement_was_unavailable(self):
        r = (SRC / "resource.rs").read_text().split("fn host_texture(", 1)[1]
        pre = r[:r.index("crate::placedrt::make(")]
        self.assertTrue("crate::regions::pool_at(at).is_none()" in pre)
        self.assertLess(pre.index("crate::placedrt::enabled()"), pre.index("crate::regions::pool_at(at)"))
    def test_queue_acquisition_does_not_wait_behind_another_init(self):
        rt = (SRC / "placedrt.rs").read_text()
        self.assertTrue("policy::try_slot(&INIT)" in rt)
        self.assertFalse("INIT.lock()" in rt)
        self.assertTrue("drop(guard)" in rt)

if __name__ == "__main__":
    unittest.main()
