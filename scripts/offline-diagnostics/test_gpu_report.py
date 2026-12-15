# SPDX-License-Identifier: GPL-3.0-or-later
"""Synthetic cardzones/PresentMon tests. No driver, game or external dependency."""
from pathlib import Path
import tempfile
import io
import unittest
import subprocess
import sys
import json
import importlib.util
HERE = Path(__file__).resolve().parent
SCRIPT = HERE/"gpu_report.py"
spec = importlib.util.spec_from_file_location("gpu_report", SCRIPT)
g = importlib.util.module_from_spec(spec)
spec.loader.exec_module(g)

def report(t=5,frames=80,ms="31.00",full="0.0"):
    return (f"2000-01-01T12:00:{t:02}.123456Z  INFO larp_gpu::cardzones: "
            f"the card's time by what ran (LARP_CARD_TIMES), per frame over {frames} frames: "
            f"graphics queue {ms} ms in 2 kinds, compute queue 12.30 ms in 1 kinds, {full} marks not taken "
            "(list full); the heaviest as ms a frame (stretches a frame, the longest stretch in ms): "
            "between lists (compute queue) 46.000 (8.0, 3.000); "
            "between lists: a submission not yet sent (compute queue) 29.100 (2.0, 2.000); "
            "between lists: a submission sent and not begun (compute queue) 16.900 (6.0, 1.000); "
            "draws: vs abc + ps 001 21.000 (1.2, 60.123); "
            "cs 99 (compute queue) 12.300 (4.0, 5.431); "
            f"layer: ray-tracing structure builds {float(ms)-21:.3f} (1.0, 19.000); "
            "between lists: the lists' read-backs of their timestamps, by one in 8 measured 2.223 (3.4, 1.000); "
            "between lists: a list the queue had and not begun, after draws: vs abc + ps 001 1.234 (0.3, 5.432); "
            "between lists: a submission sent and not begun, behind waits of several kinds (compute queue) 1.111 (0.2, 4.440)"
            "; the draws of all pipelines by their last stage's program (the pixel program where there is one), "
            "the heaviest thirty of 1 as ms a frame: ps 001 21.000\n")
def waits():
    desc = ("behind waits of several kinds (compute queue) 1.111 ms in 0.2 stretches, of them 0.100 ms in 0.1 "
            "before a submission sent under 1 ms before the list ahead of it ended or after; "
            "0.2 were sent before that, by 2.10 ms on average and 4.11 at most")
    return ("2000-01-01T12:00:05.123457Z  INFO larp_gpu::cardzones: "
            "the time submissions stood sent and not begun (LARP_CARD_TIMES), per frame over 80 frames, "
            "by the waits put on their queue ahead of them: " + desc + "; " + desc + "\n")

CSV = ("ProcessID,SwapChainAddress,TimeInMs,MsRenderPresentLatency,MsGPUTime,MsGPUBusy,"
       "MsGPUWait,CPUStartTimeInMs,MsGPULatency,MsBetweenPresents,MsCPUBusy\n"
       "1,0x1,25,2,7,6,1,18,2,8,7\n"
       "1,0x1,33,1,6,6,0,29,0,8,7\n"
       "1,0x1,48,1,15,12,3,33,1,15,15\n")

class TestCardReport(unittest.TestCase):
    def test_waits_and_gaps_are_not_duplicated_as_work(self):
        r = g.analyze_log(io.StringIO(report()+waits()))
        self.assertEqual(len(r["top10_listed_zones"]),3)
        w = r["reports"][0]
        self.assertEqual(len(w["gaps_nonadditive"]),6)
        self.assertEqual(w["work"][0]["category"],"draws")
        self.assertEqual(w["work"][2]["category"],"layer")
        self.assertEqual(w["gaps_nonadditive"][3]["category"],"readback_estimate")
        self.assertEqual(w["gaps_nonadditive"][4]["category"],"after_subset")
        self.assertEqual(w["gaps_nonadditive"][5]["category"],"wait_subset")
        self.assertEqual(len(w["wait_details_nonadditive"]),2)
        self.assertEqual(w["wait_details_nonadditive"][1]["late_ms_per_frame"],0.1)
        self.assertEqual(w["wait_details_nonadditive"][0]["queue"],"compute")
        self.assertRegex(w["last_stage_nonadditive"][0]["name"],r"^zone-[0-9]+$")
        self.assertIsNone(r["critical_path_ms"])
        self.assertIsNone(r["overlap_ms"])
        self.assertFalse(r["base_fps_certified"])
    def test_frames_weighted_not_mean_and_full_counted(self):
        r = g.analyze_log(io.StringIO(report()+report(10,20,"51.00","0.1")))
        self.assertEqual(r["queues_nonadditive"]["graphics"]["weighted_ms_per_frame"],35.0)
        self.assertEqual(r["queues_nonadditive"]["compute"]["weighted_ms_per_frame"],12.3)
        self.assertEqual(r["reports_with_visible_full_marks"],1)
        self.assertEqual(r["top10_listed_zones"][1]["ms_per_frame_when_listed"],14)
    def test_utc_report_start_and_end_filter(self):
        lines = report()+report(10)+report(15)+report(20)
        r = g.analyze_log(io.StringIO(lines),g.moment("2000-01-01T15:00:08+03:00"),
                         g.moment("2000-01-01T12:00:20Z"))
        self.assertEqual(r["reports_selected"],1)
        self.assertIn(":15.",r["reports"][0]["utc_end"])
    def test_unknown_queue_is_not_zero(self):
        row = ("the card's time by what ran (LARP_CARD_TIMES), per frame over 70 frames: "
               "graphics queue 4.00 ms in 1 kinds, compute queue 0.00 ms in 0 kinds, "
               "0.0 marks not taken (list full); the heaviest as ms a frame (stretches a frame, "
               "the longest stretch in ms): list start, before a draw or dispatch 4.000 (2.0, 9.000); "
               "the draws of all pipelines by their last stage's program (the pixel program where there is one), "
               "the heaviest thirty of 0 as ms a frame: \n")
        r = g.analyze_log(io.StringIO(row))
        self.assertIsNone(r["queues_nonadditive"]["compute"]["weighted_ms_per_frame"])
    def test_paths_and_custom_shader_aliases_redacted(self):
        row = report().replace("ps 001","TestName/private_alias [ps 001]")
        result = g.analyze_log(io.StringIO(row))
        self.assertNotIn("TestName",json.dumps(result))
        self.assertNotIn("ps 001",json.dumps(result))
        self.assertEqual(result["top10_listed_zones"][0]["category"],"draws")
    def test_labels_are_local_and_even_plain_aliases_are_removed(self):
        clean = report()
        changed = clean.replace("ps 001", "NotAPublicName").replace("cs 99", "PersonalLabel")
        first = g.analyze_log(io.StringIO(clean))
        second = g.analyze_log(io.StringIO(changed))
        self.assertEqual(first, second)
        for label in ("ps 001", "cs 99", "NotAPublicName", "PersonalLabel"):
            self.assertNotIn(label, json.dumps(second))
        for zone in second["top10_listed_zones"]:
            self.assertRegex(zone["name"], r"^zone-[0-9]+$")

    def test_ansi_log(self):
        r = g.analyze_log(io.StringIO("\033[31m"+report().replace("\n","\033[0m\n")))
        self.assertEqual(r["frames_in_reports"],80)
    def test_censored_report_not_counted_as_zero(self):
        r = g.analyze_log(io.StringIO(report()+report(10).replace("cs 99","cs 123")))
        a = next(z for z in r["top10_listed_zones"] if z["name"]==r["reports"][0]["work"][1]["name"])
        self.assertEqual(a["reports_listed"],1)
        self.assertEqual(a["ms_per_frame_when_listed"],12.3)
        self.assertEqual(a["listed_ms_divided_by_all_frames"],6.15)
    def test_reject_broken_records_and_duplicates(self):
        for bad in ["LARP_CARD_TIMES=1", report()[:-6], waits(),report()+report(),report()+waits()+waits(),
                    report().replace("80 frames","0 frames"), report().replace("31.00 ms","5.00 ms"),
                    report()+waits().replace("80 frames","70 frames")]:
            with self.subTest(message=bad[:64]):
                with self.assertRaises(ValueError):
                    g.analyze_log(io.StringIO(bad))

class TestPresentMon(unittest.TestCase):
    def test_gap_and_no_overlap(self):
        r = g.presentmon(io.StringIO(CSV))
        self.assertEqual(r["events"],3)
        self.assertEqual(r["gap_count"],1)
        self.assertEqual(r["between_events_gap_ms"],1.0)
        self.assertEqual(r["inside_wait_ms_recorded"],4.0)
        self.assertEqual(r["busy_ms_recorded"],24.0)
        self.assertEqual(r["span_ms"],29.0)
        self.assertFalse(r["base_fps_certified"])
    def test_filter_inclusive_exclusive(self):
        r = g.presentmon(io.StringIO(CSV),g.ticks("25"),g.ticks("48"))
        self.assertEqual(r["events"],2)
    def test_legacy_float_noisy_decimals(self):
        self.assertEqual(g.ticks("123.4567000000001"),1234567)
    def test_reject_na_mix_overlap_inconsistent_and_duplicate(self):
        for bad in [CSV.replace("0x1,25","0x2,25"),CSV.replace("0x1,25","0x1,NA"),
                    CSV.replace("1,6,6,0,29","1,9,9,0,29"),
                    CSV.replace("7,6,1,18","7,5,1,18"),
                    CSV.replace("18,2,8","18,0,8"),
                    CSV+CSV.splitlines()[-1]+"\n"]:
            with self.subTest(msg=bad[-30:]):
                with self.assertRaises(ValueError):
                    g.presentmon(io.StringIO(bad))
    def test_cli_writes_new_files_only_supports_utf16(self):
        with tempfile.TemporaryDirectory() as td:
            out = Path(td)/"output.json"
            log = Path(td)/"card report.log"
            log.write_text(report()+waits(),encoding="utf-16")
            cmd = [sys.executable,"-I",str(SCRIPT),str(log),"--json-out",str(out)]
            p = subprocess.run(cmd,capture_output=True)
            self.assertEqual(p.returncode,0,p.stderr)
            old = out.read_bytes()
            self.assertEqual(json.loads(old)["reports_selected"],1)
            p = subprocess.run(cmd,capture_output=True)
            self.assertNotEqual(p.returncode,0)
            self.assertEqual(out.read_bytes(),old)
    def test_cli_csv_with_bom(self):
        with tempfile.TemporaryDirectory() as td:
            path = Path(td)/"GPU.csv"
            path.write_text(CSV,encoding="utf-8-sig")
            p = subprocess.run([sys.executable,"-I",str(SCRIPT),"--presentmon",str(path),
                                "--from-ms","25","--until-ms","48"],capture_output=True)
            self.assertEqual(p.returncode,0,p.stderr)
            self.assertEqual(json.loads(p.stdout)["events"],2)

if __name__ == "__main__":
    unittest.main(verbosity=2)
