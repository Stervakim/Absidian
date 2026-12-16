"""Offline NTC archive queue. Run with the same venv as prepare.py on Windows."""
import argparse
import ctypes
from ctypes import wintypes as wt
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

import pack

PROFILE = [4000, 2.0, 35.0]
MIN_FREE = 8 << 30


def game(name):
    name = name.lower()
    return name in {"vodka.exe", "larp.exe", "absidian.exe", "game_scarlett_master.exe"} or (
        name.startswith("vodka-ntc-") and name.endswith(".exe")
    )


def playing():
    """Only enumerate executable names. Failure must stop training."""
    class Entry(ctypes.Structure):
        _fields_ = [
            ("size", wt.DWORD), ("usage", wt.DWORD), ("pid", wt.DWORD),
            ("heap", ctypes.c_size_t), ("module", wt.DWORD), ("threads", wt.DWORD),
            ("parent", wt.DWORD), ("priority", wt.LONG), ("flags", wt.DWORD),
            ("name", wt.WCHAR * 260),
        ]

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    snap = kernel.CreateToolhelp32Snapshot
    snap.argtypes, snap.restype = [wt.DWORD, wt.DWORD], wt.HANDLE
    first, following = kernel.Process32FirstW, kernel.Process32NextW
    for func in (first, following):
        func.argtypes, func.restype = [wt.HANDLE, ctypes.POINTER(Entry)], wt.BOOL
    kernel.CloseHandle.argtypes = [wt.HANDLE]
    handle = snap(2, 0)
    if handle == ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        entry = Entry()
        entry.size = ctypes.sizeof(entry)
        if not first(handle, ctypes.byref(entry)):
            raise ctypes.WinError(ctypes.get_last_error())
        while True:
            if game(entry.name):
                return True
            if not following(handle, ctypes.byref(entry)):
                error = ctypes.get_last_error()
                if error != 18:  # ERROR_NO_MORE_FILES
                    raise ctypes.WinError(error)
                return False
    finally:
        kernel.CloseHandle(handle)


def quality_failure(exc):
    return isinstance(exc, ValueError) and str(exc).startswith(
        ("no size reduction:", "PSNR ", "alpha coverage or peak alpha error rejected")
    )


def manifest(folder, key):
    meta, payload = folder / (key + ".meta"), folder / (key + ".ntc")
    if not meta.exists() and not payload.exists():
        return None
    data = pack.read_limited(meta, 512).decode("ascii").split()
    if len(data) != 7 or data[0] != "ANTC1" or not 35 <= float(data[6]) <= 100:
        raise ValueError(f"invalid metadata {key}")
    spec = pack.Surface(*map(int, data[1:4]))
    blob = pack.read_limited(payload, pack.NTC_MAX)
    if (len(blob) >= spec.size or not pack.KEY.fullmatch(data[5])
            or pack.blake3(blob).hexdigest() != data[4]):
        raise ValueError(f"invalid NTC payload {key}")
    return spec.size


def promote(root, key):
    """Retain the original playback packs. Only fill vacant preload slots."""
    live, src = root / "pack", root / "bulk" / "pack"
    slots = list(live.glob("*.meta"))
    if len(slots) >= 64 or (live / (key + ".meta")).exists():
        return
    size = manifest(src, key)
    if not size or sum(manifest(live, p.stem) for p in slots) + size > 64 << 20:
        return
    for suffix in (".ntc", ".meta"):
        target, source = live / (key + suffix), src / (key + suffix)
        try:
            target.hardlink_to(source)
        except FileExistsError:
            if not target.samefile(source):
                raise


def work(root, notify):
    bulk = root / "bulk"
    (bulk / "pack").mkdir(exist_ok=True)
    pack.verify_sdk(bulk)
    src = bulk / "incoming"
    tasks = sorted(src.glob("*.bc"))
    if not tasks or any(not pack.KEY.fullmatch(p.stem) for p in tasks):
        raise ValueError("invalid bulk inbox")
    # Prefer samples from the user's route, then the remaining keys.
    known = {p.stem for p in (root / "incoming").glob("*.bc")}
    tasks.sort(key=lambda p: p.stem not in known)
    options = argparse.Namespace(root=bulk, steps=PROFILE[0], bpp=PROFILE[1], min_psnr=PROFILE[2])
    journal = bulk / "prepare.jsonl"
    rejected = pack.rejections(journal, PROFILE)
    stats = dict(total=len(tasks), processed=0, packed=0, existing=0, rejected=0)

    def wait_idle():
        if (bulk / "pause.flag").exists() or playing():
            notify("waiting", **stats)
            while (bulk / "pause.flag").exists() or playing():
                time.sleep(10)
        if shutil.disk_usage(bulk).free < MIN_FREE:
            raise OSError("less than 8 GiB free")

    wait_idle()
    with journal.open("a+b") as log:
        if log.tell():
            log.seek(-1, 2)
            if log.read(1) != b"\n":
                log.write(b"\n")

        def record(item):
            log.write((json.dumps(item) + "\n").encode())
            log.flush()

        for path in tasks:
            key = path.stem
            wait_idle()
            if manifest(bulk / "pack", key):
                promote(root, key)
                stats["packed"] += 1
            elif manifest(root / "pack", key):
                stats["existing"] += 1
            else:
                surface, bc = pack.capture(path)
                source = pack.blake3(bc).hexdigest()
                if rejected.get(key) == source:
                    stats["rejected"] += 1
                else:
                    for attempt in range(3):
                        wait_idle()
                        notify("training", **stats, key=key)
                        try:
                            result = pack._train(key, surface, bc, options)
                        except (OSError, ValueError, subprocess.SubprocessError) as exc:
                            if quality_failure(exc):
                                result = dict(status="rejected", key=key, reason=str(exc))
                            else:
                                record(dict(status="error", key=key, reason=str(exc)[:500]))
                                if attempt == 2:
                                    raise
                                time.sleep(30)
                                continue
                        result.update(profile=PROFILE, source=source)
                        record(result)
                        stats[result["status"]] += 1
                        if result["status"] == "packed":
                            promote(root, key)
                        break
            stats["processed"] += 1
            if stats["processed"] % 100 == 0:
                notify("running", **stats)
    notify("complete", **stats)


def main(root):
    import msvcrt

    bulk = root / "bulk"
    with (bulk / "worker.lock").open("a+b") as lock:
        lock.seek(0)
        msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)

        def notify(state, **detail):
            temp = bulk / f"status-{os.getpid()}.tmp"
            status = dict(state=state, pid=os.getpid(), updated=time.strftime("%Y-%m-%d %H:%M:%S"), **detail)
            temp.write_text(json.dumps(status, indent=2), encoding="utf-8")
            for attempt in range(5):
                try:
                    temp.replace(bulk / "status.json")
                    return
                except PermissionError:
                    if attempt == 4:
                        raise
                    time.sleep(0.25)

        try:
            work(root, notify)
        except Exception as exc:
            notify("error", reason=str(exc)[:500])
            raise


if __name__ == "__main__":
    main(Path(__file__).resolve().parent)
