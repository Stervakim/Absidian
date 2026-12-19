![Absidian · Windows x64](.github/assets/absidian.webp)

<p align="center">
  <strong>English</strong>　·　<a href="README.ru.md">Русский</a>　　/　　<a href="https://github.com/Stervakim/Absidian/releases/tag/v0.1.0">Download 0.1.0</a>　·　<a href="tools/ntc/">NTC tools</a>　·　<a href="LICENSE">GPL-3.0</a>
</p>

**Absidian 0.1.0** pairs the Windows x64 0.1.0 launcher with our 0.7.7 NTC engine for GTA VI compatibility. Track texture coverage as you play, tune graphics against a VRAM estimate and manage saves, mods and diagnostics from one window.

![Absidian Play screen with NTC coverage, graphics controls and the shortcut to the portable index](.github/assets/launcher-en.png)

*The screenshot uses simulated hardware and collection data. Your counter will show your own progress.*

## Update from 0.0.9A

Close the game, choose **Updates** and confirm the restart. Play enables all three 0.0.9A memory options. Older private R12 launchers require a one-time manual installation. See the [Russian guide](ABSIDIAN.ru.md).

## First installation

1. Download **absidian-win64.zip** from [Releases](https://github.com/Stervakim/Absidian/releases/tag/v0.1.0). Extract the entire archive into a new writable folder. Keep your previous installation until you have verified your saves.
2. Run **AbsidianLauncher.exe** from the new archive. The game core is **Absidian.exe**. Older 0.0.8 Beta downloads may still use the legacy launcher filename. Select your own game folder, check components under **System** and prepare shaders.
3. Use **Saves** to import your progress. Back up your data before moving it. If you copy an existing configuration, check its paths in **Settings → Folders**.

Click **Updates** at the bottom left to check [Stervakim/Absidian](https://github.com/Stervakim/Absidian/releases). Review the version before confirming. The updater verifies SHA-256 before replacing files. This beta accepts newer betas and stable releases and skips Alpha.

## Help build the NTC cache

Varied routes, interiors and times of day help us find textures that other sessions may have missed.

1. Open **Settings → Advanced → Neural texture compression (NTC, experimental)** and choose **Collect textures**.
2. Play with your own copy of the game. The **Play** panel reports textures seen, textures with all blocks collected, uncompressed samples, and completed NTC packs separately.
3. Click **Compress textures** beside the index button. If prompted, select `ntc-cli.exe` from [NVIDIA RTX NTC SDK 0.10.1 Beta](https://github.com/NVIDIA-RTX/RTXNTC/releases/tag/v0.10.1-beta). This first click only selects the SDK; click again to start compression.
4. Once the launcher exports the validated index, click **Show reference-v1.ntci** to reveal it in Explorer.

**Share only `ntc/reference-v1.ntci` with the team.** It contains hashes and processing parameters. Collection alone does not generate it. Keep raw samples, compressed textures, configuration and saves on your PC. The launcher does not upload the index.

On Windows, choose the **Texture Cache v2** parent in **Settings → Folders**. The default is `%LOCALAPPDATA%`. Absidian uses a separate `Absidian-TextureCache-v2-<id>` directory per game and BCn format revision. The original directory remains available for rollback. If your copied directory lacks `.owner`, the engine leaves it untouched and tries a sibling with the `-recovered` suffix. Shader and NTC caches stay separate. The expanded F9 panel shows hits and requests.

Collection works without the SDK. **NTC → On** requires a compatible NVIDIA RTX GPU, a matching index and [RTXNTC 0.10.1-beta](https://github.com/NVIDIA-RTX/RTXNTC/releases/tag/v0.10.1-beta). Place the official `ntc-cli.exe`, `libntc.dll`, `dstorage.dll` and `dstoragecore.dll` in `ntc/sdk`. The engine uses the original BCn texture if a prepared texture is unavailable.

## Inside Absidian

| Feature | Location |
| --- | --- |
| Texture coverage and portable index shortcut | Play → NTC texture collection |
| Independent disk cache for processed BCn textures | Settings → Advanced → Texture Cache v2 |
| Estimated VRAM usage | Settings → Display |
| Component checks and launch diagnostics | System and Logs |
| Mods and progress backups | Mods and Saves |

NTC and Texture Cache v2 operate independently. Both are experimental. Frame rate, frame times and memory usage still need in-game measurements across different systems.

[Build instructions](ABSIDIAN.ru.md) · [NTC tools](tools/ntc/) · [Engineering archive](https://github.com/Stervakim/Absidian/tree/987de02fa5405ad3ed43856b3b7ea5619c18b3b1/engineering) · [Credits and notices](UPSTREAM.md#license-and-credits)

Absidian is an independent fork of [VODKA](https://github.com/skuza-oss/vodka) by skuza and contributors, built on larp. [GPL-3.0-or-later](LICENSE). Third-party licenses apply to their respective components. No affiliation with Rockstar Games. No game files or game assets are included.

## Diagnosing long frames

Set `LARP_LOG_HITCH_DETAIL=1` before launch to include a `submission detail for long frame` entry in each hitch report. It splits preparation into setup, refresh and finalization, and reports submission lock time, asynchronous and synchronous submission time and relay waits. Worker timings can overlap or cross frame boundaries.
