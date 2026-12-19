<p align="center">
  <img src=".github/assets/absidian-readme.svg" alt="Absidian — Windows · DX12" width="1000">
</p>

# Absidian

A Windows fork of VODKA focused on smoother frame delivery, texture memory, and fine-grained graphics control.

**[Download v0.1.9 for Windows x64](https://github.com/Stervakim/Absidian/releases/download/v0.1.9/absidian-win64.zip)** · [Release notes](https://github.com/Stervakim/Absidian/releases/tag/v0.1.9) · [Checksums](https://github.com/Stervakim/Absidian/releases/download/v0.1.9/SHA256SUMS.txt) · [Русский](README.ru.md)

Absidian is an unofficial launcher and compatibility engine for GTA VI. It is not affiliated with Rockstar Games, and the download does not contain game files.

[What's new](#whats-new-in-v019) · [How the fork works](#how-the-fork-works) · [Install](#install-or-update) · [Playtest](#help-test-absidian) · [Source](#source-and-credits)

![Absidian 0.1.8 launcher, main graphics screen](.github/assets/launcher-v0.1.8-en.webp)

*Absidian 0.1.8 · main graphics screen. Captured from the tagged interface with example settings.*

**[Report a v0.1.9 playtest](https://github.com/Stervakim/Absidian/issues/new?template=playtest_report.yml)** · Include the exact build, settings and results of a 10- or 60-minute run.

## What's new in v0.1.9

| Area | What changed |
| --- | --- |
| **Roads and textures** | The Graphics 0.1.7 profile blends adjacent texture detail levels on eligible surfaces. Reused textures stay cached longer within the same VRAM budget. Geometry and its transition distances are unchanged. |
| **Windows and shadows** | Glass reflections use revised filtering, distant window rendering has an added synchronization step, and two shadow passes now use the same integer format. |
| **DLSS Frame Generation** | If NGX is busy, the optional Frame Warp correction can be skipped for one frame. After a pause, DLSS-G waits three base frames before resuming. Slow preparation stages are recorded in the log. |
| **Shaders** | Tables were rebuilt and checked for 25,904 programs in each of five NVIDIA and AMD profiles. The first run may warm the cache again; no manual cache deletion is needed. |

Auto-tune for 30 base FPS and the six-core scheduling changes from 0.1.8 remain available. **The impact of 0.1.9 on in-game FPS and latency has not yet been measured.**

[Release notes](https://github.com/Stervakim/Absidian/releases/tag/v0.1.9) · [Code changes from v0.1.8](https://github.com/Stervakim/Absidian/compare/v0.1.8...v0.1.9) · [Graphics changes and test guide (Russian)](https://github.com/Stervakim/Absidian/blob/v0.1.9/docs/graphics-018.ru.md)

## How the fork works

- **Frame delivery.** The engine prioritizes larger independent buffer updates and reuses descriptor-table addresses within a command list where the bindings match. This targets CPU-side stalls, not the cost of drawing a frame on a GPU that's already saturated.
- **Shaders and warm-up.** The fork changes selected local RT shadow passes and filters, not the whole shader translator. Higher settings can use extra samples to reduce noise. The first drive after an update may rebuild affected pipelines; in a low-memory situation heavy background compilation can be delayed, while first-use requests still go ahead.
- **Texture memory.** Texture Cache v2 reuses compatible prepared BCn texture data. NTC is a separate experimental path, not a requirement for using the cache. Temporary GPU texture copies can be released once they're no longer needed and it's safe for the GPU; that does not make the Windows VRAM budget larger.
- **Controls in game.** **F9** shows frame timing and displayed FPS; **F10** exposes graphics options such as filtering, sharpening, and UI scale. Compare base performance with Frame Generation off rather than dividing the displayed FPS by the selected multiplier.

[Engine notes and tuning flags](https://github.com/Stervakim/Absidian/blob/v0.1.9/ABSIDIAN.ru.md) · [Texture and memory research](engineering/) · [Experimental NTC guide (Russian)](https://github.com/Stervakim/Absidian/blob/v0.1.9/tools/ntc/README.ru.md)

## Install or update

**Compatibility:** This release targets Windows x64 with DX12. Check the [upstream requirements and GPU notes](https://github.com/Stervakim/Absidian/blob/v0.1.9/UPSTREAM.md#requirements) before installing.

1. Download [`absidian-win64.zip`](https://github.com/Stervakim/Absidian/releases/download/v0.1.9/absidian-win64.zip) and, if you want to verify it, compare the archive's SHA-256 with [`SHA256SUMS.txt`](https://github.com/Stervakim/Absidian/releases/download/v0.1.9/SHA256SUMS.txt). On Windows, run `Get-FileHash .\absidian-win64.zip -Algorithm SHA256` in the download folder.
2. Extract into a writable folder and run **`AbsidianLauncher.exe`**. Point the launcher at your existing, compatible game files. Keep the launcher and core from the same package.
3. On the first run, let the cache warm up before judging stutter. If you already use the public **0.1.8** build, first close the game, back up your saves and profile, and then check **Updates** in the launcher. No need to delete the cache or saves.

> [!IMPORTANT]
> Moving from the test build labeled **0.2.1 Graphics**, or keeping a modified core? Use a fresh folder and check which executable the launcher points to before you run or update it. Keep writable save and cache paths separate and migrate copies of user data, not the only copy. Progress does not automatically sync between installs.

<details>
<summary>First-run and upgrade questions</summary>

- **Stutters on the first drive?** Repeat the same route after warm-up before changing your settings. First-use compilation and repeatable stutters are different problems.
- **VRAM climbing near the reported budget?** Try 1× tree distance first if you're using 2× and repeat the same route. Change one setting at a time so you can see what made a difference.
- **Where is Frame Generation ×6?** The public v0.1.9 core tops out at ×4 where native DLSS Multi Frame Generation is supported. A custom build is not part of this release.
- **Which files should I update together?** Keep the launcher and core paired. The updater uses the selected core's directory, so verify the core path if you keep more than one installation.

</details>

## Help test Absidian

**Take it for a drive through the city.** One repeatable hitch report can be more useful than a headline FPS number.

- Compare the same route with the same save, driver, resolution, upscaler, RT/RR, tree distance, and FPS cap. Turn off mods for an engine-only comparison and keep Frame Generation off for base FPS.
- Run a cold pass for shader warm-up and a separate warm pass for repeatable stutters. If possible, report base FPS, p99 frame time, frames over 50/65 ms, and VRAM use versus the reported budget. Say where you were and what was on screen.
- [Open a playtest report](https://github.com/Stervakim/Absidian/issues/new?template=playtest_report.yml). Include hardware, build tags, and sanitized logs if available. Issues are public: do not attach saves, keys, or game files.

[How the project measures performance](https://github.com/Stervakim/Absidian/blob/v0.1.9/docs/development/performance.md)

## Source and credits

[Tagged source](https://github.com/Stervakim/Absidian/tree/v0.1.9) · [Windows build instructions](https://github.com/Stervakim/Absidian/blob/v0.1.9/SOURCE.md#windows-x64-build) · [All releases](https://github.com/Stervakim/Absidian/releases) · [Contributing](CONTRIBUTING.md) · [GPL-3.0](LICENSE)

Absidian builds on [VODKA](https://github.com/skuza-oss/vodka) and LARP. Selected world, camera, and radar ideas come from [PengVIn](https://git.gtahub.st/joshdude/PengVIn); see the [tagged credits and notes](https://github.com/Stervakim/Absidian/blob/v0.1.9/ABSIDIAN.ru.md) for attribution and original revisions.
