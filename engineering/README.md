# Absidian engineering source handoff / Передача исходников Absidian

Experimental source, patches and tests for contributors. This is not a new game build.
Download everything: [source ZIP](../downloads/Absidian-NTC-Texture-Cache-Engineering-Source.zip) · Скачать всё одним архивом.
Экспериментальные исходники, патчи и тесты для соавторов. Это не новая игровая сборка.

| Directory | Contents / Содержимое |
| --- | --- |
| [ntc-routing-patches](ntc-routing-patches) | Rust routing, counters and preflight; ordered historical patch series with its own base. Not an active NTC renderer. / Маршрутизация, счётчики и предварительная проверка; серия патчей на своей базе. |
| [Native NTC: current development patches](ntc-native) | Stable620 provider, DX12 layout diagnostics and material provenance tests; replayable on the public V7 baseline. / Stable620, диагностика DX12 и тесты отбора; патчи применяются к публичной базе V7. |
| [ntc-journal](ntc-journal) | Structured texture error journal and its tests. / Структурированный журнал ошибок текстур и тесты. |
| [ntc-admission](ntc-admission) | Standalone Python admission/fence model and regression tests (including device loss and stale epoch). / Офлайн-модель допуска и регрессионные тесты. |
| [ntc-cache-lab](ntc-cache-lab) | Standalone NTC cache format, preparation/publication logic and synthetic unit tests. Not the native engine cache. / Формат лабораторного кэша NTC, логика подготовки и тесты. Не нативный кэш движка. |
| [ntc-telemetry](ntc-telemetry) | Offline measurement validator, schema and tests. / Офлайн-валидатор измерений, схема и тесты. |
| [Texture Cache v2: engine prototype and harness](../experiments/texture-cache-v2) | Independent native-cache deltas and standalone Rust tests; depends on the listed historical base. / Патчи нативного кэша и автономные Rust-тесты; историческая база указана отдельно. |
| [Texture Cache v2: Windows probes](../experiments/texture-cache-v2-windows) | Standalone reopen and entry-hardening probes; not game integration. / Самостоятельные пробы повторного открытия и защиты входа; не интеграция в игру. |
| [Graphify: standalone Alpha launcher](../downloads/Absidian-Launcher-Graphify-385e1053.zip) | Graph of the exact corresponding launcher source archive, not the whole game engine. / Граф точного архива исходников лаунчера, не всего движка. |
| [Test logs](test-logs) | Sanitized probe, NTC layout and cache test outputs. / Публичные логи проб, диагностики NTC и тестов кэша. |

For the standalone Python modules, enter the corresponding directory and run `python3 -B -m unittest -v`.
The engine patches have explicit base requirements in their directories; do not apply them directly to the Alpha release without checking the base.
No in-game NTC decode, cache effectiveness, FPS gain or VRAM gain is established by these sources.
Для Python-тестов: `python3 -B -m unittest -v` из каталога модуля. Патчи движка привязаны к указанным базам, а не к текущему релизу Alpha. Эти исходники не подтверждают работу NTC и кэша в игре или прирост FPS/экономию VRAM.

See the repository's GPL-3.0 license and the notices shipped with each component. No game assets, SDK binaries or user logs are included.
