"""Run with python -B -m unittest discover -s tools/ntc."""
from argparse import Namespace
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

from blake3 import blake3
from PIL import Image

import pack


class SurfaceTests(unittest.TestCase):
    def test_dds_round_trip_and_partial_edge_blocks(self):
        for fmt, (_, block, _, channels) in pack.FORMATS.items():
            with self.subTest(fmt=fmt):
                s = pack.Surface(fmt, 129, 131)
                data = bytes(33 * 33 * block)
                self.assertEqual(s.size, len(data))
                self.assertEqual(s.unpack_dds(s.dds(data)), data)
                im = s.image(data)
                self.assertEqual(im.size, (129, 131))
                self.assertEqual(pack.quality(im, im, channels), dict.fromkeys(channels, 100.0))

    def test_unsupported_geometry_or_signed_formats(self):
        for shape in [(81, 128, 128), (84, 128, 128), (80, 127, 128),
                      (80, 128, 4097), (98, 4096, 4096)]:
            with self.subTest(shape=shape), self.assertRaises(ValueError):
                pack.Surface(*shape)

    def test_dx10_geometry_type_and_length_must_match(self):
        s = pack.Surface(79, 128, 256)
        raw = s.dds(bytes(s.size))
        for off, value in [(0, 0), (4, 125), (12, 255), (16, 129), (24, 0),
                           (28, 2), (76, 33), (80, 0), (84, 0), (128, 79),
                           (128, 81), (128, 71), (132, 4), (136, 4), (140, 2)]:
            changed = bytearray(raw)
            struct.pack_into("<I", changed, off, value)
            with self.subTest(off=off, value=value), self.assertRaises(ValueError):
                s.unpack_dds(changed)
        for malformed in (raw[:147], raw[:-1], raw + b"\x00"):
            with self.assertRaises(ValueError):
                s.unpack_dds(malformed)

    def test_quality_checks_alpha_coverage_peak_and_each_channel(self):
        original = Image.new("RGBA", (16, 16), (0, 0, 0, 128))
        changed = original.copy()
        for alpha in (127, 145):
            changed.putpixel((0, 0), (0, 0, 0, alpha))
            with self.assertRaisesRegex(ValueError, "alpha"):
                pack.quality(original, changed, "RGBA")
        red = Image.new("RGBA", (16, 16), (255, 0, 0, 128))
        self.assertEqual(pack.quality(original, red, "RGBA"),
                         {"R": 0.0, "G": 100.0, "B": 100.0, "A": 100.0})


class PackTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.pack = self.root / "pack"
        self.pack.mkdir()
        self.key = "a" * 64
        self.path = self.root / (self.key + ".bc")
        self.s = pack.Surface(80, 128, 128)
        self.blocks = bytes(self.s.size)
        h = blake3(self.blocks).hexdigest()
        self.capture = f"ABCN1 80 128 128 {h}\n".encode() + self.blocks
        self.path.write_bytes(self.capture)
        self.args = Namespace(root=self.root, steps=2000, bpp=3.5, min_psnr=35)

    def test_rejects_bad_sdk_before_training(self):
        sdk = self.root / "sdk"
        sdk.mkdir()
        (sdk / "ntc-cli.exe").write_bytes(b"unexpected binary")
        with self.assertRaisesRegex(ValueError, "unexpected NVIDIA"):
            pack.verify_sdk(self.root)

    def test_capture_validation(self):
        self.assertEqual(pack.capture(self.path), (self.s, self.blocks))
        for data in [b"", self.capture[1:], self.capture[:-1], self.capture + b"!",
                     self.capture[:-1] + b"!", self.capture.replace(b"ABCN1", b"ABCN2")]:
            self.path.write_bytes(data)
            with self.assertRaises(ValueError):
                pack.capture(self.path)
        with self.assertRaisesRegex(ValueError, "filename"):
            pack.capture(self.path.with_name("foo.bc"))

    @staticmethod
    def train(cli, work, args, timeout):
        (work / "surface.ntc").write_bytes(b"fixture")
        return 0.25

    def test_repair_uses_stable_sdk_settings_and_validates_quality(self):
        self.args.compatible = True
        bad = bytes([255]) * self.s.size
        with patch.object(pack, "run", side_effect=self.train) as run, \
             patch.object(pack, "transcode", return_value=(bad, 0.1)), \
             self.assertRaisesRegex(ValueError, "PSNR"):
            pack.pack_one(self.path, self.args)
        self.assertEqual(run.call_args.args[2][-5:],
                         ["--kPixelsPerBatch", "32", "--stableTraining", "--randomSeed", "7"])
        self.assertFalse(list(self.pack.iterdir()))

    def test_nonshrinking_texture_never_published(self):
        def oversized(cli, work, args, timeout):
            (work / "surface.ntc").write_bytes(bytes(len(self.blocks)))
            return 0.1
        with patch.object(pack, "run", oversized), self.assertRaisesRegex(ValueError, "no size reduction"):
            pack.pack_one(self.path, self.args)
        self.assertFalse(list(self.pack.iterdir()))

    def test_publish_only_after_verified_transcode(self):
        with patch.object(pack, "run", self.train), \
             patch.object(pack, "transcode", return_value=(self.blocks, 0.1)):
            result = pack.pack_one(self.path, self.args)
        ntc = self.pack / (self.key + ".ntc")
        meta = self.pack / (self.key + ".meta")
        self.assertEqual(result["status"], "packed")
        self.assertEqual(ntc.read_bytes(), b"fixture")
        marker = meta.read_bytes()
        self.assertEqual(marker.split(), [
            b"ANTC1", b"80", b"128", b"128", blake3(b"fixture").hexdigest().encode(),
            blake3(self.blocks).hexdigest().encode(), b"100.0000",
        ])
        wrong = bytes([255]) * len(self.blocks)
        with patch.object(pack, "run", self.train), \
             patch.object(pack, "transcode", return_value=(wrong, 0.1)), \
             self.assertRaisesRegex(ValueError, "PSNR"):
            pack.pack_one(self.path, self.args)
        self.assertEqual(meta.read_bytes(), marker)
        self.assertEqual(ntc.read_bytes(), b"fixture")
        self.assertEqual(self.path.read_bytes(), self.capture)
        self.assertEqual(set(self.pack.iterdir()), {ntc, meta})


class BatchTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.incoming = self.root / "incoming"
        self.pack = self.root / "pack"
        self.journal = self.root / "prepare.jsonl"
        self.incoming.mkdir()
        self.pack.mkdir()
        self.args = Namespace(root=self.root, steps=4000, bpp=2.0, min_psnr=35., limit=64,
                              replace=False, retry_rejected=False)

    def sample(self, number, width=256, fill=0):
        payload = bytes([fill]) * pack.Surface(80, width, width).size
        header = f"ABCN1 80 {width} {width} {blake3(payload).hexdigest()}\n"
        path = self.incoming / f"{number:064x}.bc"
        path.write_bytes(header.encode() + payload)
        return path

    def test_limit_counts_new_attempts_only_and_resumes_after_all_rejected(self):
        paths = [self.sample(i) for i in range(66)]
        with patch.object(pack, "_train", side_effect=ValueError("PSNR too low")) as train:
            first = list(pack.batch(self.args))
            self.assertEqual((first[-1]["rejected"], first[-1]["remaining"]), (64, 2))
            second = list(pack.batch(self.args))
            self.assertEqual([x["key"] for x in second[:-1]], [p.stem for p in paths[64:]])
            self.assertEqual((second[-1]["previous"], second[-1]["remaining"]), (64, 0))
            self.assertEqual(list(pack.batch(self.args))[-1]["previous"], 66)
            self.assertEqual(train.call_count, 66)

    def test_legacy_rejections_completed_packs_small_inputs_and_broken_last_line(self):
        small, old, done, fresh = (self.sample(0, 128), self.sample(1), self.sample(2), self.sample(3))
        self.journal.write_bytes((json.dumps(dict(status="rejected", key=old.stem)) +
                                  "\n" + json.dumps(dict(status="rejected", key=done.stem)) +
                                  '\n{"broken":').encode())
        for ext in (".meta", ".ntc"):
            (self.pack / (done.stem + ext)).write_bytes(b"keep")
        with patch.object(pack, "_train", side_effect=ValueError("alpha")) as train:
            batch = list(pack.batch(self.args))
        self.assertEqual(train.call_count, 1)
        self.assertEqual(batch[0]["key"], fresh.stem)
        self.assertEqual([batch[-1][k] for k in ("skipped", "small", "previous")], [1, 1, 1])
        self.assertEqual(json.loads(self.journal.read_bytes().splitlines()[-2])["key"], fresh.stem)
        self.assertTrue(small.exists())
        self.assertTrue(all(f.read_bytes() == b"keep" for f in self.pack.iterdir()))

    def test_corrected_capture_new_profile_and_explicit_retry(self):
        self.sample(1)
        with patch.object(pack, "_train", side_effect=ValueError("too big")) as train:
            list(pack.batch(self.args))
            self.sample(1, fill=1)
            list(pack.batch(self.args))
            self.args.bpp = 1.
            list(pack.batch(self.args))
            self.assertEqual(list(pack.batch(self.args))[-1]["previous"], 1)
            self.args.retry_rejected = True
            list(pack.batch(self.args))
            self.assertEqual(train.call_count, 4)

    def test_partial_pack_and_damaged_capture_cannot_block_a_later_attempt(self):
        partial = self.sample(1)
        marker = self.pack / (partial.stem + ".meta")
        marker.write_bytes(b"keep")
        self.sample(2).write_bytes(b"damaged")
        fresh = self.sample(3)
        self.args.limit = 1
        with patch.object(pack, "run", PackTests.train), \
             patch.object(pack, "transcode", return_value=(bytes(32768), 0.1)):
            batch = list(pack.batch(self.args))
        self.assertEqual(batch[-1]["invalid"], 2)
        self.assertEqual(batch[-1]["packed"], 1)
        self.assertEqual(marker.read_bytes(), b"keep")
        self.assertEqual((self.pack / (fresh.stem + ".ntc")).read_bytes(), b"fixture")


if __name__ == "__main__":
    unittest.main()
