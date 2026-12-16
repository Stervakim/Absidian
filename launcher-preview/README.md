# Absidian v0.0.8 Alpha: launcher source preview / исходники интерфейса

Reviewed **source delta**, not an executable, full launcher source or complete build kit. It documents the current obsidian/violet launcher theme, EN/RU name, original vector icon, sidebar mark, Alpha identity, and requested versus effective cache status. Play remains locked; no verified active NTC, texture-cache v2, game test, FPS or VRAM claims.

Проверенные исходные изменения интерфейса: оформление, русское и английское имя, собственная векторная иконка и статус кэша. Это не готовый лаунчер и не полный комплект для сборки. Play закрыт; NTC и кэш v2 не подтверждены как рабочие функции.

Public lineage: [Stervakim/vodka V7 R1 at 3083639](https://github.com/Stervakim/vodka/commit/3083639e18f00c75bcfc79bf45232500c8504c12), originally [VODKA by skuza-oss](https://github.com/skuza-oss/vodka) and Larp contributors. Keep upstream copyrights and corresponding terms. This preview carries GPL-3.0-or-later with the existing GPL text. Authored Absidian mark and interface changes are credited to the project contributors; no endorsement claimed.

The public V7 commit is an ancestry reference, **not an applicable patch base**. The pre-existing Optics baseline is not publicly supplied/verified here. Do not apply to V7, expect a successful build from this folder, or infer access to the private project history. A separately audited release will need to supply a compatible corresponding-source baseline. In a separately obtained matching Optics tree, verify SHA256SUMS, use `git apply --index --check launcher-alpha-source.patch`, then apply with `git apply --index`. Copy the supplied `absidian.svg` into `launcher/src-tauri/icons/` and regenerate the existing icon paths with `python generate-icons.py launcher/src-tauri/icons preview.png`, using local Inkscape and Pillow. No binary icons or installer are included. These source changes were verified in the matching private workspace with TypeScript/Vite and 178 frontend tests; this archive alone cannot rerun that complete build.

No game/vendor assets, SDKs, compiled executables, profiles, caches, captures, host settings or Git history are included.
