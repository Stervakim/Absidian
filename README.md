![Absidian · Windows x64](.github/assets/absidian.webp)

<p align="center">
  <strong>English</strong>　·　<a href="README.ru.md">Русский</a>　　/　　<a href="https://github.com/Stervakim/Absidian/releases/tag/v0.0.8-alpha">Download 0.0.8 Alpha</a>　·　<a href="downloads/">Source &amp; checksums</a>　·　<a href="CONTRIBUTING.md">Contribute</a>
</p>

**Absidian** is an independent Windows launcher and compatibility project for Grand Theft Auto VI. We’re building a single place to configure graphics, check your system and see which texture settings the engine actually uses.

> **Public build · 0.0.8 Alpha**<br>
> Explore the launcher on Windows x64. Play is disabled. The download contains no game executable or game files.

## Inside the launcher

![Absidian development UI showing the graphics profile, resolution, upscaling and frame cap](.github/assets/launcher-en.webp)

*Design preview from this branch with simulated hardware and installation data. The released Alpha has a different interface.*

The Play screen puts your GPU, component checks and graphics controls together. Change the console profile or resolution here, then open **Settings** for individual options. **Palette Studio** is one click away in the sidebar.

## Our work on Absidian

**Texture settings.** The Alpha tracks what you request separately from what runs. You can save a preference for NVIDIA RTX Neural Texture Compression or texture cache v2. The current backend still uses original BCn textures and leaves cache v2 off. In-game FPS and VRAM effects remain unmeasured.

**Engine changes.** Our [source patch](engine-alpha-source/README.en.md) changes how the engine tracks GPU completion, releases resources and accounts for video memory. It includes a pinned base commit and a result tree so contributors can reproduce the changes.

| For contributors | Files |
| --- | --- |
| Work on the new interface | [Launcher source](launcher/) · [Preview instructions](docs/launcher-design.md) |
| Inspect the released launcher | [Matching source archive](downloads/Absidian-v0.0.8-Alpha-Launcher-Corresponding-Source.zip) · [SHA-256](downloads/SHA256SUMS) |
| Test a change | [Contribution guide](CONTRIBUTING.md) · [Issue tracker](https://github.com/Stervakim/Absidian/issues) |

---

Absidian is a fork of [VODKA](https://github.com/skuza-oss/vodka) by skuza and contributors, built on larp. [GPL-3.0-or-later](LICENSE) · [Third-party notices](third-party/)

Unofficial project. No affiliation with Rockstar Games.
