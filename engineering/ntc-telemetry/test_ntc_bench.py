#!/usr/bin/env python3
"""Test-only synthetic numbers and byte patterns; no GPU/codec claims."""
import copy
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

ENTRY = Path(__file__).with_name("ntc_bench.py")
MATERIALS = ("checker", "gradient", "seeded_edges")
ROLES = ("base_color", "normal", "roughness")
METHODS = {"host": "host-u8", "gpu": "d3d12-point-f32le"}
SLOTS = {
    "base_color": ("RGB", "srgb", 3, "BC7_UNORM_SRGB", 16),
    "normal": ("RGB", "linear", 3, "BC5_UNORM", 16),
    "roughness": ("R", "linear", 1, "BC4_UNORM", 8),
}


def digest(blob):
    return hashlib.sha256(blob).hexdigest()


def json_bytes(data):
    return (json.dumps(data, sort_keys=True, indent=2, allow_nan=False) + "\n").encode()


def rgb_srgb(v):
    x = v / 255
    return x / 12.92 if x <= .04045 else ((x+.055)/1.055)**2.4


def chunk(name, data):
    return struct.pack(">I",len(data))+name+data+struct.pack(">I",zlib.crc32(name+data)&0xffffffff)


def png(width, height, pixels, c, srgb=False):
    scan = b"".join(b"\0" + pixels[i:i+width*c] for i in range(0,len(pixels),width*c))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR",struct.pack(">IIBBBBB",width,height,8,2 if c==3 else 0,0,0,0))
            + chunk(b"gAMA",struct.pack(">I",45455 if srgb else 100000))
            + (chunk(b"sRGB",b"\0") if srgb else b"") + chunk(b"IDAT",zlib.compress(scan)) + chunk(b"IEND",b""))


def put(root, rel, data):
    dst = root/rel
    dst.parent.mkdir(parents=True,exist_ok=True)
    dst.write_bytes(data)
    return dict(path=rel, sha256=digest(data), size_bytes=len(data))


class Lab:
    """Everything emitted here, including timings and pseudo-BC blocks, is fake."""
    def __init__(self, path, mode="host"):
        self.root, self.mode = path, mode
        self.method = METHODS[mode]
        self.fixture = path/"fixtures"/"manifest.json"
        self.contract = path/"contract.json"
        self.pixels, items = {}, []
        self.width, self.height = 5, 3  # partial BCn edge blocks
        for m, material in enumerate(MATERIALS):
            for role in ROLES:
                chans, color, c, _, _ = SLOTS[role]
                n = self.width*self.height
                pixels = (bytes([64+m, 128, 200])*n if role=="base_color" else
                          bytes([127, 128, 255])*n if role=="normal" else bytes([92+m])*n)
                self.pixels[material,role] = pixels
                val = dict(material=material,role=role,width=self.width,height=self.height,
                           channel_order=chans,color_space=color,sample_type="unorm8",pixel_sha256=digest(pixels))
                if role=="normal":
                    val.update(normal_space="tangent", normal_y="up", normal_z="positive")
                items.append(dict(val,**put(self.fixture.parent,material+"/"+role+".png",
                                          png(self.width,self.height,pixels,c,color=="srgb"))))
        self.seed = dict(seed=19,schema="vodka-ntc-synthetic-fixtures-v1",width=self.width,height=self.height,
                         generator="vodka-ntc-fixture-integer-v1",mip_count=1,pixel_order="top-left,row-major,tightly-packed",
                         textures=items)
        self.fixture.write_bytes(json_bytes(self.seed))
        self.conditions = path/"conditions.txt"
        self.conditions.write_text("FICTIONAL SELF TEST: never a measurement.\n",encoding="utf-8")
        self.default_info = {
            "api":"host" if mode=="host" else "d3d12",
            "adapter":"none" if mode=="host" else "synthetic-adapter",
            "driver":"none" if mode=="host" else "synthetic-driver",
            "node":0, "harness_sha256":"a"*64, "platform":"synthetic-platform",
            "conditions_sha256":digest(self.conditions.read_bytes()),
        }
        self.arms = {}

    def invoke(self, *args):
        return subprocess.run([sys.executable,"-I","-B",str(ENTRY),*map(str,args)],
                              capture_output=True,encoding="utf-8",timeout=30)

    def plan(self, capture="self-test"):
        return self.invoke("contract","--fixtures",self.fixture,"--method",self.method,"--capture",capture,
                           "--conditions",self.conditions,"--repetitions",2,"--warmup",1,"--out",self.contract)

    def build(self, label, fallback=False, error=False, ll_gpu=False):
        folder = self.root/label
        back = {"reference":"reference", "bcn":"native-bcn", "ntc":"ntc-on-load-dp4a"}[label]
        if fallback:
            back = "native-bcn"
        arm = dict(schema="vodka-ntc-lab-arm-v1", run_id="fiction-"+label, arm=label, backend=back,
                   status="fallback" if fallback else "completed", contract_sha256=digest(self.contract.read_bytes()),
                   environment=copy.deepcopy(self.default_info), sdk=None, images=[], payloads=[],payload_complete=True,
                   timing=None, memory=None, readback=None)
        if self.mode=="gpu":
            formats=("R8G8B8A8_UNORM_SRGB","R8G8_UNORM","R8_UNORM") if label=="reference" else tuple(
                SLOTS[r][3] for r in ROLES)
            arm["readback"]=dict(kind="d3d12-srv-Load",queue="direct",copy_fence=10,completed_fence=11,
                                 shader_sha256="b"*64,srv_support1=dict.fromkeys(formats,0x120),
                                 row_layout="tight-top-left")
        if label=="ntc":
            arm["sdk"] = {"release":"0.10.1-beta","revision":"8311b54b4ae6ff54e488799f18ffd12b40e7742d","package_sha256":"b"*64}
        for material in MATERIALS:
            if label=="ntc" and not fallback:
                arm["payloads"].append(dict(material=material,role=None,kind="ntc-container",format="opaque",
                    **put(folder,material+"/fiction.ntc",b"\xa5"*29)))
            for role in ROLES:
                p = self.pixels[material,role]
                out = bytearray(p if role!="normal" else
                                bytes(p[i] for i in range(len(p)) if i%3!=2))
                if label!="reference" and error:
                    out[0] += 9
                n = self.width*self.height
                if self.mode=="gpu":
                    vals = [rgb_srgb(v) if role=="base_color" else v/255 for v in out]
                    if label=="reference" and ll_gpu and role=="base_color":
                        vals = [v/255 for v in out] # intentionally fails source reference check
                    samples = struct.pack("<"+"f"*len(vals),*vals)
                else:
                    samples = bytes(out)
                arm["images"].append(dict(material=material,role=role,mip=0,slice=0,
                    width=self.width,height=self.height,channels=len(out)//n,encoding=self.method,
                    **put(folder,material+"/"+role+".readback",samples)))
                if label!="reference":
                    _,_,_,fmt,bs = SLOTS[role]
                    blocks = ((self.width+3)//4)*((self.height+3)//4)
                    arm["payloads"].append(dict(material=material,role=role,kind="bc-blocks",format=fmt,
                        **put(folder,material+"/"+role+".blocks",bytes([3 if label=="bcn" or fallback else 5])*blocks*bs)))
        if self.mode=="gpu":
            mem, time = self.evidence(arm)
            arm["timing"] = put(folder,"timing.json",json_bytes(time))
            arm["memory"] = put(folder,"memory.json",json_bytes(mem))
        self.arms[label] = arm
        self.write_arm(label)
        return arm

    def write_arm(self,label):
        (self.root/label/"arm.json").write_bytes(json_bytes(self.arms[label]))

    def binding(self,arm):
        return {k:arm[k] for k in ("arm","run_id","backend","contract_sha256","environment")}

    def evidence(self,arm):
        # Fictional allocated/default sizes are not admissible external evidence.
        binding = self.binding(arm)
        start = 10
        gpu, cpu = [], []
        for i in range(3):
            for j, phase in enumerate(("prepare","sample")):
                k = start + i*200 + j*50
                gpu.append(dict(rep=i, phase=phase, begin_tick=k, end_tick=k+20+i))
                cpu.append(dict(rep=i, phase=phase, begin_tick=10*k, end_tick=10*k+230+i))
        time = dict(schema="vodka-ntc-timing-v1",binding=binding,
                    gpu=dict(clock="d3d12-queue-timestamp",queue="direct",frequency_hz=1_000_000,
                             resolve_fence=10,completed_fence=11,rows=gpu),
                    cpu=dict(clock="qpc",frequency_hz=10_000_000,rows=cpu))
        mem = dict(schema="vodka-ntc-memory-v1",binding=binding,clock="qpc",
                   frequency_hz=10_000_000,accounting="unique-committed-heaps",rep=2,snapshots=[])
        for i,phase in enumerate(("pre","prepare","steady","released")):
            allocated = []
            if i in (1,2):
                allocated = [
                    dict(id="textures",category="texture-cache",bytes=65536,heap="default",residency="confirmed"),
                    dict(id="payload",category="compressed-payload",bytes=4096,heap="default",residency="unknown"),
                    dict(id="scratch",category="scratch",bytes=12288 if i==1 else 0,heap="default",residency="confirmed"),
                    dict(id="copy",category="readback",bytes=4096,heap="readback",residency="unknown"),
                ]
                allocated = [a for a in allocated if a["bytes"]]
            mem["snapshots"].append(dict(phase=phase,tick=(4099,4200,4400,4900)[i],allocations=allocated,
                local=dict(usage_bytes=1024*(9+i),budget_bytes=1024*11),
                nonlocal_=None))
            mem["snapshots"][-1]["nonlocal"] = mem["snapshots"][-1].pop("nonlocal_")
        return mem,time

    def compare(self, require=None, labels=("reference","bcn","ntc")):
        cmd = ["compare","--fixtures",self.fixture,"--contract",self.contract]
        for label in labels:
            cmd += ["--"+label,self.root/label/"arm.json"]
        if require:
            cmd += ["--require-complete"]
        return self.invoke(*cmd)


class BenchTests(unittest.TestCase):
    def make(self, mode="host", ntc=True, **kw):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        plan = Lab(Path(t.name).resolve(),mode)
        result = plan.plan()
        self.assertEqual(result.returncode,0,result.stderr)
        plan.build("reference",ll_gpu=kw.get("ll_gpu",False))
        plan.build("bcn", error=True)
        if ntc:
            plan.build("ntc",fallback=kw.get("fallback",False),error=True)
        return plan

    def check(self, result, rc=0):
        self.assertEqual(result.returncode,rc,result.stderr)
        return json.loads(result.stdout) if result.stdout else None

    def test_synthetic_host_derives_quality_and_sizes(self):
        plan = self.make()
        out = self.check(plan.compare())
        self.assertEqual(out["provenance"],"self-test")
        self.assertFalse(out["hardware_validated"])
        self.assertEqual(out["arm_reports"]["bcn"]["payload"]["raw_bcn_block_bytes"],240)
        self.assertEqual(out["arm_reports"]["ntc"]["payload"]["encoded_ntc_container_bytes"],87)
        self.assertIsNone(out["arm_reports"]["ntc"]["memory"])
        self.assertEqual(out["arm_reports"]["reference"]["quality"]["max_normal_error_degrees"],0)
        self.assertGreater(out["arm_reports"]["bcn"]["quality"]["max_normal_error_degrees"],0)
        self.assertIsNone(out["ntc_baseline_comparison"]["measured_memory_delta_bytes"])
        self.assertEqual(out["ntc_baseline_comparison"]["opaque_vs_bcn_input_byte_delta"],153)

    def test_fake_gpu_evidence_remains_fictional(self):
        plan = self.make("gpu")
        out = self.check(plan.compare())
        r = out["arm_reports"]["ntc"]
        self.assertEqual(out["provenance"],"self-test")
        self.assertFalse(out["hardware_validated"])
        self.assertFalse(out["hardware_evidence_reported"])
        self.assertIsNone(out["ntc_baseline_comparison"]["measured_memory_delta_bytes"])
        self.assertEqual(r["memory"]["max_sampled_allocation_bytes"],86016)
        self.assertEqual(r["memory"]["local"]["min_sampled_headroom_bytes"],-1024)
        self.assertEqual(r["timing"]["gpu"]["prepare"]["count"],2)
        self.assertAlmostEqual(r["timing"]["gpu"]["prepare"]["mean_ms"],.0215)

    def test_optional_ntc_missing_is_not_success_claim(self):
        p = self.make(ntc=False)
        out = self.check(p.compare(labels=("reference","bcn")))
        self.assertIsNone(out["ntc_baseline_comparison"])
        self.check(p.compare(True,labels=("reference","bcn")),3)

    def test_fallback_is_not_ntc_measurement(self):
        p = self.make(fallback=True)
        out = self.check(p.compare())
        self.assertEqual(out["arm_reports"]["ntc"]["status"],"fallback")
        self.assertIsNone(out["ntc_baseline_comparison"])
        self.check(p.compare(True),3)

    def test_reject_mismatched_qpc_labels_and_overlapping_gpu(self):
        p = self.make("gpu")
        obj = p.arms["ntc"]
        for key in ("clock","frequency_hz","overlap","fence"):
            mem, tim = p.evidence(obj)
            if key=="clock":
                tim["cpu"]["clock"]="wall"
            elif key=="frequency_hz":
                tim["gpu"]["frequency_hz"]=100
            elif key=="overlap":
                tim["gpu"]["rows"][1]["begin_tick"]=tim["gpu"]["rows"][0]["begin_tick"]
            else:
                tim["gpu"]["completed_fence"]=1
            obj["timing"]=put(p.root/"ntc","timing.json",json_bytes(tim))
            p.write_arm("ntc")
            self.check(p.compare(),2)

    def test_reject_hash_drift_different_routes_and_mislabelled_pixels(self):
        p=self.make()
        obj=p.arms["ntc"]
        original=copy.deepcopy(obj)
        for key,val in (("contract_sha256","b"*64),("backend","ntc-on-sample"),("run_id","fiction-reference")):
            p.arms["ntc"]=dict(original,**{key:val})
            p.write_arm("ntc")
            self.check(p.compare(),2)
        p.arms["ntc"]=original
        original["images"][1]["mip"]=1
        p.write_arm("ntc")
        self.check(p.compare(),2)

    def test_reject_wrong_srgb_path_in_gpu_reference(self):
        p=self.make("gpu",ll_gpu=True)
        res=p.compare()
        self.assertEqual(res.returncode,2,res.stderr)

    def test_payload_size_rules_and_byte_copy_fallback(self):
        p=self.make(fallback=True)
        obj=p.arms["ntc"]
        role=obj["payloads"][0]
        role.update(put(p.root/"ntc",role["path"],b"\x00"*role["size_bytes"]))
        p.write_arm("ntc")
        self.check(p.compare(),2)
        p=self.make()
        obj=p.arms["bcn"]
        role=obj["payloads"][0]
        role.update(put(p.root/"bcn",role["path"],b"\x00"*(role["size_bytes"]-1)))
        p.write_arm("bcn")
        self.check(p.compare(),2)

    def test_reject_traversal_duplicate_json_and_artifact_edits(self):
        p=self.make()
        obj=p.arms["bcn"]
        original=copy.deepcopy(obj)
        obj["images"][0]["path"]="../reference/"+obj["images"][0]["path"]
        p.write_arm("bcn")
        self.check(p.compare(),2)
        p.arms["bcn"]=original
        p.write_arm("bcn")
        arm=p.root/"bcn"/"arm.json"
        arm.write_bytes(b'{"schema":"x",'+arm.read_bytes().strip()[1:])
        self.check(p.compare(),2)
        p.write_arm("bcn")
        item=p.root/"bcn"/original["images"][0]["path"]
        item.write_bytes(b"\0"*item.stat().st_size)
        self.check(p.compare(),2)

    def test_reject_dirty_allocator_and_underdeclared_gpu_readback(self):
        p=self.make("gpu")
        obj=p.arms["ntc"]
        mem,_=p.evidence(obj)
        mem["snapshots"][1]["allocations"][1]["id"]=mem["snapshots"][1]["allocations"][0]["id"]
        obj["memory"]=put(p.root/"ntc","memory.json",json_bytes(mem))
        p.write_arm("ntc")
        self.check(p.compare(),2)
        mem,_=p.evidence(obj)
        obj["memory"]=put(p.root/"ntc","memory.json",json_bytes(mem))
        obj["readback"]=None
        p.write_arm("ntc")
        self.check(p.compare(),2)

    def test_require_load_support_not_point_sampler_substitution(self):
        p=self.make("gpu")
        rb=p.arms["ntc"]["readback"]
        for key in ("srv_support1","copy_fence","shader_sha256"):
            start=copy.deepcopy(rb)
            if key=="srv_support1":
                rb[key]["BC5_UNORM"]=0x220  # TEXTURE2D + SAMPLE but no LOAD
            elif key=="copy_fence":
                rb[key]=12
            else:
                rb[key]="c"*64
            p.write_arm("ntc")
            self.check(p.compare(),2)
            rb.clear()
            rb.update(start)

    def test_invalid_floats_and_identity_mismatch(self):
        p=self.make("gpu")
        obj=p.arms["bcn"]
        obj["environment"]=dict(obj["environment"],adapter="synthetic-wrong-adapter")
        mem,tim=p.evidence(obj)
        obj["memory"]=put(p.root/"bcn","memory.json",json_bytes(mem))
        obj["timing"]=put(p.root/"bcn","timing.json",json_bytes(tim))
        p.write_arm("bcn")
        self.check(p.compare(),2)
        p=self.make("gpu")
        obj=p.arms["bcn"]
        row=obj["images"][0]
        source=(p.root/"bcn"/row["path"]).read_bytes()
        row.update(put(p.root/"bcn",row["path"],struct.pack("<f",float("nan"))+source[4:]))
        p.write_arm("bcn")
        self.check(p.compare(),2)

    def test_complete_package_sidecars_are_counted(self):
        p=self.make()
        for mode,size in (("bcn",11),("ntc",17)):
            obj=p.arms[mode]
            obj["payloads"].append(dict(material=None,role=None,kind="sidecar",format="opaque",
                **put(p.root/mode,"closure.bin",b"!"*size)))
            p.write_arm(mode)
        out=self.check(p.compare())
        self.assertEqual(out["ntc_baseline_comparison"]["opaque_vs_bcn_input_byte_delta"],147)
        p.arms["ntc"]["payload_complete"]=False
        p.write_arm("ntc")
        out=self.check(p.compare())
        self.assertIn("package_scope_unconfirmed",out["missing_controls"])
        self.assertIsNone(out["ntc_baseline_comparison"]["opaque_vs_bcn_input_byte_delta"])

    def test_png_corruption_refused_even_when_outer_rehashes(self):
        p=self.make()
        entry=p.seed["textures"][0]
        path=p.fixture.parent/entry["path"]
        blob=path.read_bytes()
        entry.update(put(p.fixture.parent,entry["path"],blob[:-1]+bytes([blob[-1]^1])))
        p.fixture.write_bytes(json_bytes(p.seed))
        self.check(p.compare(),2)

    def test_pinned_ntc_revision_mismatch_is_rejected(self):
        p=self.make("gpu")
        p.arms["ntc"]["sdk"]["revision"]="1"*40
        p.write_arm("ntc")
        self.check(p.compare(),2)

    def test_memory_bound_to_predeclared_repetition_and_stage(self):
        p=self.make("gpu")
        obj=p.arms["ntc"]
        for key in ("rep","tick"):
            mem,_=p.evidence(obj)
            if key=="rep":
                mem["rep"]=1
            else:
                mem["snapshots"][1]["tick"]=4390
            obj["memory"]=put(p.root/"ntc","memory.json",json_bytes(mem))
            p.write_arm("ntc")
            self.check(p.compare(),2)


if __name__=="__main__":
    unittest.main()

