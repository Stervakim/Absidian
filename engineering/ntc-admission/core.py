"""Vendor-neutral, synthetic admission model; not a renderer or an authenticator."""
from dataclasses import dataclass, replace
from enum import Enum
import re

MAX_FENCE=(1 << 64)-2  # all-ones device removed sentinel is never completion
MAX_ROWS=128
MAX_TILES=512

class Mode(Enum):
    NONE='no_valid_original'
    BCN='exact_original'
    SAMPLE='sample_lab_only'
    FEEDBACK='feedback_lab_only'

@dataclass(frozen=True)
class Binding:
    asset: str
    payload: str
    shader: str
    layout: str
    sampler: str
    device: str
    driver: str
    epoch: int
    formats: tuple
    lod: tuple

@dataclass(frozen=True, eq=False)
class Original:
    binding: Binding
    handle: object

@dataclass(frozen=True)
class Policy:
    mode: Mode
    binding: Binding
    original: Original
    policy_digest: str
    min_saving: int
    min_headroom: int
    max_age: int
    pass_limits: tuple
    quality_limits: tuple

@dataclass(frozen=True)
class Tile:
    role: str
    mip: int
    x: int
    y: int

@dataclass(frozen=True)
class TileProof:
    tile: Tile
    snapshot: object
    fence: object
    ready: int

@dataclass(frozen=True)
class Live:
    binding: Binding
    original: Original | None
    fence: object
    completed: int
    now: int
    headroom: int
    capable: bool
    memory_ok: bool
    killed: bool
    footprint: tuple=()
    snapshot: object=None
    approved_policy: Policy | None=None

@dataclass(frozen=True)
class Receipt:
    policy: Policy
    capture_digest: str
    fence: object
    ready: int
    captured: int
    expires: int
    base_p99_us: int
    fg: bool
    base_frames: bool
    closed: bool
    baseline_bytes: int
    candidate_bytes: int
    peak_bytes: int
    reserved_headroom: int
    pass_times: tuple
    quality: tuple
    tiles: tuple=()

@dataclass(frozen=True)
class Decision:
    route: Mode
    original: Original | None
    reason: str

def uint(x, lower=0, upper=MAX_FENCE):
    return type(x) is int and lower<=x<=upper

def token(x):
    return type(x) is str and 0<len(x)<=64 and re.fullmatch(r'[A-Za-z0-9_-]+',x) is not None

def digest(x):
    return type(x) is str and len(x)==64 and re.fullmatch(r'[0-9a-f]{64}',x) is not None and x!='0'*64

def binding(b):
    if type(b) is not Binding or not all(digest(x) for x in
            (b.asset,b.payload,b.shader,b.layout,b.sampler,b.device,b.driver)) or not uint(b.epoch,1):
        return False
    if type(b.formats) is not tuple or not 1<=len(b.formats)<=16:
        return False
    roles=set()
    for row in b.formats:
        if type(row) is not tuple or len(row)!=2:
            return False
        role,fmt=row
        if not token(role) or not token(fmt) or not re.fullmatch(r'BC[1-7]_[A-Z0-9_]+',fmt) or role in roles:
            return False
        roles.add(role)
    return (type(b.lod) is tuple and len(b.lod)==2 and uint(b.lod[0],0,15)
            and uint(b.lod[1],b.lod[0],15))

def rows(values, columns):
    if type(values) is not tuple or not 1<=len(values)<=MAX_ROWS:
        return None
    out={}
    for row in values:
        if (type(row) is not tuple or len(row)!=columns+1 or not all(token(k) for k in row[:-1])
                or not uint(row[-1]) or row[:-1] in out):
            return None
        out[row[:-1]]=row[-1]
    return out

def satisfies(limits, values, keys):
    a,b=rows(limits,keys),rows(values,keys)
    return a is not None and b is not None and a.keys()==b.keys() and all(b[k]<=v for k,v in a.items())

def tile_valid(t, roles, lod):
    return (type(t) is Tile and token(t.role) and t.role in roles and
            uint(t.mip,*lod) and uint(t.x,0,65535) and uint(t.y,0,65535))

def complete_feedback(l, r, roles):
    if (l.snapshot is None or type(l.footprint) is not tuple or not 1<=len(l.footprint)<=MAX_TILES
            or type(r.tiles) is not tuple or not 1<=len(r.tiles)<=MAX_TILES):
        return False
    needed=set()
    for t in l.footprint:
        if not tile_valid(t,roles,l.binding.lod):
            return False
        for level in range(t.mip,l.binding.lod[1]+1):
            step=level-t.mip
            needed.add(Tile(t.role,level,t.x>>step,t.y>>step))
            if len(needed)>MAX_TILES:
                return False
    if {t.role for t in needed}!=roles:
        return False
    seen=set()
    for proof in r.tiles:
        if (type(proof) is not TileProof or proof.snapshot is not l.snapshot or proof.fence is not l.fence
                or not uint(proof.ready,1,l.completed) or not tile_valid(proof.tile,roles,l.binding.lod)
                or proof.tile not in needed or proof.tile in seen):
            return False
        seen.add(proof.tile)
    return seen==needed

def decide(l, r=None):
    if type(l) is not Live or type(l.original) is not Original or l.original.handle is None or not binding(l.original.binding):
        return Decision(Mode.NONE,None,'original_unavailable')
    def fallback(why):
        return Decision(Mode.BCN,l.original,why)
    if not binding(l.binding) or replace(l.original.binding,payload=l.binding.payload)!=l.binding:
        return Decision(Mode.NONE,None,'original_binding_not_current')
    if l.killed is not False or l.capable is not True or l.memory_ok is not True:
        return fallback('live_health')
    if type(r) is not Receipt or type(r.policy) is not Policy:
        return fallback('no_receipt')
    p=r.policy
    if p is not l.approved_policy:
        return fallback("unapproved_policy")
    if (p.mode not in (Mode.SAMPLE,Mode.FEEDBACK) or not binding(p.binding) or p.binding!=l.binding
            or p.original is not l.original or not digest(p.policy_digest) or not digest(r.capture_digest)):
        return fallback('identity')
    if (l.fence is None or l.fence is not r.fence or not uint(l.completed) or not uint(r.ready,1,l.completed)
            or not uint(l.now) or not uint(r.captured,0,l.now) or not uint(r.expires,l.now+1)
            or not uint(p.max_age,1) or l.now-r.captured>p.max_age):
        return fallback('stale_or_unready')
    if (r.fg is not False or r.base_frames is not True or not uint(r.base_p99_us,1,33300)
            or not satisfies(p.pass_limits,r.pass_times,1)):
        return fallback('performance')
    roles={role for role,_ in l.binding.formats}
    quality=rows(p.quality_limits,2)
    if (quality is None or {role for role,_ in quality}!=roles
            or not satisfies(p.quality_limits,r.quality,2)):
        return fallback('quality')
    if (r.closed is not True or not all(uint(v,1) for v in (p.min_saving,p.min_headroom,r.baseline_bytes,r.candidate_bytes))
            or not all(uint(v) for v in (r.peak_bytes,r.reserved_headroom,l.headroom))
            or r.baseline_bytes-r.candidate_bytes<p.min_saving
            or r.reserved_headroom<p.min_headroom
            or l.headroom-r.peak_bytes<max(p.min_headroom,r.reserved_headroom)):
        return fallback('memory')
    if p.mode is Mode.FEEDBACK and not complete_feedback(l,r,roles):
        return fallback('incoherent_footprint')
    if p.mode is Mode.SAMPLE and r.tiles!=():
        return fallback('wrong_route_evidence')
    return Decision(p.mode,l.original,'synthetic_model_only')
