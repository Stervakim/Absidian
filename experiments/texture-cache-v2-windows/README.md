# Texture Cache v2: standalone Windows scratch probes

This is experimental source only. The Reopen snapshot checks a standalone scratch ledger and reopen semantics. Runtime Hardening adds restrictions to that probe's native diagnostic entry, not to the game engine. Neither integrates or enables the public [engine-cache checkpoint](../texture-cache-v2/), nor implements NTC. Do not aim these probes at an existing installation or cache.

Each snapshot is a standalone Cargo crate, keyed by its own lockfile. With pinned dependencies already installed, offline type checks can use `cargo check --locked --offline --target x86_64-pc-windows-msvc --all-targets`, with or without `--features scratch-diagnostic`. Type checks are not native Windows test results or proof of NTFS durability or game readiness. No drivers, dependencies, logs, graphs, native artifacts, or private lab records are bundled. The entry's scratch path prefix is a fixed synthetic lab contract, not a user path.

Patch 0002 records the historical delta from a prior scratch-ledger checkpoint not bundled here; use the full Reopen snapshot instead. Patch 0003 is the delta from Reopen to Runtime Hardening, not an engine patch. Both snapshots retain [VODKA](https://github.com/skuza-oss/vodka) attribution and the supplied GNU GPL v3 license; Cargo dependencies are referenced, not redistributed.
