# Stable620 NTC source review / Исходники NTC Stable620

These patches reconstruct a source-only projection of the two experimental branches on the **public** [V7 baseline](https://github.com/Stervakim/Absidian/commit/3083639e18f00c75bcfc79bf45232500c8504c12). They are not applied to the Alpha launcher/release. Device identifiers in two test modules were replaced with fictional test values. External SDK and content are not included.

## Replay / Как применить

1. Save this patch directory outside the working copy. Make a separate checkout at commit `3083639e18f00c75bcfc79bf45232500c8504c12`.
2. Apply numbered patches from `01-common/` in order with `git apply --index`.
3. Choose exactly **one** numbered patch series: `02-layout-branch/` (synthetic DX12 decode/sample instrumentation, layout checks) **or** `02-role-and-census-branch/` (texture provenance, neutral BC4 source policy and test-only census). Do not apply both.
4. Compare `git write-tree` with [SOURCE-TREES.txt](SOURCE-TREES.txt). The full Git patch replay was checked for each projection. This is not a Windows build, a gameplay test, or evidence that the game uses NTC.

В отдельном рабочем дереве на указанном коммите примени по порядку патчи из `01-common/`, затем из **одной** серии: `02-layout-branch/` для диагностики GPU либо `02-role-and-census-branch/` для проверки происхождения и отбора текстур. Применение обеих серий проверено отдельно. Исполняемый файл не собирался; игровой NTC не подтверждён.

[Provider 0012](provider-0012) is included separately for historical review. Its original prerequisite was a different private source tree; do not stack it on the public V7 patch series. For feature requirements and SDK integration, see the code and [NVIDIA RTXNTC documentation](https://github.com/NVIDIA-RTX/RTXNTC). Builds using third-party headers or libraries need separately obtained, compatible SDKs.
