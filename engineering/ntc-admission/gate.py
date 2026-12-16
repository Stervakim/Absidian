"""Strict wrapper for detached v1 decision logic. No runtime or authentication."""
from dataclasses import dataclass
from core import (Binding, Original, Live, Receipt, Policy, Tile, TileProof,
                  Mode, Decision, uint, binding, decide, MAX_TILES)

@dataclass(frozen=True)
class Role:
    name: str
    format: str
    swizzle: str
    transfer: str
    semantic: str

ALLOWED=frozenset((
    Role('base_color','BC7_UNORM_SRGB','RGB','srgb','opaque'),
    Role('normal','BC5_UNORM','RG','linear','tangent+Y/+Z'),
    Role('roughness','BC4_UNORM','R','linear','scalar'),
))
FORMATS=frozenset((r.name,r.format) for r in ALLOWED)

@dataclass(frozen=True)
class Manifest:
    binding: Binding
    roles: tuple
    grids: tuple                  # exact verified logical tile grid per mip
    packed: bool
    required: tuple               # independent complete sampler taps/halo

@dataclass(frozen=True, eq=False)
class Attestation:
    issuer: object                # owned by caller, never chosen from receipt
    snapshot: object
    fence: object
    receipt: Receipt             # immutable object vetted by trusted lookup
    manifest: Manifest
    closed_measured_medians: bool # issuer vouches for full ledger and capture

def typed(b):
    return binding(b) and all(x in FORMATS for x in b.formats)

def geometry(l, m, mode):
    if (type(m) is not Manifest or not typed(m.binding) or m.binding!=l.binding or
        m.packed is not False or type(m.roles) is not tuple or len(m.roles)!=len(m.binding.formats)):
        return False
    for role,(name,fmt) in zip(m.roles,m.binding.formats):
        if (type(role) is not Role or not all(type(v) is str for v in
             (role.name,role.format,role.swizzle,role.transfer,role.semantic))
            or role.name!=name or role.format!=fmt or role not in ALLOWED):
            return False
    if type(m.grids) is not tuple or len(m.grids)!=m.binding.lod[1]+1:
        return False
    previous=None
    for dims in m.grids:
        if type(dims) is not tuple or len(dims)!=2 or not all(uint(n,1,65536) for n in dims):
            return False
        if previous is not None and dims!=tuple((n+1)//2 for n in previous):
            return False
        previous=dims
    if mode is Mode.SAMPLE:
        return type(l.footprint) is tuple and type(m.required) is tuple and not l.footprint and not m.required
    if mode is not Mode.FEEDBACK:
        return False
    sets=[]
    roles={r.name for r in m.roles}
    for foot in (l.footprint,m.required):
        if type(foot) is not tuple or not 1<=len(foot)<=MAX_TILES:
            return False
        unique=set()
        for t in foot:
            if (type(t) is not Tile or type(t.role) is not str or t.role not in roles
                or not uint(t.mip,*m.binding.lod) or not uint(t.x,0,m.grids[t.mip][0]-1)
                or not uint(t.y,0,m.grids[t.mip][1]-1) or t in unique):
                return False
            unique.add(t)
        sets.append(unique)
    return sets[0]==sets[1]

def decide_checked(l, r, issuer, lookup):
    """lookup() takes no untrusted receipt; caller binds it to trusted context."""
    if (type(l) is not Live or type(l.original) is not Original or
        not typed(l.original.binding)):
        return Decision(Mode.NONE,None,'original_not_typed')
    safe=decide(l,None)
    if safe.route is Mode.NONE:
        return safe
    def hold(reason):
        return Decision(Mode.BCN,safe.original,reason)
    if not typed(l.binding) or safe.reason=='live_health' or type(r) is not Receipt or issuer is None:
        return hold('not_ready')
    if l.snapshot is None or l.fence is None or not callable(lookup):
        return hold('no_trusted_scope')
    try:
        a=lookup()
    except Exception:
        return hold('verifier_failed')
    if (type(a) is not Attestation or a.issuer is not issuer or a.receipt is not r or
        a.snapshot is not l.snapshot or a.fence is not l.fence or
        a.closed_measured_medians is not True or type(r.policy) is not Policy):
        return hold('unattested')
    if not geometry(l,a.manifest,r.policy.mode):
        return hold('geometry_or_sampler_scope')
    if (not uint(r.baseline_bytes,1) or not uint(r.candidate_bytes,1)
        or not uint(r.peak_bytes,r.candidate_bytes) or r.closed is not True):
        return hold('incoherent_memory')
    return decide(l,r)
