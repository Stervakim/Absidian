"""Run an explicitly requested local compression job; stdout is counts only."""
import argparse
import json
import os
from pathlib import Path
import sys

# Python starts with -I. Only add the private directory of embedded scripts.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import pack
import preplay


def emit(**row):
    print(json.dumps(row), flush=True)


def ordinary(path, directory=False):
    if path.is_symlink() or os.path.isjunction(path):
        return False
    return path.is_dir() if directory else path.is_file()


def local_paths(root, game):
    paths = (root, root / "incoming", root / "pack", root / "bulk",
             root / "bulk/incoming", root / "bulk/pack", root / "prepare.jsonl",
             root / "bulk/prepare.jsonl", root / preplay.LOCAL,
             root / preplay.PORTABLE, game)
    for path in paths:
        if path.is_symlink() or os.path.isjunction(path):
            raise ValueError("linked NTC path")


def snapshot(folder):
    incoming = folder / "incoming"
    if not ordinary(incoming, directory=True):
        return ()
    names = []
    for path in incoming.glob("*.bc"):
        if ordinary(path):
            names.append(path)
            if len(names) > preplay.LIMIT:
                raise ValueError("too many captures")
    complete = []
    for path in sorted(names):
        try:
            shape, payload = pack.capture(path)
            if len(payload) >= pack.BC_MIN:
                complete.append((path, (shape, pack.blake3(payload).hexdigest())))
        except (OSError, ValueError):
            continue
    return tuple(complete)


def refresh(root, game, fresh, check):
    game_hash = preplay.digest(game)
    target = {}
    for key, (sample, expected_source) in fresh.items():
        try:
            if pack.blake3(pack.capture(sample)[1]).hexdigest() == expected_source:
                target[key] = pack.blake3(pack.read_limited(sample, pack.BC_MAX + 128)).hexdigest()
        except (OSError, ValueError):
            continue
    if not target:
        return False

    # Reuse the full archive index if available. If absent or for another
    # game build, use the existing scanner in targeted client mode; only
    # these newly compressed capture IDs and exact sample hashes are sent.
    try:
        index = preplay.local_index(root, game_hash)
    except (OSError, ValueError):
        helper = root.parent / "ntc_archive.exe"
        if not ordinary(helper):
            return False
        index = preplay.ensure_local(root, game.parent, game_hash, check, target)

    verified = preplay.verified(root, index)
    if not any(verified.get(key) == stamp for key, stamp in target.items()):
        return False
    # Never overwrite an existing reference with a partial subset after a
    # targeted scan. Preserve prior entries only for the identical game,
    # encoder and profile and never overwrite a freshly verified stamp.
    reference = root / preplay.PORTABLE
    if reference.is_file():
        try:
            prior = preplay.decode(pack.read_limited(reference, 64 * preplay.LIMIT + 4096), game_hash)
        except (OSError, ValueError):
            prior = {}
        verified = prior | verified
    data = preplay.encode(game_hash, verified)
    if reference.is_file() and pack.read_limited(reference, 64 * preplay.LIMIT + 4096) == data:
        return True
    preplay.atomic(reference, data)
    return True


def run(root, game, sdk):
    import msvcrt
    import shutil
    local_paths(root, game)
    pack.verify_sdk_dir(sdk)
    bulk = root / "bulk"
    root_samples = snapshot(root)
    bulk_samples = snapshot(bulk)
    if not root_samples and not bulk_samples:
        emit(error="no_inputs")
        return
    if len(root_samples) + len(bulk_samples) > preplay.LIMIT:
        raise ValueError("too many captures")

    def check():
        if preplay.bulk.playing():
            raise preplay.Cancelled()
        if shutil.disk_usage(root).free < preplay.bulk.MIN_FREE:
            raise OSError("insufficient free disk space")

    bulk.mkdir(exist_ok=True)
    lock = bulk / "worker.lock"
    if lock.is_symlink() or os.path.isjunction(lock):
        raise ValueError("linked worker lock")
    with lock.open("a+b") as owner:
        owner.seek(0)
        try:
            msvcrt.locking(owner.fileno(), msvcrt.LK_NBLCK, 1)
        except PermissionError:
            emit(error="busy")
            return
        check()
        if not preplay.probe(root, sdk=sdk):
            emit(error="unsupported_gpu")
            return
        packed = rejected = 0
        fresh = {}
        # Archive captures take precedence; don't train an identical runtime
        # capture again. Distinct content remains distinct for qualification.
        archive_seen = {}
        for folder, paths in ((bulk, bulk_samples), (root, root_samples)):
            if not paths:
                continue
            target = folder / "pack"
            target.mkdir(exist_ok=True)
            if any(path.is_symlink() or os.path.isjunction(path) for path in target.iterdir()):
                raise ValueError("linked pack file")
            eligible = []
            expected = {}
            for path, digest in paths:
                if folder == bulk:
                    archive_seen[path.stem] = digest
                elif archive_seen.get(path.stem) == digest:
                    continue
                eligible.append(path)
                expected[path.stem] = digest
            known = {path.stem: path for path in eligible}
            options = argparse.Namespace(root=folder, sdk_dir=sdk, paths=eligible, limit=len(eligible),
                                         expected_sources=expected,
                                         steps=4000, bpp=2.0, min_psnr=35, replace=False,
                                         retry_rejected=False, check=check)
            for row in pack.batch(options):
                if row.get("status") == "packed":
                    packed += 1
                    fresh[row["key"]] = known[row["key"]], row["source"]
                elif row.get("status") == "rejected":
                    rejected += 1
                else:
                    continue
                emit(packed=packed, rejected=rejected)
        if packed == 0:
            emit(packed=packed, rejected=rejected, done=True, error="no_qualified_packs")
            return
        try:
            exported = refresh(root, game, fresh, check)
        except (OSError, ValueError, preplay.Cancelled):
            exported = False
        emit(packed=packed, rejected=rejected, done=True, indexExported=exported)

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    parser.add_argument("game", type=Path)
    parser.add_argument("sdk", type=Path)
    args = parser.parse_args()
    try:
        run(args.root, args.game, args.sdk)
    except preplay.Cancelled:
        emit(error="busy")
    except (OSError, ValueError, preplay.subprocess.SubprocessError):
        emit(error="compression_failed")


if __name__ == "__main__":
    main()
