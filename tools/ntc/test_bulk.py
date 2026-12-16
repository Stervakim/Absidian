import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import bulk
import pack


class QueueTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.src = self.root / "bulk" / "incoming"
        self.src.mkdir(parents=True)
        (self.root / "pack").mkdir()
        (self.root / "incoming").mkdir()
        data = bytes(32768)
        self.key = pack.blake3(data).hexdigest()
        self.src.joinpath(self.key + ".bc").write_bytes(
            f"ABCN1 80 256 256 {self.key}\n".encode() + data
        )
        self.states = []
        for obj, func, value in [(pack, "verify_sdk", None), (bulk, "playing", False),
                                 (bulk.time, "sleep", None), (bulk, "MIN_FREE", 0)]:
            p = patch.object(obj, func, value) if func == "MIN_FREE" else patch.object(obj, func, return_value=value)
            p.start()
            self.addCleanup(p.stop)

    def notify(self, state, **detail):
        self.states.append((state, detail))

    def test_process_names(self):
        self.assertTrue(bulk.game("vodka.exe"))
        self.assertTrue(bulk.game("VODKA-NTC-R3.EXE"))
        self.assertFalse(bulk.game("vodka-launcher.exe"))

    def test_wait_then_resume_and_skip_rejected(self):
        bulk.playing.side_effect = [True, True, False, False, False]
        with patch.object(pack, "_train", side_effect=ValueError("PSNR 21 below target")) as train:
            bulk.work(self.root, self.notify)
            self.assertEqual(self.states[0][0], "waiting")
            bulk.time.sleep.assert_called_once_with(10)
            bulk.playing.side_effect = None
            bulk.work(self.root, self.notify)
            self.assertEqual(train.call_count, 1)
            self.assertEqual(self.states[-1][1]["rejected"], 1)

    def test_repeated_sdk_failure_stops_without_permanent_rejection(self):
        with patch.object(pack, "_train", side_effect=ValueError("ntc-cli returned 1")) as train:
            with self.assertRaises(ValueError):
                bulk.work(self.root, self.notify)
            self.assertEqual(train.call_count, 3)
            self.assertFalse(pack.rejections(self.src.parent / "prepare.jsonl", bulk.PROFILE))

    def test_pack_promotion_and_resume(self):
        def train(key, surface, bc, args):
            payload = b"fixture"
            digest = pack.blake3(payload).hexdigest()
            out = args.root / "pack"
            (out / (key + ".ntc")).write_bytes(payload)
            (out / (key + ".meta")).write_text(f"ANTC1 80 256 256 {digest} {digest} 38\n")
            return dict(key=key, status="packed")

        with patch.object(pack, "_train", side_effect=train) as trainer:
            bulk.work(self.root, self.notify)
            bulk.work(self.root, self.notify)
            self.assertEqual(trainer.call_count, 1)
            self.assertEqual(bulk.manifest(self.root / "pack", self.key), 32768)
            self.assertEqual(self.states[-1][0], "complete")

    def test_preserve_full_playback_set(self):
        live = self.root / "pack"
        for i in range(64):
            (live / f"{i:064x}.meta").touch()
        bulk.promote(self.root, self.key)
        self.assertFalse((live / (self.key + ".meta")).exists())

    def test_stop_if_space_low(self):
        with patch.object(bulk, "MIN_FREE", 1 << 60), patch.object(pack, "_train") as train:
            with self.assertRaises(OSError):
                bulk.work(self.root, self.notify)
            train.assert_not_called()
