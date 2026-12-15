#!/usr/bin/env python3
"""VODKA offline frame analyzer. Python 3.9+, no dependencies, no game access.
SPDX-License-Identifier: GPL-3.0-or-later
"""
import argparse
import bisect
import csv
import hashlib
import json
import math
import re
import statistics
import sys
from collections import Counter
from datetime import datetime, timezone
from decimal import Decimal
from pathlib import Path

NS = 1_000_000_000
HZ = 30
WINDOW_COLS = ("UTC_end", "frames", "shortest_ms", "median_ms", "p95_ms",
               "p99_ms", "longest_ms", "interval_us", "base_fps", "ms_frame",
               "prep_ms", "draws_frame")
NUM = r"[0-9]+(?:\.[0-9]+)?"
WINDOW = re.compile(
    rf"times between presents over (\d+) frames: shortest ({NUM}) ms,\s*"
    rf"median ({NUM}), 95th percentile ({NUM}), 99th ({NUM}), longest ({NUM});.*?"
    r"total interval (\d+) us")
HOST = re.compile(rf"host:\s*({NUM}) fps,\s*({NUM}) ms/frame \(({NUM}) ms preparing:.*?"
                  rf"\),\s*({NUM}) draws/frame")
TIMESTAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d))\s+")
ANSI = re.compile(r"\x1b\[[0-9;]*m")
FIELD = re.compile(r"\b([A-Za-z_][A-Za-z0-9_]*)=(0x[0-9A-Fa-f]+|-?[0-9]+(?:\.[0-9]+)?)(?![\w.])")
BLANKS = frozenset(("", "n/a", "na", "null", "-"))
RAW_COLS = ("seq", "t_ns", "frame_id", "sim_id", "kind", "success", "dropped_total")
SEGMENT_COLS = ("name", "start_ns", "end_ns")
INTERVAL_COLS = ("segment", "from_frame", "to_frame", "from_sim", "to_sim",
                 "begin_ns", "end_ns", "dt_ticks", "ticks_per_second", "dt_ms",
                 "over_30_budget", "fg_prev", "gpu_delta_ns")
TRACE = ("total_us", "closed_us", "inline_us", "sleep_us", "other_us",
         "inline_lists", "waits", "incomplete", "lists")
STATS = ("working_MiB", "private_MiB", "gpu_pct", "total_vram_used_MiB", "gpu_C")


def unique_path(p):
    return str(Path(p).resolve()).casefold()


def hashes(paths):
    out = {}
    for key, path in paths.items():
        if path is not None:
            digest = hashlib.sha256()
            with open(path, "rb") as f:
                for block in iter(lambda: f.read(1 << 20), b""):
                    digest.update(block)
            out[key] = digest.hexdigest()
    return out


def rows(path, required=()):
    with open(path, newline="", encoding="utf-8-sig") as src:
        reader = csv.DictReader(src, strict=True)
        fields = reader.fieldnames or []
        if not fields or len(set(fields)) != len(fields) or not set(required) <= set(fields):
            raise ValueError(f"{Path(path).name}: missing or duplicate CSV columns; require {required}")
        for row in reader:
            if None in row or None in row.values():
                raise ValueError(f"{Path(path).name}: malformed row {reader.line_num}")
            yield {k: v.strip() for k, v in row.items()}


def uint(text, key="integer", positive=False):
    if not re.fullmatch(r"[0-9]{1,20}", str(text)):
        raise ValueError(f"{key}: expected unsigned integer")
    n = int(text)
    if n >= 1 << 64 or (positive and n == 0):
        raise ValueError(f"{key}: out of range")
    return n


def number(value, allow_blank=False):
    if allow_blank and (value is None or value.casefold() in BLANKS):
        return None
    n = float(value)
    if not math.isfinite(n):
        raise ValueError("nonfinite numeric value")
    return n


def utc(s):
    if not s:
        return None
    # Python 3.9-3.10 need a fraction of exactly 3 or 6 digits.
    s = re.sub(r"\.(\d+)(?=Z$|[+-]\d\d:\d\d$)",
               lambda m: "." + m[1][:6].ljust(6, "0"), s)
    t = datetime.fromisoformat(s.replace("Z", "+00:00"))
    if t.utcoffset() is None:
        raise ValueError("include UTC Z or a numeric offset")
    return t.astimezone(timezone.utc)


def within(x, lo, hi, inclusive=False):
    return (lo is None or x >= lo) and (hi is None or (x <= hi if inclusive else x < hi))


def ensure_range(lo, hi):
    if lo is not None and hi is not None and hi <= lo:
        raise ValueError("nonpositive range")


def quantile(sorted_values, per_mille):
    """Empirical nearest rank. No binary rounding in the rank."""
    return sorted_values[(len(sorted_values) * per_mille + 999) // 1000 - 1]


def metrics(values):
    xs = sorted(v for v in values if v is not None)
    if not xs:
        return {"count": 0}
    return dict(count=len(xs), mean=statistics.fmean(xs), min=xs[0],
                median=statistics.median(xs), p95=quantile(xs, 950),
                p99=quantile(xs, 990), max=xs[-1])


def summarize_fields(records, names):
    return {k: metrics(r.get(k) for r in records) for k in names}


def timing(ticks, hz):
    if not ticks:
        return {"intervals": 0}
    xs = sorted(ticks)
    n = len(xs)
    tail = (n + 99) // 100
    over = run = worst = 0
    worst_at = None
    for i, dt in enumerate(ticks):
        if dt * HZ > hz:
            over += 1
            run += 1
            if run > worst:
                worst = run
                worst_at = i - run + 1
        else:
            run = 0
    return dict(intervals=n, total_ticks=sum(xs), ticks_per_second=hz,
                mean_fps=n * hz / sum(xs), mean_ms=sum(xs) * 1000 / (n * hz),
                one_percent_low_fps=tail * hz / sum(xs[-tail:]), worst_1pct_count=tail,
                over_budget=over, over_fraction=over / n, longest_over_run=worst,
                over_50_ms=sum(x * 20 > hz for x in ticks),
                over_100_ms=sum(x * 10 > hz for x in ticks),
                longest_run_ms=(sum(ticks[worst_at:worst_at+worst]) * 1000 / hz if worst else 0),
                longest_run_first_interval_index=worst_at,
                longest_interval_index=ticks.index(xs[-1]),
                max_ms=xs[-1] * 1000 / hz,
                **{name: quantile(xs, p) * 1000 / hz for name, p in
                   (("p50_ms", 500), ("p95_ms", 950), ("p99_ms", 990), ("p99_9_ms", 999))})


def log_records(path):
    # The source log may contain unrelated non-UTF8 lines; reject malformed
    # relevant rows by withholding evidence, never turn a gap into a pass.
    with open(path, "rb") as f:
        enc = "utf-16" if f.read(2) in (b"\xfe\xff", b"\xff\xfe") else "utf-8-sig"
    with open(path, "r", encoding=enc, errors="replace") as src:
        for line in src:
            clean = ANSI.sub("", line.strip())
            m = TIMESTAMP.match(clean)
            if m:
                yield utc(m[1]), m[1], clean[m.end():]


def fields(line):
    return {k: int(v, 16) if v.startswith("0x") else number(v)
            for k, v in FIELD.findall(line)}


def read_window(row):
    d = {k: row[k] for k in WINDOW_COLS}
    if utc(d["UTC_end"]) is None:
        raise ValueError("missing window timestamp")
    for k in WINDOW_COLS[1:]:
        if not d[k] and k in WINDOW_COLS[8:]:
            continue
        if k in ("frames", "interval_us"):
            uint(d[k], k, positive=True)
        elif number(d[k]) < 0:
            raise ValueError("negative window value")
    points = [number(d[k]) for k in WINDOW_COLS[2:7]]
    if sorted(points) != points:
        raise ValueError("unsorted window quantiles")
    mean = int(d["interval_us"]) / int(d["frames"]) / 1000
    if not points[0] - 0.051 <= mean <= points[-1] + 0.051:
        raise ValueError("window duration inconsistent with its range")
    return d


def certain_over_budget(row):
    """Minimum over-budget count consistent with rounded interval order statistics.

    The interval logger uses sorted interval_us and rank=round((n-1)*fraction) where Rust
    rounds positive half-ties upwards. A logged value covers +/-50 us.
    Bound each block by its upper endpoint. Capping the first g values to
    floor(1e6/30) gives an upper bound on the sum if g fit the budget.
    No allocation proportional to the (untrusted) reported frame count.
    """
    n, total = int(row["frames"]), int(row["interval_us"])
    if n > 2**32:
        raise ValueError("unreasonable window size")
    limit = 1_000_000 // HZ
    boundaries = []
    for key, share in zip(WINDOW_COLS[2:7], (0., .5, .95, .99, 1.)):
        center = Decimal(row[key]) * 1000
        if center != center.to_integral_value():
            raise ValueError("sub-microsecond interval aggregate")
        index = math.floor((n - 1) * share + .5)
        boundaries.append((index, int(center)))
    def upper(good):
        left = result = 0
        for index, center in boundaries:
            right = index + 1
            capped = max(0, min(good, right) - left)
            result += capped * min(limit, center + 50) + (right-left-capped) * (center + 50)
            left = right
        return result
    low = 0
    high = min([n] + [i for i, center in boundaries if center - 50 > limit])
    if upper(0) < total:
        raise ValueError("aggregate exceeds rounded quantile envelope")
    while low < high:
        middle = (low + high + 1) // 2
        if upper(middle) >= total:
            low = middle
        else:
            high = middle - 1
    return n - low


def pair_windows(intervals, hosts, reference, lo, hi):
    # intervals_line and the 1 s host snapshot are independent counters;
    # only attach the very next host line within 100 ms of the same report.
    # Preserve the missing fields if the reporting pair wasn't captured.
    source = "native_log" if intervals else "unavailable"
    if reference:
        ref = [read_window(r) for r in rows(reference, WINDOW_COLS)
               if within(utc(r["UTC_end"]), lo, hi)]
        if intervals:
            if [tuple(r[k] for k in WINDOW_COLS[:8]) for r in ref] != [
                    tuple(r[k] for k in WINDOW_COLS[:8]) for r in intervals]:
                raise ValueError("native interval rows disagree with reference")
        else:
            intervals, source = ref, "provided_reference_csv"
    if any(utc(b["UTC_end"]) <= utc(a["UTC_end"]) for a, b in zip(intervals, intervals[1:])):
        raise ValueError("non-increasing interval window end times")
    pairs = mismatch = 0
    delays = []
    i = 0
    for d in intervals:
        end = utc(d["UTC_end"])
        while i < len(hosts) and hosts[i][0] < end:
            i += 1
        if i >= len(hosts) or (hosts[i][0] - end).total_seconds() > .100:
            continue
        delays.append(round((hosts[i][0] - end).total_seconds() * 1_000_000))
        snapshot = hosts[i][1]
        i += 1
        pairs += 1
        if any(d.get(k) and number(d[k]) != number(snapshot[k]) for k in WINDOW_COLS[8:]):
            mismatch += 1
        if source == "native_log":
            d.update(snapshot)
    return intervals, dict(source=source, host_pairs=pairs, host_value_mismatches=mismatch,
                           missing_host_pairs=len(intervals) - pairs,
                           host_delay_us=metrics(delays))


def read_benchmark(args):
    lo, hi = utc(args.from_utc), utc(args.to_utc)
    ensure_range(lo, hi)
    native, hosts, hitch, sendprep, cards, thin, fg, init = [], [], [], [], [], [], [], []
    bad_interval = bad_host = occluded = 0
    first = last = None
    builds = set()
    primary_markers = 0
    for path in (args.log, args.supplement):
        if not path:
            continue
        for t, stamp, line in log_records(path):
            if "vodka build build=" in line:
                builds.add((t, line.partition("build=")[2]))
                primary_markers += int(path == args.log)
            if not within(t, lo, hi):
                continue
            first, last = (t if first is None else min(t, first)), (t if last is None else max(t, last))
            # The supplement often repeats unrelated warnings verbatim.
            # Only take host meter series and hitches from the primary log.
            if path == args.log:
                if "times between presents over " in line:
                    m = WINDOW.search(line)
                    if m:
                        native.append(read_window(dict(zip(WINDOW_COLS, (stamp,) + m.groups() + ("",) * 4))))
                    else:
                        bad_interval += 1
                elif " fps, " in line and " ms/frame " in line and "host:" in line:
                    m = HOST.search(line)
                    if m:
                        hosts.append((t, dict(zip(WINDOW_COLS[8:], m.groups()))))
                    else:
                        bad_host += 1
                elif "hitch: frame interval exceeded threshold" in line:
                    values = fields(line)
                    if "dt_ms" not in values:
                        raise ValueError("incomplete hitch record")
                    hitch.append(dict(utc=stamp, **values))
                elif "DLSS frame generation: running" in line:
                    fg.append(fields(line))
                elif "swap chain: Present did not plainly succeed" in line:
                    occluded += 1
                elif "card memory summary" in line:
                    cards.append(fields(line))
                elif "deferred lists: submission time on the calling thread" in line:
                    thin.append(fields(line))
            if "plan_check_ms_per_frame=" in line:
                sendprep.append((t, line))
            if "frame warp: NVIDIA Reflex 2 NGX backend initialized" in line:
                init.append(t)
    if len(builds) > 1 or primary_markers > 1:
        raise ValueError("multiple run markers in input; analyze one process/run at a time")
    native_count = len(native)
    windows, provenance = pair_windows(native, hosts, args.reference, lo, hi)
    base = dict(native_rows=native_count, window_rows=len(windows), **provenance)
    if windows:
        n = sum(int(r["frames"]) for r in windows)
        total = sum(int(r["interval_us"]) for r in windows)
        # A lower bound only, using the worst-case 0.05 ms rounding margin
        # and the logger's round((count-1)*.5), not the count of warning lines.
        certain = 0
        for r in windows:
            count = int(r["frames"])
            if number(r["shortest_ms"]) - 0.05 > 1000 / HZ:
                certain += count
            elif number(r["median_ms"]) - 0.05 > 1000 / HZ:
                certain += count - count // 2
            elif number(r["longest_ms"]) - 0.05 > 1000 / HZ:
                certain += 1
        ranked = sorted((dict(end=r["UTC_end"], n=int(r["frames"]),
                              ms=int(r["interval_us"]) / int(r["frames"]) / 1000,
                              fps=int(r["frames"]) * 1_000_000 / int(r["interval_us"]))
                         for r in windows), key=lambda x: -x["ms"])
        consistency = [round((utc(r["UTC_end"]) - utc(prev["UTC_end"])).total_seconds() * 1_000_000)
                       - int(r["interval_us"]) for prev, r in zip(windows, windows[1:])]
        base.update(slowest_windows=ranked[:10],
                    consecutive_end_spacing_minus_next_duration_us=metrics(consistency),
                    entire_windows_over_budget=sum(number(r["shortest_ms"])-.05 > 1000 / HZ for r in windows),
                    intervals=n, total_us=total, weighted_fps=n * 1_000_000 / total,
                    mean_interval_ms=total / (1000 * n),
                    mean_gap_to_30_ms=total / (1000 * n) - 1000 / HZ,
                    required_speedup=HZ * total / (n * 1_000_000),
                    over_budget_lower_bound=sum(certain_over_budget(r) for r in windows),
                    using_min_and_median_only_lower_bound=certain,
                    lower_bound_is_conditional_on_csv=provenance["source"] == "provided_reference_csv",
                    first_window_end=windows[0]["UTC_end"], last_window_end=windows[-1]["UTC_end"])
    maximum = max(hitch, key=lambda x: x["dt_ms"], default=None)
    hfields = ("dt_ms", "reflex_ms", "thin_wait_ms", "pso_wait_ms", "prep_ms", "gpu_wait_ms",
               "dlssfg_ms", "frame_wait_ms", "present_ms")
    if maximum:
        # Keep only known counters; some builds add application-specific keys.
        maximum = {k: maximum[k] for k in ("utc",) + hfields if k in maximum}
    hinfo = dict(selection="hitch warnings only; overlapping counters, not a population",
                 warning_count=len(hitch), fields=summarize_fields(hitch, hfields), longest=maximum)
    if init and maximum:
        hinfo["first_ngx_init_minus_longest_ms"] = (min(init) - utc(maximum["utc"])).total_seconds() * 1000
    if maximum and windows:
        hinfo["hypothetical_mean_ms_reduction_if_only_that_hitch_fixed"] = max(
            0, maximum["dt_ms"] - 1000 / HZ) / base["intervals"]
    preps = [fields(line) for _, line in sorted(set(sendprep))]
    result = dict(mode="aggregate", target_certified=False,
                  limitations=["No successful base-present time series: strict timing, 1% low, rolling minimum and global percentiles unavailable.",
                               "Host FPS/prep are short snapshots, not the longer interval totals. GPU-wait is CPU wait, not GPU duration.",
                               "Display intervals and FG reports are separate, not base frames."],
                  range_utc_half_open=[args.from_utc, args.to_utc],
                  first_log_utc=first.isoformat() if first else None,
                  last_log_utc=last.isoformat() if last else None,
                  malformed_window_lines=bad_interval, malformed_host_lines=bad_host,
                  meter=base, host_snapshots=summarize_fields(
                      [{k: number(v) for k, v in h.items()} for _, h in hosts], WINDOW_COLS[8:]),
                  hitches=hinfo, fg_running_reports=len(fg),
                  fg_status_ok_reports=sum(x.get("status") == 0 for x in fg),
                  fg_presented_each=metrics(x.get("presented_each") for x in fg),
                  nonplain_present_warnings=occluded,
                  sendprep=summarize_fields(preps, ("plan_check_ms_per_frame", "ms_gained_per_frame",
                                                   "order_violations", "sent_with_unsent_dependency")),
                  cardmem=summarize_fields(cards, ("min_headroom_mb", "over_target_samples", "window_refused")),
                  thin_trace=dict(threshold_selected_calls=len(thin), fields=summarize_fields(thin, TRACE)))
    if provenance["source"] == "provided_reference_csv":
        result["limitations"].append("Interval counts, durations and quantiles come from supplied CSV, not recovered from this log.")
    if not windows:
        result["limitations"].append("No full-window interval reports in the primary log. No weighted base FPS inferred.")
    if not hosts and not windows and not thin and not hitch and not fg and not cards and not preps:
        raise ValueError("no recognized telemetry records in this time range")
    if args.presentmon:
        result["display_including_generated"] = display(args)
    if args.stats:
        result["system_samples"] = system_stats(args)
    return result, windows


def display(args):
    ensure_range(args.from_ms, args.to_ms)
    intervals, longest, all_rows, streams = [], None, 0, set()
    for r in rows(args.presentmon, ("TimeInMs", "MsBetweenDisplayChange")):
        t = number(r["TimeInMs"])
        if not within(t, args.from_ms, args.to_ms):
            continue
        if args.pid is not None and r.get("ProcessID") != str(args.pid):
            continue
        if args.swapchain and r.get("SwapChainAddress") != args.swapchain:
            continue
        stream = tuple(r.get(k, "") for k in ("Application", "ProcessID", "SwapChainAddress"))
        streams.add(stream)
        if len(streams) > 1:
            raise ValueError("multiple PresentMon streams; select --pid and --swapchain first")
        all_rows += 1
        dt = number(r["MsBetweenDisplayChange"], True)
        if dt is None or dt <= 0:
            continue
        intervals.append(dt)
        if longest is None or dt > longest["MsBetweenDisplayChange"]:
            longest = {k: number(r.get(k), True) for k in
                       ("TimeInMs", "MsBetweenDisplayChange", "MsBetweenPresents", "MsCPUBusy", "MsGPUTime")}
    if not intervals:
        raise ValueError("no positive display intervals")
    return dict(range_ms_half_open=[args.from_ms, args.to_ms], selected_rows=all_rows,
                ignored_rows=all_rows - len(intervals), positive_intervals_ms=metrics(intervals),
                sum_ms=math.fsum(intervals), mean_display_fps=1000 * len(intervals) / math.fsum(intervals),
                longest_display_row=longest,
                note="Output including generated frames; alignment to base events not established.")


def system_stats(args):
    ensure_range(args.from_age, args.to_age)
    selected = []
    for r in rows(args.stats, ("age_s",)):
        if within(number(r["age_s"]), args.from_age, args.to_age, True):
            selected.append({k: number(r.get(k), True) for k in STATS})
    return dict(range_age_s_inclusive=[args.from_age, args.to_age], selected_rows=len(selected),
                fields=summarize_fields(selected, STATS))


def rolling_minimum(points, start, end, second):
    """Minimum count in (s,s+second] for every s in [start,end-second].
    Between frame departures the count can only increase. All times integral
    in the same common unit; testing only windows ending on a frame is wrong.
    """
    if end - start < second:
        return None, None
    last = end - second
    lo = bisect.bisect_right(points, start)
    hi = bisect.bisect_right(points, start + second)
    best = hi - lo
    where = start
    while lo < len(points) and points[lo] <= last:
        s = points[lo]
        while lo < len(points) and points[lo] <= s:
            lo += 1
        while hi < len(points) and points[hi] <= s + second:
            hi += 1
        if hi - lo < best:
            best, where = hi - lo, s
    return best, where


def parse_events(path):
    events = []
    faults = Counter()
    seen_end = False
    last_seq = last_loss = 0
    last_tick = None
    clock = None
    for i, row in enumerate(rows(path, RAW_COLS), 2):
        if seen_end:
            raise ValueError("event after end marker")
        kind = row["kind"]
        if kind not in {"real", "generated", "repeat", "pause", "resume", "end"}:
            raise ValueError(f"line {i}: invalid event kind")
        if row["success"] not in ("0", "1"):
            raise ValueError(f"line {i}: success must be 0 or 1")
        seq = uint(row["seq"], "seq", True)
        loss = uint(row["dropped_total"], "dropped_total")
        ns = uint(row["t_ns"], "t_ns")
        if seq != last_seq + 1:
            faults["sequence_discontinuity"] += 1
        if loss < last_loss:
            faults["drop_counter_decreased"] += 1
        if loss:
            faults["ring_drops"] = max(faults["ring_drops"], loss)
        last_seq, last_loss = seq, loss
        qpc = any(row.get(k) for k in ("qpc_tick", "qpc_hz", "qpc_origin"))
        if qpc:
            hz = uint(row.get("qpc_hz"), "qpc_hz", True)
            tick = uint(row.get("qpc_tick"), "qpc_tick")
            origin = uint(row.get("qpc_origin"), "qpc_origin")
            if tick * NS // hz != ns:
                raise ValueError(f"line {i}: inconsistent QPC and t_ns")
        else:
            hz, tick, origin = NS, ns, 0
        if clock is None:
            clock = (qpc, hz, origin)
        if clock != (qpc, hz, origin):
            raise ValueError("mixed time domains")
        if last_tick is not None and tick < last_tick:
            raise ValueError(f"line {i}: nonmonotonic trace")
        last_tick = tick
        if kind == "end":
            seen_end = True
            if row["success"] != "1":
                faults["bad_trailer"] += 1
        event = dict(kind=kind, seq=seq, ns=ns, tick=tick, ok=row["success"] == "1",
                     frame=uint(row["frame_id"] or "0", "frame_id"),
                     sim=uint(row["sim_id"] or "0", "sim_id"),
                     gpu=uint(row["gpu_done_ns"], "gpu_done_ns") if row.get("gpu_done_ns") else None)
        if row.get("hr") and kind == "real":
            hr = int(row["hr"], 10)
            if (hr == 0) != event["ok"]:
                raise ValueError(f"line {i}: HRESULT contradicts success flag")
        if row.get("origin_id"):
            event["origin"] = uint(row["origin_id"], "origin_id")
        if any(row.get(k) for k in ("fg_prev_continuous", "fg_prev_status", "fg_prev_presented")):
            valid = row.get("fg_prev_continuous", "")
            if valid not in ("0", "1"):
                raise ValueError(f"line {i}: invalid FG continuity")
            status = uint(row.get("fg_prev_status"), "fg_prev_status")
            shown = uint(row.get("fg_prev_presented"), "fg_prev_presented")
            event["fg"] = (f"x{shown}" if status == 0 else "nonzero_status") if valid == "1" else "transition"
        events.append(event)
    if not events:
        raise ValueError("empty event trace")
    if not seen_end:
        faults["missing_end"] += 1
    return events, clock, faults


def classify(events, faults):
    good = []
    anomalies = []
    pauses = []
    paused = None
    last_frame = last_sim = last_origin = None
    for event in events:
        t, k = event["tick"], event["kind"]
        if k == "pause":
            if paused is not None:
                faults["nested_pause"] += 1
            paused = t
            continue
        if k == "resume":
            if paused is None:
                faults["resume_without_pause"] += 1
            else:
                pauses.append((paused, t))
            paused = last_frame = last_sim = last_origin = None
            continue
        if k == "end":
            break
        if k == "repeat" and paused is None:
            anomalies.append((t, "explicit_repeat"))
        if k != "real" or paused is not None:
            continue
        frame, sim = event["frame"], event["sim"]
        ok = True
        if not event["ok"]:
            anomalies.append((t, "failed_present"))
            ok = False
        if not frame:
            anomalies.append((t, "unknown_frame"))
            ok = False
        elif last_frame is not None:
            if frame <= last_frame:
                anomalies.append((t, "repeated_or_regressed_frame"))
                ok = False
            elif frame != last_frame + 1:
                anomalies.append((t, "frame_gap"))
        if frame:
            last_frame = max(frame, last_frame or 0)
        if not sim:
            anomalies.append((t, "unverified_simulation"))
            ok = False
        elif last_sim is not None:
            if sim <= last_sim:
                anomalies.append((t, "repeated_or_regressed_simulation"))
                ok = False
            elif sim != last_sim + 1:
                anomalies.append((t, "simulation_id_gap"))
        if sim:
            last_sim = max(sim, last_sim or 0)
        if "origin" in event:
            origin = event["origin"]
            if not origin or (last_origin is not None and origin != last_origin + 1):
                anomalies.append((t, "origin_id_discontinuity"))
            last_origin = origin
        if ok:
            if good and t <= good[-1]["tick"]:
                anomalies.append((t, "non_increasing_real_timestamp"))
            else:
                good.append(event)
    if paused is not None:
        faults["unclosed_pause"] += 1
        pauses.append((paused, events[-1]["tick"]))
    return good, anomalies, pauses


def load_segments(path, events, hz):
    if path:
        plans = []
        names = set()
        for row in rows(path, SEGMENT_COLS):
            name = row["name"]
            if name in names or not re.fullmatch(r"[\w][\w .-]{0,80}", name):
                raise ValueError("duplicate or unsafe segment name")
            names.add(name)
            a, b = uint(row["start_ns"], "start_ns") * hz, uint(row["end_ns"], "end_ns") * hz
            ensure_range(a, b)
            if plans and a < plans[-1][2]:
                raise ValueError("unordered or overlapping declared segments")
            plans.append((name, a, b))
        if not plans:
            raise ValueError("no declared segments")
        return plans
    return [("exploratory", events[0]["tick"] * NS, events[-1]["tick"] * NS)]


def read_trace(args):
    events, clock, faults = parse_events(args.csv)
    qpc, hz, origin = clock
    frames, issues, pauses = classify(events, faults)
    plans = load_segments(args.segments, events, hz)
    locations = [event["tick"] * NS for event in frames]
    saved = []
    results = []
    for name, a, b in plans:
        why = Counter(faults)
        if not args.segments:
            why["no_declared_segments"] += 1
        if b - a < hz * NS:
            why["less_than_one_second"] += 1
        if not locations or locations[0] > a or locations[-1] < b:
            why["unbracketed_segment"] += 1
        if any(t * NS < b and u * NS > a for t, u in pauses):
            why["pause_in_segment"] += 1
        start = max(0, bisect.bisect_right(locations, a) - 1)
        stop = min(len(frames), bisect.bisect_left(locations, b) + 1)
        chosen = frames[start:stop]
        left = min(a, chosen[0]["tick"] * NS) if chosen else a
        right = max(b, chosen[-1]["tick"] * NS) if chosen else b
        why.update(reason for t, reason in issues if left <= t * NS <= right)
        dts, gpu_dts, fg_state = [], [], Counter()
        for before, after in zip(chosen, chosen[1:]):
            if any(begin < after["tick"] and end > before["tick"] for begin, end in pauses):
                continue
            dt = after["tick"] - before["tick"]
            if dt <= 0:
                why["invalid_duration"] += 1
                continue
            dts.append(dt)
            gpu = None
            if before["gpu"] is not None and after["gpu"] is not None:
                gpu = after["gpu"] - before["gpu"]
                if gpu <= 0:
                    why["nonmonotonic_gpu_completion"] += 1
                else:
                    gpu_dts.append(gpu)
            # Streamline's state sampled at the next submission is for the preceding interval.
            fg = after.get("fg", "unknown")
            fg_state[fg] += 1
            saved.append(dict(segment=name, from_frame=before["frame"], to_frame=after["frame"],
                              from_sim=before["sim"], to_sim=after["sim"],
                              begin_ns=before["ns"], end_ns=after["ns"], dt_ticks=dt,
                              ticks_per_second=hz, dt_ms=dt * 1000 / hz,
                              over_30_budget=int(dt * HZ > hz), fg_prev=fg, gpu_delta_ns=gpu))
        if not dts:
            why["no_base_intervals"] += 1
        metric = timing(dts, hz)
        if not why.get("unbracketed_segment") and not why.get("pause_in_segment"):
            minimum, worst_at = rolling_minimum(locations, a, b, hz * NS)
        else:
            minimum = worst_at = None
        timing_status = ("INCOMPLETE" if why else "FAIL" if metric["over_budget"] or minimum < HZ else "PASS")
        if why or not dts or fg_state["unknown"] or fg_state["transition"]:
            fg_status = "INCOMPLETE"
        elif args.expected_fg is None:
            fg_status = "NOT_REQUESTED"
        else:
            fg_status = "PASS" if fg_state[f"x{args.expected_fg}"] == len(dts) else "FAIL"
        results.append(dict(name=name, start_ns=a // hz, end_ns=b // hz, timing=metric,
                            rolling_min_fps=minimum,
                            first_worst_window_start_ns=None if worst_at is None else worst_at // hz,
                            timing_status=timing_status, reasons=dict(why),
                            fg_prior_interval_evidence=dict(fg_state), fg_status=fg_status,
                            gpu_completion_intervals=timing(gpu_dts, NS)))
    status = "FAIL" if any(r["timing_status"] == "FAIL" for r in results) else (
        "PASS" if all(r["timing_status"] == "PASS" for r in results) else "INCOMPLETE")
    return dict(mode="raw", target_certified=False, timing_status=status, expected_fg=args.expected_fg,
                clock="QPC" if qpc else "ns", ticks_per_second=hz, origin_ticks=origin,
                events=dict(Counter(r["kind"] for r in events)), valid_base_samples=len(frames),
                trace_faults=dict(faults), event_anomalies=dict(Counter(s for _, s in issues)),
                segments=results, limitations=[
                    "PASS is for observed CPU return times of verified real Present calls only, not GPU completion, scanout, game correctness or image quality.",
                    "Timing requires predeclared coverage, intact stream and full seconds. Each crossing boundary interval is included in full.",
                    "Source timestamps must be trustworthy. Independently validate counters, FG/warp, settings, route and instrumentation overhead.",
                    "Any INCOMPLETE statistics are exploratory; missing or failed submissions cannot be reconstructed."
                ]), saved


def arguments(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="mode", required=True)
    logs = sub.add_parser("logs", help="Engine snapshots and optional external streams, not a base trace")
    raw = sub.add_parser("raw", help="Monotonic presentation-event CSV")
    for p in (logs, raw):
        p.add_argument("--out", help="New UTF-8 JSON file, otherwise stdout")
    for flag in ("log", "supplement", "from-utc", "to-utc", "presentmon", "stats", "reference",
                 "swapchain", "windows-csv"):
        logs.add_argument("--" + flag, required=flag == "log")
    for flag in ("from-ms", "to-ms", "from-age", "to-age"):
        logs.add_argument("--" + flag, type=number)
    logs.add_argument("--pid", type=int)
    raw.add_argument("--csv", required=True)
    raw.add_argument("--segments")
    raw.add_argument("--expected-fg", type=int, help="Optional expected presentations per rendered frame (1 to 255)")
    raw.add_argument("--intervals-csv")
    raw.add_argument("--require-timing-pass", action="store_true", help="Exit 3 unless timing status is PASS")
    args = parser.parse_args(argv)
    if args.mode == "raw" and args.expected_fg is not None and not 1 <= args.expected_fg <= 255:
        parser.error("--expected-fg must be between 1 and 255")
    return args


def main(argv=None):
    args = arguments(argv)
    try:
        log_mode = args.mode == "logs"
        labels = ("log", "supplement", "presentmon", "stats", "reference") if log_mode else ("csv", "segments")
        sources = {key: getattr(args, key) for key in labels}
        extra = args.windows_csv if log_mode else args.intervals_csv
        outputs = [p for p in (args.out, extra) if p]
        inputs = {unique_path(p) for p in sources.values() if p}
        if len(inputs) != sum(bool(p) for p in sources.values()):
            raise ValueError("duplicate input file")
        if len({unique_path(p) for p in outputs} | inputs) != len(inputs) + len(outputs):
            raise ValueError("unsafe input/output path collision")
        for p in outputs:
            target = Path(p)
            if target.is_symlink() or target.exists():
                raise ValueError(f"output exists or is unsafe: {target.name}")
        before = hashes(sources)
        report, table = read_benchmark(args) if log_mode else read_trace(args)
        if hashes(sources) != before:
            raise ValueError("input changed while reading; use a closed capture")
        report.update(schema="vodka.frame-diagnostics.v1",
                      percentile_method="nearest rank; 1% low = reciprocal of mean of ceil(n/100) worst intervals")
        output = json.dumps(report, indent=2, ensure_ascii=False, allow_nan=False) + "\n"
        mode = "x"
        if extra:
            with open(extra, mode, encoding="utf-8-sig", newline="") as f:
                writer = csv.DictWriter(f, fieldnames=WINDOW_COLS if log_mode else INTERVAL_COLS)
                writer.writeheader()
                writer.writerows(table)
        if args.out:
            with open(args.out, mode, encoding="utf-8", newline="\n") as f:
                f.write(output)
        else:
            print(output, end="")
        if not log_mode and args.require_timing_pass and report["timing_status"] != "PASS":
            return 3
        return 0
    except (ValueError, KeyError, OSError, csv.Error, ArithmeticError) as e:
        print("telemetry: " + str(e), file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())

