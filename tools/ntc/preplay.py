"""Reference-PC export and Windows launcher preflight. No remote data or code."""
import argparse
import threading
import queue
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time

import bulk
import ntc_repair as repair
import pack

ENCODER = "RTXNTC-0.10.1-beta"
PROFILE = [4000, 2.0, 35]
LIMIT = 1 << 20
PORTABLE = "reference-v1.ntci"
LOCAL = "textures-v1.tsv"
READY = "ready-v1.txt"


class Cancelled(Exception):
    pass


def emit(stage, done=0, total=0):
    print(stage, done, total, flush=True)


def atomic(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as out:
        tmp = Path(out.name)
        try:
            out.write(data)
            out.flush()
        except BaseException:
            out.close()
            tmp.unlink(missing_ok=True)
            raise
    try:
        tmp.replace(path)
    finally:
        tmp.unlink(missing_ok=True)


def digest(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"not a regular file: {path.name}")
    h = pack.blake3()
    with path.open("rb") as f:
        while block := f.read(1024 * 1024):
            h.update(block)
    return h.hexdigest()


def header(game_hash):
    return dict(schema="Absidian-NTC-1", game=game_hash, encoder=ENCODER,
                sdk=pack.SDK, profile=PROFILE, format="ABCN1", decode="vk-no-coop-no-dither")


def encode(game_hash, approved):
    # The binary part contains exactly two BLAKE3 hashes per record, no file paths.
    if not approved or len(approved) > LIMIT:
        raise ValueError("invalid number of approved entries")
    raw = json.dumps(header(game_hash), sort_keys=True, separators=(",", ":")).encode() + b"\n"
    raw += b"".join(bytes.fromhex(k + approved[k]) for k in sorted(approved))
    return raw + pack.blake3(raw).digest()


def decode(raw, game_hash):
    if len(raw) > 64 * LIMIT + 4096 or pack.blake3(raw[:-32]).digest() != raw[-32:]:
        raise ValueError("invalid reference checksum")
    line, body = raw[:-32].split(b"\n", 1)
    if len(line) > 4096 or json.loads(line) != header(game_hash):
        raise ValueError("incompatible reference game, encoder or profile")
    if not body or len(body) % 64 or len(body) > 64 * LIMIT:
        raise ValueError("bad reference length")
    entries = {}
    for i in range(0, len(body), 64):
        key = body[i:i + 32].hex()
        if key in entries:
            raise ValueError("duplicate reference key")
        entries[key] = body[i + 32:i + 64].hex()
    return entries


def local_index(root, game_hash):
    path = root / LOCAL
    rows = {}
    with path.open("r", encoding="utf-8") as f:
        if f.readline(512).strip().split("\t") != ["ANTCINDEX1", game_hash, "4000", "2.0", "35"]:
            raise ValueError("incompatible local index")
        for line in f:
            key, stamp, _, offset, size = line.rstrip("\r\n").split("\t")
            if (not pack.KEY.fullmatch(key) or not pack.KEY.fullmatch(stamp) or key in rows
                    or len(rows) >= LIMIT or int(offset) < 0 or int(size) <= 0):
                raise ValueError("bad local index record")
            rows[key] = stamp
    if not rows:
        raise ValueError("no local candidates")
    return rows


def inventory(game, game_hash, helper):
    # The stamp is local only. Per-level hashes remain mandatory before training.
    files = []
    for group in ("data", "pack"):
        folder = game / group
        if not folder.is_dir() or folder.is_symlink() or os.path.isjunction(folder):
            raise ValueError("invalid game folder")
        for p in folder.rglob("*.ttpf"):
            stat = p.stat()
            files.append((p.relative_to(game).as_posix(), stat.st_size, stat.st_mtime_ns, stat.st_ino))
    if not files:
        raise ValueError("game has no archives")
    return pack.blake3(json.dumps([game_hash, digest(helper), sorted(files)]).encode()).hexdigest()


def ensure_local(root, game, game_hash, check, target=None):
    helper = root.parent / "ntc_archive.exe"
    index, stamp = root / LOCAL, root / "inventory-v1.txt"
    selection = b"" if target is None else b"".join(bytes.fromhex(k + v) for k, v in sorted(target.items()))
    if target is not None:
        atomic(root / "requested-v1.bin", selection)
    current = inventory(game, game_hash, helper)
    identity = "v2" + current + pack.blake3(selection).hexdigest()
    if (index.is_file() and stamp.is_file() and
            stamp.read_bytes() == (identity + digest(index)).encode()):
        entries = local_index(root, game_hash)
        available = {p.stem for p in (root / "bulk/incoming").glob("*.bc")}
        if entries.keys() <= available:
            return entries
    emit("INDEX")
    if shutil.disk_usage(root).free < bulk.MIN_FREE:
        raise OSError("insufficient free disk space")
    # Keep cancellation responsive during decoding of a large individual archive.
    mode = "index" if target is None else "client"
    with subprocess.Popen([str(helper), str(root), mode, str(game)], cwd=root,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          creationflags=subprocess.CREATE_NO_WINDOW) as child:
        messages = queue.Queue()

        def read():
            for line in child.stdout:
                messages.put(line.decode("utf8", "replace").strip())
            messages.put(None)

        threading.Thread(target=read, daemon=True).start()
        try:
            while True:
                check()
                try:
                    line = messages.get(timeout=0.25)
                except queue.Empty:
                    continue
                if line is None:
                    break
                print(line[:512], flush=True)
            if child.wait() != 0:
                raise ValueError("archive indexing failed")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
    check()
    if inventory(game, game_hash, helper) != current:
        raise ValueError("game files changed while indexing")
    entries = local_index(root, game_hash)
    atomic(stamp, (identity + digest(index)).encode())
    return entries


def gpu_supported(cuda, vk):
    device = re.search(r"Device 0:\s+(.+?) \(compute capability (\d+)\.(\d+),", cuda)
    adapter = re.search(r"Adapter 0:\s+(.+?) \(\d+ MB", vk)
    return bool(device and adapter and device[1] == adapter[1] and int(device[2]) >= 7)


def probe(root, sdk=None):
    sdk = root / "sdk" if sdk is None else sdk
    pack.verify_sdk_dir(sdk)

    def run(*args):
        return subprocess.check_output([str(sdk / "ntc-cli.exe"), *args], cwd=root,
                                       stderr=subprocess.STDOUT, timeout=25,
                                       creationflags=subprocess.CREATE_NO_WINDOW).decode("utf8", "replace")
    cuda, vk = run("--listCudaDevices"), run("--listAdapters", "--vk")
    if not gpu_supported(cuda, vk):
        return False
    # Use the hardware description and driver build, never a serial number.
    driver = Path(os.environ["SystemRoot"]) / "System32" / "nvcuda.dll"
    stat = driver.stat()
    names = re.sub(r"\d+ MB VRAM", "VRAM", cuda + vk)
    return pack.blake3(f"{names}|{stat.st_size}|{stat.st_mtime_ns}".encode()).hexdigest()


def profiles(root):
    # Old experiments with a different bit rate must never enter a 2.0 bpp reference.
    accepted = set()
    for folder in (root, root / "bulk"):
        journal = folder / "prepare.jsonl"
        if not journal.is_file():
            continue
        with journal.open("rb") as f:
            for line in f:
                try:
                    row = json.loads(line)
                except (UnicodeDecodeError, json.JSONDecodeError):
                    continue
                if (isinstance(row, dict) and row.get("status") == "packed"
                        and isinstance(row.get("key"), str)):
                    if row.get("profile", [4000, row.get("bpp", 2.0), 35]) == PROFILE:
                        accepted.add(row["key"])
                    else:
                        accepted.discard(row["key"])
    return accepted


def valid_pair(root, key, surface):
    for folder in (root / "pack", root / "bulk/pack"):
        if not any((folder / (key + suffix)).exists() for suffix in (".meta", ".ntc")):
            continue
        if bulk.manifest(folder, key) != surface.size:
            return False
        fields = (folder / (key + ".meta")).read_text("ascii").split()
        return pack.Surface(*map(int, fields[1:4])) == surface
    return False


def verified(root, local):
    found = {}
    for key in profiles(root) & local.keys():
        src = root / "bulk/incoming" / (key + ".bc")
        try:
            if digest(src) == local[key] and valid_pair(root, key, pack.capture(src)[0]):
                found[key] = local[key]
        except (ValueError, OSError):
            continue
    return found


@contextmanager
def lock_queue(root, check):
    import msvcrt
    folder = root / "bulk"
    folder.mkdir(exist_ok=True)
    with (folder / "worker.lock").open("a+b") as lock:
        lock.seek(0)
        while True:
            check()
            try:
                msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                break
            except PermissionError:
                try:
                    status = json.loads((folder / "status.json").read_text("utf8"))
                    emit("WAITING", int(status["processed"]), int(status["total"]))
                except (OSError, ValueError, KeyError, TypeError):
                    emit("WAITING")
                time.sleep(1)
        yield


def export(root, game_hash):
    rows = verified(root, local_index(root, game_hash))
    if not rows:
        raise ValueError("no validated reference entries yet")
    atomic(root / PORTABLE, encode(game_hash, rows))
    print(f"Reference export: {len(rows)} approved records", flush=True)


def cache_identity(root, local, target, context):
    """Reuse a completed pass only for an unchanged index, packs and decision logs."""
    h = pack.blake3()
    h.update(context.encode())
    for key in sorted(local):
        h.update((key + local[key]).encode())
    if target is not None:
        h.update(b"client")
        for key in sorted(target):
            h.update((key + target[key]).encode())
    for folder in (root / "bulk/incoming", root / "bulk/pack", root / "pack"):
        entries = []
        with os.scandir(folder) as files:
            for f in files:
                if f.name.endswith((".ntc", ".meta", ".bc")):
                    info = f.stat(follow_symlinks=False)
                    entries.append((f.name, info.st_size, info.st_mtime_ns, info.st_file_attributes))
        h.update(json.dumps(sorted(entries)).encode())
    for path in (root / repair.LEDGER, root / READY, root / PORTABLE, root / "bulk/prepare.jsonl", root / "prepare.jsonl"):
        h.update(digest(path).encode() if path.is_file() else b"-")
    return h.hexdigest().encode()


def provision(root, game, check, repairs_only=False):
    check()
    emit("REPAIR" if repairs_only else "VERIFY")
    device = probe(root)
    if not device:
        raise ValueError("CUDA and Vulkan device 0 do not support this profile")
    game_hash = digest(game / "game_scarlett_master.exe")
    reference = (root / "reference.flag").is_file()
    target = None if reference else decode(pack.read_limited(root / PORTABLE, 64 * LIMIT + 4096), game_hash)
    with lock_queue(root, check):
        if bulk.playing():
            raise ValueError("another game process is active")
        local = ensure_local(root, game, game_hash, check, target)
        candidates = local if reference else {
            k: v for k, v in target.items() if local.get(k) == v
        }
        if not candidates:
            raise ValueError("no matching local textures")
        folder = root / "bulk"
        (folder / "pack").mkdir(exist_ok=True)
        (root / "pack").mkdir(exist_ok=True)
        receipt = root / "prepared-v1.txt"
        ready_file = root / READY
        context = pack.blake3(json.dumps([header(game_hash), device, repair.POLICY],
                                          sort_keys=True).encode()).hexdigest()
        pending = repair.pending(root) & candidates.keys()
        if repairs_only and not pending:
            return False
        if (not pending and receipt.is_file() and ready_file.is_file()
                and receipt.read_bytes() == cache_identity(root, candidates, target, context)):
            check()
            print("NTC verified local cache reused", flush=True)
            return ready_file.stat().st_size != 0
        known = profiles(root)
        journal = folder / "prepare.jsonl"
        rejected = pack.rejections(journal, PROFILE)
        states = repair.load(root, context)
        approved = {}
        selected = candidates
        if repairs_only:
            selected = {k: candidates[k] for k in sorted(pending)}
            if ready_file.is_file():
                for key in ready_file.read_text("ascii").splitlines():
                    if key in candidates and key not in pending:
                        approved[key] = candidates[key]
        skipped = 0
        transient = False
        total = len(selected)
        phase = "REPAIR" if repairs_only else "PREPARE"
        emit(phase, 0, total)
        processed = []
        with journal.open("a+b") as log, (root / repair.LEDGER).open("a+b") as ledger:
            for stream in (log, ledger):
                if stream.tell():
                    stream.seek(-1, 2)
                    if stream.read(1) != b"\n":
                        stream.write(b"\n")
            for n, (key, stamp) in enumerate(selected.items(), 1):
                check()
                if n % 64 == 0:
                    emit(phase, n - 1, total)
                path = folder / "incoming" / (key + ".bc")
                try:
                    if digest(path) != stamp:
                        skipped += 1
                        continue
                    surface, data = pack.capture(path)
                except (OSError, ValueError):
                    skipped += 1
                    continue
                # A reference candidate that never qualified for the index
                # isn't a broken client pack. Avoid retraining bulk rejects.
                if (reference and key not in known and key not in pending and key not in states
                        and rejected.get(key) == pack.blake3(data).hexdigest()):
                    continue
                try:
                    success, _ = repair.recover(
                        root, context, check, emit, key, stamp, surface, data, PROFILE,
                        known, states.get(key), key in pending, log, ledger, n - 1, total)
                except OSError as exc:
                    if shutil.disk_usage(folder).free < bulk.MIN_FREE:
                        raise
                    transient = True
                    skipped += 1
                    print(f"NTC deferred {key}: {str(exc)[:180]}", flush=True)
                    continue
                if success:
                    approved[key] = stamp
                if key in pending:
                    # The ledger is flushed. A cancelled batch must not mistake
                    # this request for a second runtime failure on the next Play.
                    (root / "repair-pending" / (key + ".retry")).unlink(missing_ok=True)
                    processed.append(key)
        check()
        emit(phase, total, total)
        print(f"NTC eligible={len(candidates)} ready={len(approved)} invalid={skipped} "
              f"recovery_requests={len(processed)} reference={reference}", flush=True)
        if reference and not repairs_only:
            # Never include machine-only repair profiles in a portable file.
            portable = {k: approved[k] for k in profiles(root) & approved.keys()}
            if portable:
                atomic(root / PORTABLE, encode(game_hash, portable))
        atomic(ready_file, "".join(k + "\n" for k in sorted(approved)).encode("ascii"))
        if not repairs_only and not transient:
            atomic(receipt, cache_identity(root, candidates, target, context))
        return bool(approved)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--game", type=Path, required=True)
    parser.add_argument("--cancel", type=Path)
    parser.add_argument("--repairs-only", action="store_true")
    parser.add_argument("--export", action="store_true")
    parser.add_argument("--follow", action="store_true")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent

    def check():
        if args.cancel and (not args.cancel.parent.is_dir() or args.cancel.exists()):
            raise Cancelled()

    try:
        if args.export or args.follow:
            if not (root / "reference.flag").is_file():
                raise ValueError("export is only enabled on the reference PC")
            pack.verify_sdk(root)
            game_hash = digest(args.game / "game_scarlett_master.exe")
            if args.follow:
                # The existing standalone queue can be running before Play.
                last = -1
                while True:
                    status = json.loads((root / "bulk/status.json").read_text("utf8"))
                    if status["state"] in ("complete", "error"):
                        break
                    count = status.get("packed", 0)
                    if count >= last + 512:
                        export(root, game_hash)
                        last = count
                    time.sleep(30)
            export(root, game_hash)
            return 0
        return 0 if provision(root, args.game, check, args.repairs_only) else 2
    except Cancelled:
        return 3
    except (ValueError, OSError, subprocess.SubprocessError) as exc:
        print(f"BCn fallback: {str(exc)[:480]}", flush=True)
        return 2


if __name__ == "__main__":
    sys.exit(main())
