"""Test-first cache contract with fake workers in a marked test-only root."""
import hashlib
import json
import os
from pathlib import Path
import struct
import tempfile
from threading import Barrier, Thread
import unittest
from unittest.mock import patch
import warnings

import ntc_cache
import zlib

from ntc_cache import (
    CacheTrust, cache_identity, cache_key, initialize_ntc_cache, prepare_ntc_cache,
)

M = ("checker", "gradient", "seeded_edges")
R = ("base_color", "normal", "roughness")
DEV = {"index": 0, "name": "Synthetic device", "compute_capability": [12, 0],
       "vram_reported_mb": 8192}
TAG = "v0.10.1-beta"
COMMIT = "8311b54b4ae6ff54e488799f18ffd12b40e7742d"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def png(channels):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag+data))
    header = struct.pack(">IIBBBBB", 32, 32, 8, 2 if channels == 3 else 0, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(bytes(32 * (32*channels+1)))) + chunk(b"IEND", b""))


def put_json(path, obj):
    path.write_text(json.dumps(obj), encoding="utf-8")


class Case(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.original = self.root / "original-reference"
        self.original.mkdir()
        self.cache = self.root / "ntc-cache"
        initialize_ntc_cache(self.cache, namespace="test")
        fixture = self.root / "fixtures"
        fixture.mkdir()
        self.fixture = fixture
        items = []
        for m in M:
            (fixture / m).mkdir()
            for r in R:
                name = f"{m}/{r}.png"
                src = png(1 if r == "roughness" else 3)
                (fixture / name).write_bytes(src)
                items.append(dict(material=m,role=r,width=32,height=32,path=name,size_bytes=len(src),
                                  sha256=digest(src)))
        manifest = fixture / "manifest.json"
        put_json(manifest, dict(schema="vodka-ntc-synthetic-fixtures-v1",width=32,height=32,
                                mip_count=1,textures=items))
        for name in ("tool.exe", "bridge.py", "generator.py"):
            (self.root / name).write_bytes(name.encode())
        self.trust = CacheTrust(
            cli=self.root / "tool.exe", bridge=self.root / "bridge.py",
            fixture_generator=self.root / "generator.py", tool_sha256=digest(b"tool.exe"),
            bridge_sha256=digest(b"bridge.py"), generator_sha256=digest(b"generator.py"),
            fixture_manifest_sha256=digest(manifest.read_bytes()), vendor_sdk_tag=TAG, tools_commit=COMMIT,
        )

    def run_cache(self, runner, **kwargs):
        options = dict(trust=self.trust, device=DEV, bits_per_pixel=4, runner=runner,
                       original=self.original, namespace="test")
        options.update(kwargs)
        return prepare_ntc_cache(self.cache, self.fixture, **options)

    def fake(self, out, identity):
        self.assertFalse(out.exists())
        self.assertTrue(out.parent.name.startswith(".stage-"))
        self.assertEqual(self.cache, out.parent.parent)
        out.mkdir()
        materials = {}
        for m in M:
            child = out / m
            child.mkdir()
            blob = b"MOCK-NTC:" + m.encode("ascii")
            filename = m + ".mock.ntc"
            (child / filename).write_bytes(blob)
            pngs = {}
            for role in R:
                channels = 1 if role == "roughness" else 3
                raw = png(channels)
                (child / (role + ".png")).write_bytes(raw)
                pngs[role] = dict(filename=role+".png",file_sha256=digest(raw),
                                  bytes=len(raw),width=32,height=32,channels=channels,bit_depth=8,
                                  vendor_file_sha256=digest(raw),vendor_bytes=len(raw),
                                  pixel_sha256=digest(bytes(32*32*channels)),
                                  vendor_color_type=0 if channels==1 else 2,vendor_bit_depth=8)
            materials[m] = dict(
                ntc=dict(filename=filename,bytes=len(blob),sha256=digest(blob)),pngs=pngs,
                worker_log_sha256={key:digest(key.encode()) for key in ("encode","describe","decode")},
                worker_exit_codes={key:0 for key in ("encode","describe","decode")})
        put_json(out/"receipt.json",dict(
            schema="vodka-ntc-cuda-roundtrip-v1",status="complete_codec_smoke",
            genuine_ntc=False,mode="mock",backend="cuda",gpu_benchmark=False,target_certified=False,
            branch="mock-fixture",version_log_sha256=digest(b"version"),
            device_probe_log_sha256=digest(b"device"),
            device=DEV,tool_sha256=digest(b"tool.exe"),tool_bytes=len(b"tool.exe"),vendor_sdk_tag=TAG,
            expected_tools_commit=COMMIT,reported_commit=COMMIT[:12],
            fixture_manifest_sha256=self.trust.fixture_manifest_sha256,
            bits_per_pixel=identity["bits_per_pixel"],stable_training=True,training_seed=20261215,
            width=32,height=32,mip=0,materials=materials))

    def fail_if_run(self, *_):
        self.fail("runner should not have been invoked")

    def rewrite_receipt(self, out, change):
        path = out / "receipt.json"
        r = json.loads(path.read_text(encoding="utf-8"))
        change(r)
        put_json(path, r)

    def test_namespace_never_mistakes_mock_for_ntc(self):
        built = self.run_cache(self.fake)
        self.assertEqual((built.route,built.status),("mock","built"))
        self.assertEqual(set(p.name for p in built.entry.iterdir()),
                         {"entry.json", *[m+".mock.ntc" for m in M]})
        hit = self.run_cache(self.fail_if_run)
        self.assertEqual((hit.route,hit.status,hit.key,hit.entry),("mock","hit",built.key,built.entry))
        real = self.run_cache(self.fail_if_run, namespace="external")
        self.assertEqual((real.route,real.status,real.original),("original","fallback",self.original))
        self.assertNotEqual(real.key, built.key)

    def test_key_canonical_numbers_and_separation(self):
        key = cache_key(cache_identity(self.trust, dict(reversed(list(DEV.items()))), 4, namespace="test"))
        self.assertEqual(key, cache_key(cache_identity(self.trust, DEV, 4, namespace="test")))
        self.assertNotEqual(key, cache_key(cache_identity(self.trust, DEV, 5, namespace="test")))
        dev2 = {**DEV, "index": 1}
        self.assertNotEqual(key, cache_key(cache_identity(self.trust, dev2, 4, namespace="test")))
        self.assertNotEqual(key, cache_key(cache_identity(self.trust, DEV, 4, namespace="external")))

    def test_corrupted_payload_is_fallback_never_overwritten(self):
        built = self.run_cache(self.fake)
        bad = built.entry / "checker.mock.ntc"
        tampered = b"X" * bad.stat().st_size
        bad.write_bytes(tampered)
        result = self.run_cache(self.fail_if_run)
        self.assertEqual((result.route,result.reason),("original","cache-invalid"))
        self.assertEqual(bad.read_bytes(),tampered)
        self.assertEqual(result.original,self.original)

    def test_trailing_or_missing_payload_not_a_hit(self):
        for kind in ("missing","extra"):
            with self.subTest(kind=kind):
                bpp = 4 if kind == "missing" else 5
                entry = self.run_cache(self.fake, bits_per_pixel=bpp).entry
                if kind == "missing":
                    (entry/"gradient.mock.ntc").unlink()
                else:
                    (entry/"ignored.txt").write_text("extra",encoding="utf-8")
                self.assertEqual(self.run_cache(self.fail_if_run,bits_per_pixel=bpp).reason,
                                 "cache-invalid")

    def test_foreign_or_nonordinary_marker_stops_before_worker(self):
        marker, = [p for p in self.cache.iterdir() if p.is_file()]
        marker.write_bytes(b"not the cache marker")
        self.assertEqual(self.run_cache(self.fail_if_run).reason,"cache-root-invalid")

    def test_refuse_adopt_preexisting_unmarked_root(self):
        other = self.root/"old"
        other.mkdir()
        stale = other/"ntc-cache"
        stale.mkdir()
        with self.assertRaises((ValueError,OSError)):
            initialize_ntc_cache(stale,namespace="test")
        self.assertEqual(list(stale.iterdir()),[])

    def test_symlink_or_hardlink_payload_never_a_hit(self):
        for bpp, linker in ((4,"symlink"),(5,"hardlink")):
            with self.subTest(link=linker):
                entry = self.run_cache(self.fake, bits_per_pixel=bpp).entry
                target = entry/"checker.mock.ntc"
                outside = self.root/(linker+".bin")
                outside.write_bytes(target.read_bytes())
                target.unlink()
                try:
                    if linker == "symlink":
                        target.symlink_to(outside)
                    else:
                        os.link(outside,target)
                except OSError:
                    self.skipTest("filesystem does not permit this link type")
                self.assertEqual(self.run_cache(self.fail_if_run,bits_per_pixel=bpp).reason,
                                 "cache-invalid")
                self.assertTrue(outside.is_file())

    def test_fixture_mutation_is_preflight_fallback_including_on_hit(self):
        self.assertEqual(self.run_cache(self.fake).status,"built")
        target = self.fixture/"gradient"/"roughness.png"
        target.write_bytes(b"corrupted")
        self.assertEqual(self.run_cache(self.fail_if_run).reason,"fixture-unverified")

    def test_cli_change_rejected_even_on_hit(self):
        self.assertEqual(self.run_cache(self.fake).status,"built")
        self.trust.cli.write_bytes(b"other")
        self.assertEqual(self.run_cache(self.fail_if_run).reason,"tool-unverified")

    def test_missing_decode_wrong_identity_and_unclean_output_are_refused(self):
        for n,change in enumerate((
            lambda r: r["materials"]["checker"]["worker_log_sha256"].pop("decode"),
            lambda r: r.update(device={**DEV,"index":1}),
            lambda r: r.update(genuine_ntc=True),
        )):
            with self.subTest(case=n):
                def incomplete(out, identity):
                    self.fake(out,identity)
                    self.rewrite_receipt(out,change)
                result = self.run_cache(incomplete,bits_per_pixel=4+n)
                self.assertEqual((result.route,result.reason),("original","roundtrip-invalid"))
                self.assertIsNone(result.entry)
                self.assertFalse((self.cache/result.key).exists())

    def test_worker_failure_never_commits_partial_or_stale(self):
        def broken(out, _):
            out.mkdir()
            (out/"stale.ntc").write_bytes(b"no")
            raise RuntimeError("PRIVATE vendor path not to be echoed")
        res = self.run_cache(broken)
        self.assertEqual((res.route,res.status,res.reason),("original","fallback","worker-failed"))
        self.assertNotIn("PRIVATE",repr(res))
        self.assertFalse((self.cache/res.key).exists())
        self.assertEqual(self.run_cache(self.fake).status,"built")

    def test_published_race_preserves_even_an_empty_existing_destination(self):
        def appears(out,identity):
            self.fake(out,identity)
            (self.cache/cache_key(identity)).mkdir()
        res = self.run_cache(appears)
        self.assertEqual((res.route,res.reason),("original","cache-invalid"))
        self.assertTrue((self.cache/res.key).is_dir())
        self.assertEqual(list((self.cache/res.key).iterdir()),[])

    def test_concurrent_publish_has_one_complete_winner(self):
        barrier = Barrier(2,timeout=5)
        results = []
        def synced(out,identity):
            self.fake(out,identity)
            barrier.wait()
        threads = [Thread(target=lambda:results.append(self.run_cache(synced))) for _ in range(2)]
        for t in threads: t.start()
        for t in threads: t.join(timeout=10)
        self.assertFalse(any(t.is_alive() for t in threads))
        self.assertEqual(sorted(r.status for r in results),["built","hit"])
        self.assertEqual(results[0].entry,results[1].entry)

    def test_journal_only_stable_evidence(self):
        calls = []
        def event(s,o,**k):
            calls.append((s,o,k))
        self.assertEqual(self.run_cache(self.fake,event=event).status,"built")
        self.assertTrue(any(s=="cache_lookup" and o=="miss" for s,o,_ in calls))
        self.assertTrue(any(s=="publish" and o=="committed" for s,o,_ in calls))
        self.assertFalse(any(str(self.root) in repr(e) for e in calls))
        calls.clear()
        self.assertEqual(self.run_cache(self.fail_if_run,event=event).status,"hit")
        self.assertTrue(any(s=="cache_lookup" and o=="hit" for s,o,_ in calls))
        self.assertFalse(any(s=="publish" for s,_,_ in calls))


    def test_bad_output_sha_and_nonzero_decode_receipt_refused(self):
        def bad_sha(out,identity):
            self.fake(out,identity)
            (out/"gradient"/"roughness.png").write_bytes(png(3))
        def bad_exit(out,identity):
            self.fake(out,identity)
            def change(r):
                r["materials"]["gradient"]["worker_exit_codes"]["decode"] = 1
            self.rewrite_receipt(out,change)
        for bpp, worker in ((5,bad_sha),(6,bad_exit)):
            with self.subTest(bpp=bpp):
                result = self.run_cache(worker,bits_per_pixel=bpp)
                self.assertEqual((result.route,result.reason),("original","roundtrip-invalid"))
                self.assertFalse((self.cache/result.key).exists())

    def test_richer_bridge_png_receipt_shape_roundtrips(self):
        def extended(out,identity):
            self.fake(out,identity)
            def change(r):
                for mat in r["materials"].values():
                    for image in mat["pngs"].values():
                        image.update(vendor_color_type=3,vendor_bit_depth=1)
            self.rewrite_receipt(out,change)
        self.assertEqual(self.run_cache(extended).status,"built")
        self.assertEqual(self.run_cache(self.fail_if_run).status,"hit")

    def test_journal_failure_warns_and_finish_is_once(self):
        calls = []
        def disconnected(stage,outcome,**kw):
            calls.append((stage,outcome))
            raise OSError("personal-path-not-shared")
        with warnings.catch_warnings(record=True) as seen:
            warnings.simplefilter("always")
            result = self.run_cache(self.fake,event=disconnected)
        self.assertEqual(result.status,"built")
        self.assertTrue(result.journal_warning)
        self.assertEqual([x for x in calls if x[0]=="finish"],[("finish","built")])
        self.assertEqual(len(seen),1)
        self.assertNotIn("personal-path", str(seen[0].message))

    def test_linked_cache_root_not_followed(self):
        alias = self.root/"alias"
        try:
            alias.symlink_to(self.root, target_is_directory=True)
        except OSError:
            self.skipTest("directory symlinks unavailable")
        result = prepare_ntc_cache(alias/"ntc-cache",self.fixture,trust=self.trust,device=DEV,
                                   bits_per_pixel=4,runner=self.fail_if_run,original=self.original,
                                   namespace="test")
        self.assertEqual(result.reason,"cache-root-invalid")

    def test_invalid_root_preserves_original(self):
        result = prepare_ntc_cache("relative/ntc-cache",self.fixture,trust=self.trust,device=DEV,
                                   bits_per_pixel=4,runner=self.fail_if_run,original=self.original,
                                   namespace="test")
        self.assertEqual((result.route,result.original,result.reason),
                         ("original",self.original,"cache-root-invalid"))


    def test_hash_read_does_not_compare_cross_api_ctime_on_windows(self):
        real_fstat = os.fstat
        class DescriptorStat:
            def __init__(self, value):
                self.value = value
                self.st_ctime_ns = value.st_ctime_ns + 1234567
            def __getattr__(self, name):
                return getattr(self.value, name)
        with patch.object(ntc_cache.os,"fstat",lambda fd: DescriptorStat(real_fstat(fd))):
            sha, size, data = ntc_cache._read(self.trust.cli,64,collect=True)
        self.assertEqual((sha,size,data),(self.trust.tool_sha256,8,b"tool.exe"))


if __name__ == "__main__":
    unittest.main()
