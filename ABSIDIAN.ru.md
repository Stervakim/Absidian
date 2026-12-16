# Absidian 0.7.6 Local

Локальная сборка для Windows x64 на основе [Vodka v0.7.6](https://github.com/skuza-oss/vodka/tree/0f331e0875b1fec4acfb663a098a4d4bd7bc0fdc). Патч GPU и оформление перенесены из [Absidian 0.0.8 Alpha](https://github.com/Stervakim/Absidian/tree/ee41dabfbdf8b092c85dccae371da77953f53047). Сохранена интеграция [DualSense PS5 Parity](https://github.com/Chris346logo/dualsense-ps5-parity) из локальной Vodka. Исходный код распространяется по условиям GPL, см. LICENSE и уведомления авторов в файлах. У внешних библиотек свои лицензии.

## Запуск

Откройте `vodka-launcher.exe` из каталога этой сборки. В заголовке окна должна быть версия 0.7.6 Local. Имена обоих EXE сохранены для совместимости. Перед игрой закройте другую запущенную копию игры. Встроенное обновление из канала Vodka отключено, чтобы оно не заменило локальные файлы.

Файл `vodka-portable.txt` указывает лаунчеру хранить настройки рядом с EXE. В поставленной копии пути к `data`, `cache` и `shader-replace` заданы в `launcher-config.json`. После перемещения каталога проверьте абсолютные пути в настройках. Лаунчер открывает исходные файлы установленной игры. Сейвы в папке `data` независимы с момента копирования. Для переноса более свежего прогресса используйте импорт сохранений, предварительно сделав резервную копию.

В этой сборке нет декодера NTC и Texture Cache v2. В опубликованной Alpha эти функции не были подключены к обработке текстур. Работают исходные загрузка текстур и кеширование Vodka. Готовые шейдеры могут потребовать пересборки при изменении драйвера или параметров рендеринга.

## Что изменено

- Сохранён расчёт бюджета VRAM из 0.7.6 с учётом уже зарезервированной памяти. Перед передачей текстуры проверяется, что и приёмник, и задание загрузки ещё актуальны. Повторное ожидание того же завершённого задания прерывается.
- Ожидания CPU при сбое очереди подгрузки делят один лимит в 10 секунд. При смене разрешения с генерацией кадров обе очереди делят 30 секунд. Потеря устройства прерывает ожидание. Эти лимиты относятся к исключительным ситуациям.
- При задержках от 50 мс ищите в логах `deferred lists: submission time on the calling thread`. Поле `total_us` показывает общее время, `sleep_us` — время ожидания, `inline_us` — время работы в вызывающем потоке. Все значения в микросекундах. Эти записи не измеряют время всего кадра или чистое время GPU. Переменная среды `LARP_THIN_TRACE_MS=0` отключает замер. Положительное число задаёт собственный порог и включает более подробный сбор данных.
- Лаунчер использует штатные команды запуска и подготовки шейдеров Vodka 0.7.6. Добавлены оформление Absidian, переключение языка и отдельное имя ярлыка.

## Сборка из корня репозитория

Проверенная среда использует Rust 1.98.1, MSVC x64, Windows SDK с DXC, Node.js 24 и pnpm 11.25. Понадобится консоль разработчика PowerShell с доступными cargo, dxc и pnpm. Для повторной сборки с уже скачанными зависимостями можно заменить `--locked` на `--frozen` в командах Cargo.

```powershell
$env:VODKA_BUILD_ID = 'absidian-076-local-0f331e0875b1-r1'
$env:VODKA_SOURCE_COMMIT = '0f331e0875b1fec4acfb663a098a4d4bd7bc0fdc'
$env:DXC = (Get-Command dxc.exe).Source
$env:CARGO_ENCODED_RUSTFLAGS = $null
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
$env:CARGO_PROFILE_RELEASE_LTO = 'fat'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
cargo build --locked --release --target x86_64-pc-windows-msvc -p larp --features larp-gpu/v8-texture-route-seam
$env:RUSTFLAGS = $null
$env:CARGO_PROFILE_RELEASE_LTO = $null
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = $null
Push-Location -LiteralPath launcher
pnpm install --frozen-lockfile
pnpm run build
node --test tests/*.test.mjs
Push-Location -LiteralPath src-tauri
cargo build --locked --release --target x86_64-pc-windows-msvc
cargo test --locked --release --target x86_64-pc-windows-msvc
Pop-Location
Pop-Location
cargo test --locked --workspace --lib --features larp-gpu/v8-texture-route-seam
cargo test --locked -p larp --tests --features larp-gpu/v8-texture-route-seam
cargo test --locked -p larp-gpu --test v072_cache_compat --features v8-texture-route-seam
cargo test --locked -p larp-gpu --lib --features v8-texture-route-seam,abcent-private-playtest nvprofile
```

В отдельном каталоге с ресурсами версии 0.7.6 разместите собранные `vodka.exe` и `larp-launcher.exe`. Последний должен называться `vodka-launcher.exe`. Создайте рядом пустой файл `vodka-portable.txt`. Сохранения, настройки, сторонние библиотеки и кеш в Git не входят.
