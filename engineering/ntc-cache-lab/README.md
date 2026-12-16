# Immutable V8 NTC cache core (lab only)

The caller chooses a private, local **V8** directory, independent of V7 and
ordinary shader/PSO caches. Initialize its new `ntc-cache` subdirectory
explicitly, once. An existing unmarked directory is never adopted. Only the
caller-selected synthetic fixture manifest and pinned tools may participate.
This module launches nothing, does not download tools, does not read the
fallback resource, and never enables a runtime texture route.

```python
from ntc_cache import CacheTrust, initialize_ntc_cache, prepare_ntc_cache

# Here trust is a CacheTrust instantiated with independently reviewed absolute
# cli/bridge/fixture_generator paths, four approved SHA-256 values, vendor SDK
# tag and commit. device comes from the approved bridge preflight.
root = v8_private_dir / "ntc-cache"
initialize_ntc_cache(root)  # Only on explicit first setup, not on Play.
result = prepare_ntc_cache(
    root, fixture_dir,
    trust=trust, device=device, bits_per_pixel=8, runner=approved_bridge_runner,
    original=original_absolute_path, event=optional_journal_adapter)
```

- Key material: pinned fixture manifest bytes (and verification of all nine PNGs
  listed in it), tool binary digest, SDK tag and whole tools commit, exact
  backend/device metadata, mode, integer bpp 1–20 and recipe with the bridge
  and generator hashes, stable training seed and base mip. `cache_identity`
  and `cache_key` are deterministic pure helpers. This is a cache identity,
  not a renderer performance or device-certification claim.
- `runner(fresh_absent_out, identity)` is **a trusted in-process adapter** for
  the reviewed bridge, synchronously invoked on misses only. It must use the
  actual pinned files, exact settings and selected CUDA device, pass a bounded
  timeout and raise on errors. It may read the fixture but cannot substitute
  the original, copy a precooked receipt, or let partial media appear valid.
  Runner is passed a copy of the canonical key material. The bridge owns
  vendor execution, process controls and fresh separate encode/describe/decode
  verification. This core rechecks tooling/fixture hashes immediately after the
  worker, output inventory and readback fingerprints, normalized PNG headers
  and recorded exact worker exits. The genuine route requires a genuine bridge
  receipt with external CUDA provenance; no raw vendor logs or paths persist.
- Entry: `ntc-cache/<key>/entry.json` plus exactly three named `.ntc` files.
  Same-root private stage then no-replace atomic directory publication
  ([Windows source rename](https://docs.python.org/3/library/os.html#os.rename);
  [Linux RENAME_NOREPLACE](https://man7.org/linux/man-pages/man2/rename.2.html)).
  A concurrent valid winner is a verified hit. Even an empty existing entry
  cannot be replaced. No following symlinks, junctions/reparse points, or
  hardlinked payload aliases; local ordinary paths only. A partially written
  or interrupted stage is not a cache entry and is never reused. NTC payload
  byte counts and SHA-256 are checked on **every** accepted hit. Bad entries
  remain unchanged for inspection. Decoded PNGs are verified but not retained.
- Result: `route="ntc"` with `status="built"|"hit"` and validated entry, or
  `route="original"`, `status="fallback"`, `entry=None`, original absolute path
  and a fixed reason code. A malformed original path is a caller contract
  error, not permission to search for another source. Test invocation must use
  a distinct `namespace="test"` marker in another temporary root and the
  bridge's explicitly fake mode. This returns `route="mock"` and
  `.mock.ntc` names, never `route="ntc"`. Genuine preparation is Windows-only.
- Optional journal callback `event(stage,outcome,code=...)` uses only fixed
  enum values, emits `finish` once for a completed invocation and never
  includes input, fallback or executable paths. It is best effort, independent
  of the immutable data proof: sink exceptions warn once and set
  `result.journal_warning`. The app maps these fixed codes to its own journal
  enum and may add audited per-worker phase events itself.

The caller must supply independently approved digests and choose a private
directory with suitable Windows ACLs. This is not a hostile shared-directory
sandbox: an administrator or arbitrary code under the same owner can change
local data or forge a receipt. A cache entry is not an attestation of real
hardware timing. This prototype neither replaces any game texture nor
modifies a driver, runtime, installation, or V7.

Run `python3 -B -m unittest -v` in this directory. The suite uses fake
bitstreams under a marked temporary test root. Linux tests exercise actual
no-replace publication; Windows/CUDA/vendor execution requires a separately
authorized verified host and is not implied by these tests.
