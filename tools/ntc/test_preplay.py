from contextlib import nullcontext
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import bulk
import pack
import preplay as pre


class IndexTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name) / "ntc"
        self.game = Path(temp.name) / "game"
        self.game.mkdir()
        self.exe = self.game / "game_scarlett_master.exe"
        self.exe.write_bytes(b"build-1")
        self.version = pre.digest(self.exe)
        data = bytes(32768)
        self.key = "ab" * 32
        self.src = self.root / "bulk/incoming" / (self.key + ".bc")
        self.src.parent.mkdir(parents=True)
        self.src.write_bytes(f"ABCN1 80 256 256 {pack.blake3(data).hexdigest()}\n".encode() + data)
        self.data = {self.key: pre.digest(self.src)}
        self.reference = self.root / pre.PORTABLE
        self.reference.write_bytes(pre.encode(self.version, self.data))
        for obj, func, value in [(pre, "lock_queue", nullcontext()), (pre, "probe", True),
                                 (pre, "ensure_local", self.data), (bulk, "playing", False),
                                 (pre, "emit", None)]:
            p = patch.object(obj, func, return_value=value)
            p.start()
            self.addCleanup(p.stop)
        p = patch.object(bulk, "MIN_FREE", 0)
        p.start()
        self.addCleanup(p.stop)

    def provision(self):
        return pre.provision(self.root, self.game, lambda: None)

    def fake_train(self, key, surface, blocks, opts):
        self.assertEqual([opts.steps, opts.bpp, opts.min_psnr], pre.PROFILE)
        self.assertEqual(opts.sdk_root, self.root)
        out = opts.root / "pack"
        payload = b"local-gpu-output"
        digest = pack.blake3(payload).hexdigest()
        (out / (key + ".ntc")).write_bytes(payload)
        (out / (key + ".meta")).write_text(f"ANTC1 80 256 256 {digest} {digest} 38\n")
        return {"status": "packed", "key": key}

    def test_reference_has_only_fixed_fields_and_two_hashes(self):
        raw = self.reference.read_bytes()
        header, body = raw.split(b"\n", 1)
        self.assertEqual(json.loads(header), pre.header(self.version))
        self.assertEqual(len(body), 64 + 32)
        self.assertEqual(pre.decode(raw, self.version), self.data)
        self.assertNotIn(b"local-gpu-output", raw)
        for bad in (raw[:-1], raw + raw, raw.replace(b"RTX", b"XYZ")):
            with self.assertRaises(ValueError):
                pre.decode(bad, self.version)
        with patch.object(pre, "ENCODER", "other"), self.assertRaises(ValueError):
            pre.decode(raw, self.version)
        with patch.object(pre, "PROFILE", [1, 2, 35]), self.assertRaises(ValueError):
            pre.decode(raw, self.version)

    def test_client_builds_once_then_validates_cache(self):
        with patch.object(pack, "_train", side_effect=self.fake_train) as train:
            self.assertTrue(self.provision())
            self.assertTrue(self.provision())
            train.assert_called_once()
            self.assertEqual((self.root / pre.READY).read_text().splitlines(), [self.key])
            (self.root / "pack" / (self.key + ".ntc")).write_bytes(b"changed")
            self.assertFalse(self.provision())

    def test_reference_mode_exports_only_accepted_results(self):
        (self.root / "reference.flag").touch()
        self.reference.unlink()
        with patch.object(pack, "_train", side_effect=self.fake_train):
            self.assertTrue(self.provision())
        self.assertEqual(pre.decode(self.reference.read_bytes(), self.version), self.data)

    def test_hash_and_version_mismatches_never_train(self):
        with patch.object(pack, "_train") as train:
            self.exe.write_bytes(b"build-2")
            with self.assertRaises(ValueError):
                self.provision()
            self.exe.write_bytes(b"build-1")
            self.src.write_bytes(b"damaged")
            self.assertFalse(self.provision())
            with patch.object(pre, "ensure_local", return_value={self.key: "0" * 64}), self.assertRaises(ValueError):
                self.provision()
            train.assert_not_called()

    def test_rejected_quality_stays_bcn_after_restart(self):
        with patch.object(pack, "_train", side_effect=ValueError("PSNR 21 below target")) as train:
            self.assertFalse(self.provision())
            self.assertFalse(self.provision())
            train.assert_called_once()
            self.assertFalse((self.root / pre.READY).exists())

    def test_reject_unsupported_adapter_and_cancel(self):
        cuda = "Device 0: NVIDIA GeForce RTX 4070 Ti SUPER (compute capability 8.9, 16375 MB VRAM)"
        vk = "Adapter 0: NVIDIA GeForce RTX 4070 Ti SUPER (16061 MB VRAM)"
        self.assertTrue(pre.gpu_supported(cuda, vk))
        self.assertFalse(pre.gpu_supported(cuda, vk.replace("4070", "3080")))
        self.assertFalse(pre.gpu_supported("", vk))
        with patch.object(pre, "probe", return_value=False), self.assertRaises(ValueError):
            self.provision()
        with patch.object(pack, "_train") as train:
            with self.assertRaises(pre.Cancelled):
                pre.provision(self.root, self.game, lambda: (_ for _ in ()).throw(pre.Cancelled()))
            train.assert_not_called()
