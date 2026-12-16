#!/usr/bin/env python3
"""Read only on Linux: classify a privately staged PE + exact app-local inputs.

Not a launcher, installer, Windows custody attestation, device probe or provider.
"""
# SPDX-License-Identifier: GPL-3.0-or-later
import argparse
from contextlib import contextmanager, ExitStack
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import struct
import sys


class Hold(ValueError):
    """Fixed diagnostic codes; never print local paths or untrusted PE data."""


def need(test, code):
    if not test:
        raise Hold(code)


@dataclass(frozen=True)
class Profile:
    id: str
    exe: str
    sdk: int
    members: tuple[tuple[str, str], ...]


# Existing Abcent/VODKA catalogue: no rolling update, optional plug-in or
# driver. All byte pins independently copy the reviewed source catalogue.
RETAIL = Profile("retail-int8", "vodka.exe", 620, (
    ("D3D12/D3D12Core.dll", "70a6d47d335b4a15180544c01a35b84474522a369dc582d85fe057313a3aeaa0"),
    ("dlss/nvngx_dlss.dll", "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e"),
    ("streamline/sl.interposer.dll", "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf"),
    ("streamline/sl.common.dll", "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75"),
    ("streamline/sl.dlss_g.dll", "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f"),
    ("streamline/sl.reflex.dll", "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122"),
    ("streamline/sl.pcl.dll", "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770"),
    ("streamline/nvngx_dlssg.dll", "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7"),
))
# Exact 1.722.0-preview C1 package, NOT 1.722.1-preview with the same SDKVersion.
# Independent C1 child. This is not a GPU execution/ABI/approval receipt.
C1 = Profile("preview-c1-only", "abcent-c1.exe", 722, (
    ("D3D12/D3D12Core.dll", "1a588965b12422db5df18f9331e244616f4f7a3893db83a4c578f7de50a36f13"),
    ("D3D12/d3d12SDKLayers.dll", "813ef7d06bc052d74e690acf1a40878932a280a34767998837d6c39e74cd7eab"),
))
PE_LIMIT = 128 << 20
DLL_LIMIT = 192 << 20


def exports(image: bytes) -> tuple[int, bytes]:
    """Parse data exports by their RVA and file ImageBase, never by strings alone."""
    def unpack(fmt, offset):
        size = struct.calcsize("<" + fmt)
        need(0 <= offset <= len(image) - size, "truncated-pe")
        return struct.unpack_from("<"+fmt, image, offset)

    need(64 <= len(image) <= PE_LIMIT and image[:2] == b"MZ", "not-pe")
    pe, = unpack("I",0x3c)
    need(pe >= 64 and image[pe:pe+4] == b"PE\0\0", "not-pe")
    machine,nsects,_,_,_,opt_len,char = unpack("HHIIIHH",pe+4)
    opt = pe+24
    need(machine == 0x8664 and char&2 and not char&0x2000 and 1 <= nsects <= 96
         and opt_len >= 120 and unpack("H",opt)[0] == 0x20b, "not-x64-executable")
    image_base, = unpack("Q",opt+24)
    image_size,headers_size = unpack("II",opt+56)
    count, = unpack("I",opt+108)
    er, en = unpack("II",opt+112)
    first = opt+opt_len
    need(first+40*nsects <= headers_size <= len(image) and count >= 1
        and image_base > 0 and er and 40 <= en <= 1 << 20 and er+en <= image_size,
        "bad-export-directory")
    sections=[]
    for i in range(nsects):
        _,vsize,va,n,off,_,_,_,_,flags = unpack("8sIIIIIIHHI",first+40*i)
        need(va >= headers_size and max(vsize,n)>0 and va+max(vsize,n)<=image_size,
             "bad-section-range")
        need(n==0 or headers_size<=off<=len(image)-n,"truncated-section")
        for sva, svsize, sn, so, _ in sections:
            need(va+max(vsize,n)<=sva or va>=sva+max(svsize,sn),"overlapping-virtual-sections")
            need(not n or not sn or off+n<=so or off>=so+sn,"overlapping-raw-sections")
        sections.append((va,vsize,n,off,flags))

    def locate(rva,n):
        for va,vs,raw,off,flags in sections:
            # Refuse virtual zero padding and non-data/exec sections.
            if va<=rva and rva+n<=va+min(vs,raw):
                need(flags&0x40 and flags&0x40000000 and not flags&0x20000000, "not-data-export")
                return off+rva-va, min(vs,raw)-(rva-va), flags
        raise Hold("not-backed-rva")

    def cstring(rva):
        start, room, _ = locate(rva,1)
        end = image.find(b"\0",start,start+min(room,129))
        need(end>start,"bad-export-string")
        return image[start:end]

    e,_,_ = locate(er,en)
    _,_,_,_,_,_,nf,nn,fr,nr,orva = unpack("IIHHIIIIIII",e)
    need(2 <= nn <= nf <= 4096,"bad-export-count")
    fp, _,_ = locate(fr,4*nf)
    np, _,_ = locate(nr,4*nn)
    optr, _,_ = locate(orva,2*nn)
    names=set()
    found={}
    sdk_slots=[]
    for i in range(nn):
        name = cstring(unpack("I",np+4*i)[0])
        ordinal, = unpack("H",optr+2*i)
        need(name not in names and ordinal<nf,"ambiguous-export")
        names.add(name)
        if name in (b"D3D12SDKPath",b"D3D12SDKVersion"):
            rva, = unpack("I",fp+4*ordinal)
            need(not er<=rva<er+en,"forwarded-export")
            used = 8 if name == b"D3D12SDKPath" else 4
            off,_,_ = locate(rva,used)
            need(all(off+used<=begin or off>=end for begin,end in sdk_slots), "aliased-sdk-data")
            sdk_slots.append((off,off+used))
            found[name]=unpack("Q" if used==8 else "I",off)[0]
    need(len(found)==2,"missing-sdk-exports")
    rva = found[b"D3D12SDKPath"]-image_base
    need(0 < rva < image_size,"invalid-path-va")
    return found[b"D3D12SDKVersion"],cstring(rva)


def verify_image(profile,image,expected_sha256):
    need(re.fullmatch(r"[a-f0-9]{64}",expected_sha256) is not None, "invalid-engine-pin")
    need(hashlib.sha256(image).hexdigest()==expected_sha256, "engine-sha256")
    sdk, path=exports(image)
    need((sdk,path)==(profile.sdk,b".\\D3D12\\"), "sdk-export-mismatch")
    return sdk


@contextmanager
def directory(root: Path):
    # This is an offline Linux build gate, not a way to open paths on Windows.
    need(sys.platform=="linux" and root.anchor=="/" and len(root.parts)>1
         and ".." not in root.parts,"unsafe-root")
    flags=os.O_RDONLY|os.O_DIRECTORY|os.O_CLOEXEC|os.O_NOFOLLOW
    with ExitStack() as stack:
        at=os.open("/",flags)
        stack.callback(os.close,at)
        for part in root.parts[1:]:
            at=os.open(part,flags,dir_fd=at)
            stack.callback(os.close,at)
        info=os.fstat(at)
        need(info.st_uid==os.geteuid() and not info.st_mode&0o22,"unsafe-root")
        yield at


def same_win_name(at, name):
    """Catch ambiguities from Linux staging before transfer to Windows."""
    key=name.rstrip(" .").casefold()
    return [leaf for leaf in os.listdir(at) if leaf.rstrip(" .").casefold()==key]


def no_win_alias(at, name):
    need(all(leaf==name for leaf in same_win_name(at,name)), "windows-name-collision")


@contextmanager
def member(root_fd,name):
    parts=name.split("/")
    need(all(re.fullmatch(r"[A-Za-z0-9_.-]+",p) and p not in (".","..") for p in parts),
         "unsafe-member-name")
    at=root_fd
    with ExitStack() as stack:
        for part in parts[:-1]:
            no_win_alias(at,part)
            at=os.open(part,os.O_RDONLY|os.O_DIRECTORY|os.O_CLOEXEC|os.O_NOFOLLOW,dir_fd=at)
            stack.callback(os.close,at)
            info=os.fstat(at)
            need(info.st_uid==os.geteuid() and not info.st_mode&0o22,"unsafe-member-directory")
        yield at,parts[-1]


def measure(root_fd,name,*,max_bytes,keep=False):
    with member(root_fd,name) as (at,name):
        no_win_alias(at,name)
        fd=os.open(name,os.O_RDONLY|os.O_CLOEXEC|os.O_NOFOLLOW|os.O_NONBLOCK,dir_fd=at)
        with os.fdopen(fd,"rb") as f:
            before=os.fstat(fd)
            need(stat.S_ISREG(before.st_mode) and before.st_nlink==1 and before.st_uid==os.geteuid()
                 and not before.st_mode&0o22,"unsafe-file")
            need(0<before.st_size<=max_bytes,"file-size")
            h=hashlib.sha256()
            contents=[] if keep else None
            left=before.st_size
            while left:
                chunk=f.read(min(left,1<<20))
                need(chunk,"file-changed")
                left-=len(chunk)
                h.update(chunk)
                if keep:contents.append(chunk)
            need(not f.read(1),"file-changed")
            def facts(s):return s.st_dev,s.st_ino,s.st_size,s.st_ctime_ns,s.st_mtime_ns,s.st_nlink,s.st_mode
            need(facts(os.fstat(fd))==facts(before)==facts(os.stat(name,dir_fd=at,follow_symlinks=False)),
                 "file-changed")
            return h.hexdigest(),b"".join(contents) if keep else None


def absent(root_fd,name,reason):
    with member(root_fd,name) as (p,leaf):
        need(not same_win_name(p,leaf), reason)


def verify_stage(root,profile,expected_sha256):
    try:
        # Validate externally trusted hash before reading the designated engine.
        need(re.fullmatch(r"[a-f0-9]{64}",expected_sha256) is not None,"invalid-engine-pin")
        with directory(root) as stage:
            found,_=measure(stage,profile.exe,max_bytes=PE_LIMIT)
            need(found==expected_sha256,"engine-sha256")
            # Deliberately separate parsing from permission. The second snapshot
            # must still match the authorized engine exactly before parsing.
            _,image=measure(stage,profile.exe,max_bytes=PE_LIMIT,keep=True)
            version=verify_image(profile,image,expected_sha256)
            other= C1.exe if profile.sdk==620 else RETAIL.exe
            absent(stage,other,"mixed-engine-stage")
            for name,digest in profile.members:
                actual,_=measure(stage,name,max_bytes=DLL_LIMIT)
                need(actual==digest,"dependency-sha256")
            if profile.sdk==620:
                absent(stage,"D3D12/d3d12SDKLayers.dll","unreviewed-debug-layers")
            return {"phase":"static-layout-only","profile":profile.id,"exported_sdk":version,
                    "pinned_members_matched":len(profile.members),"approved_engine_bytes_match":True,
                    "loaded_core_proved":False,"effective_ntc":False,"play_allowed":False,
                    "streamline_verified_on_device":False}
    except OSError as exc:
        # Never pass file paths through an exception to a user-facing log.
        raise Hold("unavailable-or-unsafe-stage") from None


def main():
    parser=argparse.ArgumentParser(description=__doc__,allow_abbrev=False)
    parser.add_argument("--stage",type=Path,required=True)
    parser.add_argument("--mode",choices=(RETAIL.id,C1.id),required=True)
    parser.add_argument("--reviewed-engine-sha256",required=True)
    a=parser.parse_args()
    profile=RETAIL if a.mode==RETAIL.id else C1
    try:
        report=verify_stage(a.stage,profile,a.reviewed_engine_sha256)
        print(json.dumps(report,sort_keys=True))
    except Hold as hold:
        print(json.dumps({"phase":"hold","reason":str(hold),"play_allowed":False},sort_keys=True))
        return 2
    return 0 # fixed bytes/layout only; never means ready to play


if __name__=="__main__":
    sys.exit(main())
