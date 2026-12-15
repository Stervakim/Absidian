#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Offline check of normalized, metadata-only 2D/2D-array road binding traces.

The runtime does NOT natively emit this JSONL. This validator checks an independently
joined trace. It never requests readback or infers a shader's dynamic choice.
"""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import statistics

MAX = 0xFFFFFFFF
PHASES = {"drive", "stop", "repeat"}
MATERIALS = {"road", "asphalt", "marking"}
PATHS = {"cpu", "gpu", "mixed", "kept", "unknown"}
TERMINAL = {"cancel", "refused", "evict", "release"}
FIELDS = {
    "request": "phase material material_id levels slices first_mip mip_count first_slice slice_count",
    "publish": "publication first_mip mip_count first_slice slice_count path",
    "bind": ("publication frame_id heap slot descriptor_version expected_descriptor_version "
             "shader_slot shader_slice host_base host_levels MostDetailedMip MipLevels "
             "first_slice slice_count present ready ordered"),
    "end": "lost_events",
}
COMMON = "seq t_ns kind"
IDENTITY = "request_id resource_id generation content_version"


def uint(v, positive=False, ceiling=2**64-1):
    if type(v) is not int or v < int(positive) or v > ceiling:
        raise ValueError("invalid unsigned integer, ID or count")
    return v


def unique(pairs):
    out = {}
    for k,v in pairs:
        if k in out:
            raise ValueError("duplicate key")
        out[k]=v
    return out


def bounds(first, count, limit, all_remaining=False):
    first=uint(first, ceiling=MAX)
    count=uint(count, True, MAX)
    end=limit if count==MAX and all_remaining else first+count
    if first >= limit or end>limit:
        raise ValueError("range outside resource")
    return first, end


def inside(outer, inner):
    return outer[0] <= inner[0] and inner[1] <= outer[1]


def slices(row, total):
    return bounds(row["first_slice"],row["slice_count"],total)


def key(row):
    return tuple(uint(row[k]) for k in IDENTITY.split()[1:])


def validate(d, cursor):
    if not isinstance(d,dict):
        raise ValueError("expected an event object")
    typ=d.get("kind")
    if not isinstance(typ,str) or (typ not in FIELDS and typ not in TERMINAL):
        raise ValueError("unknown kind")
    want=set(COMMON.split())|set(FIELDS.get(typ,"").split())
    if typ!="end":
        want.update(IDENTITY.split())
    if set(d)!=want:
        raise ValueError("unexpected or missing fields")
    seq,t=uint(d["seq"],True),uint(d["t_ns"])
    if seq!=cursor[0]+1 or t<cursor[1]:
        raise ValueError("sequence gap or non-monotonic clock")
    cursor[:]=seq,t
    return typ


def audit(stream):
    requests, descriptors, observations = {}, {}, []
    issues, totals, paths = Counter(), Counter(), Counter()
    groups = defaultdict(lambda: {"bindings":0, "flags":Counter(), "latencies":[]})
    cursor = [0,0]
    ended = False
    for i, line in enumerate(stream,1):
        try:
            if ended:
                raise ValueError("events after end marker")
            if len(line)>8192:
                raise ValueError("unexpectedly large event")
            d=json.loads(line, object_pairs_hook=unique)
            typ=validate(d, cursor)
            totals[typ]+=1
            if typ=="end":
                ended=True
                if uint(d["lost_events"])!=0:
                    raise ValueError("dropped events: cannot join snapshots safely")
                continue
            rid=uint(d["request_id"],True)
            identity=key(d)
            if typ=="request":
                if rid in requests:
                    raise ValueError("request ID reused; retries need fresh IDs")
                if d["phase"] not in PHASES or d["material"] not in MATERIALS:
                    raise ValueError("unknown phase or material class")
                uint(d["material_id"],True)
                uint(d["levels"],True,32)
                uint(d["slices"],True,65535)
                req_range=bounds(d["first_mip"],d["mip_count"],d["levels"],True)
                req_slice=slices(d,d["slices"])
                requests[rid]=dict(row=d, identity=identity, mips=req_range, slices=req_slice,
                                   published={}, terminal=None, first_cover=None, binds=0)
                continue
            if rid not in requests:
                raise ValueError("event without a preceding request")
            req=requests[rid]
            r=req["row"]
            group=groups[(r["phase"],r["material"],r["material_id"])]
            if typ in TERMINAL:
                if req["terminal"] or identity!=req["identity"]:
                    raise ValueError("terminal event for wrong or already closed request")
                req["terminal"]=typ
                continue
            if typ=="publish":
                publication=uint(d["publication"],True)
                if publication in req["published"]:
                    raise ValueError("publication ID reused")
                if d["path"] not in PATHS:
                    raise ValueError("unknown upload path")
                paths[d["path"]]+=1
                pm=bounds(d["first_mip"],d["mip_count"],r["levels"])
                ps=slices(d,r["slices"])
                req["published"][publication]=(identity,pm,ps)
                if req["terminal"]:
                    issues["publication_after_terminal"]+=1
                elif identity!=req["identity"]:
                    issues["published_different_version"]+=1
                elif req["first_cover"] is None and inside(pm,req["mips"]) and inside(ps,req["slices"]):
                    # Only logical availability at publication. This is not a GPU fence.
                    req["first_cover"]=d["t_ns"]-r["t_ns"]
                    group["latencies"].append(req["first_cover"])
                continue
            # A bind is the descriptor actually selected at submit, not merely
            # an earlier write. Descriptor and publication versions must travel
            # with the same resource lifetime. Unknown GPU indices stay null.
            flags=[]
            frame=uint(d["frame_id"],True)
            heap,slot=uint(d["heap"]),uint(d["slot"])
            rev=uint(d["descriptor_version"])
            if rev!=uint(d["expected_descriptor_version"]):
                flags.append("descriptor_version_differs")
            if identity!=req["identity"]:
                flags.append("resource_or_content_version_differs")
            if req["terminal"]:
                flags.append("bind_after_terminal")
            base=uint(d["host_base"],ceiling=31)
            levels=uint(d["host_levels"],True,32)
            if base+levels>r["levels"]:
                raise ValueError("host range exceeds title layout")
            lo,hi=bounds(d["MostDetailedMip"],d["MipLevels"],levels,True)
            bound=(base+lo,base+hi)
            bs=slices(d,r["slices"])
            desc=(identity,base,levels,lo,hi,bs)
            desc_key=(heap,slot,rev)
            if descriptors.setdefault(desc_key,desc)!=desc:
                flags.append("same_descriptor_version_different_view")
            if not inside(bound,req["mips"]):
                flags.append("srv_does_not_cover_request")
            if not inside(bs,req["slices"]):
                flags.append("srv_slices_do_not_cover_request")
            if d["shader_slot"] is None:
                flags.append("shader_slot_unknown")
            elif uint(d["shader_slot"])!=slot:
                flags.append("shader_selected_other_slot")
            if d["shader_slice"] is None:
                if r["slices"]>1:
                    flags.append("shader_slice_unknown")
            else:
                index=uint(d["shader_slice"],ceiling=r["slices"]-1)
                if not inside(bs,(index,index+1)) or not inside(req["slices"],(index,index+1)):
                    flags.append("shader_slice_outside_request_or_view")
            if d["publication"] is None:
                flags.append("no_publication_observed")
            else:
                pub=req["published"].get(uint(d["publication"],True))
                if pub is None:
                    flags.append("publication_not_yet_observed")
                elif pub[0]!=identity:
                    flags.append("publication_version_differs")
                else:
                    if not inside(pub[1],bound):
                        flags.append("srv_outside_reported_mips")
                    if not inside(pub[2],bs):
                        flags.append("srv_outside_reported_slices")
            for name in ("ready","ordered"):
                val=d[name]
                if val is not None and type(val) is not bool:
                    raise ValueError("ready/ordered must be true, false or null")
                if val is not True:
                    flags.append(name+("_unknown" if val is None else "_false"))
            present=d["present"]
            if present is None or present in ("NEVER_READ","NONE_THERE"):
                flags.append({None:"present_unknown","NEVER_READ":"never_read_not_evidence_of_empty",
                              "NONE_THERE":"last_read_no_complete_level"}[present])
            elif uint(present,ceiling=r["levels"]-1)>bound[0]:
                flags.append("last_complete_level_coarser_than_srv")
            group["bindings"]+=1
            req["binds"]+=1
            group["flags"].update(flags)
            issues.update(flags)
            observations.append(dict(frame_id=frame, request_id=rid, flags=flags,
                                     srv_title_mips_half_open=bound, srv_array_half_open=bs))
        except (ValueError,TypeError,KeyError,RecursionError) as err:
            raise ValueError(f"line {i}: invalid trace ({err})") from None
    if not ended or not requests:
        raise ValueError("empty or incomplete trace: require request and loss-count trailer")
    if not observations:
        issues["no_bindings_observed"]+=1
    for req in requests.values():
        if not req["binds"]:
            issues["request_without_bind"]+=1
        if req["first_cover"] is None:
            issues["request_without_covering_publication"]+=1
    rows=[]
    for (phase,material,mid),g in sorted(groups.items()):
        ts=g["latencies"]
        rows.append(dict(phase=phase, material=material, material_id=mid, bindings=g["bindings"],
                         flags=dict(g["flags"]), first_cover_count=len(ts),
                         first_cover_median_ms=statistics.median(ts)/1e6 if ts else None,
                         first_cover_max_ms=max(ts)/1e6 if ts else None))
    return dict(schema="vodka.mipbind.report.v1", counts=dict(totals), publication_paths=dict(paths),
                flags=dict(issues), groups=rows, observations=observations,
                visual_cause_proven=False, byte_identity_proven=False,
                limits=["Only 2D and 2D-array metadata. Half-open logical ranges, not texture reads.",
                        "A missing, delayed or deliberately held view can be valid. Flags are review points, not defects.",
                        "Publication time is not GPU completion. No statement about physical bytes or actual shader LOD."])


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--trace",type=Path,required=True)
    parser.add_argument("--out",type=Path)
    args=parser.parse_args()
    try:
        with args.trace.open(encoding="utf-8-sig") as src:
            result=audit(src)
        text=json.dumps(result,indent=2,allow_nan=False)
        if args.out:
            with args.out.open("x", encoding="utf-8") as out:
                out.write(text+"\n")
        else:
            print(text)
    except (ValueError,OSError) as exc:
        parser.error(str(exc))


if __name__=="__main__":
    main()
