# Absidian v0.0.8 Alpha: engine source delta (BCn only)
This is a standalone **source patch**, not a complete source distribution, engine binary, game, or installer. It depends on the public VODKA/larp-derived source at the exact base below. Patches cover only reviewed Rust and Cargo changes. No executables, SDKs, shaders, game data, private records, or Git history are included.
 
## Scope
GPU fence/retirement safeguards, frame-generation/NR fence validation, GPU residency and telemetry changes, a conservative disabled texture-publication seam, and an opt-in guard against engine-initiated NVIDIA profile changes. No working NTC provider or texture cache v2; it stays on original BCn. The source delta does not imply game launch, compatible graphics settings, or FPS measurements.

## Reconstruct exactly
Use a clean checkout of the [real Absidian fork](https://github.com/Stervakim/Absidian), detached at the public [v7-r1-source commit](https://github.com/Stervakim/Absidian/commit/3083639e18f00c75bcfc79bf45232500c8504c12). Check SHA256SUMS.
1. Run `git apply --index --check 0001-absidian-alpha-engine-owned-bcn.patch`.
2. Run `git apply --index 0001-absidian-alpha-engine-owned-bcn.patch`.
3. Compare `git write-tree` to RESULT-TREE; use MANIFEST.json for per-file SHA-256. No build or execution is implied.

## Before any engine binary release
This patch alone is not the binary's Corresponding Source. The exact build must have auditable complete source, scripts, lockfiles, upstream notices and release instructions under the [GPLv3](https://www.gnu.org/licenses/gpl-3.0.html). Check inherited replacement-shader sources/sidecars and the embedded BCPack tables individually; the patch does not vouch for their origin or license. Do not bundle third-party SDK/runtime binaries or add unverified game data. Build from a clean approved configuration, suppress automatic driver/profile changes, statically scan for private paths, and verify exact binary/source pairing. Keep the existing launcher-only Alpha and private lab diagnostics separate.
 
VODKA by skuza, larp and contributor credits remain with the base. This delta follows GPL-3.0-or-later; see LICENSE. No endorsement by NVIDIA, Microsoft or the game publisher.
