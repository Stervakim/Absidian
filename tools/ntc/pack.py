"""Train NVIDIA RTXNTC packs offline from local Absidian BCn captures.

Example: python tools/ntc/pack.py --root F:/Games/Absidian-076-NTC/ntc
Keep the matching RTXNTC Windows x64 CLI and libraries under <root>/sdk.
Each input is read-only. Only validated NTC files receive a .meta marker.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from io import BytesIO
import json
import math
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import time

from blake3 import blake3
from PIL import Image, ImageChops

# Keep the trainer and renderer on the same RTXNTC 0.10.1 Windows build.
SDK = {
    "ntc-cli.exe": "563ecb2b81adf54373bcad646f83cd86f6383d5af0a867e0c49f440e42e4c829",
    "libntc.dll": "40d592b4648a695fa8d0484278eb1d0e1563879bfe768143fe41d79724607c1e",
    "dstorage.dll": "ffd0cb79c13e9e945e02419abc64890b5607f22e41aa36b53e5150bdad1bc790",
    "dstoragecore.dll": "b1a2ad9079e43f1ca140a38b646b9228449d6fcb93e65976e20f49f4e7519231",
}
BC_MIN = 32 << 10
BC_MAX = 4 << 20
NTC_MAX = 8 << 20
HEADER = re.compile(rb"ABCN1 (\d{2}) (\d{3,4}) (\d{3,4}) ([0-9a-f]{64})\n")
KEY = re.compile(r"[0-9a-f]{64}")
# DXGI family, bytes per block, normalized DDS enum, significant channels.
FORMATS = {
    **dict.fromkeys((70, 71, 72), ("bc1", 8, 71, "RGBA")),
    **dict.fromkeys((76, 77, 78), ("bc3", 16, 77, "RGBA")),
    **dict.fromkeys((79, 80), ("bc4", 8, 80, "L")),
    **dict.fromkeys((82, 83), ("bc5", 16, 83, "RG")),
    **dict.fromkeys((97, 98, 99), ("bc7", 16, 98, "RGBA")),
}


@dataclass(frozen=True)
class Surface:
    dxgi: int
    width: int
    height: int

    def __post_init__(self):
        if self.dxgi not in FORMATS or not all(128 <= n <= 4096 for n in (self.width, self.height)):
            raise ValueError("unsupported format or dimensions")
        if self.size > BC_MAX:
            raise ValueError("surface exceeds the BCn upload limit")

    @property
    def size(self) -> int:
        return ((self.width + 3) // 4) * ((self.height + 3) // 4) * FORMATS[self.dxgi][1]

    def dds(self, payload: bytes) -> bytes:
        # Measure in source code values. In particular do not apply sRGB a
        # second time when the game later binds the original sRGB view.
        if len(payload) != self.size:
            raise ValueError("invalid BCn length")
        h = bytearray(148)
        struct.pack_into("<4s7I", h, 0, b"DDS ", 124, 0x81007, self.height, self.width, self.size, 1, 1)
        struct.pack_into("<II4s", h, 76, 32, 4, b"DX10")
        struct.pack_into("<I", h, 108, 0x1000)
        struct.pack_into("<5I", h, 128, FORMATS[self.dxgi][2], 3, 0, 1, 0)
        return bytes(h) + payload

    def image(self, payload: bytes) -> Image.Image:
        im = Image.open(BytesIO(self.dds(payload)), formats=["DDS"])
        im.load()
        return im

    def unpack_dds(self, raw: bytes) -> bytes:
        if len(raw) != self.size + 148 or raw[:8] != b"DDS |\0\0\0":
            raise ValueError("expected a single tightly packed DX10 DDS")
        height, width, _, depth, levels = struct.unpack_from("<5I", raw, 12)
        format_size, flags, fourcc = struct.unpack_from("<II4s", raw, 76)
        fmt, dim, misc, count, _ = struct.unpack_from("<5I", raw, 128)
        dxgi = FORMATS[self.dxgi][2]
        allowed = (dxgi, dxgi + 1) if dxgi in (71, 77, 98) else (dxgi,)
        if ((width, height) != (self.width, self.height) or depth != 1 or levels != 1
                or format_size != 32 or not flags & 4 or fourcc != b"DX10"
                or fmt not in allowed or (dim, misc, count) != (3, 0, 1)):
            raise ValueError("DDS format or geometry mismatch")
        return raw[148:]


def read_limited(path: Path, limit: int) -> bytes:
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"expected regular file {path.name}")
    with path.open("rb") as f:
        data = f.read(limit + 1)
    if not data or len(data) > limit:
        raise ValueError(f"invalid length for {path.name}")
    return data


def verify_sdk(root: Path) -> None:
    verify_sdk_dir(root / "sdk")


def verify_sdk_dir(sdk: Path) -> None:
    for name, digest in SDK.items():
        data = read_limited(sdk / name, 16 << 20)
        if blake3(data).hexdigest() != digest:
            raise ValueError(f"unexpected NVIDIA RTXNTC binary {name}")


def capture(path: Path) -> tuple[Surface, bytes]:
    if not KEY.fullmatch(path.stem) or path.suffix != ".bc":
        raise ValueError("invalid capture filename")
    data = read_limited(path, BC_MAX + 128)
    match = HEADER.match(data)
    if not match:
        raise ValueError("invalid ABCN1 header")
    surface = Surface(*(int(x) for x in match.groups()[:3]))
    blocks = data[match.end():]
    if len(blocks) != surface.size or blake3(blocks).hexdigest().encode() != match[4]:
        raise ValueError("BCn capture length or digest mismatch")
    return surface, blocks


def quality(source: Image.Image, decoded: Image.Image, channels: str) -> dict[str, float]:
    if source.size != decoded.size or source.mode != decoded.mode:
        raise ValueError("image geometry mismatch")
    scores = {}
    for c in channels:
        a, b = source.getchannel(c), decoded.getchannel(c)
        error = ImageChops.difference(a, b)
        if c == "A":
            # Average error alone misses thin foliage, decals and cutouts.
            mask = [0] * 128 + [255] * 128
            if (ImageChops.difference(a.point(mask), b.point(mask)).getbbox()
                    or error.getextrema()[1] > 16):
                raise ValueError("alpha coverage or peak alpha error rejected")
        total = sum(error * error * count for error, count in enumerate(error.histogram()))
        scores[c] = min(100.0, 10 * math.log10(a.width * a.height * 255**2 / total)) if total else 100.0
    return scores


def run(cli: Path, work: Path, args: list[str], timeout: int, check=None) -> float:
    started = time.monotonic()
    with tempfile.TemporaryFile(dir=work) as log:
        with subprocess.Popen([str(cli), *args], cwd=work, stdin=subprocess.DEVNULL,
                              stdout=log, stderr=subprocess.STDOUT,
                              creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)) as proc:
            try:
                while proc.poll() is None:
                    if check:
                        check()
                    if time.monotonic() - started > timeout:
                        raise subprocess.TimeoutExpired(str(cli), timeout)
                    try:
                        proc.wait(timeout=0.25)
                    except subprocess.TimeoutExpired:
                        pass
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
        if proc.returncode:
            log.seek(max(0, log.tell() - 1500))
            raise ValueError(f"ntc-cli returned {proc.returncode}: {log.read().decode('utf-8', 'replace').strip()}")
    return round(time.monotonic() - started, 3)


def transcode(cli: Path, work: Path, shape: Surface, ntc: Path, check=None) -> tuple[bytes, float]:
    output = work / "decoded"
    output.mkdir()
    elapsed = run(cli, work, ["--vk", "--no-coopVec", "--no-dithering", "--loadCompressed", str(ntc),
                              "--bcFormat", FORMATS[shape.dxgi][0], "--saveImages", str(output)], 60, check=check)
    files = list(output.iterdir())
    if len(files) != 1 or files[0].name != "surface.dds":
        raise ValueError("expected exactly one output DDS")
    return shape.unpack_dds(read_limited(files[0], shape.size + 148)), elapsed


def pack_one(path: Path, args: argparse.Namespace) -> dict:
    return _train(path.stem, *capture(path), args)


def _train(key: str, shape: Surface, bc: bytes, args: argparse.Namespace) -> dict:
    cli = getattr(args, "sdk_dir", getattr(args, "sdk_root", args.root) / "sdk") / "ntc-cli.exe"
    pack = args.root / "pack"
    control = {"check": args.check} if hasattr(args, "check") else {}
    with tempfile.TemporaryDirectory(dir=pack, prefix=".train-") as tmp:
        work = Path(tmp)
        images = work / "images"
        images.mkdir()
        original = shape.image(bc)
        png = original
        if original.mode == "RGBA" and original.getchannel("A").getextrema() == (255, 255):
            png = original.convert("RGB")
        png.save(images / "surface.png")
        candidate = work / "surface.ntc"
        params = ["--loadImages", str(images), "--compress", "--bitsPerPixel", str(args.bpp),
                  "--trainingSteps", str(args.steps), "--saveCompressed", str(candidate)]
        if getattr(args, "compatible", False):
            params += ["--kPixelsPerBatch", "32", "--stableTraining", "--randomSeed", "7"]
        train_s = run(cli, work, params, 600, **control)
        encoded = read_limited(candidate, NTC_MAX)
        if len(encoded) >= len(bc):
            raise ValueError(f"no size reduction: {len(encoded)} NTC bytes vs {len(bc)} BCn bytes")
        decoded, decode_s = transcode(cli, work, shape, candidate, **control)
        scores = quality(original, shape.image(decoded), FORMATS[shape.dxgi][3])
        minimum = min(scores.values())
        if minimum < args.min_psnr:
            raise ValueError(f"PSNR {minimum:.3f} dB below {args.min_psnr} dB, channels {scores}")
        marker = work / "surface.meta"
        marker.write_bytes((f"ANTC1 {shape.dxgi} {shape.width} {shape.height} "
                            f"{blake3(encoded).hexdigest()} {blake3(decoded).hexdigest()} {minimum:.4f}\n").encode())
        # The marker is always published last. Outside an explicit --replace,
        # publish without clobbering files another batch has just finished.
        for src, dst in ((candidate, pack / f"{key}.ntc"), (marker, pack / f"{key}.meta")):
            if getattr(args, "replace", False):
                src.replace(dst)
            else:
                dst.hardlink_to(src)
        return {"status": "packed", "key": key, "dxgi": shape.dxgi, "width": shape.width, "height": shape.height,
                "bc_bytes": len(bc), "ntc_bytes": len(encoded), "training_s": train_s, "transcode_s": decode_s,
                "psnr_db": {k: round(v, 4) for k, v in scores.items()}}


def rejections(path: Path, profile: list) -> dict:
    rejected = {}
    if not path.is_file():
        return rejected
    # The original prepare.py used these fixed options and logged only keys.
    legacy_profile = [4000, 2.0, 35.]
    with path.open("rb") as history:
        for line in history:
            try:
                entry = json.loads(line)
            except (UnicodeDecodeError, json.JSONDecodeError):
                continue  # interrupted write
            if (isinstance(entry, dict) and entry.get("status") == "rejected"
                    and isinstance(entry.get("key"), str) and KEY.fullmatch(entry["key"])
                    and entry.get("profile", legacy_profile) == profile):
                rejected[entry["key"]] = entry.get("source")
    return rejected


def batch(args: argparse.Namespace):
    """Emit one record per attempt, then a summary including the next batch."""
    incoming, pack = args.root / "incoming", args.root / "pack"
    journal = args.root / "prepare.jsonl"
    profile = [args.steps, args.bpp, args.min_psnr]
    rejected = {} if args.retry_rejected else rejections(journal, profile)
    counts = dict(packed=0, rejected=0, skipped=0, previous=0, small=0, remaining=0, invalid=0)
    with journal.open("a+b") as log:
        if log.tell():
            log.seek(-1, 2)
            if log.read(1) != b"\n":
                log.write(b"\n")

        def record(item):
            log.write((json.dumps(item) + "\n").encode())
            log.flush()

        paths = args.paths if hasattr(args, "paths") else sorted(incoming.glob("*.bc"))
        for path in paths:
            key = path.stem
            meta, ntc = pack / f"{key}.meta", pack / f"{key}.ntc"
            if not args.replace and meta.is_file() and ntc.is_file():
                counts["skipped"] += 1
                continue
            try:
                if not args.replace and (meta.exists() or ntc.exists()):
                    raise ValueError("incomplete existing pack; inspect before retrying")
                shape, bc = capture(path)
            except (ValueError, OSError) as exc:
                counts["invalid"] += 1
                item = dict(status="invalid", key=key, reason=str(exc))
                record(item)
                yield item
                continue
            if len(bc) < BC_MIN:
                counts["small"] += 1
                continue
            # The key includes format, geometry, layout and original tiled bytes.
            # Also fingerprint the local export to notice a corrected .bc file.
            source = blake3(bc).hexdigest()
            if hasattr(args, "expected_sources") and args.expected_sources.get(key) != (shape, source):
                continue
            if key in rejected and rejected[key] in (None, source):
                counts["previous"] += 1
                continue
            if counts["packed"] + counts["rejected"] >= args.limit:
                counts["remaining"] += 1
                continue
            try:
                result = _train(key, shape, bc, args)
            except (ValueError, OSError, subprocess.SubprocessError) as exc:
                result = dict(status="rejected", key=key, reason=str(exc))
            counts[result["status"]] += 1
            result.update(profile=profile, source=source)
            record(result)
            yield result
        record(counts)
        yield counts


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True, help="directory containing incoming/ and sdk/")
    parser.add_argument("--limit", type=int, default=8, help="maximum number of training attempts")
    parser.add_argument("--steps", type=int, default=2000)
    parser.add_argument("--bpp", type=float, default=3.5)
    parser.add_argument("--min-psnr", type=float, default=35., help="minimum per-channel dB, 35 or higher")
    parser.add_argument("--replace", action="store_true", help="retrain previously packed captures")
    parser.add_argument("--retry-rejected", action="store_true", help="retry previously rejected captures")
    args = parser.parse_args()
    args.root = args.root.resolve()
    if not (1 <= args.limit <= 256 and 1 <= args.steps <= 100000
            and 1 <= args.bpp <= 20 and 35 <= args.min_psnr <= 100):
        parser.error("limit 1..256, steps 1..100000, bpp 1..20, min-psnr 35..100 required")
    try:
        verify_sdk(args.root)
    except (ValueError, OSError) as exc:
        parser.error(str(exc))
    incoming, pack = args.root / "incoming", args.root / "pack"
    if not incoming.is_dir():
        parser.error("missing incoming/ directory; collect textures first")
    pack.mkdir(exist_ok=True)
    for item in batch(args):
        print(json.dumps(item), flush=True)
    return 1 if item["rejected"] or item["invalid"] else 0


if __name__ == "__main__":
    sys.exit(main())
