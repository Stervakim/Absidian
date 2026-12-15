#!/usr/bin/env python3
"""Offline tests; run python -I test_telemetry.py [-v]. No Windows or GPU needed.
SPDX-License-Identifier: GPL-3.0-or-later
"""
import csv
import importlib.util
import json
import math
import random
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "telemetry.py"
spec = importlib.util.spec_from_file_location("frame_telemetry", SCRIPT)
tm = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tm)
NS = tm.NS


def profiles(count=41, step=25_000_000, hz=NS):
    events = []
    for i in range(count):
        d = dict(seq=i+1, t_ns=i*step*NS//hz, frame_id=i+101, sim_id=i+201, kind="real",
                 success=1, dropped_total=0, gpu_done_ns="", fg_prev_status=0,
                 fg_prev_presented=2, fg_prev_continuous=1, hr=0)
        if hz != NS:
            d.update(qpc_tick=i*step, qpc_hz=hz, qpc_origin=12345)
        events.append(d)
    events.append(dict(events[-1], seq=count+1, frame_id=0, sim_id=0, kind="end"))
    return events


def resequence(events):
    for i, event in enumerate(events):
        event["seq"] = i + 1
    return events


class Trace(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.events = self.root / "events.csv"
        self.phases = self.root / "segments.csv"
        self.intervals = self.root / "intervals.csv"
        self.summary = self.root / "summary.json"

    def write(self, records, phases=None):
        with self.events.open("w", encoding="utf-8-sig", newline="") as f:
            writer = csv.DictWriter(f, fieldnames=records[0].keys())
            writer.writeheader()
            writer.writerows(records)
        if phases is None:
            phases = [("route", 0, NS)]
        with self.phases.open("w", encoding="utf-8-sig", newline="") as f:
            w = csv.writer(f)
            w.writerow(tm.SEGMENT_COLS)
            w.writerows(phases)
        return ["raw", "--csv", str(self.events), "--segments", str(self.phases)]

    def read(self, records, phases=None):
        report, table = tm.read_trace(tm.arguments(self.write(records, phases) + ["--expected-fg", "2"]))
        self.assertFalse(report["target_certified"])
        return report["segments"][0], table

    def cli(self, *args, expected=0):
        proc = subprocess.run([sys.executable, "-I", str(SCRIPT), *map(str, args)],
                              capture_output=True, encoding="utf-8")
        self.assertEqual(proc.returncode, expected, proc.stderr)
        return proc.stdout

    def test_synthetic_entrypoint(self):
        args = self.write(profiles())
        self.cli(*args, "--out", self.summary, "--intervals-csv", self.intervals,
                 "--require-timing-pass")
        result = json.loads(self.summary.read_text())
        self.assertEqual(result["timing_status"], "PASS")
        self.assertFalse(result["target_certified"])
        self.assertEqual(result["segments"][0]["rolling_min_fps"], 40)
        self.assertEqual(len(list(tm.rows(self.intervals))), 40)
        self.cli(*args, "--out", self.summary, expected=2)
        self.cli(*args, "--out", self.events, expected=2)

    def test_no_predeclared_segment(self):
        args = self.write(profiles())
        r = json.loads(self.cli(*args[:3], "--require-timing-pass", expected=3))
        self.assertEqual(r["timing_status"], "INCOMPLETE")

    def test_missing_end_or_seq(self):
        for records in [profiles()[:-1], profiles()[1:], profiles()[:12] + profiles()[13:]]:
            result, _ = self.read(records)
            self.assertEqual(result["timing_status"], "INCOMPLETE")
            self.assertEqual(result["fg_status"], "INCOMPLETE")

    def test_generated_and_repeat_do_not_raise_fps(self):
        e = profiles()
        interleaved = []
        for r in e[:-2]:
            interleaved += [r, dict(r, kind="generated", t_ns=r["t_ns"]+8_000_000),
                            dict(r, kind="generated", t_ns=r["t_ns"]+16_000_000)]
        records = resequence(interleaved + e[-2:])
        result, table = self.read(records)
        self.assertEqual((len(table), result["timing"]["mean_fps"], result["rolling_min_fps"]), (40, 40, 40))
        self.assertEqual(result["timing_status"], "PASS")
        records[1]["kind"] = "repeat"
        result, table = self.read(records)
        self.assertEqual(len(table), 40)
        self.assertEqual(result["fg_status"], "INCOMPLETE")
        self.assertEqual(result["timing_status"], "INCOMPLETE")

    def test_bad_real_frames_not_counted(self):
        for edit in (dict(frame_id=105), dict(sim_id=205), dict(sim_id=0), dict(frame_id=0),
                     dict(success=0, hr=-1), dict(success=0, hr=142213121)):
            e = profiles()
            e[6].update(edit)
            result, table = self.read(e)
            self.assertEqual(len(table), 39)
            self.assertEqual(result["timing_status"], "INCOMPLETE")
            self.assertEqual(result["fg_status"], "INCOMPLETE")
            self.assertEqual(result["timing"]["max_ms"], 50)

    def test_pause_no_bridging_or_false_zero_time(self):
        e = profiles(121)
        e[30]["kind"] = "pause"
        e[42]["kind"] = "resume"
        result, intervals = self.read(e, [("all", 0, NS*3)])
        self.assertIn("pause_in_segment", result["reasons"])
        self.assertEqual(result["timing"]["max_ms"], 25)
        self.assertIsNone(result["rolling_min_fps"])
        self.assertTrue(all(not (r["from_frame"] < 131 and r["to_frame"] > 142) for r in intervals))
        result, _ = self.read(e, [("after", 2*NS, 3*NS)])
        self.assertEqual(result["timing_status"], "PASS")

    def test_bad_pause_controls(self):
        for marker in ["pause", "resume"]:
            e = profiles()
            e[12]["kind"] = marker
            result, _ = self.read(e)
            self.assertEqual(result["timing_status"], "INCOMPLETE")

    def test_starvation_caught_with_high_mean(self):
        e = profiles(160, 10_000_000)
        for r in e[75:]:
            r["t_ns"] += 1_100_000_000
        result, _ = self.read(e, [("long", 0, e[-1]["t_ns"])])
        self.assertGreater(result["timing"]["mean_fps"], 30)
        self.assertEqual(result["rolling_min_fps"], 0)
        self.assertEqual(result["timing_status"], "FAIL")
        self.assertEqual(result["timing"]["over_budget"], 1)
        self.assertEqual(result["timing"]["max_ms"], 1110)
        self.assertEqual(result["timing"]["over_50_ms"], 1)
        self.assertEqual(result["timing"]["over_100_ms"], 1)
        self.assertAlmostEqual(result["timing"]["one_percent_low_fps"], 2000 / (1110+10))

    def test_cross_phase_censoring_prevented(self):
        e = profiles(99, 25_000_000)
        for r in e[40:]:
            r["t_ns"] += 75_000_000
        args = self.write(e, [("first", 0, NS), ("second", NS+1, 2*NS + 1)])
        report, _ = tm.read_trace(tm.arguments(args))
        self.assertEqual([r["timing"]["max_ms"] for r in report["segments"]], [100, 100])
        self.assertEqual([r["timing_status"] for r in report["segments"]], ["FAIL", "FAIL"])

    def test_integer_budget_exact_qpc_boundary(self):
        result, _ = self.read(profiles(31, 1, 30))
        self.assertEqual(result["timing_status"], "PASS")
        self.assertEqual(result["timing"]["over_budget"], 0)
        self.assertEqual(result["rolling_min_fps"], 30)
        # 33,333,333.4 ns rounds down to t_ns=33,333,333. Still too slow.
        result, _ = self.read(profiles(31, 333_333_334, 10_000_000_000))
        self.assertEqual(result["timing"]["over_budget"], 30)
        self.assertEqual(result["timing"]["longest_over_run"], 30)
        self.assertEqual(result["timing_status"], "FAIL")

    def test_integer_budget_ns(self):
        e = profiles(33, 33_333_333)
        result, _ = self.read(e)
        self.assertEqual(result["timing"]["over_budget"], 0)
        for event in e[3:]:
            event["t_ns"] += 1
        result, _ = self.read(e)
        self.assertEqual(result["timing"]["over_budget"], 1)

    def test_complete_seconds_and_bracketing(self):
        for plan in [[("short", 0, NS-1)], [("late", 1, NS+1)]]:
            result, _ = self.read(profiles(), plan)
            self.assertEqual(result["timing_status"], "INCOMPLETE")

    def test_gpu_events_separate(self):
        e = profiles()
        for i, r in enumerate(e[:-1]):
            r["gpu_done_ns"] = (i+1)*45_000_000
        result, _ = self.read(e)
        self.assertEqual(result["gpu_completion_intervals"]["over_budget"], 40)
        self.assertEqual(result["timing"]["over_budget"], 0)

    def test_fg_has_no_implicit_profile(self):
        args = self.write(profiles())
        def status(*extra):
            return json.loads(self.cli(*args, *extra))["segments"][0]["fg_status"]
        self.assertEqual(status(), "NOT_REQUESTED")
        self.assertEqual(status("--expected-fg", "2"), "PASS")
        self.assertEqual(status("--expected-fg", "1"), "FAIL")
        self.cli(*args, "--expected-fg", "0", expected=2)
        self.cli(*args, "--expected-fg", "256", expected=2)

    def test_hitch_summary_keeps_only_known_fields(self):
        path = self.root / "synthetic.log"
        path.write_text("2000-01-01T00:00:00Z WARN larp_gpu::host: "
                        "hitch: frame interval exceeded threshold dt_ms=48.2 unknown_private_counter=42\n")
        result = self.cli("logs", "--log", path)
        self.assertNotIn("unknown_private_counter", result)
        self.assertNotIn("input_sha256", result)
        self.assertEqual(json.loads(result)["hitches"]["longest"]["dt_ms"], 48.2)

    def test_previous_fg_independent_and_actual(self):
        e = profiles()
        e[1]["fg_prev_presented"] = 1
        result, rows = self.read(e)
        self.assertEqual(result["timing_status"], "PASS")
        self.assertEqual(result["fg_status"], "FAIL")
        self.assertEqual(rows[0]["fg_prev"], "x1")
        e[1]["fg_prev_continuous"] = 0
        result, _ = self.read(e)
        self.assertEqual(result["fg_status"], "INCOMPLETE")

    def test_loss_in_trailer_and_bad_clock(self):
        e = profiles()
        e[-1]["dropped_total"] = 1
        result, _ = self.read(e)
        self.assertIn("ring_drops", result["reasons"])
        e = profiles(31, 1, 30)
        e[7]["qpc_hz"] = 31
        with self.assertRaises(ValueError):
            self.read(e)
        e = profiles()
        e[7]["t_ns"] = 1
        with self.assertRaises(ValueError):
            self.read(e)

    def test_malformed_trace(self):
        for edit in [dict(kind="ignored"), dict(success="yes"), dict(seq="1.5"),
                     dict(dropped_total=-1), dict(sim_id="NaN"), dict(hr=-1)]:
            e = profiles()
            e[5].update(edit)
            with self.assertRaises(ValueError):
                self.read(e)
        with self.assertRaises(ValueError):
            self.read(profiles() + profiles())
        with self.assertRaises(ValueError):
            self.read(profiles(), [("=bad",0,NS)])
        with self.assertRaises(ValueError):
            self.read(profiles(), [("a",0,NS),("b",NS-1,2*NS)])

    def test_missing_gpu_and_card_fields(self):
        path = self.root / "raw.log"
        path.write_text("2000-01-01T00:00:00Z INFO larp_gpu::cardmem: card memory summary min_headroom_mb=-7\n", encoding="utf-16")
        samples = self.root / "stats.csv"
        samples.write_text("age_s,gpu_pct,total_vram_used_MiB,working_MiB\n0,,,99\n1,NA,45,95\n")
        report = json.loads(self.cli("logs", "--log", path, "--stats", samples))
        self.assertEqual(report["cardmem"]["min_headroom_mb"]["min"], -7)
        self.assertEqual(report["system_samples"]["fields"]["gpu_pct"]["count"], 0)
        self.assertEqual(report["system_samples"]["fields"]["working_MiB"]["max"], 99)

    def test_native_windows_no_reference_invention(self):
        path = self.root / "raw.log"
        line = ("2000-01-01T00:00:00.001000Z INFO larp_gpu::host: "
                "25.0 fps, 40.0 ms/frame (10.0 ms preparing: copies 0.1 ms 1.0 MB; 0.0 ms on the GPU; "
                "0.0 ms copying back 0.0 MB), 2345 draws/frame; dropped per frame: 0 without a host pipeline\n")
        path.write_text(line)
        r = json.loads(self.cli("logs", "--log", path))
        self.assertNotIn("weighted_fps", r["meter"])
        path.write_text("2000-01-01T00:00:00.000000Z INFO larp_gpu::host: times between presents over 100 frames: "
                        "shortest 40.0 ms, median 40.0, 95th percentile 40.0, 99th 40.0, longest 40.0; "
                        "change from one to the next: median 0.0 ms, 95th percentile 0.0, largest 0.0; "
                        "total interval 4000000 us\n" + line)
        r = json.loads(self.cli("logs", "--log", path))
        self.assertEqual(r["meter"]["weighted_fps"],25)
        self.assertEqual(r["meter"]["host_pairs"],1)
        self.assertEqual(r["meter"]["native_rows"],1)
        self.assertEqual(r["meter"]["over_budget_lower_bound"],100)
        self.assertFalse(r["target_certified"])

    def test_repeated_build_and_mixed_display_rejected(self):
        path = self.root / "raw.log"
        marker = '2000-01-01T00:00:00Z INFO vodka: vodka build build="same;"\n'
        line = '2000-01-01T00:00:01Z INFO larp_gpu::cardmem: card memory summary min_headroom_mb=700\n'
        path.write_text(marker + line + marker)
        self.cli("logs", "--log", path, expected=2)
        path.write_text(marker + line)
        pm = self.root / "display.csv"
        pm.write_text('TimeInMs,ProcessID,MsBetweenDisplayChange\n1,10,20\n2,20,30\n')
        self.cli("logs", "--log", path, "--presentmon", pm, expected=2)
        filtered = json.loads(self.cli("logs", "--log", path, "--presentmon", pm, "--pid", "10"))
        self.assertEqual(filtered["display_including_generated"]["mean_display_fps"], 50)

    def test_c_only_records(self):
        path = self.root / "raw.log"
        path.write_text("2000-01-01T00:00:00Z INFO larp_gpu::list::thin: "
                        "deferred lists: submission time on the calling thread total_us=12000 closed_us=50 "
                        "inline_us=8850 sleep_us=3000 inline_lists=6 waits=2 incomplete=5 lists=8 other_us=100\n")
        r = json.loads(self.cli("logs", "--log", path))
        self.assertEqual(r["thin_trace"]["fields"]["sleep_us"]["max"], 3000)

    def test_random_rolling_minimum_vs_enumeration(self):
        rng = random.Random(301406)
        for _ in range(500):
            xs = sorted(rng.sample(range(201), rng.randint(2, 80)))
            lo, hi, size = rng.randint(0, 55), rng.randint(135, 200), rng.randint(1, 60)
            count = lambda s: sum(s < x <= s+size for x in xs)
            brute = min((count(s),s) for s in range(lo, hi-size+1))
            self.assertEqual(tm.rolling_minimum(xs, lo, hi, size), brute)

    def test_worst_run_and_percentiles(self):
        dts = [20, 50, 50, 20, 50, 50, 50] + [10] * 993
        summary = tm.timing(dts, 1000)
        self.assertEqual(summary["longest_over_run"], 3)
        self.assertEqual(summary["longest_run_first_interval_index"], 4)
        self.assertEqual(summary["p99_9_ms"], 50)
        self.assertEqual(summary["over_50_ms"], 0)
        self.assertEqual(summary["over_100_ms"], 0)
        self.assertEqual(summary["longest_run_ms"], 150)
        self.assertEqual(summary["p99_ms"], 10)
        self.assertEqual(summary["worst_1pct_count"], 10)
        self.assertEqual(summary["one_percent_low_fps"], 10000 / (5*50+2*20+3*10))

    def test_bound_never_exceeds_literal_count(self):
        rng = random.Random(69433)
        for _ in range(1000):
            n = rng.randint(2,250)
            xs = sorted(rng.choice((33330+rng.randrange(8),rng.randrange(500,120000))) for _ in range(n))
            q = [xs[math.floor((n-1)*f+.5)] for f in (0., .5, .95, .99, 1.)]
            row = dict(zip(tm.WINDOW_COLS[2:7], [f"{v/1000:.1f}" for v in q]))
            row.update(frames=n, interval_us=sum(xs))
            self.assertLessEqual(tm.certain_over_budget(row), sum(30*x > 1_000_000 for x in xs))


if __name__ == "__main__":
    unittest.main()

