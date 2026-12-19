"""Staging checks using the production compiler. No GPU or game data needed."""

from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import verify_shadow_filters as filters


class ShadowFilterPack(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        try:
            dxc = filters.find_dxc()
        except FileNotFoundError as exc:
            raise unittest.SkipTest(str(exc)) from exc
        work = tempfile.TemporaryDirectory()
        cls.addClassCleanup(work.cleanup)
        cls.pack = Path(work.name)
        filters.compile_pair(dxc, cls.pack)

    def test_both_widths_match(self):
        digests = filters.verify(self.pack)
        self.assertEqual(set(digests), {"b1eb5db361c10621.compute.dxil", "c07823591d4c66c0.compute.dxil"})
        self.assertEqual(len(set(digests.values())), 2)

    def test_missing_packed_shader_fails_without_repair(self):
        with tempfile.TemporaryDirectory() as work:
            folder = Path(work)
            wide = "b1eb5db361c10621.compute.dxil"
            (folder / wide).write_bytes((self.pack / wide).read_bytes())
            with self.assertRaisesRegex(FileNotFoundError, "c07823591d4c66c0"):
                filters.verify(folder)
            self.assertEqual(list(folder.iterdir()), [folder / wide])

    def test_same_size_corruption_of_either_shader_fails(self):
        for stem in filters.FILTERS:
            with self.subTest(stem=stem), tempfile.TemporaryDirectory() as work:
                folder = Path(work)
                for shader in self.pack.iterdir():
                    (folder / shader.name).write_bytes(shader.read_bytes())
                bad = folder / (stem + ".dxil")
                data = bytearray(bad.read_bytes())
                data[-1] ^= 1
                bad.write_bytes(data)
                with self.assertRaisesRegex(ValueError, stem):
                    filters.verify(folder)
                self.assertEqual(bad.read_bytes(), data)


if __name__ == "__main__":
    unittest.main()
