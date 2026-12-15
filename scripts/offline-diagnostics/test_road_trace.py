# SPDX-License-Identifier: GPL-3.0-or-later
"""Small synthetic fixtures for the metadata validator. Not gameplay measurements."""
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT=Path(__file__).resolve().parent
SCRIPT=ROOT/"road_trace.py"
SPEC=importlib.util.spec_from_file_location('road_trace',SCRIPT)
m=importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(m)

BASE=dict(request_id=1,resource_id=2,generation=3,content_version=4)
REQ=dict(BASE,kind="request",phase="drive",material="asphalt",material_id=70,
         levels=10,slices=3,first_mip=2,mip_count=8,first_slice=1,slice_count=2)
PUB=dict(BASE,kind="publish",publication=1,first_mip=2,mip_count=8,
         first_slice=1,slice_count=2,path="mixed")
BIND=dict(BASE,kind="bind",publication=1,frame_id=101,heap=101,slot=30,
          descriptor_version=5,expected_descriptor_version=5,
          shader_slot=30,shader_slice=2,host_base=2,host_levels=8,
          MostDetailedMip=0,MipLevels=0xFFFFFFFF,first_slice=1,slice_count=2,
          present=2,ready=True,ordered=True)
END=dict(kind="end",lost_events=0)


def trace(*rows):
    return "".join(json.dumps(dict(r,seq=i,t_ns=i*1000000),separators=(",",":"))+"\n"
                   for i,r in enumerate(rows,1))


def run(*rows):
    return m.audit(io.StringIO(trace(*rows,END)))


class TestTrace(unittest.TestCase):
    def test_title_coordinate_shift_and_all_remaining(self):
        r=run(REQ,PUB,BIND)
        self.assertEqual(r["flags"],{})
        self.assertEqual(r["observations"][0]["srv_title_mips_half_open"],(2,10))
        self.assertEqual(r["groups"][0]["first_cover_median_ms"],1.0)
        self.assertFalse(r["visual_cause_proven"])
        self.assertFalse(r["byte_identity_proven"])

    def test_late_slice_partial_then_complete(self):
        r=run(REQ,dict(PUB,slice_count=1),BIND,dict(PUB,publication=2),
              dict(BIND,publication=2,frame_id=102))
        self.assertEqual(r["flags"]["srv_outside_reported_slices"],1)
        self.assertEqual(r["observations"][-1]["flags"],[])
        self.assertEqual(r["groups"][0]["first_cover_median_ms"],3)

    def test_before_publication_and_gpu_queue_unknown(self):
        r=run(REQ,dict(BIND,ready=False,ordered=None),PUB,dict(BIND,frame_id=102))
        for flag in ("publication_not_yet_observed","ready_false","ordered_unknown"):
            self.assertEqual(r["flags"][flag],1)

    def test_unknown_shader_and_never_read(self):
        r=run(REQ,PUB,dict(BIND,shader_slot=None,shader_slice=None,present="NEVER_READ"))
        self.assertEqual(set(r["flags"]),{"shader_slot_unknown","shader_slice_unknown",
                                            "never_read_not_evidence_of_empty"})
        self.assertFalse(r["visual_cause_proven"])
        r=run(REQ,PUB,dict(BIND,present="NONE_THERE"))
        self.assertEqual(set(r["flags"]),{"last_read_no_complete_level"})

    def test_lifetime_reuse_and_descriptor_mutation(self):
        r=run(REQ,PUB,BIND,dict(BIND,generation=4,frame_id=102,expected_descriptor_version=6))
        self.assertIn("resource_or_content_version_differs",r["flags"])
        self.assertIn("publication_version_differs",r["flags"])
        self.assertIn("same_descriptor_version_different_view",r["flags"])
        self.assertIn("descriptor_version_differs",r["flags"])
        r=run(REQ,dict(PUB,content_version=8),BIND)
        self.assertIn("published_different_version",r["flags"])
        self.assertIn("request_without_covering_publication",r["flags"])

    def test_small_view_wrong_slot_and_observed_coarser_mip(self):
        r=run(REQ,PUB,dict(BIND,MostDetailedMip=1,shader_slot=9,present=4,shader_slice=0))
        for flag in ("srv_does_not_cover_request","shader_selected_other_slot",
                     "last_complete_level_coarser_than_srv","shader_slice_outside_request_or_view"):
            self.assertIn(flag,r["flags"])

    def test_refusal_cancel_eviction_release_and_retry(self):
        for state in ("refused","cancel","evict","release"):
            with self.subTest(state=state):
                retry=[dict(row,request_id=2) for row in (REQ,PUB,BIND)]
                r=run(REQ,dict(BASE,kind=state),PUB,BIND,*retry)
                self.assertEqual(r["counts"][state],1)
                self.assertEqual(r["flags"]["publication_after_terminal"],1)
                self.assertEqual(r["flags"]["bind_after_terminal"],1)
                self.assertEqual(r["groups"][0]["first_cover_count"],1)

    def test_phase_and_material_separation(self):
        events=[]
        for i,phase in enumerate(("drive","stop","repeat"),1):
            events += [dict(REQ,phase=phase,request_id=i),dict(PUB,request_id=i),dict(BIND,request_id=i)]
        r=run(*events)
        self.assertEqual(len(r["groups"]),3)
        self.assertEqual(r["counts"]["bind"],3)
        self.assertEqual(r["publication_paths"]["mixed"],3)

    def test_reject_loss_duplicates_nonmonotonic_and_malformed(self):
        bad=[trace(REQ),trace(REQ,dict(END,lost_events=1)),trace(REQ,PUB,PUB,END),
             trace(REQ,dict(BIND,host_levels=100),END),trace(REQ,dict(BIND,MipLevels=0),END),
             trace(REQ,PUB,dict(BIND,ready=1),END),trace(REQ,dict(BIND,slot=-1),END),
             trace(REQ,dict(BIND,unexpected="ignored?"),END),trace(PUB,END),
             trace(REQ,END).replace('"seq":2','"seq":3'),
             trace(REQ,END).replace('"seq":2','"seq":2,"seq":2'),
             trace(REQ,END).replace('"t_ns":2000000','"t_ns":0')]
        for item in bad:
            with self.subTest(item=item[-120:]):
                with self.assertRaises(ValueError):
                    m.audit(io.StringIO(item))

    def test_cli_no_overwrite(self):
        with tempfile.TemporaryDirectory() as work:
            p=Path(work)/"trace.jsonl"
            out=Path(work)/"output.json"
            p.write_text(trace(REQ,PUB,BIND,END),encoding="utf-8-sig")
            cmd=[sys.executable,"-I",str(SCRIPT),"--trace",str(p),"--out",str(out)]
            proc=subprocess.run(cmd,capture_output=True)
            self.assertEqual(proc.returncode,0,proc.stderr)
            before=out.read_bytes()
            self.assertEqual(json.loads(before)["counts"]["bind"],1)
            self.assertEqual(subprocess.run(cmd,capture_output=True).returncode,2)
            self.assertEqual(out.read_bytes(),before)


if __name__=="__main__":
    if len(sys.argv)==2 and sys.argv[1]=="--print-example":
        print(trace(REQ,PUB,dict(BIND,shader_slot=None,shader_slice=None,present="NEVER_READ"),END),end="")
    else:
        unittest.main(verbosity=2)
