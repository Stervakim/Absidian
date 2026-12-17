# Absidian 0.1.0

**[Download for Windows x64](https://github.com/Stervakim/Absidian/releases/download/v0.1.0/absidian-win64.zip)** · [Русский](README.ru.md) · [Release notes](https://github.com/Stervakim/Absidian/releases/tag/v0.1.0) · [SHA-256](https://github.com/Stervakim/Absidian/releases/download/v0.1.0/SHA256SUMS.txt)

Absidian is an unofficial Windows launcher and compatibility engine for GTA VI, based on [VODKA](https://github.com/skuza-oss/vodka). It has no affiliation with Rockstar Games. The download contains no game files.

## Install or update

- **From 0.0.9A** — Close the game, choose **Updates** in the launcher and confirm the restart.
- **First install or no Updates button** — Extract `absidian-win64.zip` into a new writable folder and run `AbsidianLauncher.exe`. Keep your previous folder until you have checked your saves and settings.

## What's new

Version 0.1.0 combines the three VRAM optimizations from 0.0.9A with the R12 core on VODKA 0.7.7. The launcher enables all three when you choose **Play**. They preserve your texture quality settings. Memory usage varies by GPU and scene.

This release also includes Texture Cache v2 warmup, local NTC texture repair, optional graphics pipeline prediction and fixes for NVIDIA Reflex and ray-traced shadows. The first launch after updating may need shader preparation.

## Source and development

For the code matching the download, use the [v0.1.0 source](https://github.com/Stervakim/Absidian/tree/v0.1.0) and [build instructions](https://github.com/Stervakim/Absidian/blob/v0.1.0/SOURCE.md). The default branch hosts the project overview and development material.

[Earlier releases](https://github.com/Stervakim/Absidian/releases) · [NTC and Texture Cache v2 research](engineering/) · [Contributing](CONTRIBUTING.md) · [GPL-3.0](LICENSE)
