# Absidian 0.1.2

**[Download for Windows x64](https://github.com/Stervakim/Absidian/releases/download/v0.1.2/absidian-win64.zip)** · [Русский](README.ru.md) · [Release notes](https://github.com/Stervakim/Absidian/releases/tag/v0.1.2) · [SHA-256](https://github.com/Stervakim/Absidian/releases/download/v0.1.2/SHA256SUMS.txt)

Absidian is an unofficial Windows launcher and compatibility engine for GTA VI, based on [VODKA](https://github.com/skuza-oss/vodka). It has no affiliation with Rockstar Games. The download contains no game files.

**Same look. Smoother drives. Come put Absidian to the test.** Absidian 0.1.2 cuts CPU work when preparing graphics commands, batches ready GPU submissions, and includes our Texture Cache v2. We’re actively tuning the engine, and we want to know how it drives on your PC.

**[Grab 0.1.2](https://github.com/Stervakim/Absidian/releases/tag/v0.1.2) · [Send a playtest report](https://github.com/Stervakim/Absidian/issues/new?template=playtest_report.yml).** Try the same route in Absidian and VODKA with the same settings. Tell us your specs, where the drive felt smoother, and where it still stuttered.

## Install or update

- **From 0.1.1, 0.1.0 or 0.0.9A** — Close the game, choose **Updates** in the launcher and confirm the restart.
- **First install or no Updates button** — Extract `absidian-win64.zip` into a new writable folder and run `AbsidianLauncher.exe`. Keep your previous folder until you have checked your saves and settings.

## What's new

Version 0.1.2 repairs incomplete texture loads, reduces texture lookups and batches ready GPU submissions. Choose 16× anisotropic filtering in the launcher or F10 menu and restart to apply it. Auto keeps the previous pipeline cache key. The three VRAM modes, Texture Cache v2 and NTC remain available.

## Source and development

For the code matching the download, use the [v0.1.2 source](https://github.com/Stervakim/Absidian/tree/v0.1.2) and [build instructions](https://github.com/Stervakim/Absidian/blob/v0.1.2/SOURCE.md). The default branch hosts the project overview and development material.

[Earlier releases](https://github.com/Stervakim/Absidian/releases) · [NTC and Texture Cache v2 research](engineering/) · [Contributing](CONTRIBUTING.md) · [GPL-3.0](LICENSE)
