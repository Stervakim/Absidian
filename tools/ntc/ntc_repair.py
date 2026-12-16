"""Local-only RTXNTC recovery. A .retry marker never authorizes a source by itself."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
from types import SimpleNamespace
import uuid

import bulk
import pack

LEDGER = "compatibility-v1.jsonl"
ERRORS = (ValueError, OSError, subprocess.SubprocessError)
POLICY = "local-v1-stable-32k"


class GameActive(ValueError):
    pass


def pending(root):
    folder = root / "repair-pending"
    if not folder.is_dir():
        return set()
    return {f.stem for f in folder.glob("*.retry")
            if pack.KEY.fullmatch(f.stem) and not f.is_symlink() and f.is_file()}


def load(root, context):
    path = root / LEDGER
    states = {}
    if path.is_file():
        with path.open("rb") as f:
            for line in f:
                try:
                    row = json.loads(line)
                    if (row["context"] == context and pack.KEY.fullmatch(row["key"])
                            and row["status"] in ("ready", "bcn") and isinstance(row["profile"], list)):
                        states[row["key"]] = row
                except (KeyError, ValueError, TypeError):
                    continue
    return states


def append(log, item):
    log.write((json.dumps(item, separators=(",", ":")) + "\n").encode())
    log.flush()


def folder_for(root, key):
    # This order must agree with the runtime. An incomplete live pair also
    # requires repair, otherwise a stale marker can shadow a good bulk pair.
    live = root / "pack"
    if any((live / (key + suffix)).exists() for suffix in (".meta", ".ntc")):
        return live
    return root / "bulk/pack"


def signature(folder, key):
    h = pack.blake3()
    for suffix, limit in ((".meta", 512), (".ntc", pack.NTC_MAX)):
        path = folder / (key + suffix)
        if path.exists():
            try:
                h.update(pack.blake3(pack.read_limited(path, limit)).digest())
            except ValueError:
                h.update(b"invalid")
        else:
            h.update(b"absent")
    return h.hexdigest()


def validate(folder, key, shape):
    if bulk.manifest(folder, key) != shape.size:
        raise ValueError("invalid or missing NTC pair")
    fields = (folder / (key + ".meta")).read_text("ascii").split()
    if pack.Surface(*map(int, fields[1:4])) != shape:
        raise ValueError("unexpected NTC dimensions or format")
    return fields[5]


def verify_gpu(root, folder, key, shape, bc, check):
    expected = validate(folder, key, shape)
    with tempfile.TemporaryDirectory(dir=root / "bulk", prefix=".check-") as tmp:
        decoded, seconds = pack.transcode(root / "sdk/ntc-cli.exe", Path(tmp), shape,
                                          folder / (key + ".ntc"), check=check)
    if seconds >= 12 or pack.blake3(decoded).hexdigest() != expected:
        raise ValueError("GPU decode mismatch or playback timeout")
    scores = pack.quality(shape.image(bc), shape.image(decoded), pack.FORMATS[shape.dxgi][3])
    if min(scores.values()) < 35:
        raise ValueError("PSNR below playback requirement")


def publish(root, candidate, dest, key):
    # Break any hard link shared with a previous version. Never overwrite
    # an existing inode in place. Save the original first, and roll back
    # both names on ordinary errors. The decoder always checks both hashes.
    before = {}
    changed = []
    destinations = [dest]
    if dest == root / "pack":
        destinations.append(root / "bulk/pack")
    paths = []
    for folder in destinations:
        previous = root / "repair-backup" / (key + "-" + uuid.uuid4().hex)
        for suffix in (".ntc", ".meta"):
            path = folder / (key + suffix)
            paths.append(path)
            if path.is_symlink():
                raise ValueError("refusing a linked cache entry")
            if path.exists():
                if not path.is_file():
                    raise ValueError("unexpected cache entry")
                backup = previous.with_suffix(suffix)
                backup.parent.mkdir(exist_ok=True)
                backup.hardlink_to(path)
                before[path] = backup
    try:
        # Keep the new payload and manifest linked between both caches.
        for path in paths:
            staging = candidate / ("publish" + path.suffix)
            staging.hardlink_to(candidate / path.name)
            staging.replace(path)
            changed.append(path)
    except OSError:
        for path in reversed(changed):
            if path in before:
                before[path].replace(path)
            else:
                path.unlink(missing_ok=True)
        raise


def alternative(shape, reason):
    # A smaller training batch limits temporary memory. Pick a lower rate
    # for size/decoder failures, or spend more bits if quality was the issue.
    rate = 1.0 if shape.size <= 32768 else 1.5
    if reason.startswith(("PSNR", "alpha coverage")):
        rate = 3.5 if shape.size > 32768 else 2.0
    return [4000, rate, 35, POLICY]


def train(root, dest, key, shape, data, profile, check):
    check()
    if bulk.playing():
        raise GameActive("game opened during preparation")
    if shutil.disk_usage(root).free < bulk.MIN_FREE:
        raise OSError("less than 8 GiB available")
    with tempfile.TemporaryDirectory(dir=root / "bulk", prefix=".recover-") as tmp:
        candidate = Path(tmp) / "pack"
        candidate.mkdir()
        opts = SimpleNamespace(root=Path(tmp), sdk_root=root, steps=profile[0], bpp=profile[1],
                               min_psnr=profile[2], check=check, compatible=len(profile) > 3)
        # _train runs the exact Vulkan decoder and checks PSNR and alpha
        # before creating any marker. Only a fully validated pair is published.
        result = pack._train(key, shape, data, opts)
        if result.get("transcode_s", 0) >= 12:
            raise ValueError("playback deadline exceeded")
        validate(candidate, key, shape)
        check()
        publish(root, candidate, dest, key)
        return result


def recover(root, context, check, emit, key, stamp, shape, bc, original, known, state, forced, log, ledger, n, total):
    """Return whether this exact local artifact can be used, and its profile."""
    dest = folder_for(root, key)
    token = signature(dest, key)
    cached = state and state.get("stamp") == stamp and state.get("token") == token
    repair = forced
    profile = original
    reason = "runtime decode failed" if forced else ""
    if cached and not forced:
        if state["status"] == "bcn":
            return False, state["profile"]
        try:
            validate(dest, key, shape)
            return True, state["profile"]
        except ERRORS as exc:
            repair, reason = True, str(exc)

    if not repair and key in known:
        try:
            verify_gpu(root, dest, key, shape, bc, check)
        except ERRORS as exc:
            repair, reason = True, str(exc)
        else:
            append(ledger, dict(key=key, stamp=stamp, token=token, status="ready",
                                profile=original, context=context))
            return True, original
    if not repair and any((dest / (key + suffix)).exists() for suffix in (".meta", ".ntc")):
        repair, reason = True, "unknown or incomplete local pair"

    # A repeat failure of an already repaired file is terminal for this
    # device and artifact. A different driver, source or pair can retry.
    exhausted = forced and cached and len(state["profile"]) > 3
    if exhausted:
        profile = state["profile"]
    elif repair:
        profile = alternative(shape, reason)
    attempts = [] if exhausted else [profile]
    for attempt in attempts:
        check()
        emit("REPAIR" if len(attempt) > 3 else "PREPARE", n, total)
        try:
            item = train(root, dest, key, shape, bc, attempt, check)
        except GameActive:
            raise
        except (ValueError, subprocess.SubprocessError) as exc:
            reason = str(exc)
            append(log, dict(status="local-failed", key=key, source=pack.blake3(bc).hexdigest(),
                             profile=attempt, reason=reason[:240]))
            if len(attempt) == 3:
                attempts.append(alternative(shape, reason))
            profile = attempt
            continue
        item.update(profile=attempt, source=pack.blake3(bc).hexdigest())
        append(log, item)
        if dest == root / "bulk/pack":
            try:
                bulk.promote(root, key)
            except (OSError, ValueError):
                # The validated bulk entry is still available on demand.
                pass
        append(ledger, dict(key=key, stamp=stamp, token=signature(folder_for(root, key), key),
                            status="ready", profile=attempt, context=context))
        return True, attempt

    append(ledger, dict(key=key, stamp=stamp, token=token, status="bcn",
                        profile=profile, reason=reason[:240], context=context))
    return False, profile
