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
        self.assertEqual([opts.steps, opts.min_psnr], [4000, 35])
        self.assertEqual(opts.bpp, 1.0 if opts.compatible else 2.0)
        self.assertEqual(opts.sdk_root, self.root)
        out = opts.root / "pack"
        payload = b"local-repair" if opts.compatible else b"local-gpu-output"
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
            self.assertEqual(train.call_count, 1)
            self.assertEqual((self.root / pre.READY).read_text().splitlines(), [self.key])
            (self.root / "pack" / (self.key + ".ntc")).write_bytes(b"changed")
            self.assertTrue(self.provision())
            self.assertTrue(self.provision())
            self.assertEqual(train.call_count, 2)
            live = self.root / "pack" / (self.key + ".ntc")
            self.assertEqual(live.read_bytes(), b"local-repair")
            self.assertTrue(live.samefile(self.root / "bulk/pack" / live.name))
            self.assertEqual(next((self.root / "repair-backup").glob("*.ntc")).read_bytes(), b"changed")
            self.assertNotIn(self.key, pre.profiles(self.root))

    def marker(self):
        path = self.root / "repair-pending" / (self.key + ".retry")
        path.parent.mkdir(exist_ok=True)
        path.touch()
        return path

    def test_after_play_isolates_key_and_stops_repeated_failure(self):
        other = "cd" * 32
        (self.src.parent / (other + ".bc")).write_bytes(self.src.read_bytes())
        self.data[other] = self.data[self.key]
        self.reference.write_bytes(pre.encode(self.version, self.data))
        with patch.object(pack, "_train", side_effect=self.fake_train) as train:
            self.assertTrue(self.provision())
            marker = self.marker()
            self.assertTrue(pre.provision(self.root, self.game, lambda: None, repairs_only=True))
            self.assertFalse(marker.exists())
            self.assertEqual(train.call_count, 3)
            self.assertEqual(train.call_args.args[0], self.key)
            self.assertTrue(train.call_args.args[-1].compatible)
            self.assertEqual((self.root / pre.READY).read_text().splitlines(), sorted(self.data))
            self.marker()
            self.assertTrue(self.provision())
            self.assertTrue(self.provision())
            self.assertEqual((self.root / pre.READY).read_text().splitlines(), [other])
            self.assertEqual(train.call_count, 3)

    def test_bad_decode_on_changed_gpu_recovers_locally(self):
        with patch.object(pack, "_train", side_effect=self.fake_train) as train:
            self.assertTrue(self.provision())
            with patch.object(pre, "probe", return_value="another GPU"), patch.object(
                    pre.repair, "verify_gpu", side_effect=ValueError("GPU decode mismatch")) as verify:
                self.assertTrue(self.provision())
                self.assertTrue(self.provision())
                self.assertEqual(verify.call_count, 1)
                self.assertEqual(train.call_count, 2)
                self.assertTrue(train.call_args.args[-1].compatible)

    def test_cancel_then_failed_recovery_keeps_original_pair(self):
        with patch.object(pack, "_train", side_effect=self.fake_train):
            self.assertTrue(self.provision())
        marker = self.marker()
        with patch.object(pack, "_train", side_effect=pre.Cancelled()), self.assertRaises(pre.Cancelled):
            self.provision()
        self.assertTrue(marker.exists())
        with patch.object(pack, "_train", side_effect=ValueError("bad output")) as train:
            self.assertFalse(self.provision())
            self.assertFalse(self.provision())
            self.assertEqual(train.call_count, 1)
        self.assertFalse(marker.exists())
        self.assertEqual((self.root / "pack" / (self.key + ".ntc")).read_bytes(), b"local-gpu-output")

    def test_rollback_on_partial_publish(self):
        with patch.object(pack, "_train", side_effect=self.fake_train):
            self.assertTrue(self.provision())
            self.marker()
            replace = Path.replace

            def denied(path, dest):
                if path.name == "publish.meta" and dest.parent == self.root / "bulk/pack":
                    raise PermissionError("locked")
                return replace(path, dest)

            with patch.object(Path, "replace", denied):
                self.assertFalse(self.provision())
            for folder in ("pack", "bulk/pack"):
                self.assertEqual(bulk.manifest(self.root / folder, self.key), 32768)
                self.assertEqual((self.root / folder / (self.key + ".ntc")).read_bytes(), b"local-gpu-output")
            self.assertTrue(self.provision())

    def test_unverified_source_is_never_retrained_from_marker(self):
        self.marker()
        self.src.unlink()
        with patch.object(pack, "_train") as train:
            self.assertFalse(self.provision())
            self.assertEqual(train.call_count, 0)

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
            self.assertEqual([c.args[-1].compatible for c in train.call_args_list], [False, True])
            self.assertEqual((self.root / pre.READY).read_bytes(), b"")
            with patch.object(pre, "probe", return_value="new driver"):
                self.assertFalse(self.provision())
            self.assertEqual(train.call_count, 4)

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
