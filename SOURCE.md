# Absidian 0.1.0 source and attribution

Full GPL-3.0 source for this release is in the [v0.1.0 tag](https://github.com/Stervakim/Absidian/tree/v0.1.0). See LICENSE and the upstream notices. No game files or proprietary GPU SDK are distributed.

This release combines [R12](https://github.com/Stervakim/Absidian/tree/cd881ff1a60455e0ca7dc52a8445df56e218a715) with the three source patches published alongside [0.0.9A](https://github.com/Stervakim/Absidian/releases/tag/v0.0.9-beta.1) on 7695523. The 0.7.7 command-list elision already implements the optimization from Vodka b96831ad. The 4 MiB fresh copy layout uses 0.7.7's synchronized allocator. The checked warm manifest includes the adapter and driver, and falls back to executable identity without an attested toolchain. This Windows build uses that fallback.

Credits include VODKA, LARP, Absidian, Rohan03x (VODKA #3352, LARP #4573), VODKA f6426ea6, b96831ad and the contributors listed in CHANGELOG.md and UPSTREAM.md.

## Windows x64 build

Use Rust 1.98.1 MSVC, Windows SDK with DXC, Node.js and pnpm. Run in PowerShell at the repository root. Start with a clean output directory. Set DXC to the installed compiler path. Build IDs are shared across the three binaries.

```powershell
$env:VODKA_SOURCE_COMMIT = (git rev-parse HEAD)
$env:VODKA_BUILD_ID = $env:VODKA_SOURCE_COMMIT.Substring(0,12) + '-' + [datetime]::UtcNow.ToString('yyyyMMddHHmmss')
$triple = 'x86_64-pc-windows-msvc'
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'target-out'
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
cargo build --locked --release --target $triple -p larp -p larp-gpu --bin vodka --example ntc_archive --features abcent-private-playtest,ntc-onload,v8-texture-cache-v2-bcn
$env:ABSIDIAN_WARM_HELPER = Join-Path $env:CARGO_TARGET_DIR "$triple/release/examples/ntc_archive.exe"
$env:RUSTFLAGS = $null
$env:CARGO_TARGET_DIR = Join-Path $env:CARGO_TARGET_DIR 'launcher'
Set-Location -LiteralPath launcher
pnpm install --frozen-lockfile
pnpm run build
cargo build --locked --release --target $triple --manifest-path src-tauri/Cargo.toml
```

Package vodka.exe as Absidian.exe and larp-launcher.exe as AbsidianLauncher.exe with ntc_archive.exe, the generated shader replacements (excluding retired entries), notices, runtime setup and NTC scripts. The optional Python runtime and WebView2 loader come from the 0.0.9A distribution. Compiler and linker metadata can affect checksums.
