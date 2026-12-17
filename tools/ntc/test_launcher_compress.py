"""User-triggered packing only exports an archive-verified portable index."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import launcher_compress as manual
import pack
import preplay


class ManualExportTest(unittest.TestCase):
    def setUp(self):
        self.temp = TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        home = Path(self.temp.name)
        self.root = home / "ntc"
        self.root.mkdir()
        self.game = home / "game_scarlett_master.exe"
        self.game.write_bytes(b"fixture game build")
        self.hash = preplay.digest(self.game)
        self.key = "a" * 64
        self.bc = b"x" * 32768
        self.source = pack.blake3(self.bc).hexdigest()
        self.capture = self.root / "incoming" / (self.key + ".bc")
        self.capture.parent.mkdir()
        self.capture.write_bytes(f"ABCN1 80 256 256 {self.source}\n".encode() + self.bc)
        self.fresh = {self.key: (self.capture, self.source)}
        out = self.root / "pack"
        out.mkdir()
        compressed = b"fixture packed bytes"
        (out / (self.key + ".ntc")).write_bytes(compressed)
        stamp = pack.blake3(compressed).hexdigest()
        (out / (self.key + ".meta")).write_text(f"ANTC1 80 256 256 {stamp} {'c' * 64} 35.1\n")
        (self.root / "prepare.jsonl").write_text(
            '{"profile":[4000,2.0,35],"status":"packed","key":"' + self.key + '"}\n')
        self.reference = self.root / preplay.PORTABLE

    def archive_match(self):
        sample = self.root / "bulk/incoming" / self.capture.name
        sample.parent.mkdir(parents=True)
        sample.write_bytes(self.capture.read_bytes())
        stamp = preplay.digest(sample)
        (self.root / preplay.LOCAL).write_text(
            f"ANTCINDEX1	{self.hash}	4000	2.0	35\n{self.key}	{stamp}	archive\t0\t10\n")
        return stamp

    def test_existing_archive_provenance_exports(self):
        stamp = self.archive_match()
        self.assertTrue(manual.refresh(self.root, self.game, self.fresh, lambda: None))
        self.assertEqual(preplay.decode(self.reference.read_bytes(), self.hash), {self.key: stamp})

    def test_missing_index_requests_exact_archive_id_and_hash(self):
        (self.root.parent / "ntc_archive.exe").touch()
        def indexed(root, game, game_hash, check, target):
            stamp = self.archive_match()
            self.assertEqual(target, {self.key: stamp})
            self.assertEqual(game_hash, self.hash)
            return preplay.local_index(root, game_hash)
        with patch.object(preplay, "ensure_local", side_effect=indexed):
            self.assertTrue(manual.refresh(self.root, self.game, self.fresh, lambda: None))

    def test_missing_provenance_or_changed_sample_keeps_prior_bytes(self):
        self.reference.write_bytes(b"prior reference")
        self.assertFalse(manual.refresh(self.root, self.game, self.fresh, lambda: None))
        self.archive_match()
        self.capture.write_bytes(self.capture.read_bytes() + b"bad")
        self.assertFalse(manual.refresh(self.root, self.game, self.fresh, lambda: None))
        self.assertEqual(self.reference.read_bytes(), b"prior reference")
