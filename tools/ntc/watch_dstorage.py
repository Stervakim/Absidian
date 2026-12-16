"""Follow completed DirectStorage BCn writes for one already running Windows game."""
from pathlib import Path
import argparse
import ctypes
from ctypes import wintypes
import json
import os
import shutil
import struct
import time
import zlib
from blake3 import blake3

RECORD = struct.Struct("<4Q4IQ4I")


def collect(cache, dest, first, running):
    dest.mkdir(parents=True, exist_ok=True)
    stats = dict(first=first, cursor=first, collected=0, duplicates=0, skipped=0, bytes=0)
    with (dest / "observations.jsonl").open("a", encoding="utf8") as journal:
        while True:
            active = running()
            with (cache / "index.bin").open("rb") as index, (cache / "data.bin").open("rb") as data:
                if index.read(12) != b"larp dstorag":
                    raise ValueError("unexpected cache")
                index.seek(48 + stats["cursor"] * RECORD.size)
                for _ in range(128):
                    row = index.read(RECORD.size)
                    if len(row) != RECORD.size:
                        break
                    _, size, _, offset, src, mid, length, opts, pos, n, _, crc, _ = RECORD.unpack(row)
                    if opts not in (2, 6, 8, 10, 14) or not 1 <= length <= 8 << 20 or not 1 <= n <= 2048:
                        stats["skipped"] += 1
                    else:
                        data.seek(pos + 56)
                        name = data.read(n).decode("utf8", "replace").replace("\\", "/").lower()
                        raw = data.read(length)
                        if len(raw) != length and active:
                            break
                        if (not name.endswith(".ttpf") or len(raw) != length or zlib.crc32(raw) != crc
                                or offset + src > size):
                            stats["skipped"] += 1
                        else:
                            key = blake3(raw).hexdigest()
                            path = dest / (key + ".tiled")
                            if not path.exists():
                                if shutil.disk_usage(dest).free < (12 << 30) + length:
                                    raise OSError("12 GiB free space reserve reached")
                                with path.open("xb") as f:
                                    f.write(raw)
                                stats["collected"] += 1
                                stats["bytes"] += length
                            else:
                                stats["duplicates"] += 1
                            journal.write(json.dumps(dict(id=key, archive=name.removeprefix("g:/./"),
                                                          offset=offset, packed=src, size=length,
                                                          codec=opts >> 1, crc=crc)) + "\n")
                    stats["cursor"] += 1
                end = os.fstat(index.fileno()).st_size
            journal.flush()
            done = not active and 48 + (stats["cursor"] + 1) * RECORD.size > end
            temp = dest / "status.tmp"
            temp.write_text(json.dumps(dict(stats, state="complete" if done else "collecting")))
            temp.replace(dest / "status.json")
            if done:
                return
            time.sleep(0.25 if 48 + (stats["cursor"] + 1) * RECORD.size <= end else 3)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("cache", type=Path)
    ap.add_argument("dest", type=Path)
    ap.add_argument("pid", type=int)
    ap.add_argument("first", type=int)
    args = ap.parse_args()
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    handle = kernel.OpenProcess(0x00100000, False, args.pid)
    if not handle:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        collect(args.cache, args.dest, args.first, lambda: kernel.WaitForSingleObject(handle, 0) == 258)
    finally:
        kernel.CloseHandle(handle)
