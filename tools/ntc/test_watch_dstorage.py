from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from types import SimpleNamespace
import json
import zlib

import watch_dstorage as watch


class SessionCacheTests(unittest.TestCase):
    def test_follow_only_complete_verified_writes(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            out = root / "tiled"
            src = b"some tiled bytes"
            name = b"g:\\.\\data\\sample.ttpf"
            (root / "data.bin").write_bytes(bytes(56) + name + src)

            def row(crc):
                return watch.RECORD.pack(0, 2048, 0, 512, 16, 0, len(src), 2,
                                         0, len(name), 0, crc, 0)

            good = row(zlib.crc32(src))
            (root / "index.bin").write_bytes(b"larp dstorag".ljust(48, b"\0") + good * 3 + row(0) + good[:22])
            with patch.object(watch.shutil, "disk_usage", return_value=SimpleNamespace(free=1 << 30)):
                with self.assertRaisesRegex(OSError, "free space reserve"):
                    watch.collect(root, out, 1, lambda: False)
            with patch.object(watch.shutil, "disk_usage", return_value=SimpleNamespace(free=20 << 30)):
                watch.collect(root, out, 1, lambda: False)
            state = json.loads((out / "status.json").read_text())
            self.assertEqual(state["state"], "complete")
            self.assertEqual(state["collected"], 1)
            self.assertEqual(state["duplicates"], 1)
            self.assertEqual(state["skipped"], 1)
            self.assertEqual(state["cursor"], 4)
            self.assertEqual(next(out.glob("*.tiled")).read_bytes(), src)
