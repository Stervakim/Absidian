# Absidian 0.1.6

**[Download for Windows x64](https://github.com/Stervakim/Absidian/releases/download/v0.1.6/absidian-win64.zip)** · [Русский](README.ru.md) · [Release notes](https://github.com/Stervakim/Absidian/releases/tag/v0.1.6) · [SHA-256](https://github.com/Stervakim/Absidian/releases/download/v0.1.6/SHA256SUMS.txt)

Absidian is an unofficial Windows launcher and compatibility engine for GTA VI, based on [VODKA](https://github.com/skuza-oss/vodka). It is not affiliated with Rockstar Games. No game files are included.

**Help us make city drives smoother.** We're testing CPU-side improvements alongside Texture Cache v2, NTC and three VRAM-saving modes.

## What's new in 0.1.6

- **Adaptive command batching:** The engine adjusts how many commands it hands off at once based on the number of worker threads.
- **Better load balancing:** When a worker is available, the calling thread can process a smaller graphics command list while the worker handles the larger one. GPU submission order stays the same.
- **Copy Memo:** Buffer lookups can be reused while copying descriptors within the same command list.

## Install or update

- **From 0.1.5:** Close the game and use **Updates** in the launcher.
- **First install, older build or no Updates button:** Extract `absidian-win64.zip` into a separate writable folder and run `AbsidianLauncher.exe`. Keep your old installation until you've checked your saves and settings.

## Help test Absidian

Drive the same route at the same settings in Absidian and VODKA, or compare 0.1.6 with 0.1.5. In your **[playtest report](https://github.com/Stervakim/Absidian/issues/new?template=playtest_report.yml)**, include your PC specs and settings, where the game stuttered, and, if available, the launcher log and FPS before frame generation.

## Source and development

[Source for v0.1.6](https://github.com/Stervakim/Absidian/tree/v0.1.6) · [Build instructions](https://github.com/Stervakim/Absidian/blob/v0.1.6/SOURCE.md#windows-x64-build) · [Earlier releases](https://github.com/Stervakim/Absidian/releases) · [NTC and Texture Cache v2 research](engineering/) · [Contributing](CONTRIBUTING.md) · [GPL-3.0](LICENSE)
