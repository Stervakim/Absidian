#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""VODKA: parse LARP_CARD_TIMES or audit one PresentMon CSV. Python 3.9+, stdlib only.

No absolute paths, addresses or environment variables are written into the JSON.
A report is diagnostic, not a base-frame measurement or an acceptance test.
"""
import argparse
import collections
import contextlib
import csv
import datetime as dt
import io
import json
from decimal import Decimal, InvalidOperation, ROUND_HALF_EVEN
from pathlib import Path
import re
import sys

CARD = "the card's time by what ran (LARP_CARD_TIMES)"
STOOD = "the time submissions stood sent and not begun (LARP_CARD_TIMES)"
NUM = r"([0-9]{1,14}(?:\.[0-9]{1,9})?)"
COUNT = r"([0-9]{1,12})"
HEAD = re.compile(re.escape(CARD) + r", per frame over " + COUNT +
                  r" frames: graphics queue " + NUM + r" ms in " + COUNT +
                  r" kinds, compute queue " + NUM + r" ms in " + COUNT +
                  r" kinds, " + NUM + r" marks not taken \(list full\); the heaviest as ms a frame "
                  r"\(stretches a frame, the longest stretch in ms\): ")
DRAWS = re.compile(r"; the draws of all pipelines by their last stage's program "
                   r"\(the pixel program where there is one\), the heaviest thirty of "
                   + COUNT + r" as ms a frame: ?")
HEAVY = re.compile(r"(.+?) " + NUM + r" \(" + NUM + r", " + NUM + r"\)")
PIXEL = re.compile(r"(.+?) ([0-9]{1,14}\.[0-9]{3})")
WAIT_HEAD = re.compile(re.escape(STOOD) + r", per frame over " + COUNT +
                       r" frames, by the waits put on their queue ahead of them: ")
WAIT = re.compile(r"(.+?) " + NUM + r" ms in " + NUM + r" stretches, of them " + NUM +
                  r" ms in " + NUM + r" before a submission sent under " + NUM +
                  r" ms before the list ahead of it ended or after; " + NUM +
                  r" were sent before that, by " + NUM + r" ms on average and " + NUM + r" at most")
UTC = re.compile(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)")
ANSI = re.compile(r"\x1b\[[0-9;]*m")
SUFFIX = " (compute queue)"
TICKS_MS = 10000
GAPS = {
    "between lists": "total_unmarked",
    "between lists: lists of one submission": "same_submission",
    "between lists: a submission not yet sent": "not_yet_sent",
    "between lists: a submission sent and not begun": "sent_not_begun",
    "between lists: when a submission was sent not read": "unknown_send",
}

def moment(value):
    if not UTC.fullmatch(value):
        raise ValueError("use ISO-8601 with explicit timezone, e.g. 2000-01-01T00:00:00Z")
    # Truncate fractional seconds only for CLI comparison (the engine reports UTC microseconds).
    normalized = re.sub(r"\.(\d+)(?=Z$|[+-]\d\d:\d\d$)",
                        lambda m: "." + m[1][:6].ljust(6, "0"), value)
    return dt.datetime.fromisoformat(normalized.replace("Z", "+00:00"))

def queue_name(text):
    if text.endswith(SUFFIX):
        return "compute", text[:-len(SUFFIX)]
    return "graphics", text

def label_for(labels, name):
    # Map every input label to a per-report ordinal. Do not retain aliases,
    # program identifiers, or a deterministic digest of a private label.
    if name not in labels:
        labels[name] = f"zone-{len(labels)+1}"
    return labels[name]

def category(name):
    if name in GAPS:
        return GAPS[name]
    if name.startswith("between lists: a submission sent and not begun, "):
        return "wait_subset"
    if name.startswith("between lists: the lists' read-backs"):
        return "readback_estimate"
    if name.startswith("between lists: a list the queue had and not begun, after "):
        return "after_subset"
    if name.startswith("between lists"):
        return "gap_detail"
    if name.startswith("draws: ") or name == "draws":
        return "draws"
    if name.startswith("layer: "):
        return "layer"
    if name == "list start, before a draw or dispatch":
        return "list_start"
    return "program_or_other"

def parse_main(body, stamp, labels):
    head = HEAD.match(body)
    if not head:
        raise ValueError("unrecognized LARP_CARD_TIMES header")
    frames, gms, gn, cms, cn, full = head.groups()
    if int(frames) == 0:
        raise ValueError("zero frames in report")
    split = DRAWS.search(body, head.end())
    if not split:
        raise ValueError("missing draw section (truncated log?)")
    queues = {}
    for q, ms, n in (("graphics", gms, gn), ("compute", cms, cn)):
        if int(n) == 0 and float(ms) > 0:
            raise ValueError("queue time without kinds")
        queues[q] = {"ms_per_frame": float(ms) if int(n) else None, "kinds": int(n)}
    report = {"utc_end": stamp, "frames": int(frames), "queues": queues,
              "unrecorded_marks_per_frame_rounded": float(full), "work": [],
              "gaps_nonadditive": [], "last_stage_kinds": int(split.group(1)),
              "last_stage_nonadditive": [], "wait_details_nonadditive": []}
    listed = body[head.end():split.start()]
    for token in listed.split("; ") if listed else []:
        entry = HEAVY.fullmatch(token)
        if not entry:
            raise ValueError("unknown zone entry or unescaped delimiter in shader name")
        name, ms, stretches, longest = entry.groups()
        q, name = queue_name(name)
        if not queues[q]["kinds"]:
            raise ValueError("zone on unmeasured queue")
        item = {"queue": q, "name": label_for(labels, name), "category": category(name),
                "ms_per_frame": float(ms), "stretches_per_frame": float(stretches),
                "longest_stretch_ms": float(longest)}
        report["gaps_nonadditive" if name.startswith("between lists") else "work"].append(item)
    last = body[split.end():]
    for token in last.split("; ") if last else []:
        stage = PIXEL.fullmatch(token)
        if not stage:
            raise ValueError("bad last-stage program (truncated log?)")
        report["last_stage_nonadditive"].append({"name": label_for(labels, stage.group(1)), "ms_per_frame": float(stage.group(2))})
    visible = len(report["work"]) + len(report["gaps_nonadditive"])
    if visible > 40 or len(report["last_stage_nonadditive"]) != min(30, report["last_stage_kinds"]):
        raise ValueError("unexpected top-40/30 row count")
    if min(40, int(gn) + int(cn)) > visible:
        raise ValueError("fewer rows than advertised queue kinds")
    for q in queues:
        rows = [r for r in report["work"] if r["queue"] == q]
        if len(rows) > queues[q]["kinds"]:
            raise ValueError("too many listed zones")
        if len({r["name"] for r in rows}) != len(rows):
            raise ValueError("duplicate work zone")
        if sum(r["ms_per_frame"] for r in rows) > (queues[q]["ms_per_frame"] or 0) + 0.005001 + len(rows)*0.0005:
            raise ValueError("listed times exceed queue value")
    return report

def parse_wait(body, report, labels):
    head = WAIT_HEAD.match(body)
    if not head or int(head.group(1)) != report["frames"] or report["wait_details_nonadditive"]:
        raise ValueError("orphaned, duplicate, or inconsistent waits report")
    # A row contains its own semicolon. Only split at the end of one formatted row.
    for token in re.split(r"(?<= at most); ", body[head.end():]):
        entry = WAIT.fullmatch(token)
        if not entry:
            raise ValueError("invalid wait record")
        name = entry.group(1)
        q, name = queue_name(name)
        if not report["queues"][q]["kinds"]:
            raise ValueError("wait on unmeasured queue")
        # Different bit masks can have the same 'behind waits of several kinds' label.
        fields = ["ms_per_frame", "stretches_per_frame", "late_ms_per_frame",
                  "late_stretches_per_frame", "late_threshold_ms", "lead_samples_per_frame",
                  "mean_lead_ms", "max_lead_ms"]
        row = dict(zip(fields, map(float, entry.groups()[1:])))
        if row["late_ms_per_frame"] > row["ms_per_frame"]:
            raise ValueError("late subset exceeds parent")
        report["wait_details_nonadditive"].append({"name": label_for(labels, name), "queue": q, **row})

def summarize(reports, n_input):
    n_frames = sum(r["frames"] for r in reports)
    queues = {}
    for queue in ("graphics", "compute"):
        good = [r for r in reports if r["queues"][queue]["ms_per_frame"] is not None]
        cnt = sum(r["frames"] for r in good)
        queues[queue] = {
            "measured_reports": len(good), "frames_with_data": cnt,
            "weighted_ms_per_frame": (round(sum(r["frames"]*r["queues"][queue]["ms_per_frame"]
                                                  for r in good) / cnt, 6) if cnt else None),
            "reports_over_33_333ms": sum(r["queues"][queue]["ms_per_frame"] > 1000/30 for r in good),
        }
    def rank(section):
        pooled = collections.defaultdict(list)
        for rep in reports:
            for z in rep[section]:
                pooled[(z.get("queue"), z["name"])].append((rep["frames"], z))
        result = []
        for (q, name), values in pooled.items():
            n = sum(f for f, _ in values)
            observed = sum(f*z["ms_per_frame"] for f,z in values)
            item = {"name": name, "frames_in_listed_reports": n, "reports_listed": len(values),
                    "listed_ms_divided_by_all_frames": round(observed/n_frames,6),
                    "ms_per_frame_when_listed": round(observed/n,6)}
            if q:
                item.update(queue=q, category=values[0][1]["category"],
                            longest_listed_stretch_ms=max(z["longest_stretch_ms"] for _,z in values),
                            stretches_per_frame_when_listed=round(sum(f*z["stretches_per_frame"] for f,z in values)/n,6))
            result.append(item)
        return sorted(result,key=lambda r: -r["listed_ms_divided_by_all_frames"])[:10]
    return {"mode": "cardzones", "reports_in_log": n_input, "reports_selected": len(reports),
            "frames_in_reports": n_frames, "queues_nonadditive": queues,
            "reports_with_visible_full_marks": sum(r["unrecorded_marks_per_frame_rounded"]>0 for r in reports),
            "top10_listed_zones": rank("work"), "top10_last_stages_nonadditive": rank("last_stage_nonadditive"),
            "critical_path_ms": None, "overlap_ms": None, "base_fps_certified": False,
            "limits": [
                "Zone names are local ordinals, not comparable across separate reports.",
                "Queue totals exclude BETWEEN. Compute and graphics overlap; do not add.",
                "Top 40 zones and top 30 last stages are censored. Unlisted is unknown; rank by observed contribution only.",
                "BETWEEN may contain unmarked work. Subsets, readback estimates and last stages are not independent.",
                "Stretch count is not dispatch count. FULL is rounded; 0.0 is not proof of no lost marks.",
                "No per-list timestamps/fence IDs here. Zone labels include work up to the next mark; not pure shader time.",
            ], "reports": reports}

def analyze_log(stream, first=None, until=None):
    if first and until and first >= until:
        raise ValueError("empty UTC interval")
    reports = []
    labels = {}
    count = 0
    current = None
    prev_time = None
    for num, line in enumerate(stream, 1):
        if "LARP_CARD_TIMES" not in line:
            continue
        line = ANSI.sub("", line).rstrip("\r\n")
        try:
            if CARD in line:
                stamp_match = UTC.search(line[:line.index(CARD)])
                stamp = stamp_match.group(0) if stamp_match else None
                now = moment(stamp) if stamp else None
                if (first or until) and not now:
                    raise ValueError("missing report timestamp; cannot filter")
                if prev_time and now and now <= prev_time:
                    raise ValueError("unordered or duplicate report timestamp; supply one run")
                current = parse_main(line[line.index(CARD):], stamp, labels)
                count += 1
                # Never silently include a report straddling a declared start.
                if (not first or (prev_time and first <= prev_time)) and (not until or now < until):
                    reports.append(current)
                prev_time = now
            elif STOOD in line:
                if current is None:
                    raise ValueError("orphaned waits")
                parse_wait(line[line.index(STOOD):], current, labels)
        except ValueError as exc:
            raise ValueError(f"line {num}: {exc}") from exc
    if not count:
        raise ValueError("no cardzones reports: collect a log with LARP_CARD_TIMES=1 and retain INFO lines")
    if not reports:
        raise ValueError("no complete report in the requested interval")
    if not any(r["queues"][q]["kinds"] for r in reports for q in ("graphics","compute")):
        raise ValueError("no queue kinds: check GPU timestamp availability")
    return summarize(reports, count)

def ticks(value):
    if not isinstance(value, str) or not re.fullmatch(r"[+-]?[0-9]{1,15}(?:\.[0-9]{1,24})?", value.strip()):
        raise ValueError("missing or malformed time; use dot-decimal milliseconds, no NA")
    try:
        # Legacy CSV has float-formatting noise beyond the 100-ns tick.
        return int((Decimal(value) * TICKS_MS).to_integral_value(rounding=ROUND_HALF_EVEN))
    except InvalidOperation as exc:
        raise ValueError("invalid time") from exc

def presentmon(stream, first=None, until=None, pid=None, swap=None):
    if first is not None and until is not None and first >= until:
        raise ValueError("empty PresentMon interval")
    reader = csv.DictReader(stream)
    required = ("TimeInMs", "MsRenderPresentLatency", "MsGPUTime", "MsGPUBusy", "MsGPUWait",
                "CPUStartTimeInMs", "MsGPULatency", "MsBetweenPresents", "MsCPUBusy")
    if not reader.fieldnames or not set(required + ("ProcessID", "SwapChainAddress")).issubset(reader.fieldnames):
        raise ValueError("need PresentMon TimeInMs CSV (legacy names) with GPU/CPU timing fields")
    if len(set(reader.fieldnames)) != len(reader.fieldnames):
        raise ValueError("duplicate column names")
    keys = set()
    gaps = []
    begins = last = prev = None
    n = busy = wait = overlap = 0
    for i, row in enumerate(reader, 2):
        p, sc = row["ProcessID"], row["SwapChainAddress"]
        if pid is not None and p != pid or swap is not None and sc != swap:
            continue
        t = ticks(row["TimeInMs"])
        if first is not None and t < first or until is not None and t >= until:
            continue
        if not p or not sc or None in row:
            raise ValueError(f"line {i}: invalid CSV row")
        keys.add((p, sc))
        if len(keys) != 1:
            raise ValueError("multiple PID/swapchains; select --pid and --swapchain")
        if prev is not None and t <= prev:
            raise ValueError(f"line {i}: duplicate or unordered Present")
        prev = t
        try:
            _, rendering, duration, b, w, cpu, latency, dp, cb = (ticks(row[k]) for k in required)
        except ValueError as exc:
            raise ValueError(f"line {i}: {exc}") from exc
        end = t + rendering
        start = end - duration
        if min(duration, b, w, rendering, latency, dp, cb) < 0 or duration != b+w:
            raise ValueError(f"line {i}: invalid GPU duration/busy/wait or negative time")
        if max(0, start-cpu) != latency:
            raise ValueError(f"line {i}: GPU latency inconsistent with reconstructed interval at 100 ns")
        if begins is None:
            begins = start
        if last is not None and start < last:
            overlap += last - start
        if last is not None and start > last:
            gaps.append({"gap_ms": (start-last)/TICKS_MS, "preceding_end_ms": last/TICKS_MS,
                         "next_start_ms": start/TICKS_MS, "present_at_ms": t/TICKS_MS,
                         "next_ms_between_presents": dp/TICKS_MS, "next_ms_cpu_busy": cb/TICKS_MS,
                         "next_ms_gpu_time": duration/TICKS_MS, "next_ms_gpu_latency": latency/TICKS_MS})
        last = end if last is None else max(last, end)
        busy += b
        wait += w
        n += 1
    if n < 2:
        raise ValueError("need at least two matching PresentMon events")
    if overlap:
        raise ValueError("overlapping or unordered event spans; no additive occupancy result")
    span = last - begins
    if span <= 0 or busy == 0:
        raise ValueError("empty GPU trace")
    return {"mode": "PresentMon_single_swapchain", "events": n, "nonoverlap_verified": True,
            "frame_type_column_present": "FrameType" in reader.fieldnames,
            "first_gpu_start_ms": begins/TICKS_MS, "last_gpu_end_ms": last/TICKS_MS,
            "span_ms": span/TICKS_MS, "busy_ms_recorded": busy/TICKS_MS,
            "inside_wait_ms_recorded": wait/TICKS_MS, "gap_count": len(gaps),
            "between_events_gap_ms": (span-busy-wait)/TICKS_MS,
            "busy_fraction_of_span_percent": round(100*busy/span,6),
            "largest_gaps": sorted(gaps,key=lambda g:-g["gap_ms"])[:10],
            "critical_path_ms": None, "base_fps_certified": False,
            "limits": ["Present events, including FG. No base-frame attribution.",
                       "Busy means at least one tracked engine; it does not measure saturation, queue occupancy or shader time.",
                       "Filtering is by Present timestamps. First and last GPU spans may extend beyond the selected range.",
                       "Gaps are uncovered event time in this stream, not proof of whole-device idleness or of a CPU cause."]}

@contextlib.contextmanager
def input_text(path):
    with path.open("rb") as stream:
        bom = stream.read(3)
        stream.seek(0)
        enc = "utf-16" if bom.startswith((b"\xff\xfe",b"\xfe\xff")) else "utf-8-sig"
        with io.TextIOWrapper(stream, encoding=enc, newline="") as text:
            yield text

def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("log", nargs="?", type=Path, help="Log with cardzones INFO records")
    p.add_argument("--presentmon", type=Path, help="alternative input: PresentMon TimeInMs CSV")
    p.add_argument("--pid")
    p.add_argument("--swapchain")
    p.add_argument("--from-ms", type=ticks)
    p.add_argument("--until-ms", type=ticks)
    p.add_argument("--from-utc", type=moment)
    p.add_argument("--until-utc", type=moment)
    p.add_argument("--json-out", type=Path, help="new output file (no overwrite); defaults to stdout")
    args = p.parse_args(argv)
    if bool(args.log) == bool(args.presentmon):
        p.error("provide a log or --presentmon FILE, not both")
    if args.log and any(x is not None for x in (args.pid,args.swapchain,args.from_ms,args.until_ms)):
        p.error("use --from-utc and --until-utc for a log")
    if args.presentmon and (args.from_utc or args.until_utc):
        p.error("use --from-ms and --until-ms for PresentMon CSV")
    try:
        with input_text(args.log or args.presentmon) as stream:
            if args.log:
                result = analyze_log(stream,args.from_utc,args.until_utc)
            else:
                result = presentmon(stream,args.from_ms,args.until_ms,args.pid,args.swapchain)
        output = json.dumps(result, indent=2, allow_nan=False) + "\n"
        if args.json_out:
            with args.json_out.open("x", encoding="utf-8") as file:
                file.write(output)
            print("Saved diagnostic JSON. No base FPS or critical path certified.")
        else:
            sys.stdout.write(output)
    except (OSError,ValueError,csv.Error) as exc:
        p.error(str(exc))
    return 0

if __name__ == "__main__":
    sys.exit(main())
