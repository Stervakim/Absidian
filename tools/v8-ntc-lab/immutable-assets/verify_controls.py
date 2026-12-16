#!/usr/bin/env python3
"""Replay on *previously pinned*, independently authored A/B. No NTEX or SDK needed."""
# SPDX-License-Identifier: GPL-3.0-or-later
import hashlib, json, os, pathlib, subprocess, sys, tempfile
from pathlib import Path


def require(ok, label):
    if not ok:
        raise RuntimeError(label)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def read_control(root, name, pin):
    p = root / (name+"-reference.bc4")
    require(p.is_file() and not p.is_symlink() and p.stat().st_size == 65536,"control shape")
    with p.open("rb") as f:
        b = f.read(65537)
    require(sha(b) == pin,"wrong owned fixture")
    return b


def check(binary, root):
    a = read_control(root,"A","c18b9a21ba3438737b3eaaad0b69f22226cc0c1e7f52a18d3f92114d8967a5f9")
    b = read_control(root,"B","b02b7f34072a36d021134d1d983030eb021208173b9a45c80e8637ca40e9c9e8")
    reports = []
    with tempfile.TemporaryDirectory(prefix="abcent-c1-replay-") as work:
        d=Path(work)
        origin, manifest, obj = (d/n for n in ("original.bc4","manifest.json","material.ntc"))
        def signature():
            return sorted((p.name, "symlink" if p.is_symlink() else "dir" if p.is_dir()
                           else sha(p.read_bytes())) for p in d.iterdir())
        def run(action, code):
            before=signature()
            p=subprocess.run([binary,action],cwd=work,capture_output=True,stdin=subprocess.DEVNULL,
                             timeout=10,check=False)
            require(p.returncode == code and signature() == before,"wrong status or side effect")
            require(work.encode() not in p.stdout+p.stderr,"private location disclosed")
            return p.stdout
        def probe(reason, corner="A"):
            result=json.loads(run("inspect",3))
            require(result == {
                "scope":"private-offline-C1-"+corner, "reason":reason, "observed":1,
                "retained_original":1,"stopped":0,"effective":"BCn-control",
                "decode_attempted":0,"ntc_selected":0,"cache_io":0,"gpu_proof":False,
            },"misclassified evidence")
            reports.append(corner+":"+reason)

        origin.write_bytes(a)
        wire=run("request",0)
        require(sha(wire)=="0210ba785a3702e44782b881e7c2978a27e806ae6a8d9d71e0ac8180a3b80267",
                "descriptor drift")
        m=json.loads(wire)
        profile=json.dumps(m["profile"],separators=(",",":")).encode()
        require(m["rowsSHA256"]==sha(a) and m["profileSHA256"]==sha(profile)
            and m["qualified"] is False and m["publication"] is False
            and m["typedSRV"]==[80,4,5768,0,0,1,0,0,0,0],"descriptor")
        probe("NoManifest")
        manifest.write_bytes(wire)
        probe("MissingAsset")
        # This is authentic A or B BC4 used as WRONG input, never a fake NTEX.
        obj.write_bytes(a)
        probe("AssetLength")
        obj.write_bytes((b*4)[:248252])
        probe("AssetHash")
        obj.write_bytes((b*4)[:248253])
        probe("AssetLength")
        for forged in (wire[:-1],wire+b"\n",wire+wire,
                       wire.replace(b'"qualified":false',b'"qualified":true '),
                       wire.replace(b"Preview722",b"Preview721")):
            manifest.write_bytes(forged)
            probe("ManifestRejected")
        manifest.write_bytes(wire)
        origin.write_bytes(b)
        probe("NoManifest","B")
        require(run("request",2)==b"","B must not mint an A manifest")
        origin.write_bytes(a[:-1])
        require(run("inspect",2)==b"","truncated control")
        origin.write_bytes(a[:-1]+bytes([a[-1]^1]))
        require(run("inspect",2)==b"","unapproved source")
        origin.write_bytes(a)
        obj.unlink()
        obj.mkdir()
        probe("AssetRead")
        obj.rmdir()
        if os.name=="posix":
            obj.symlink_to(origin)
            probe("AssetRead")
            obj.unlink()
            manifest.unlink()
            manifest.symlink_to(origin)
            probe("ManifestRead")
        return {"source":"owned-c1-previously-pinned A+B","reports":reports,
                "diagnostic_only":True,"descriptor_sha256":sha(wire),"ntc_used":False,
                "side_effects_in_input_directory":False,"gpu_test":False}


if __name__=="__main__":
    print(json.dumps(check(Path(sys.argv[1]).resolve(strict=True),
                          Path(sys.argv[2]).resolve(strict=True)),indent=2))
