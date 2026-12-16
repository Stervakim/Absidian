#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Read only explicitly provided tracing text on stdin. Never opens a title, cache or asset."""
from collections import Counter
import json
import sys

MARK = "ABCENT_NTC_AUDIT_V1 "
U64 = 2**64 - 1
REASONS = (
    "no_shown_hosted",
    "native_resource_not_bc4_unorm",
    "incompatible_texture_shape_layout",
    "nonzero_resource_creation_flags",
    "source_and_host_full_mips_not_matched",
    "multimip_outside_current_provider",
    "loaded_original_incomplete_or_not_current",
    "exact_original_source_missing",
    "loaded_direct_object_path",
    "mip_can_stream_write_replace",
    "native_object_escape_recorded",
    "native_object_currently_live",
    "open_mip_changes",
    "whole_typed_bc4_srv_missing",
    "canonical_one_mip_slot_srv_missing",
    "source_view_conflict",
    "original_execute_not_observed",
    "original_not_engine_live_or_unchecked",
    "material_role_not_attested",
    "same_resource_sampler_pass_missing",
    "whole_immutable_lifetime_missing",
    "owned_ntc_asset_not_attested",
)
MANDATORY = sum(1 << i for i in range(18, 22))
SHAPE_REJECT = sum(1 << i for i in (*range(8), 13, 14, 15))
ROW = {"type", "snapshot", "ordinal", "route", "format", "width", "height", "mips", "reasons"}
END = {"type", "snapshot", "scanned", "live", "loaded", "mip", "exact_original", "eligible"}

def distinct(pairs):
    out = {}
    for key, value in pairs:
        if key in out:
            raise ValueError("duplicate key")
        out[key] = value
    return out

def integer(row, key, low=0, high=U64):
    value = row[key]
    if type(value) is not int or not low <= value <= high:
        raise ValueError("invalid numeric field")
    return value

def read(lines):
    reports, reasons = [], Counter()
    active, last = None, 0
    count, loaded, exact = 0, 0, 0
    for line in lines:
        _, match, payload = line.partition(MARK)
        if not match:
            continue
        if not payload or len(payload) > 1024:
            raise ValueError("audit row outside protocol length")
        row = json.loads(payload, object_pairs_hook=distinct)
        if not isinstance(row, dict):
            raise ValueError("not an audit object")
        mode = row.get("type")
        if not isinstance(mode, str) or set(row) != {"row": ROW, "end": END}.get(mode):
            raise ValueError("unknown audit schema")
        current = integer(row, "snapshot", 1)
        if current <= last or (active is not None and current != active):
            raise ValueError("non-monotonic or interleaved snapshots")
        active = current
        if mode == "row":
            count += 1
            if integer(row, "ordinal", 1) != count:
                raise ValueError("row dropped, duplicated or out of order")
            integer(row, "format", high=2**32-1)
            integer(row, "width")
            integer(row, "height", high=2**32-1)
            integer(row, "mips", high=2**16-1)
            route = row["route"]
            mask = integer(row, "reasons", 1, (1 << len(REASONS))-1)
            if mask & MANDATORY != MANDATORY:
                raise ValueError("flat metadata cannot authorize publication")
            if route == "loaded" and ((mask >> 8) & 3) == 1:
                loaded += 1
            elif route != "mip" or ((mask >> 8) & 3) != 2:
                raise ValueError("inconsistent observation route")
            exact += int(not mask & SHAPE_REJECT)
            reasons.update(label for i, label in enumerate(REASONS) if mask & (1 << i))
            continue
        scanned, live, roots, mips, matching, eligible = (
            integer(row, k) for k in ("scanned", "live", "loaded", "mip", "exact_original", "eligible")
        )
        if (live, roots, mips, matching, eligible) != (count, loaded, count-loaded, exact, 0) or scanned < count:
            raise ValueError("audit summary does not match records or attempts to enable publication")
        reports.append(row | {"scope": "current-mips-slots-non-atomic", "reasons": dict(reasons)})
        reasons.clear()
        count, loaded, exact = 0, 0, 0
        last, active = current, None
    if active is not None or not reports:
        raise ValueError("audit snapshot not complete")
    return reports

if __name__ == "__main__":
    try:
        # Atomic report: never emit a partial report if any snapshot is malformed.
        print(json.dumps(read(sys.stdin), indent=2, sort_keys=True))
    except (ValueError, RecursionError):
        print("Abcent audit refused: absent, malformed, or incomplete single-process snapshot.", file=sys.stderr)
        raise SystemExit(2)
