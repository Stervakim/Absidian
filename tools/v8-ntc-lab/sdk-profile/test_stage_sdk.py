#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Test on owned in-memory PE structures and inert synthetic files only."""
import ast
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
import struct
import os
import hashlib
import stage_sdk as subject

IMAGE_BASE=0x140000000
BARE_RVA=0x1000

def fixture(sdk=620, path=b".\\D3D12\\", *, machine=0x8664, as_dll=False):
    # Minimal own PE32+ data/export layout; there is no code to execute.
    img=bytearray(0x600)
    def pack(fmt,at,*values):
        struct.pack_into("<"+fmt,img,at,*values)
    def off(rva):return 0x200+rva-BARE_RVA
    img[:2]=b"MZ"
    pack("I",0x3c,0x80)
    img[0x80:0x84]=b"PE\x00\x00"
    pack("HHIIIHH",0x84,machine,1,0,0,0,0xf0,0x2022 if as_dll else 0x0022)
    op=0x98
    pack("H",op,0x20b)
    pack("Q",op+24,IMAGE_BASE)
    pack("II",op+32,0x1000,0x200)
    pack("II",op+56,0x2000,0x200)
    pack("H",op+68,3)
    pack("I",op+108,16)
    pack("II",op+112,0x1000,0xd0)
    pack("8sIIIIIIHHI",op+0xf0,b".rdata",0x400,0x1000,0x400,0x200,0,0,0,0,0x40000040)
    pack("IIHHIIIIIII",off(0x1000),0,0,0,0,0x1030,1,2,2,0x1040,0x1048,0x1050)
    img[off(0x1030):off(0x1030)+8]=b"fixture\x00"
    pack("II",off(0x1040),0x1110,0x1120)
    pack("II",off(0x1048),0x1060,0x1078)
    pack("HH",off(0x1050),0,1)
    for rva,data in ((0x1060,b"D3D12SDKPath\x00"),(0x1078,b"D3D12SDKVersion\x00"),(0x1130,path+b"\x00")):
        img[off(rva):off(rva)+len(data)]=data
    pack("Q",off(0x1110),IMAGE_BASE+0x1130)
    pack("I",off(0x1120),sdk)
    return bytes(img)

def patch(data,at,fmt,*values):
    b=bytearray(data);struct.pack_into("<"+fmt,b,at,*values);return bytes(b)

def sha(b):return hashlib.sha256(b).hexdigest()

class TestSdk(unittest.TestCase):
    def test_exact_exports_decode_actual_data_not_nearby_strings(self):
        for sdk in (620,621,722):
            self.assertEqual(subject.exports(fixture(sdk)),(sdk,b".\\D3D12\\"))
        with self.assertRaisesRegex(subject.Hold,"not-x64-executable"):
            subject.exports(fixture(machine=0xaa64))
        with self.assertRaisesRegex(subject.Hold,"not-x64-executable"):
            subject.exports(fixture(as_dll=True))
        for broken in (fixture()[:0x3f],fixture()[:0x2a0],patch(fixture(),0x240,"I",0x1025),
                       patch(fixture(),0x310,"Q",0x1130),patch(fixture(),0x250,"HH",0,0),
                       patch(fixture(),0x248,"II",0x1060,0x1060)):
            with self.subTest(broken_hash=sha(broken)), self.assertRaises(subject.Hold):
                subject.exports(broken)

    def test_retail_621_and_both_preview_versions_are_not_the_retail_gate(self):
        retail=subject.RETAIL
        self.assertEqual(subject.verify_image(retail,fixture(),sha(fixture())),620)
        for version in (0,621,721,722,0xffffffff):
            b=fixture(version)
            with self.assertRaisesRegex(subject.Hold,"sdk-export-mismatch"):
                subject.verify_image(retail,b,sha(b))
        for path in (b"D:\\D3D12\\",b"..\\D3D12\\",b".\\d3d12\\",b".\\D3D12-Lab\\"):
            b=fixture(620,path)
            with self.assertRaisesRegex(subject.Hold,"sdk-export-mismatch"):
                subject.verify_image(retail,b,sha(b))

    def test_no_runtime_mixing_and_no_play_even_if_all_reviewed_inputs_match(self):
        img=fixture()
        profile=subject.Profile("retail-int8","vodka.exe",620,(("D3D12/D3D12Core.dll",sha(b"retail")),))
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            (root/"D3D12").mkdir()
            (root/"vodka.exe").write_bytes(img)
            core=root/"D3D12/D3D12Core.dll"
            core.write_bytes(b"preview-with-the-same-filename")
            with self.assertRaisesRegex(subject.Hold,"dependency-sha256"):
                subject.verify_stage(root,profile,sha(img))
            core.write_bytes(b"retail")
            with self.assertRaisesRegex(subject.Hold,"engine-sha256"):
                subject.verify_stage(root,profile,"f"*64)
            report=subject.verify_stage(root,profile,sha(img))
            self.assertEqual(report["phase"],"static-layout-only")
            for key in ("loaded_core_proved","effective_ntc","play_allowed","streamline_verified_on_device"):
                self.assertIs(report[key],False)
            self.assertEqual(core.read_bytes(),b"retail")
            (root/"D3D12/d3d12SDKLayers.dll").write_bytes(b"unreviewed")
            with self.assertRaisesRegex(subject.Hold,"unreviewed-debug-layers"):
                subject.verify_stage(root,profile,sha(img))

    def test_preview_profile_is_c1_only_and_point_releases_need_exact_hash(self):
        old=subject.C1
        self.assertEqual(old.sdk,722)
        self.assertEqual(old.exe,"abcent-c1.exe")
        self.assertEqual(subject.verify_image(old,fixture(722),sha(fixture(722))),722)
        with self.assertRaisesRegex(subject.Hold,"sdk-export-mismatch"):
            subject.verify_image(old,fixture(),sha(fixture()))
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            (root/"D3D12").mkdir()
            (root/"abcent-c1.exe").write_bytes(fixture(722))
            core=root/"D3D12/D3D12Core.dll"
            core.write_bytes(b"1.722.1 has same SDKVersion but not the same package")
            with self.assertRaisesRegex(subject.Hold,"dependency-sha256"):
                subject.verify_stage(root,old,sha(fixture(722)))

    def test_symlinks_hardlinks_wrong_case_and_external_stage_do_not_authorize_reads(self):
        img=fixture()
        profile=subject.Profile("retail-int8","vodka.exe",620,(("D3D12/D3D12Core.dll",sha(b"retail")),))
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            (root/"vodka.exe").write_bytes(img)
            p=root/"D3D12"
            target=root/"confined"
            target.mkdir()
            (target/"D3D12Core.dll").write_bytes(b"retail")
            p.symlink_to(target,target_is_directory=True)
            with self.assertRaises(subject.Hold):
                subject.verify_stage(root,profile,sha(img))
            p.unlink()
            p.mkdir()
            os.link(target/"D3D12Core.dll",p/"D3D12Core.dll")
            with self.assertRaisesRegex(subject.Hold,"unsafe-file"):
                subject.verify_stage(root,profile,sha(img))
            (p/"D3D12Core.dll").unlink()
            (p/"D3D12CORE.DLL").write_bytes(b"retail")
            with self.assertRaises(subject.Hold):
                subject.verify_stage(root,profile,sha(img))
            with self.assertRaisesRegex(subject.Hold,"unsafe-root"):
                subject.verify_stage(Path("."),profile,sha(img))

    def test_exact_pins_match_renderer_sources_and_c1_catalogue(self):
        repo=Path(__file__).resolve().parents[3]
        catalogue=(repo/"launcher/src-tauri/src/runtimes.rs").read_text()
        expected={}
        for pid,title in (("agility","Direct3D 12 Agility SDK 1.620.2"),
                          ("dlss","NVIDIA DLSS 310.9.16"),
                          ("streamline","NVIDIA Streamline 2.14.16")):
            block=catalogue.split(f'id: "{pid}"',1)[1].split("    Package {",1)[0].split("];",1)[0]
            self.assertIn(f'title: "{title}"',block)
            prefix=re.search(r'folder: "([^"]+)"',block).group(1)
            for name,digest in re.findall(
                    r'Member::new\(\s*"([^"]+)",\s*"[^"]*",\s*"([a-fA-F0-9]{64})"',block):
                if name.lower().endswith(".dll"):
                    expected[prefix+"/"+name]=digest.lower()
        self.assertEqual(dict(subject.RETAIL.members),expected)
        source=(repo/"apps/larp/src/agility.rs").read_text()
        for export in ("D3D12SDKPath", "D3D12SDKVersion"):
            self.assertIn(f":{export},DATA",(repo/"apps/larp/build.rs").read_text())
        self.assertIn(f"D3D12SDKVersion: u32 = {subject.RETAIL.sdk};",source)
        self.assertIn(r'Path(c".\\D3D12\\".as_ptr().cast())',source)
        source_set=ast.parse((repo/"tools/v8-ntc-lab/windows-full-chain/ntc_dx12_dp4a.py").read_text())
        pinned=next(ast.literal_eval(stmt.value) for stmt in source_set.body if isinstance(stmt,ast.Assign)
                    and any(isinstance(t,ast.Name) and t.id=="SDK_MEMBERS" for t in stmt.targets))
        self.assertEqual({name:digest for name,(_,digest) in pinned.items()
                          if name.startswith("d3d12/")},
                         {name.replace("D3D12/","d3d12/",1):digest for name,digest in subject.C1.members})

    def test_reject_unsafe_subdirectory_and_windows_case_collisions(self):
        profile=subject.Profile("retail-int8","vodka.exe",620,(("D3D12/D3D12Core.dll",sha(b"retail")),))
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            image=fixture()
            (root/"vodka.exe").write_bytes(image)
            dx=root/"D3D12"
            dx.mkdir(mode=0o700)
            (dx/"D3D12Core.dll").write_bytes(b"retail")
            dx.chmod(0o777)
            with self.assertRaisesRegex(subject.Hold,"unsafe-member-directory"):
                subject.verify_stage(root,profile,sha(image))
            dx.chmod(0o700)
            for twin in (dx/"d3d12core.dll. ",dx/"D3D12CORE.DLL",root/"D3d12"):
                if twin.parent==root:
                    twin.mkdir()
                else:
                    twin.write_bytes(b"preview")
                with self.assertRaisesRegex(subject.Hold,"windows-name-collision"):
                    subject.verify_stage(root,profile,sha(image))
                twin.rmdir() if twin.is_dir() else twin.unlink()
            (root/"ABCENT-C1.EXE.").write_bytes(fixture(722))
            with self.assertRaisesRegex(subject.Hold,"mixed-engine-stage"):
                subject.verify_stage(root,profile,sha(image))

    def test_cli_mismatched_known_locator_reports_closed_without_leaking_stage(self):
        with tempfile.TemporaryDirectory(prefix="no-private-path-in-report") as d:
            root=Path(d)
            (root/"D3D12").mkdir()
            (root/"D3D12/D3D12Core.dll").write_bytes(b"mock core; must never count")
            img=fixture()
            exe=root/"vodka.exe"
            exe.write_bytes(img)
            before={p.relative_to(root):p.read_bytes() for p in root.rglob("*") if p.is_file()}
            check=subprocess.run([sys.executable,"-BI",str(Path(subject.__file__)),"--stage",d,
                                  "--mode","retail-int8","--reviewed-engine-sha256",sha(img)],
                                  capture_output=True,text=True,check=False)
            self.assertEqual(check.returncode,2)
            self.assertEqual(json.loads(check.stdout),
                             {"phase":"hold","reason":"dependency-sha256","play_allowed":False})
            self.assertNotIn(d,check.stdout+check.stderr)
            self.assertEqual(before,{p.relative_to(root):p.read_bytes() for p in root.rglob("*") if p.is_file()})

if __name__=="__main__":
    unittest.main()
