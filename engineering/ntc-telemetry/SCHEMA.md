# NTC laboratory evidence contract v1

This is an interchange format for a future, independently reviewed hardware harness. The repository provides **no exporter that measures GPU time**, codec, RTXNTC binary, DirectX installation, or game integration. The unit test harness writes deliberately fabricated receipts under `--capture self-test`, in temporary directories only. Do not copy fictional values under a captured contract.

## Conditions and contract

1. Use the public synthetic generator fixture manifest and all its nine PNGs. Squared size 32, 64, 128, or 256; three materials (checker, gradient, seeded_edges), all fixed size/seed and the same top-left row order. Base color RGB8 sRGB, normal RGB8 with tangent-space +Y up, +Z positive, roughness R8 linear. The comparator hashes PNG files, checks PNG CRCs and metadata, decodes scanlines, and checks raw pixel hashes.
2. Before capture, write a local conditions file. Record adapter, OS build, driver and runtime, shader/helper hashes, thresholds for NTC quality **relative to BCn**, payload savings, steady and peak memory, worst available budget and decode/point probe costs. Specify the BCn encoder/version/flags, NTC training/packaging parameters, clocks/other workloads, and canary failure policy. Do not put user data, private paths or credentials in the fixtures. `contract` records only the content digest of this file; it does not interpret the thresholds, certify them, or prove that conditions were held.
3. Run `ntc_bench.py contract` with predeclared capture class, method, and warmup/repetition policy. The generated JSON is exactly one supported route: full 2D textures, mip **0**, slice **0**; integer texel coordinates; row-major y/x with top-left origin; material order checker, gradient, seeded_edges; role order base_color, normal, roughness. No resizing, resampling, other slice, alpha, HDR, signed BC, extra normal blend, mips, feedback, or gameplay. This single mode is not suitable for streaming comparisons. One shared readback shader across arms.
4. In each repetition use fresh experimental resources, prepare, point-load every texel, release before the next repetition. Source package already in CPU memory before starting the timed preparation; do not time offline BCn encoding, NTC training, disk loading, preflight, or UI. `prepare` includes the upload and GPU work needed to make the arm's tested textures usable, including NTC decompression/transcode where applicable. `sample` is the same full-texel probe dispatch for all arms; any debugging readout is outside that interval and behind a fence. The harness must enforce these boundaries, synchronize lifecycle transitions, and retain every declared repetition. Horizontal and vertical texture routing must not change.
5. The GPU mode has one D3D12 **direct** queue for both phases. If the chosen device cannot support the typed SRV and HLSL `Load` for every required format, STOP. A different technique (e.g. `SampleLevel`, asynchronous queue, NTC on sample, BC3/BC7 normal, WARP, driver change) needs a separate experiment, not the same contract with changed labels.

## Files and identity

All referenced artifacts are ordinary local files rooted next to their receiving JSON. Every artifact has exactly `path`, `sha256`, and `size_bytes`, plus any metadata fields defined below. Paths are safe bounded relative POSIX names such as `checker/base_color.rb`; no backslashes, absolute paths, reparse points, traversal, or duplicates. SHA-256 is lowercase hex. The two track scopes are self-test code behavior and producer-declared captured evidence; neither is hardware attestation. Capture receipts are written only after all referenced files are closed. Runtime identities are tokens `[A-Za-z0-9._:+-]{1,120}`; use labels rather than Windows paths.

### Arm JSON

Fields (all required, nullable where specified):

| Field | Type / invariant |
|---|---|
| `schema` | `vodka-ntc-lab-arm-v1` |
| `arm` | `reference`, `bcn`, `ntc` |
| `run_id` | Distinct opaque token per arm; never reuse an old trace. |
| `contract_sha256` | SHA-256 of exact predeclared contract bytes |
| `backend`, `status` | `reference` / `completed`; `native-bcn` / `completed`; `ntc-on-load-dp4a` / `completed`. NTC that falls back reports `native-bcn` / `fallback`; never claim NTC results. |
| `environment` | `api` (`d3d12` or `host`), `adapter` (fixed GPU label / LUID; `none` for host), `driver` (fixed version; `none` for host), `platform` (e.g. OS + Agility version without spaces), `node` (0..15), `harness_sha256` (exact harness identity, identical across modes), `conditions_sha256` (predeclared file digest). All fields must match across arms. |
| `sdk` | null on Reference and BCn. NTC has `release:"0.10.1-beta"`, `revision:"8311b54b4ae6ff54e488799f18ffd12b40e7742d"`, `package_sha256`. For captured D3D12 specifically require the pinned official Windows ZIP digest below. SDK is not included. |
| `images` | Nine artifact descriptors plus `material`, `role`, `width`, `height`, `mip:0`, `slice:0`, `channels` (3/2/1), `encoding` equal to contract method. No padded rows or file headers. |
| `payloads` | List described below. |
| `payload_complete` | True only if declared input payload list covers **the complete arm-specific package**; all external model weights/settings/codec-specific data required for decoding must be counted. Report sizes are not filesystem extent sizes or ZIP compression. |
| `readback` | null for host, required structured GPU receipt for D3D12. |
| `timing`, `memory` | Artifact references to evidence JSON, or null if not available. Must be null for host. |

### Pixel values and GPU readback

Host method `host-u8`: raw U8 RGB for source-encoded sRGB, XY for unit-normal reconstruction, R for linear roughness; no sRGB transform for normal/roughness. Reference bytes must equal the corresponding raw source PNG channels. Images of actual codec output are required for host quality comparison; the analyzer will not decode BCn or NTC by itself.

GPU method `d3d12-point-f32le`: little-endian IEEE754 binary32 shader values `[0,1]`, same channel order, compact rows. From typed SRVs: sRGB is **already decoded** by the view, XY and roughness normalized without sRGB. Reference typed formats `R8G8B8A8_UNORM_SRGB` (alpha ignored), `R8G8_UNORM`, `R8_UNORM`; BCn and NTC-transcoded formats `BC7_UNORM_SRGB`, `BC5_UNORM`, `BC4_UNORM`. Do not export raw compressed bytes under `images`, convert screenshots, or pack values into PNG as a proxy for a GPU measurement. Export only after witnessing the actual copy fence and mapping the readback. `readback` fields:

- `kind:"d3d12-srv-Load"`, `queue:"direct"`, `row_layout:"tight-top-left"`.
- `copy_fence` and `completed_fence` positive integers with `completed_fence >= copy_fence`.
- `shader_sha256`: measured shader blob SHA-256, identical across all arms.
- `srv_support1`: object keyed by the exact three typed SRV strings actually used in that arm, values are integer `D3D12_FEATURE_DATA_FORMAT_SUPPORT.Support1`. Must contain texture 2D and shader-load support (0x20 | 0x100). These are producer receipts, not proof that the hardware ran here.

GPU reference blobs are cross-checked against source known values. Interior sRGB is compared in sRGB code units with half-code tolerance + a small numerical guard, normalized linear channels with absolute tolerance 2e-6; sRGB endpoints reference must be exact. This catches accidental wrong SRV/gamma, not general graphics correctness. Both arms reconstruct +Z from XY and normalize/clamp XY outside the unit disk; clamp counts and normal angles are reported. This does **not** validate the encoded source Z byte, different normal conventions, or material appearance.

### Package byte counts

- `reference`: fixture PNG sizes are included directly; no separate `bc-blocks` or NTC containers. Sidecars may be declared if actually needed.
- `bcn`: artifact per material/role with `kind:"bc-blocks"` and exact typed format above. Exact raw 4×4 block rows, tightly packed with no DDS header, row padding, uninitialized copy-footprint padding, or mip metadata. Base/normal blocks 16 bytes, roughness blocks 8, multiply `ceil(width/4)*ceil(height/4)`. Export these **actual input block bytes** without decode/reencode. The validator measures file bytes and compares hashes, not correctness of a codec or provenance of a DMA upload.
- Completed `ntc`: one `kind:"ntc-container",format:"opaque",role:null` per material; also exact decoded/transcoded BCn block artifact per material/role as above, not added to input file size. Report opaque container hashes and sizes; validate exporter support/provenance independently. Any required separate metadata, bitstream tables or trained data appear as `kind:"sidecar",format:"opaque",role:null`, `material` (one material or null); no double counting if already inside a container. Include BCn metadata as sidecars too when necessary. `payload_complete:false` suppresses package deltas.
- `fallback`: require identical BCn control package bytes and decoded images; no NTC comparison published. Keep the failed attempt as an explicit note, never quietly replace it.

Staging copy row pitches and process memory are not storage savings. Any .DDS headers or other **required** container metadata belong in sidecar count once, not in BCn blocks. Persisted padding, if actually used as storage, has its own sidecar bytes; GPU padding belongs in allocator telemetry, not in the tight payload count. Do not double count or silently omit it.

### Timings JSON (`vodka-ntc-timing-v1`)

- Exactly `schema`, `binding`, `gpu`, `cpu`. `binding`: exact copy of arm fields `arm, run_id, backend, contract_sha256, environment`.
- GPU: `clock:"d3d12-queue-timestamp"`, `queue:"direct"`, `frequency_hz` integer from the queue, `resolve_fence` and `completed_fence` positive integers, `completed_fence >= resolve_fence`; and `rows`. Mark begin and end in the same queue, resolve timestamps into verified readback, only use completed data. Refuse device resets or untracked queues.
- CPU: `clock:"qpc"`, `frequency_hz` positive, `rows`. Record elapsed host QPC across each **same logical phase**, including any required CPU work, waits, submission and completion where called for by the fixed phase. This is not GPU busy time.
- Each row: `rep` zero-based, `phase` (`prepare`, then `sample`), `begin_tick`, `end_tick` integers. Include all warmups first, then all recorded repetitions; adjacent rows do not overlap. Missing series may be null. The comparator verifies shared clocks/frequencies and reports stages separately; never subtract CPU timestamps from GPU timestamps or sum overlapping domains.

### Memory JSON (`vodka-ntc-memory-v1`)

- Exactly `schema`, `binding`, `clock:"qpc"`, `frequency_hz`, `accounting:"unique-committed-heaps"`, `rep`, `snapshots`. Binding as above. `rep` is the last predeclared measured repetition (warmup + repetitions - 1). Monotonic integer QPC ticks, at least one sample for each lifecycle phase: `pre` (before allocations), `prepare` (include working scratch and peak vicinity), `steady` (all material resources usable), `released` (after fenced release). Sample repeatedly; these peaks are sample maxima, not a continuous proof. If CPU timing is present the memory QPC must match its frequency and last measured preparation/sample span. The allowed inclusive ranges are before/at prepare start, prepare start–end, prepare end–sample end, and at/after sample end respectively. Without matching CPU QPC the memory data are context only.
- Snapshot: `phase`, `tick`, `allocations`, `local`, `nonlocal`. Both DXGI segments use `{usage_bytes,budget_bytes}`, from IDXGIAdapter3 QueryVideoMemoryInfo for the same process, adapter and node; null if unavailable. Headroom can be negative.
- Record each live **unique** committed allocation exactly once: `id`, `bytes` from allocation accounting, `heap` (`default`, `upload`, `readback`), `category` (`texture-cache`, `compressed-payload`, `weights`, `scratch`, `staging`, `readback`, `other`), `residency` (`confirmed`, `not-resident`, `unknown`). Capture all relevant heaps incl. retained latent/bitstream and transcoded BCn, weights, work buffers, temporary/decode/staging/readback storage. Do not use compressed file sizes for committed bytes. Shared/placed/reserved alias accounting needs a different exporter scope, not duplicate descendant accounting. Only confirmed default-heap residency can contribute to the resident-cache number. When evidence cannot confirm residency report unknown; never infer from allocation or DXGI usage.
- Bytes sum **within** a snapshot, not between snapshots. Do not add DXGI usage/budgets to the allocator total. Nonlocal usage and CPU staging differ from local VRAM. A lower file size with unchanged resident BCn or more scratch is not a GPU memory win.

## Primary references

- [NVIDIA, pinned RTXNTC release v0.10.1-beta](https://github.com/NVIDIA-RTX/RTXNTC/releases/tag/v0.10.1-beta), [asset digests](https://github.com/NVIDIA-RTX/RTXNTC/releases/expanded_assets/v0.10.1-beta). Windows asset `RTXNTC_windows_x64_v0.10.1b.zip` SHA-256 `ce87104df62184fd035b4b56fe6ffea870faf82da86295ec5ee6b1909aed9eed` is the publisher-listed digest, not a download or execution statement.
- [NVIDIA, pinned on-load integration](https://github.com/NVIDIA-RTX/RTXNTC/blob/8311b54b4ae6ff54e488799f18ffd12b40e7742d/docs/integration/InferenceOnLoad.md).
- [Microsoft, D3D12 format support flags](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_format_support1), [D3D12 GPU query clock](https://learn.microsoft.com/en-us/windows/win32/direct3d12/timing), [DXGI budget and process usage](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/ns-dxgi1_4-dxgi_query_video_memory_info).

