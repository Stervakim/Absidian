"""Immutable, fixture-only NTC cache; no vendor imports or process launches.

SPDX-License-Identifier: GPL-3.0-or-later
"""
import ctypes
from dataclasses import dataclass
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import sys
import tempfile
import warnings

MATERIALS = ("checker", "gradient", "seeded_edges")
ROLES = ("base_color", "normal", "roughness")
PHASES = {"encode", "describe", "decode"}
MARKER = ".vodka-ntc-cache-v1"
SCHEMA = "vodka-ntc-cache-entry-v1"
ID_SCHEMA = "vodka-ntc-cache-identity-v1"
FI_SCHEMA = "vodka-ntc-synthetic-fixtures-v1"
LIMIT_TOOL = 256 << 20
LIMIT_NTC = 32 << 20
LIMIT_PNG = 4 << 20
LIMIT_JSON = 128 << 10
REPARSE = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)
PNG = b"\x89PNG\r\n\x1a\n"
MOCK_MAGIC = b"MOCK-NTC:"


@dataclass(frozen=True)
class CacheTrust:
    cli: Path
    bridge: Path
    fixture_generator: Path
    tool_sha256: str
    bridge_sha256: str
    generator_sha256: str
    fixture_manifest_sha256: str
    vendor_sdk_tag: str
    tools_commit: str


@dataclass(frozen=True)
class CacheResult:
    route: str
    status: str
    key: str = None
    entry: Path = None
    original: Path = None
    reason: str = None
    journal_warning: bool = False


def _check(condition):
    if not condition:
        raise ValueError("Cache contract violation.")


def _pattern(value, regex):
    _check(isinstance(value, str) and re.fullmatch(regex, value) is not None)
    return value


def _sha(value):
    return _pattern(value, r"[a-f0-9]{64}")


def _int(value, minimum, maximum):
    _check(type(value) is int and minimum <= value <= maximum)
    return value


def _exact(value, fields):
    _check(type(value) is dict and set(value) == set(fields))
    return value


def _unique_pairs(pairs):
    result = dict(pairs)
    _check(len(result) == len(pairs))
    return result


def _bad_constant(_):
    raise ValueError("Nonfinite JSON number.")


def _json(raw):
    obj = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique_pairs, parse_constant=_bad_constant)
    _check(type(obj) is dict)
    return obj


def _canon(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True,
                      allow_nan=False).encode("ascii")


def _digest(data):
    return hashlib.sha256(data).hexdigest()


def _device(value):
    _exact(value, ("index", "name", "compute_capability", "vram_reported_mb"))
    cap = value["compute_capability"]
    _check(type(cap) in (tuple, list) and len(cap) == 2)
    return {"index": _int(value["index"], 0, 63),
            "name": _pattern(value["name"], r"[A-Za-z0-9 ._()+-]{1,120}"),
            "compute_capability": [_int(cap[0], 1, 99), _int(cap[1], 0, 99)],
            "vram_reported_mb": _int(value["vram_reported_mb"], 1, 999999999)}


def cache_identity(trust, device, bits_per_pixel, *, namespace="external"):
    """Build the canonical key material from independently approved pins."""
    _check(isinstance(trust, CacheTrust) and namespace in ("external", "test"))
    return {"schema": ID_SCHEMA, "fixture_manifest_sha256": _sha(trust.fixture_manifest_sha256),
            "tool_sha256": _sha(trust.tool_sha256),
            "vendor_sdk_tag": _pattern(trust.vendor_sdk_tag, r"[A-Za-z0-9._+-]{1,100}"),
            "tools_commit": _pattern(trust.tools_commit, r"[a-f0-9]{40}"),
            "backend": "cuda" if namespace == "external" else "mock",
            "device": _device(device), "mode": namespace,
            "bits_per_pixel": _int(bits_per_pixel, 1, 20),
            "recipe": {"id": "pinned-cuda-roundtrip-v1", "bridge_sha256": _sha(trust.bridge_sha256),
                       "generator_sha256": _sha(trust.generator_sha256), "stable_training": True,
                       "training_seed": 20261215, "mip": 0}}


def cache_key(identity):
    return _digest(_canon(identity))


def _ordinary_path(value):
    p = Path(value)
    _check(p.is_absolute() and ".." not in p.parts)
    if os.name == "nt":
        _check(re.fullmatch(r"[A-Za-z]:\\", p.anchor) is not None)
        _check(all(":" not in part and not part.endswith((".", " ")) for part in p.parts[1:]))
    return p


def _ordinary_info(info, folder=False):
    mode = stat.S_ISDIR if folder else stat.S_ISREG
    _check(mode(info.st_mode) and not getattr(info, "st_file_attributes", 0) & REPARSE)
    # Reject hardlink aliases for immutable/cache inputs as well.
    if not folder:
        _check(info.st_nlink == 1)
    return info


def _directory(path):
    for part in (*reversed(path.parents), path):
        _ordinary_info(part.lstat(), folder=True)


def _file_id(info):
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns


def _snapshot(info):
    return _file_id(info), info.st_ctime_ns


def _read(path, bound, *, collect=False):
    _directory(path.parent)
    initial = _ordinary_info(path.lstat())
    _int(initial.st_size, 1, bound)
    flags = (os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_BINARY", 0)
             | getattr(os, "O_NONBLOCK", 0))
    with os.fdopen(os.open(path, flags), "rb") as f:
        opened = _ordinary_info(os.fstat(f.fileno()))
        # On Windows, lstat and fstat may expose different meanings of ctime.
        # Compare change stamps only between calls of the same kind.
        _check(_file_id(opened) == _file_id(initial))
        size = 0
        h = hashlib.sha256()
        contents = bytearray() if collect else None
        while chunk := f.read(min(1 << 20, bound + 1 - size)):
            size += len(chunk)
            _check(size <= bound)
            h.update(chunk)
            if collect:
                contents.extend(chunk)
        _check(size == initial.st_size)
        _check(_snapshot(_ordinary_info(os.fstat(f.fileno()))) == _snapshot(opened))
    _check(_snapshot(_ordinary_info(path.lstat())) == _snapshot(initial))
    return h.hexdigest(), size, bytes(contents) if collect else None


def _names(path, expected):
    _directory(path)
    _check({p.name for p in path.iterdir()} == set(expected))


def _new_file(path, data):
    with path.open("xb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())


def _sync_dir(path):
    if sys.platform.startswith("linux"):
        fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | getattr(os, "O_NOFOLLOW", 0))
        try:
            os.fsync(fd)
        finally:
            os.close(fd)


def _marker(namespace):
    _check(namespace in ("external", "test"))
    return ("VODKA NTC CACHE v1 " + namespace + "\n").encode("ascii")


def initialize_ntc_cache(cache_root, *, namespace="external"):
    """Explicitly create a new dedicated root; never adopt an existing dir."""
    p = _ordinary_path(cache_root)
    _check(p.name == "ntc-cache")
    marker = _marker(namespace)
    _directory(p.parent)
    p.mkdir(mode=0o700)
    _new_file(p / MARKER, marker)
    _sync_dir(p)
    _sync_dir(p.parent)
    return p


def _cache_root(root, namespace):
    p = _ordinary_path(root)
    _check(p.name == "ntc-cache")
    _, _, raw = _read(p / MARKER, 80, collect=True)
    _check(raw == _marker(namespace))
    return p


def _inside(path, parent):
    return path == parent or parent in path.parents


def _inputs(root, trust):
    for path, want, bound in ((trust.cli, trust.tool_sha256, LIMIT_TOOL),
                              (trust.bridge, trust.bridge_sha256, LIMIT_JSON * 4),
                              (trust.fixture_generator, trust.generator_sha256, LIMIT_JSON * 4)):
        p = _ordinary_path(path)
        _check(not _inside(p, root))
        sha, size, _ = _read(p, bound)
        _check(sha == want)
        if path == trust.cli:
            cli_size = size
    return cli_size


def _fixture(root, fixture_root, identity):
    p = _ordinary_path(fixture_root)
    _check(not _inside(p, root) and not _inside(root, p))
    _names(p, {"manifest.json", *MATERIALS})
    manifest_sha, _, raw = _read(p/"manifest.json", LIMIT_JSON, collect=True)
    _check(manifest_sha == identity["fixture_manifest_sha256"])
    data = _json(raw)
    width = _int(data["width"], 1, 256)
    height = _int(data["height"], 1, 256)
    _check(width == height and width in (32, 64, 128, 256))
    _check(data["schema"] == FI_SCHEMA and type(data["mip_count"]) is int and data["mip_count"] == 1)
    rows = data["textures"]
    expected = {(m, r) for m in MATERIALS for r in ROLES}
    _check(type(rows) is list and len(rows) == len(expected))
    for m in MATERIALS:
        _names(p/m, {r + ".png" for r in ROLES})
    for row in rows:
        pair = row["material"], row["role"]
        _check(pair in expected)
        expected.remove(pair)
        m,r = pair
        relative = f"{m}/{r}.png"
        _check(row["path"] == relative and row["width"] == width and row["height"] == height)
        size = _int(row["size_bytes"], 1, LIMIT_PNG)
        actual_sha, actual_size, _ = _read(p/m/(r+".png"), size)
        _check(actual_size == size and actual_sha == _sha(row["sha256"]))
    return width, height


def _suffix(namespace):
    return ".ntc" if namespace == "external" else ".mock.ntc"


def _art(ref, file, namespace):
    _exact(ref, ("filename","bytes","sha256"))
    _check(ref["filename"] == file)
    _int(ref["bytes"], 64 if namespace == "external" else 1, LIMIT_NTC)
    _sha(ref["sha256"])


def _png_meta(ref, role, dims):
    base = {"filename","file_sha256","bytes","width","height","channels","bit_depth"}
    extra = {"vendor_file_sha256","vendor_bytes","pixel_sha256","vendor_color_type","vendor_bit_depth"}
    _exact(ref, base | extra)
    _sha(ref["vendor_file_sha256"])
    _int(ref["vendor_bytes"], 33, LIMIT_PNG)
    _sha(ref["pixel_sha256"])
    vendor_color = _int(ref["vendor_color_type"], 0, 3)
    vendor_depth = _int(ref["vendor_bit_depth"], 1, 8)
    _check(vendor_depth in {0:(1,2,4,8), 2:(8,), 3:(1,2,4,8)}.get(vendor_color, ()))
    _check(ref["filename"] == role+".png" and (ref["width"],ref["height"]) == dims and
           ref["channels"] == (1 if role == "roughness" else 3) and ref["bit_depth"] == 8)
    _int(ref["bytes"], 33, LIMIT_PNG)
    _sha(ref["file_sha256"])


def _receipt(r, identity, dims, cli_size):
    """Validate persisted process evidence; the app owns trusted invocation."""
    external = identity["mode"] == "external"
    _check(r["schema"] == "vodka-ntc-cuda-roundtrip-v1" and r["status"] == "complete_codec_smoke")
    _check(r["genuine_ntc"] is external and r["gpu_benchmark"] is False and r["target_certified"] is False)
    _check(r["mode"] == ("external" if external else "mock") and r["backend"] == "cuda")
    for k in ("fixture_manifest_sha256","tool_sha256","vendor_sdk_tag"):
        _check(r[k] == identity[k])
    _check(r["expected_tools_commit"] == identity["tools_commit"] and
           identity["tools_commit"].startswith(_pattern(r["reported_commit"], r"[a-f0-9]{7,40}")))
    recipe = identity["recipe"]
    _check(_device(r["device"]) == identity["device"] and (r["width"],r["height"]) == dims)
    _check(_int(r["tool_bytes"], 1, LIMIT_TOOL) == cli_size and
           _int(r["bits_per_pixel"], 1, 20) == identity["bits_per_pixel"] and
           r["stable_training"] is True and _int(r["training_seed"], 0, 0xFFFFFFFF) == recipe["training_seed"]
           and _int(r["mip"], 0, 0) == recipe["mip"])
    header = ("schema","status","mode","backend","fixture_manifest_sha256","tool_sha256","vendor_sdk_tag",
              "expected_tools_commit","reported_commit","device","width","height","tool_bytes","bits_per_pixel",
              "stable_training","training_seed","mip","genuine_ntc","gpu_benchmark","target_certified")
    _pattern(r["branch"], r"[A-Za-z0-9._/-]{1,120}")
    _check((r["branch"] == "mock-fixture") != external)
    _sha(r["version_log_sha256"])
    _sha(r["device_probe_log_sha256"])
    header += ("branch","version_log_sha256","device_probe_log_sha256")
    materials = _exact(r["materials"], MATERIALS)
    for m in MATERIALS:
        detail = _exact(materials[m], ("ntc","pngs","worker_log_sha256","worker_exit_codes"))
        _art(detail["ntc"], m + _suffix(identity["mode"]), identity["mode"])
        logs = _exact(detail["worker_log_sha256"], PHASES)
        exits = _exact(detail["worker_exit_codes"], PHASES)
        for phase in PHASES:
            _sha(logs[phase])
            _int(exits[phase], 0, 0)
        pngs = _exact(detail["pngs"], ROLES)
        for role in ROLES:
            _png_meta(pngs[role], role, dims)
    # Unknown bridge prose and process paths are never retained.
    return {**{k:r[k] for k in header}, "materials":materials}


def _copy_verified(out, dest, identity, dims, cli_size):
    _names(out, {"receipt.json", *MATERIALS})
    _, _, raw = _read(out/"receipt.json", LIMIT_JSON, collect=True)
    report = _receipt(_json(raw), identity, dims, cli_size)
    for m, evidence in report["materials"].items():
        source = out/m
        ntc = evidence["ntc"]
        _names(source, {ntc["filename"], *[r+".png" for r in ROLES]})
        for role, p in evidence["pngs"].items():
            sha, size, raw = _read(source/p["filename"], p["bytes"], collect=True)
            _check((sha,size) == (p["file_sha256"],p["bytes"]))
            _check(raw[:16] == PNG + b"\x00\x00\x00\x0dIHDR")
            color_type = 0 if role == "roughness" else 2
            _check(struct.unpack(">IIBBBBB",raw[16:29]) == (*dims,8,color_type,0,0,0))
        sha, size, raw = _read(source/ntc["filename"], ntc["bytes"], collect=True)
        _check((sha,size) == (ntc["sha256"],ntc["bytes"]))
        _check(raw.startswith(MOCK_MAGIC) == (identity["mode"] == "test"))
        _new_file(dest/ntc["filename"], raw)
    return report


def _hit(entry, key, identity, dims, cli_size):
    _names(entry, {"entry.json", *[m+_suffix(identity["mode"]) for m in MATERIALS]})
    _, _, raw = _read(entry/"entry.json", LIMIT_JSON, collect=True)
    meta = _exact(_json(raw), ("schema","key","identity","receipt"))
    _check(meta["schema"] == SCHEMA and meta["key"] == key and _canon(meta["identity"]) == _canon(identity))
    receipt = _receipt(meta["receipt"], identity, dims, cli_size)
    _check(_canon(receipt) == _canon(meta["receipt"]))
    for m in MATERIALS:
        ref = receipt["materials"][m]["ntc"]
        sha, size, raw = _read(entry/ref["filename"], ref["bytes"], collect=True)
        _check((sha,size) == (ref["sha256"],ref["bytes"]))
        _check(raw.startswith(MOCK_MAGIC) == (identity["mode"] == "test"))


def _exists(path):
    try:
        path.lstat()
        return True
    except FileNotFoundError:
        return False


def _publish(source, target):
    """Fail closed if true atomic no-replace rename is unavailable."""
    if os.name == "nt":
        os.rename(source, target)  # On Windows it fails for any existing dst.
    elif sys.platform.startswith("linux"):
        libc = ctypes.CDLL(None, use_errno=True)
        rename = getattr(libc, "renameat2", None)
        if rename is None:
            raise OSError(errno.ENOTSUP, "No atomic no-replace rename.")
        rename.argtypes = (ctypes.c_int, ctypes.c_char_p, ctypes.c_int,
                           ctypes.c_char_p, ctypes.c_uint)
        rename.restype = ctypes.c_int
        # Linux AT_FDCWD=-100 and RENAME_NOREPLACE=1 (renameat2(2)).
        if rename(-100, os.fsencode(source), -100, os.fsencode(target), 1):
            number = ctypes.get_errno()
            raise OSError(number, os.strerror(number))
    else:
        raise OSError(errno.ENOTSUP, "No atomic no-replace rename.")


def prepare_ntc_cache(cache_root, fixture_root, *, trust, device, bits_per_pixel,
                      runner, original, event=None, namespace="external"):
    """Return a verified entry or the explicit, untouched original path.

    A caller-owned runner invokes the pinned bridge synchronously, writing only
    the fresh absent output passed to it. It raises on any nonzero/timeout.
    Neither an untrusted JSON receipt nor a successful child exit alone is proof.
    """
    original = _ordinary_path(original)
    try:
        root_syntax = _ordinary_path(cache_root)
    except (OSError, ValueError, TypeError):
        root_syntax = None
    if root_syntax is not None:
        # Never pass a path inside the cache as an original resource.
        _check(not _inside(original, root_syntax))
    journal_failed = False
    def note(stage, outcome, code=None):
        nonlocal journal_failed
        if event is not None:
            try:
                event(stage, outcome, **({"code":code} if code else {}))
            except Exception:
                if not journal_failed:
                    journal_failed = True
                    try:
                        warnings.warn("NTC journal event sink failed; cache proof remains separate.",
                                      RuntimeWarning, stacklevel=2)
                    except Warning:
                        pass

    key = stage = None
    result_entry = None
    status, route = "fallback", "original"
    reason = "cache-root-invalid"
    try:
        note("preflight", "started")
        _check(root_syntax is not None)
        root = _cache_root(root_syntax, namespace)
        reason = "request-invalid"
        identity = cache_identity(trust, device, bits_per_pixel, namespace=namespace)
        key = cache_key(identity)
        reason = "platform-unsupported"
        _check(namespace != "external" or os.name == "nt")
        reason = "tool-unverified"
        cli_size = _inputs(root, trust)
        note("preflight", "verified")
        reason = "fixture-unverified"
        dims = _fixture(root, fixture_root, identity)
        note("input", "verified")
        entry = root/key
        reason = "cache-invalid"
        if _exists(entry):
            try:
                _hit(entry, key, identity, dims, cli_size)
            except (OSError, ValueError, TypeError, KeyError, RecursionError):
                note("cache_lookup", "invalid", "cache-invalid")
                raise
            note("cache_lookup", "hit")
            status = "hit"
        else:
            note("cache_lookup", "miss")
            reason = "staging-failed"
            stage = Path(tempfile.mkdtemp(prefix=".stage-", dir=root))
            out, temp_entry = stage/"roundtrip", stage/"entry"
            temp_entry.mkdir(mode=0o700)
            reason = "worker-failed"
            try:
                runner(out, _json(_canon(identity)))
            except Exception:
                raise ValueError("Approved worker did not complete.") from None
            reason = "tool-unverified"
            _check(cli_size == _inputs(root, trust))
            reason = "fixture-unverified"
            _check(dims == _fixture(root, fixture_root, identity))
            reason = "roundtrip-invalid"
            report = _copy_verified(out, temp_entry, identity, dims, cli_size)
            meta = {"schema":SCHEMA,"key":key,"identity":identity,"receipt":report}
            _new_file(temp_entry/"entry.json", _canon(meta)+b"\n")
            _hit(temp_entry,key,identity,dims,cli_size)
            note("validate", "verified")
            reason = "publish-failed"
            _sync_dir(temp_entry)
            _cache_root(root, namespace)
            try:
                _publish(temp_entry,entry)
            except OSError:
                if not _exists(entry):
                    raise
                reason = "cache-invalid"
                try:
                    _hit(entry,key,identity,dims,cli_size)
                except (OSError, ValueError, TypeError, KeyError, RecursionError):
                    note("cache_lookup", "invalid", "cache-invalid")
                    raise
                note("cache_lookup", "hit")
                note("publish", "concurrent-hit")
                status = "hit"
            else:
                _sync_dir(root)
                _hit(entry,key,identity,dims,cli_size)
                note("publish", "committed")
                status = "built"
        route, result_entry, reason = ("ntc" if namespace == "external" else "mock"), entry, None
    except (OSError, ValueError, TypeError, KeyError, RecursionError, struct.error):
        note("fallback", "original", reason)
    finally:
        if stage is not None:
            # Remove only our own random staging dir, never stale siblings.
            # On Windows, supported Python rmtree removes junctions themselves.
            try:
                _directory(stage)
                if os.name == "nt" or shutil.rmtree.avoids_symlink_attacks:
                    shutil.rmtree(stage, ignore_errors=True)
            except (OSError, ValueError):
                pass
    note("finish", status)
    return CacheResult(route, status, key, result_entry, original, reason, journal_failed)
