# Test logs / Журналы проверок

Historical logs for the engineering snapshots, with local path and fixture metadata redacted. These are not new runs of the sanitized public patch series.
Исторические логи проверок инженерных снимков; локальные пути и часть служебных данных удалены. Это не новый прогон опубликованных патчей.

- `windows-cache-reopen/`: Linux unit/scratch tests and a Windows-target type check.
- `windows-cache-hardening/`: Linux debug/release tests and Windows-target type checks.
- `cache-v2-engine/`: Linux cache harness, repeat checks, and Windows-target Rust metadata checks.
- `ntc-layout/`: CPU-side layout model tests and a source-patch replay.

The red/failed cases are intentional negative controls or pre-fix reproductions, not results from the final source. Cross-target checks are not native Windows runs. No GTA VI gameplay or live NTC/cache activation is shown by these logs.
Файлы red/FAILED показывают проверки с намеренной поломкой или воспроизведение до исправления. Проверка под целевую Windows не означает запуск на Windows. Логов игрового NTC здесь нет.
