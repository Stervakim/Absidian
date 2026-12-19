<p align="center">
  <img src=".github/assets/absidian-readme.svg" alt="Absidian — Windows · DX12" width="1000">
</p>

# Absidian

A Windows fork of VODKA focused on smoother frame delivery, texture memory, and fine-grained graphics control.

**[Download v0.1.8 for Windows x64](https://github.com/Stervakim/Absidian/releases/download/v0.1.8/absidian-win64.zip)** · [Release notes](https://github.com/Stervakim/Absidian/releases/tag/v0.1.8) · [Checksums](https://github.com/Stervakim/Absidian/releases/download/v0.1.8/SHA256SUMS.txt) · [Русский](README.ru.md)

Absidian is an unofficial launcher and compatibility engine for GTA VI. It is not affiliated with Rockstar Games, and the download does not contain game files.

[What's new](#whats-new-in-v018) · [How the fork works](#how-the-fork-works) · [Install](#install-or-update) · [Playtest](#help-test-absidian) · [Source](#source-and-credits)

![Absidian 0.1.8 launcher, main graphics screen](.github/assets/launcher-v0.1.8-en.webp)

*Absidian 0.1.8 · main graphics screen. Captured from the tagged interface with example settings.*

**[Report a v0.1.8 playtest](https://github.com/Stervakim/Absidian/issues/new?template=playtest_report.yml)** · Include the exact build, settings and results of a 10- or 60-minute run. [Previous v0.1.7 test call](https://github.com/Stervakim/Absidian/issues/2).

## What's new in v0.1.8

| Area | What changed in the hotfix |
| --- | --- |
| **Six-core CPUs** | Balanced mode distinguishes 6 cores / 6 threads from 6 cores / 12 threads when scheduling reads and background graphics work. With a confirmed topology and the worker count on **Auto**, the two DirectStorage profiles use 2 main workers + 2 helpers and 3 main workers + 1 helper, respectively. |
| **Auto-tune for 30 FPS** | The launcher estimates settings from your CPU, RAM, GPU, VRAM and output resolution. Review the recommendations and save them as a separate profile without replacing your existing one. It targets 30 base FPS, leaves Frame Generation unchanged, and may propose disabling Ray Reconstruction in a constrained profile. It does not measure or guarantee that frame rate. |
| **Tree detail transitions** | Adjusted the far-distance transition between tree detail levels. The tree-distance slider is still separate from the world-detail preset. |
| **Shader pipeline preparation** | Shadow pipeline warm-up can use prior usage to set priorities. Cancelled background jobs no longer leave the queue waiting, and pipeline preparation delays are measured more precisely. |
| **Launcher branding** | Fixed the logo in the main window and on the splash screen. |

The controls introduced in 0.1.7 are still here: world-detail profiles, separate lighting, shadows and reflections, camera FOV and radar scale, and per-effect DualSense controls.

[Release notes](https://github.com/Stervakim/Absidian/releases/tag/v0.1.8) · [Code changes from v0.1.7](https://github.com/Stervakim/Absidian/compare/v0.1.7...v0.1.8) · [Settings guide (Russian)](https://github.com/Stervakim/Absidian/blob/v0.1.8/ABSIDIAN.ru.md)

## How the fork works

- **Frame delivery.** The engine prioritizes larger independent buffer updates and reuses descriptor-table addresses within a command list where the bindings match. This targets CPU-side stalls, not the cost of drawing a frame on a GPU that's already saturated.
- **Shaders and warm-up.** The fork changes selected local RT shadow passes and filters, not the whole shader translator. Higher settings can use extra samples to reduce noise. The first drive after an update may rebuild affected pipelines; in a low-memory situation heavy background compilation can be delayed, while first-use requests still go ahead.
- **Texture memory.** Texture Cache v2 reuses compatible prepared BCn texture data. NTC is a separate experimental path, not a requirement for using the cache. Temporary GPU texture copies can be released once they're no longer needed and it's safe for the GPU; that does not make the Windows VRAM budget larger.
- **Controls in game.** **F9** shows frame timing and displayed FPS; **F10** exposes graphics options such as filtering, sharpening, and UI scale. Compare base performance with Frame Generation off rather than dividing the displayed FPS by the selected multiplier.

[Engine notes and tuning flags](https://github.com/Stervakim/Absidian/blob/v0.1.8/ABSIDIAN.ru.md) · [Texture and memory research](engineering/) · [Experimental NTC guide (Russian)](https://github.com/Stervakim/Absidian/blob/v0.1.8/tools/ntc/README.ru.md)

## Install or update

**Compatibility:** This release targets Windows x64 with DX12. Check the [upstream requirements and GPU notes](https://github.com/Stervakim/Absidian/blob/v0.1.8/UPSTREAM.md#requirements) before installing.

1. Download [`absidian-win64.zip`](https://github.com/Stervakim/Absidian/releases/download/v0.1.8/absidian-win64.zip) and, if you want to verify it, compare the archive's SHA-256 with [`SHA256SUMS.txt`](https://github.com/Stervakim/Absidian/releases/download/v0.1.8/SHA256SUMS.txt). On Windows, run `Get-FileHash .\absidian-win64.zip -Algorithm SHA256` in the download folder.
2. Extract into a writable folder and run **`AbsidianLauncher.exe`**. Point the launcher at your existing, compatible game files. Keep the launcher and core from the same package.
3. On the first run, let the cache warm up before judging stutter. If you already use the public **0.1.7** build, first close the game, back up your saves and profile, and then check **Updates** in the launcher. No need to delete the cache or saves.

> [!IMPORTANT]
> Moving from the test build labeled **0.2.1 Graphics**, or keeping a modified core? Use a fresh folder and check which executable the launcher points to before you run or update it. Keep writable save and cache paths separate and migrate copies of user data, not the only copy. Progress does not automatically sync between installs.

<details>
<summary>First-run and upgrade questions</summary>

- **Stutters on the first drive?** Repeat the same route after warm-up before changing your settings. First-use compilation and repeatable stutters are different problems.
- **VRAM climbing near the reported budget?** Try 1× tree distance first if you're using 2× and repeat the same route. Change one setting at a time so you can see what made a difference.
- **Where is Frame Generation ×6?** The public v0.1.8 core tops out at ×4 where native DLSS Multi Frame Generation is supported. A custom build is not part of this release.
- **Which files should I update together?** Keep the launcher and core paired. The updater uses the selected core's directory, so verify the core path if you keep more than one installation.

</details>

## Help test Absidian

**Take it for a drive through the city.** One repeatable hitch report can be more useful than a headline FPS number.

- Compare the same route with the same save, driver, resolution, upscaler, RT/RR, tree distance, and FPS cap. Turn off mods for an engine-only comparison and keep Frame Generation off for base FPS.
- Run a cold pass for shader warm-up and a separate warm pass for repeatable stutters. If possible, report base FPS, p99 frame time, frames over 50/65 ms, and VRAM use versus the reported budget. Say where you were and what was on screen.
- [Open a playtest report](https://github.com/Stervakim/Absidian/issues/new?template=playtest_report.yml). Include hardware, build tags, and sanitized logs if available. Issues are public: do not attach saves, keys, or game files.

[How the project measures performance](https://github.com/Stervakim/Absidian/blob/v0.1.8/docs/development/performance.md)

## Source and credits

[Tagged source](https://github.com/Stervakim/Absidian/tree/v0.1.8) · [Windows build instructions](https://github.com/Stervakim/Absidian/blob/v0.1.8/SOURCE.md#windows-x64-build) · [All releases](https://github.com/Stervakim/Absidian/releases) · [Contributing](CONTRIBUTING.md) · [GPL-3.0](LICENSE)

Absidian builds on [VODKA](https://github.com/skuza-oss/vodka) and LARP. Selected world, camera, and radar ideas come from [PengVIn](https://git.gtahub.st/joshdude/PengVIn); see the [tagged credits and notes](https://github.com/Stervakim/Absidian/blob/v0.1.8/ABSIDIAN.ru.md) for attribution and original revisions.
