#!/usr/bin/env python3
"""Offline synthetic texture A/B validator. Python 3.9+, stdlib only.

Never imports SDK code, runs a codec/GPU, or authenticates measurements.
SPDX-License-Identifier: GPL-3.0-or-later
"""
import argparse
from collections import Counter
import hashlib
import json
import math
import os
from pathlib import Path, PurePosixPath
import re
import stat
import statistics
import struct
import sys
import zlib

FIXTURE = "vodka-ntc-synthetic-fixtures-v1"
CONTRACT = "vodka-ntc-lab-contract-v1"
ARM = "vodka-ntc-lab-arm-v1"
ROUTE = "synthetic-2d-mip0-slice0-point-load-v1"
MATERIALS = ("checker", "gradient", "seeded_edges")
ROLES = ("base_color", "normal", "roughness")
FOOTPRINT = {
    # Fixture channels, sampled channels, DXGI format, bytes per 4x4 block.
    "base_color": (3,3,"BC7_UNORM_SRGB",16),
    "normal": (3,2,"BC5_UNORM",16),
    "roughness": (1,1,"BC4_UNORM",8),
}
PAIRS = {(m,r) for m in MATERIALS for r in ROLES}
METHODS = ("host-u8","d3d12-point-f32le")
PHASES = ("prepare","sample")
MEM_PHASES = ("pre","prepare","steady","released")
CATEGORIES = ("texture-cache", "compressed-payload", "weights", "scratch",
              "staging", "readback", "other")
ARTIFACT = {"path","sha256","size_bytes"}
REFERENCE_SRV = {
    "base_color":"R8G8B8A8_UNORM_SRGB", "normal":"R8G8_UNORM", "roughness":"R8_UNORM"
}
SDK_REVISION = "8311b54b4ae6ff54e488799f18ffd12b40e7742d"
SDK_WINDOWS_SHA256 = "ce87104df62184fd035b4b56fe6ffea870faf82da86295ec5ee6b1909aed9eed"
REQUIRED_SUPPORT1 = 0x20 | 0x100  # TEXTURE2D, SHADER_LOAD
FILE_MAX = 32 * 1024 * 1024
JSON_MAX = 4 * 1024 * 1024
LIMIT = (1 << 64)-1
PNG = b"\x89PNG\r\n\x1a\n"
TOKEN = re.compile(r"[A-Za-z0-9._:+-]{1,120}\Z")
PART = re.compile(r"[A-Za-z0-9._-]{1,120}\Z")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def exact(obj, expected, name):
    require(type(obj) is dict and set(obj) == set(expected), "Wrong fields: "+name)
    return obj


def uint(n, label, low=0, high=LIMIT):
    require(type(n) is int and low <= n <= high, "Invalid integer: "+label)
    return n


def text(value, pattern, label):
    require(isinstance(value,str) and re.fullmatch(pattern,value) is not None, "Invalid label: "+label)
    return value


def sha(value):
    return text(value,r"[0-9a-f]{64}","SHA-256")


def digest(blob):
    return hashlib.sha256(blob).hexdigest()


def small_key_dict(pairs):
    out = dict(pairs)
    require(len(out) == len(pairs), "Duplicate JSON key.")
    return out


def reject(_):
    raise ValueError("Nonfinite JSON number.")


def parse(blob):
    obj = json.loads(blob.decode("utf-8-sig"), object_pairs_hook=small_key_dict, parse_constant=reject)
    require(type(obj) is dict, "Expected JSON object.")
    return obj


def local(value, folder=False):
    p = Path(os.path.abspath(value))
    if os.name == "nt":
        require(not str(p).startswith("\\\\") and ":" not in str(p)[2:], "Use ordinary local paths.")
    for part in (p,*p.parents):
        info = part.lstat()
        require(not (stat.S_ISLNK(info.st_mode) or getattr(info,"st_file_attributes",0)&0x400),
                "Links and reparse points are not supported.")
    test = stat.S_ISDIR if folder else stat.S_ISREG
    require(test(p.lstat().st_mode),"Expected an ordinary file or directory.")
    return p


def read(path, upper=FILE_MAX):
    path = local(path)
    require(path.stat().st_size <= upper, "File size exceeds lab bound.")
    with path.open("rb") as f:
        out = f.read(upper+1)
    require(len(out) <= upper,"File size exceeds lab bound.")
    return out


def load(path):
    data = read(path, JSON_MAX)
    return parse(data),digest(data)


def safe_artifact(root, ref, seen, max_bytes=FILE_MAX):
    rel = ref["path"]
    require(isinstance(rel,str) and 1 <= len(rel) <= 480, "Invalid artifact path.")
    parts = rel.split("/")
    require(all(PART.fullmatch(p) and p not in (".","..") and not p.endswith(".") for p in parts)
            and str(PurePosixPath(rel)) == rel, "Use a bounded relative POSIX artifact path.")
    key = rel.casefold()
    require(key not in seen, "Artifact reused or case alias.")
    seen.add(key)
    size=uint(ref["size_bytes"],"file bytes",1,max_bytes)
    h=sha(ref["sha256"])
    raw=read(root.joinpath(*parts),size)
    require(len(raw)==size and digest(raw)==h,"Artifact size or SHA-256 mismatch.")
    return raw


def paeth(a,b,c):
    p=a+b-c
    da,db,dc=abs(p-a),abs(p-b),abs(p-c)
    return a if da<=db and da<=dc else b if db<=dc else c


def unpack_png(blob,width,height,channels,color):
    require(blob.startswith(PNG), "Invalid fixture PNG signature.")
    i=8
    stream=[]
    tags=set()
    gamma=srgb=None
    state="header"
    while i<len(blob):
        require(i+12<=len(blob),"Truncated PNG chunk.")
        length,tag=struct.unpack_from(">I4s",blob,i)
        end=i+12+length
        require(end<=len(blob),"Truncated PNG payload.")
        data=blob[i+8:i+8+length]
        crc=struct.unpack_from(">I",blob,i+8+length)[0]
        require(zlib.crc32(tag+data)&0xffffffff==crc, "PNG CRC mismatch.")
        if tag==b"IHDR":
            require(state=="header" and length==13 and i==8,"Bad PNG header.")
            kind=2 if channels==3 else 0
            require(struct.unpack(">IIBBBBB",data)==(width,height,8,kind,0,0,0),
                    "PNG is not the declared RGB8/R8 non-interlaced image.")
            state="ancillary"
        elif tag in (b"sRGB",b"gAMA"):
            require(state=="ancillary" and tag not in tags,"Ambiguous PNG color tags.")
            if tag==b"sRGB":
                require(data==b"\0","Unexpected rendering intent.")
                srgb=True
            else:
                require(length==4,"Wrong gamma tag.")
                gamma=struct.unpack(">I",data)[0]
            tags.add(tag)
        elif tag==b"IDAT":
            require(state in ("ancillary","data"),"Bad PNG chunk order.")
            state="data"
            stream.append(data)
        elif tag==b"IEND":
            require(state=="data" and length==0 and end==len(blob),"Bad PNG trailer.")
            state="end"
        else:
            raise ValueError("Unsupported PNG chunk; use the pinned fixture writer.")
        i=end
    require(state=="end","Missing PNG trailer.")
    require((gamma,srgb)==((45455,True) if color=="srgb" else (100000,None)),
            "Fixture PNG color metadata differs from the declared color space.")
    stride=width*channels
    expected=(stride+1)*height
    decoder=zlib.decompressobj()
    raw=decoder.decompress(b"".join(stream),expected+1)
    require(decoder.eof and not decoder.unused_data and not decoder.unconsumed_tail and len(raw)==expected,
            "Unexpected decoded PNG length or compressed trailer.")
    pixels=bytearray(stride*height)
    previous=bytes(stride)
    for y in range(height):
        offset=y*(stride+1)
        typ=raw[offset]
        require(0<=typ<=4,"Unknown PNG row filter.")
        row=bytearray(raw[offset+1:offset+1+stride])
        for x in range(stride):
            a=row[x-channels] if x>=channels else 0
            b=previous[x]
            c=previous[x-channels] if x>=channels else 0
            if typ:
                correction=a if typ==1 else b if typ==2 else (a+b)//2 if typ==3 else paeth(a,b,c)
                row[x]=(row[x]+correction)&255
        pixels[y*stride:(y+1)*stride]=row
        previous=row
    return bytes(pixels)


def fixture(path,capture):
    path=local(path)
    data,h=load(path)
    exact(data,("schema","generator","seed","width","height","mip_count","pixel_order","textures"),"fixture")
    require(data["schema"]==FIXTURE and data["generator"]=="vodka-ntc-fixture-integer-v1"
            and data["pixel_order"]=="top-left,row-major,tightly-packed" and data["mip_count"]==1,
            "Not the supported synthetic fixture manifest.")
    uint(data["mip_count"],"mip count",1,1)
    w=uint(data["width"],"width",4,256)
    hgt=uint(data["height"],"height",3,256)
    require(capture=="self-test" or (w==hgt and w in (32,64,128,256)),
            "Use the square size options of the published fixture generator.")
    uint(data["seed"],"fixture seed",0,(1<<32)-1)
    require(type(data["textures"]) is list and len(data["textures"])==len(PAIRS),"Expected all nine texture fixtures.")
    result={}
    seen=set()
    for item in data["textures"]:
        role=item["role"]
        key=(item["material"],role)
        require(key in PAIRS and key not in result,"Duplicate or unsupported fixture.")
        expected=ARTIFACT|{"material","role","width","height","channel_order","color_space","sample_type","pixel_sha256"}
        n=FOOTPRINT[role][0]
        color="srgb" if role=="base_color" else "linear"
        if role=="normal":
            expected|={"normal_space","normal_y","normal_z"}
            require((item["normal_space"],item["normal_y"],item["normal_z"])==("tangent","up","positive"),
                    "Unsupported normal-map convention.")
        exact(item,expected,"fixture entry")
        require((uint(item["width"],"fixture width"),uint(item["height"],"fixture height"),
                 item["channel_order"],item["color_space"],item["sample_type"])
                ==(w,hgt,"RGB" if n==3 else "R",color,"unorm8"),"Fixture dimensions or channels differ.")
        require(item["path"]==f"{key[0]}/{role}.png","Fixture path/name mismatch.")
        blob=safe_artifact(path.parent,item,seen)
        pixels=unpack_png(blob,w,hgt,n,color)
        require(digest(pixels)==sha(item["pixel_sha256"]),"Decoded fixture texels do not match manifest.")
        if role=="normal":
            require(all(z>=128 for z in pixels[2::3]),"Fixture violates +Z convention.")
        result[key]=dict(raw=pixels,png_bytes=len(blob))
    return dict(sha=h,width=w,height=hgt,seed=data["seed"],textures=result)


def make_contract(f,method,capture,conditions,n,warmup):
    require(method in METHODS and capture in ("self-test","captured"),"Unsupported method or evidence class.")
    uint(n,"repetitions",2 if capture=="self-test" else 3,60)
    uint(warmup,"warmup",1,10)
    return dict(schema=CONTRACT,capture=capture,fixture_sha256=f["sha"],method=method,
                route=ROUTE, source=dict(width=f["width"],height=f["height"],seed=f["seed"],mip=0,slice=0),
                repetitions=n,warmup=warmup,conditions_sha256=sha(conditions),
                workload=dict(sample_order="material-role-row-major-full-texels",
                              preparation="fresh-per-repetition-release-after-sample",
                              gpu_queue="direct",measurement_phases=list(PHASES),
                              memory_repetition=n+warmup-1))


def verify_contract(f,c):
    a=make_contract(f,c["method"],c["capture"],c["conditions_sha256"],c["repetitions"],c["warmup"])
    canonical=lambda v:json.dumps(v,sort_keys=True,separators=(",",":"),allow_nan=False)
    require(canonical(c)==canonical(a),"Unexpected contract, route, or source hash.")


def env(e, contract):
    exact(e,("api","adapter","driver","node","harness_sha256","platform","conditions_sha256"),"environment")
    gpu=contract["method"]==METHODS[1]
    require(e["api"]==("d3d12" if gpu else "host"),"GPU and host evidence cannot be relabelled.")
    require(e["conditions_sha256"]==contract["conditions_sha256"],"Condition receipt mismatch.")
    sha(e["harness_sha256"])
    for k in ("adapter","driver","platform"):
        text(e[k],TOKEN,k)
        if gpu:
            require(e[k] not in ("unknown","none","unspecified"),"Missing GPU capture identity.")
        if contract["capture"]=="captured":
            require(not e[k].lower().startswith(("synthetic-","fiction-","self-test")),
                    "Test-only identity cannot be labelled captured.")
    uint(e["node"],"adapter node",0,15)
    require(gpu or (e["node"]==0 and e["adapter"]=="none" and e["driver"]=="none"),
            "Host results do not carry a GPU identity.")


def srgb_linear(x):
    return x/12.92 if x<=.04045 else ((x+.055)/1.055)**2.4


def linear_srgb(x):
    return 12.92*x if x<=.0031308 else 1.055*x**(1/2.4)-.055


def vectors(raw,method,role):
    if method=="host-u8":
        convert=srgb_linear if role=="base_color" else lambda x:x
        return [convert(n/255) for n in raw]
    values=[v[0] for v in struct.iter_unpack("<f",raw)]
    require(all(math.isfinite(x) and 0<=x<=1 for x in values),"Readback contains invalid normalized floats.")
    return values


def source_samples(pixels,role):
    return pixels if role!="normal" else bytes(v for i,v in enumerate(pixels) if i%3!=2)


def check_reference(images, source, method):
    for key, raw in images.items():
        role=key[1]
        expect=source_samples(source[key]["raw"],role)
        if method=="host-u8":
            require(raw==expect,"Host reference pixels do not match source and channel layout.")
            continue
        vals=vectors(raw,method,role)
        if role=="base_color":
            # 0.5 code step on the encoded side, not 0.5 in linear light.
            require(all((v==p/255 if p in (0,255) else abs(linear_srgb(v)*255-p)<=.501)
                        for p,v in zip(expect,vals)),
                    "GPU reference type/sRGB conversion differs from source.")
        else:
            require(all(abs(v-p/255)<=2e-6 for p,v in zip(expect,vals)),
                    "GPU linear reference differs from source or channel layout.")


def nearest(xs,q):
    return xs[math.ceil(q*len(xs))-1]


def errors(values):
    xs=sorted(values)
    count=len(xs)
    mean=math.fsum(xs)/count
    mse=math.fsum(v*v for v in xs)/count
    return dict(samples=count,mae=mean,rmse=math.sqrt(mse),psnr_db=-10*math.log10(mse) if mse else None,
                p95=nearest(xs,.95),p99=nearest(xs,.99),maximum=xs[-1],exact_values=mse==0)


def normal(x,y):
    # Both arms use BC5-compatible reconstructed +Z. This is not a
    # statement of identity for the original Z column.
    x,y=2*x-1,2*y-1
    r=x*x+y*y
    if r>1:
        den=math.sqrt(r)
        return (x/den,y/den,0),True
    return (x,y,math.sqrt(1-r)),False


def angle(a,b):
    if a==b:
        return 0.0
    ax,ay,az=a
    bx,by,bz=b
    d=ax*bx+ay*by+az*bz
    cross=math.hypot(ay*bz-az*by,az*bx-ax*bz,ax*by-ay*bx)
    return math.degrees(math.atan2(cross,d))


def quality(images,reference,method):
    output=[]
    angle_max=0.0
    for key,raw in sorted(images.items()):
        role=key[1]
        size=FOOTPRINT[role][1]
        a,b=vectors(reference[key],method,role),vectors(raw,method,role)
        named=("R","G","B") if role=="base_color" else ("X_encoded","Y_encoded") if role=="normal" else ("R",)
        row=dict(material=key[0],role=role,mip=0,slice=0,
                 domain="linear-light" if role=="base_color" else "linear-unorm",
                 per_channel={name:errors(abs(x-y) for x,y in zip(a[i::size],b[i::size]))
                              for i,name in enumerate(named)})
        if role=="normal":
            angles=[]
            ref_clamps=decoded_clamps=0
            for i in range(0,len(a),2):
                av,ac=normal(*a[i:i+2])
                bv,bc=normal(*b[i:i+2])
                ref_clamps+=ac
                decoded_clamps+=bc
                angles.append(angle(av,bv))
            angles.sort()
            row["unit_normal_angle_degrees"]=dict(mean=statistics.fmean(angles),p95=nearest(angles,.95),
                p99=nearest(angles,.99),maximum=angles[-1],reference_clamped_xy=ref_clamps,decoded_clamped_xy=decoded_clamps)
            angle_max=max(angle_max,angles[-1])
        output.append(row)
    return dict(method=method,max_normal_error_degrees=angle_max,textures=output)


ENV_FIELDS=("arm","run_id","backend","contract_sha256","environment")


def readback(data, label, c):
    exact(data,("kind","queue","copy_fence","completed_fence","shader_sha256","srv_support1","row_layout"),
          "GPU readback receipt")
    require((data["kind"],data["queue"],data["row_layout"])
            ==("d3d12-srv-Load",c["workload"]["gpu_queue"],"tight-top-left"),
            "Readback method, layout or queue changed.")
    require(uint(data["completed_fence"],"readback completed fence",1)
            >=uint(data["copy_fence"],"readback copy fence",1),"Readback copy has not completed.")
    sha(data["shader_sha256"])
    formats=set(REFERENCE_SRV.values()) if label=="reference" else {FOOTPRINT[r][2] for r in ROLES}
    support=data["srv_support1"]
    exact(support,formats,"exact bound SRV format flags")
    require(all((uint(u,"D3D12 Support1",0,(1<<32)-1)&REQUIRED_SUPPORT1)==REQUIRED_SUPPORT1
                for u in support.values()),
            "Actual typed SRV lacks Texture2D or shader Load support; do not silently substitute SampleLevel.")
    return data


def binding(actual,arm):
    require(actual=={k:arm[k] for k in ENV_FIELDS},"Evidence belongs to another run or arm.")


def safe_json(root,ref,seen):
    exact(ref,ARTIFACT,"JSON receipt")
    return parse(safe_artifact(root,ref,seen,JSON_MAX))


def stats(xs):
    xs=sorted(xs)
    return dict(count=len(xs),median_ms=statistics.median(xs),mean_ms=statistics.fmean(xs),
                p95_ms=nearest(xs,.95),min_ms=xs[0],max_ms=xs[-1])


def times(data, arm, c):
    exact(data,("schema","binding","gpu","cpu"),"timing")
    require(data["schema"]=="vodka-ntc-timing-v1","Wrong timing schema.")
    binding(data["binding"],arm)
    require(data["gpu"] is not None or data["cpu"] is not None,"Empty timing receipt.")
    out={}
    for domain,clock in (("gpu","d3d12-queue-timestamp"),("cpu","qpc")):
        d=data[domain]
        if d is None:
            out[domain]=None
            continue
        keys={"clock","frequency_hz","rows"}
        if domain=="gpu":
            keys|={"queue","resolve_fence","completed_fence"}
        exact(d,keys,domain+" timing")
        require(d["clock"]==clock,"Wrong timing clock label.")
        if domain=="gpu":
            require(d["queue"]==c["workload"]["gpu_queue"] and
                    uint(d["completed_fence"],"completed fence",1)>=uint(d["resolve_fence"],"resolve fence",1),
                    "GPU query readback not complete on the declared queue.")
        freq=uint(d["frequency_hz"],"clock Hz",1,10**11)
        expected=[(i,p) for i in range(c["repetitions"]+c["warmup"]) for p in PHASES]
        rows=d["rows"]
        require(type(rows) is list and len(rows)==len(expected),"Missing or extra repetition.")
        ticks={p:[] for p in PHASES}
        spans={p:[] for p in PHASES}
        last=0
        for row,(i,p) in zip(rows,expected):
            exact(row,("rep","phase","begin_tick","end_tick"),"timing row")
            require((uint(row["rep"],"repetition"),row["phase"])==(i,p),"Unexpected phase/order.")
            start=uint(row["begin_tick"],"start tick")
            end=uint(row["end_tick"],"end tick")
            require(last<=start<end,"Overlapping, zero-length or reversed clock span.")
            last=end
            if i>=c["warmup"]:
                ticks[p].append(end-start)
                spans[p].append([start,end])
        out[domain]=dict(clock=clock,frequency_hz=freq,queue=d.get("queue"),
                         **{p:dict(stats([1000*x/freq for x in v]),duration_ticks=v,interval_ticks=spans[p]) for p,v in ticks.items()})
    return out


def segment_stats(values):
    if not values:
        return None
    return dict(sample_count=len(values),max_sampled_usage_bytes=max(u for u,b in values),
                min_sampled_budget_bytes=min(b for u,b in values),
                min_sampled_headroom_bytes=min(b-u for u,b in values),
                samples_over_budget=sum(u>b for u,b in values))


def memory(data,arm,c,clock):
    exact(data,("schema","binding","clock","frequency_hz","accounting","rep","snapshots"),"memory")
    require(data["schema"]=="vodka-ntc-memory-v1" and data["clock"]=="qpc"
            and data["accounting"]=="unique-committed-heaps","Unrecognized memory scope or clock.")
    binding(data["binding"],arm)
    hz=uint(data["frequency_hz"],"memory QPC frequency",1,10**11)
    rep=uint(data["rep"],"memory repetition")
    require(rep==c["workload"]["memory_repetition"],"Memory is not from the predeclared repetition.")
    bounds=None
    if clock:
        require(clock["frequency_hz"]==hz,"Memory and CPU QPC frequencies differ.")
        a,b=clock["prepare"]["interval_ticks"][-1]
        _,d=clock["sample"]["interval_ticks"][-1]
        bounds=((0,a),(a,b),(b,d),(d,LIMIT))
    raw=data["snapshots"]
    require(type(raw) is list and 4<=len(raw)<=1200,"Unreasonable memory sample count.")
    seen={}
    lasttime=-1
    lastphase=-1
    phase_counts=Counter()
    scopes={"local":[],"nonlocal":[]}
    all_rows=[]
    for row in raw:
        exact(row,("phase","tick","allocations","local","nonlocal"),"memory snapshot")
        t=uint(row["tick"],"memory timestamp")
        p=MEM_PHASES.index(row["phase"])
        require(lasttime<t and lastphase<=p<=lastphase+1,"Unordered or skipped memory phase.")
        require(bounds is None or bounds[p][0]<=t<=bounds[p][1],
                "Memory snapshot timestamp is outside its CPU QPC phase.")
        lasttime,lastphase=t,p
        phase_counts[row["phase"]]+=1
        cat=Counter(dict.fromkeys(CATEGORIES,0))
        heaps=Counter(dict.fromkeys(("default","upload","readback"),0))
        current=set()
        resident=resident_cache=resident_unknown=0
        records=row["allocations"]
        require(type(records) is list and len(records)<=512,"Too many or non-list committed heap rows.")
        for record in records:
            exact(record,("id","category","bytes","heap","residency"),"allocation")
            ident=text(record["id"],TOKEN,"allocation ID")
            category,heap,rest=record["category"],record["heap"],record["residency"]
            require(category in CATEGORIES and heap in heaps and rest in ("confirmed","not-resident","unknown"),
                    "Invalid allocation category or residency label.")
            require(rest!="confirmed" or heap=="default","No GPU residency claim on CPU-visible staging.")
            require(ident not in current,"Duplicate allocation ID in one snapshot.")
            current.add(ident)
            b=uint(record["bytes"],"committed allocation bytes",1)
            stable=(category,heap,b)
            require(seen.setdefault(ident,stable)==stable,"Allocation ID reused for different storage.")
            cat[category]+=b
            heaps[heap]+=b
            if rest=="confirmed":
                resident+=b
                resident_cache+=b if category=="texture-cache" else 0
            elif rest=="unknown" and heap=="default":
                resident_unknown+=b
        measured={}
        for scope in scopes:
            s=row[scope]
            measured[scope]=None
            if s is not None:
                exact(s,("usage_bytes","budget_bytes"),"DXGI "+scope)
                u,b=(uint(s[k],k) for k in ("usage_bytes","budget_bytes"))
                scopes[scope].append((u,b))
                measured[scope]=dict(usage_bytes=u,budget_bytes=b,headroom_bytes=b-u)
        all_rows.append(dict(phase=row["phase"],tick=t,total_committed_bytes=sum(cat.values()),
                         by_category_bytes=dict(cat),by_heap_bytes=dict(heaps),
                         reported_resident_default_heap_bytes=resident,reported_resident_cache_bytes=resident_cache,
                         default_heap_residency_unknown_bytes=resident_unknown,
                         local=measured["local"],nonlocal_dxgi=measured["nonlocal"]))
    require(set(phase_counts)==set(MEM_PHASES),"Missing lifecycle snapshot.")
    phases={}
    for p in MEM_PHASES:
        rows=[s for s in all_rows if s["phase"]==p]
        phases[p]=dict(samples=len(rows),max_sampled_allocation_bytes=max(s["total_committed_bytes"] for s in rows),
                       max_sampled_default_heap_bytes=max(s["by_heap_bytes"]["default"] for s in rows),
                       max_sampled_resident_cache_bytes=max(s["reported_resident_cache_bytes"] for s in rows),
                       max_allocated_by_category_bytes={c:max(s["by_category_bytes"][c] for s in rows)
                                                       for c in CATEGORIES})
    return dict(clock="qpc",frequency_hz=hz,snapshots=all_rows,
                accounting=data["accounting"],rep=rep,matched_cpu_qpc=bool(bounds),max_sampled_allocation_bytes=max(x["total_committed_bytes"] for x in all_rows),
                phase_summary=phases,local=segment_stats(scopes["local"]),nonlocal_dxgi=segment_stats(scopes["nonlocal"]),
                dxgi_full_coverage=all(len(s)==len(raw) for s in scopes.values()),
                notes=["Committed allocation counter includes staging/readback; it is not driver usage.",
                       "Residency is producer-reported, unknown bytes are separately visible.",
                       "DXGI local/nonlocal are process-wide; do not sum them with allocation or file bytes.",
                       "Per-category maxima can occur at different times; do not sum their maxima."])


def payload(rows, where, seen, label, backend, source):
    require(type(rows) is list and len(rows)<=60,"Too many or non-list payload descriptors.")
    bcn, ntc, extras={},{},[]
    totals=Counter()
    expect_bcn=backend in ("native-bcn","ntc-on-load-dp4a")
    expect_ntc=backend=="ntc-on-load-dp4a"
    for r in rows:
        exact(r,ARTIFACT|{"material","role","kind","format"},"payload")
        key=(r["material"],r["role"])
        kind=r["kind"]
        n=uint(r["size_bytes"],"payload bytes",1,FILE_MAX)
        if kind=="bc-blocks":
            require(expect_bcn and key in PAIRS and key not in bcn,"Unexpected or repeated BCn payload.")
            _,_,fmt,bs=FOOTPRINT[key[1]]
            need=((source["width"]+3)//4)*((source["height"]+3)//4)*bs
            require(r["format"]==fmt and n==need,"BCn format or tight block byte count mismatch.")
            bcn[key]=sha(r["sha256"])
        elif kind=="ntc-container":
            require(expect_ntc and key[0] in MATERIALS and key[1] is None and key[0] not in ntc
                    and r["format"]=="opaque","Unexpected or duplicated NTC container.")
            ntc[key[0]]=sha(r["sha256"])
        elif kind=="sidecar":
            require((key[0] is None or key[0] in MATERIALS) and key[1] is None and r["format"]=="opaque",
                    "Unexpected sidecar scope.")
            extras.append((key[0] or "",sha(r["sha256"]),n))
        else:
            raise ValueError("Unsupported payload kind.")
        safe_artifact(where,r,seen)
        totals[kind]+=n
    require(set(bcn)==(PAIRS if expect_bcn else set()) and set(ntc)==(set(MATERIALS) if expect_ntc else set()),
            "Incomplete payload closure: mandatory textures are missing.")
    reference_bytes=sum(r["png_bytes"] for r in source["textures"].values()) if label=="reference" else 0
    input_bytes=(totals["ntc-container"] if expect_ntc else totals["bc-blocks"])+totals["sidecar"]+reference_bytes
    return dict(reference_png_bytes=reference_bytes,raw_bcn_block_bytes=totals["bc-blocks"],
                encoded_ntc_container_bytes=totals["ntc-container"],input_sidecar_bytes=totals["sidecar"],
                declared_input_package_bytes=input_bytes,
                note="File payloads only. NTC's decoded BCn file bytes are not additional NTC input or measured VRAM."), (bcn,sorted(extras))


def arm(path,label,c,h,source):
    parent=local(path)
    where=parent.parent
    data,_=load(parent)
    exact(data,("schema","run_id","arm","backend","status","contract_sha256","environment",
                "sdk","images","payloads","payload_complete","timing","memory","readback"),"arm")
    require(data["schema"]==ARM and data["arm"]==label and data["contract_sha256"]==h,"Wrong arm or contract receipt.")
    text(data["run_id"],TOKEN,"run ID")
    require(type(data["payload_complete"]) is bool,"Package completeness not explicitly declared.")
    env(data["environment"],c)
    status,backend=data["status"],data["backend"]
    modes={"reference":"reference","bcn":"native-bcn","ntc":"ntc-on-load-dp4a"}
    fallback=label=="ntc" and status=="fallback" and backend=="native-bcn"
    require(fallback or (status=="completed" and backend==modes[label]),"Unexpected mode or fallback.")
    sd=data["sdk"]
    if label=="ntc":
        exact(sd,("release","revision","package_sha256"),"NTC SDK pin")
        require(sd["release"]=="0.10.1-beta","SDK version not covered by this lab contract.")
        require(sd["revision"]==SDK_REVISION,"Unexpected pinned SDK revision.")
        sha(sd["package_sha256"])
        if c["capture"]=="captured" and c["method"]==METHODS[1]:
            require(sd["package_sha256"]==SDK_WINDOWS_SHA256,"Not the pinned official Windows SDK package.")
    else:
        require(sd is None,"Reference and BCn are controls, not NTC runs.")
    gpu=c["method"]==METHODS[1]
    if gpu:
        readback(data["readback"],label,c)
    else:
        require(all(data[k] is None for k in ("readback","memory","timing")),
                "Host result cannot claim D3D12 readback, VRAM or timing.")
    raw=data["images"]
    require(type(raw) is list and len(raw)==len(PAIRS),"Image output set incomplete.")
    w,hgt=source["width"],source["height"]
    seen=set()
    images={}
    for r in raw:
        exact(r,ARTIFACT|{"material","role","mip","slice","width","height","channels","encoding"},"image")
        key=(r["material"],r["role"])
        require(key in PAIRS and key not in images,"Unexpected material or duplicate role.")
        n=FOOTPRINT[key[1]][1]
        expect=(0,0,w,hgt,n)
        actual=tuple(uint(r[k],k) for k in ("mip","slice","width","height","channels"))
        require(actual==expect and r["encoding"]==c["method"],"Mismatched texture, mip, slice, or encoding.")
        size=w*hgt*n*(4 if gpu else 1)
        require(r["size_bytes"]==size,"Readback not a tightly packed full image.")
        image=safe_artifact(where,r,seen,size)
        if gpu:
            vectors(image,c["method"],key[1]) # reject NaN/Inf/out-of-range up front
        images[key]=image
    p,identity=payload(data["payloads"],where,seen,label,backend,source)
    tim=times(safe_json(where,data["timing"],seen),data,c) if data["timing"] is not None else None
    mem=memory(safe_json(where,data["memory"],seen),data,c,tim["cpu"] if tim else None
               ) if data["memory"] is not None else None
    return data,images,identity,dict(status=status,backend=backend,payload=p,timing=tim,memory=mem,
                  declared_complete_payload=data["payload_complete"],
                  reported_readback=data["readback"],
                  measurement_values_are_fictional=c["capture"]=="self-test",
                  sdk=data["sdk"])


def timings_compatible(reports):
    for clock in ("cpu","gpu"):
        labels={(tim[clock]["clock"],tim[clock]["frequency_hz"],tim[clock]["queue"])
                for r in reports if (tim:=r["timing"]) and tim[clock]}
        require(len(labels)<=1,"Timing clock labels, Hz, or queue changed across arms.")
    qpc={report["memory"]["frequency_hz"] for report in reports if report["memory"]}
    require(len(qpc)<=1,"Memory QPC frequency changed across arms.")
    for scope in ("local","nonlocal_dxgi"):
        presence={m[scope] is not None for r in reports if (m:=r["memory"])}
        require(len(presence)<=1,"DXGI memory segment scope changed across arms.")


def comparison(arg):
    c,ch=load(arg.contract)
    src=fixture(arg.fixtures,c["capture"])
    verify_contract(src,c)
    states={}
    images={}
    reports={}
    identities={}
    for label in ("reference","bcn","ntc"):
        value=getattr(arg,label)
        if value is not None:
            states[label],images[label],identities[label],reports[label]=arm(value,label,c,ch,src)
    method=c["method"]
    check_reference(images["reference"],src["textures"],method)
    require(all(a["environment"]==states["reference"]["environment"] for a in states.values()),
            "Adapter, driver, runtime, harness or condition labels differ.")
    require(len({x["run_id"] for x in states.values()})==len(states),"Run ID reused.")
    timings_compatible(reports.values())
    if method==METHODS[1]:
        require(len({x["readback"]["shader_sha256"] for x in states.values()})==1,
                "Point-load shader changed across arms.")
    fallback="ntc" in states and states["ntc"]["status"]=="fallback"
    if fallback:
        require(identities["ntc"]==identities["bcn"] and images["ntc"]==images["bcn"],
                "Reported BCn fallback changed baseline package bytes or decoded texels.")
    for name in sorted(reports):
        reports[name]["quality"]=quality(images[name],images["reference"],method)
    gpu=method==METHODS[1]
    real=c["capture"]=="captured" and gpu
    reasons=[]
    if not real:
        reasons.append("no_captured_gpu_experiment")
    if "ntc" not in reports:
        reasons.append("no_ntc_arm")
    if fallback:
        reasons.append("ntc_fell_back_to_bcn")
    if any(not r["declared_complete_payload"] for r in reports.values()):
        reasons.append("package_scope_unconfirmed")
    if any(not (r["timing"] and r["timing"]["cpu"] and r["timing"]["gpu"])
           for r in reports.values()):
        reasons.append("missing_cpu_or_gpu_intervals")
    if any(not (r["memory"] and r["memory"]["dxgi_full_coverage"] and r["memory"]["matched_cpu_qpc"]) for r in reports.values()):
        reasons.append("incomplete_allocation_or_dxgi_samples")
    compare_ntc=None
    if "ntc" in reports and not fallback:
        b,n=(reports[x] for x in ("bcn","ntc"))
        bc_bytes=b["payload"]["declared_input_package_bytes"]
        ntc_bytes=n["payload"]["declared_input_package_bytes"]
        payload_complete=b["declared_complete_payload"] and n["declared_complete_payload"]
        eligible=real and not reasons
        deltas=None
        memory_delta=None
        if eligible:
            deltas={kind:{p:b["timing"][kind][p]["mean_ms"]-n["timing"][kind][p]["mean_ms"]
                          for p in PHASES} for kind in ("cpu","gpu")}
            memory_delta=b["memory"]["max_sampled_allocation_bytes"]-n["memory"]["max_sampled_allocation_bytes"]
        compare_ntc=dict(opaque_vs_bcn_input_byte_delta=(bc_bytes-ntc_bytes) if payload_complete else None,
                         bcn_package_divided_by_ntc_package=(bc_bytes/ntc_bytes) if payload_complete else None,
                         measured_memory_delta_bytes=memory_delta,captured_timing_mean_ms_delta=deltas,
                         ntc_minus_bcn_worst_normal_degrees=n["quality"]["max_normal_error_degrees"]
                             -b["quality"]["max_normal_error_degrees"],
                         sign="Byte/time deltas: BCn minus NTC. Error delta: NTC minus BCn, positive is worse.",
                         memory_scope="Sampled peak committed allocations across full harness; not DXGI budget or whole-card VRAM.")
    return dict(schema="vodka-ntc-lab-report-v1",provenance=c["capture"],contract_sha256=ch,fixture_sha256=src["sha"],
                route=c["route"],method=method,synthetic_textures_only=True,hardware_validated=False,
                hardware_evidence_reported=real,arm_reports=reports,ntc_baseline_comparison=compare_ntc,
                missing_controls=reasons,artifact_comparison_ready=not reasons,
                limitations=[
                    "An offline file check cannot authenticate a GPU, codec, timestamps, allocation provenance or actual driver behavior.",
                    "Self-test values are fabricated by the tests. No comparison with real hardware is permitted.",
                    "Captured means declared exporter evidence, not independent hardware verification.",
                    "Base mip, no array slices, alpha, HDR, signed BC, moved/streamed mips, shader changes or gameplay.",
                    "Quality compares point-loaded or host-decoded texels per channel. Not perceived quality or temporal stability.",
                    "Memory samples are not a complete peak guarantee; payload, committed buffers and DXGI usage are separate scopes.",
                    "Timing phase means use matching homogeneous clocks and an identical warmup/repetition policy. No CPU+GPU or cross-queue sum.",
                    "Numerical comparison does not imply compression quality, performance, fitness for game integration or V8 readiness."
                ])


def output(obj,out):
    content=json.dumps(obj,ensure_ascii=True,indent=2,sort_keys=True,allow_nan=False)+"\n"
    if out:
        local(out.parent,True)
        require(not out.exists() and not out.is_symlink(),"Use a fresh output file.")
        if os.name=="nt":
            require(":" not in out.name and not out.name.endswith("."),"Invalid Windows output name.")
        with out.open("x",encoding="utf-8",newline="\n") as f:
            f.write(content)
    else:
        print(content,end="")


def main(argv=None):
    cli=argparse.ArgumentParser(description=__doc__,allow_abbrev=False)
    sub=cli.add_subparsers(dest="action",required=True)
    for action in ("contract","compare"):
        p=sub.add_parser(action,allow_abbrev=False)
        p.add_argument("--fixtures",type=Path,required=True,help="Pinned synthetic fixture manifest.json")
        p.add_argument("--out",type=Path,help="New output JSON (stdout by default)")
        if action=="contract":
            p.add_argument("--capture",choices=("self-test","captured"),required=True,
                           help="Self-test = fabricated measurement artifacts; captured = honest export only")
            p.add_argument("--method",choices=METHODS,required=True)
            p.add_argument("--conditions",type=Path,required=True,help="Closed predeclared conditions/thresholds text, hashed only")
            p.add_argument("--repetitions",type=int,default=5)
            p.add_argument("--warmup",type=int,default=1)
        else:
            for label in ("reference","bcn","ntc"):
                p.add_argument("--"+label,type=Path,required=label!="ntc",help="Completed arm.json")
            p.add_argument("--contract",type=Path,required=True)
            p.add_argument("--require-complete",action="store_true",help="Exit 3 without all captured GPU evidence; not attestation")
    a=cli.parse_args(argv)
    try:
        if a.action=="contract":
            f=fixture(a.fixtures,a.capture)
            c=make_contract(f,a.method,a.capture,digest(read(a.conditions,JSON_MAX)),a.repetitions,a.warmup)
            output(c,a.out)
            return 0
        report=comparison(a)
        output(report,a.out)
        return 3 if a.require_complete and report["missing_controls"] else 0
    except (OSError,ValueError,TypeError,KeyError,AttributeError,ArithmeticError,
            RecursionError,struct.error,zlib.error) as err:
        print("ntc_bench:",str(err),file=sys.stderr)
        return 2


if __name__=="__main__":
    sys.exit(main())

