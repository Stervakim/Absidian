"""Verify the staged DX12 shadow filters with the same DXC as apps/larp/build.rs.

The two Poisson programs already include the gated nine-tap mean. The Rust
shadow_atlas tests check their arithmetic and packing. Recompile just this
pair here so an older or mixed shader pack cannot silently undo the fix.
Never load a compiler from the installation being checked.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


SOURCES = Path(__file__).resolve().parents[1] / "shaders" / "replace"
FILTERS = ("b1eb5db361c10621.compute", "c07823591d4c66c0.compute")


def find_dxc():
    if os.environ.get("DXC"):
        return os.environ["DXC"]
    if os.name == "nt":
        kits = Path(r"C:\Program Files (x86)\Windows Kits\10\bin")
        tools = sorted(path for path in kits.glob("*/x64/dxc.exe") if path.is_file())
        if tools:
            return str(tools[-1])
    tool = shutil.which("dxc")
    if not tool:
        raise FileNotFoundError("Set DXC to the compiler used for the shader pack")
    return tool


def compile_pair(dxc, target):
    for stem in FILTERS:
        subprocess.run(
            [dxc, "-nologo", "-T", "cs_6_6", "-E", "main", "-HV", "2021",
             "-O3", "-Qstrip_reflect", str(SOURCES / (stem + ".hlsl")),
             "-Fo", str(target / (stem + ".dxil"))],
            check=True,
        )


def verify(pack):
    digests = {}
    with tempfile.TemporaryDirectory(prefix="shadow-filter-") as work:
        reference = Path(work)
        compile_pair(find_dxc(), reference)
        for stem in FILTERS:
            name = stem + ".dxil"
            candidate = pack / name
            expected = (reference / name).read_bytes()
            if candidate.stat().st_size != len(expected) or candidate.read_bytes() != expected:
                raise ValueError(f"{candidate}: DXIL differs from the checked-out shader compiled with DXC")
            digests[name] = hashlib.sha256(expected).hexdigest()
    return digests


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pack", type=Path, help="staged shader-replace directory")
    args = parser.parse_args()
    try:
        print(json.dumps(verify(args.pack), indent=2))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Shadow filter check failed: {error}\n")
