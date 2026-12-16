# Absidian 0.7.6 Local

Локальная сборка для Windows x64 на основе [Vodka v0.7.6](https://github.com/skuza-oss/vodka/tree/0f331e0875b1fec4acfb663a098a4d4bd7bc0fdc). Патч GPU и оформление перенесены из [Absidian 0.0.8 Alpha](https://github.com/Stervakim/Absidian/tree/ee41dabfbdf8b092c85dccae371da77953f53047). Сохранена интеграция [DualSense PS5 Parity](https://github.com/Chris346logo/dualsense-ps5-parity) из локальной Vodka. Исходный код распространяется по условиям GPL, см. LICENSE и уведомления авторов в файлах. У внешних библиотек свои лицензии.

## Запуск

Откройте `vodka-launcher.exe` из каталога этой сборки. В заголовке окна должна быть версия 0.7.6 Local. Имена обоих EXE сохранены для совместимости. Перед игрой закройте другую запущенную копию игры. Встроенное обновление из канала Vodka отключено, чтобы оно не заменило локальные файлы.

Файл `vodka-portable.txt` указывает лаунчеру хранить настройки рядом с EXE. В поставленной копии пути к `data`, `cache` и `shader-replace` заданы в `launcher-config.json`. После перемещения каталога проверьте абсолютные пути в настройках. Лаунчер открывает исходные файлы установленной игры. Сейвы в папке `data` независимы с момента копирования. Для переноса более свежего прогресса используйте импорт сохранений, предварительно сделав резервную копию.

### Кэш текстур v2 в Windows

В расширенных настройках лаунчера включите «Кэш текстур v2 (экспериментально)» и нажмите «Играть». По умолчанию переключатель выключен. Для отдельной проверки отключите NTC. Он настраивается независимо, см. [подготовку NTC](tools/ntc/README.ru.md). Включение кэша не требует подготовки шейдеров или обучения текстур.

В основе лежат [патчи 0009 и 0010](https://github.com/Stervakim/Absidian/tree/4810969/experiments/texture-cache-v2). Для поддерживаемых целых двумерных BCn-текстур фоновый поток CPU проверяет хеш исходных блоков и раскладку. При первом обращении он выполняет обычное преобразование, затем передаёт копию активных строк на запись. При повторном запросе проверенные строки копируются в буфер загрузки. Данные NTC в кэш не попадают. Если запись занята, испорчена или отсутствует, игра использует обычную обработку. При заполненной очереди запись пропускается. Операции в потоке игры и частичные загрузки к кэшу не обращаются.

- В Windows используется отдельный каталог `%LOCALAPPDATA%\Absidian-TextureCache-v2` на локальном NTFS. Путь не меняется вместе с папкой игры. Запуск с повышенными правами, перенаправление папки или второй владелец блокировки могут отключить кэш.
- Действуют ограничения прототипа в 256 слотов по первому байту ключа, до 4 МиБ на запись, до 1 ГиБ полезных данных. При совпадении слота проверяется полный ключ. Автоматического вытеснения и ремонта записей нет.
- В журнале движка `ready=true` означает, что хранилище открыто. Смотрите `Texture cache v2: cumulative CPU detile statistics`. Поле `hits` считает фактические подстановки, `writes` — завершённые записи, `bypassed` — отказы при обработке, `occupied` — занятые слоты, `corrupt` — повреждения. В `hit_us` суммируется время успешных обращений в микросекундах вместе с проверками и копированием.
- Хеширование и чтение с диска могут занять больше времени, чем повторная обработка блоков. Проверяйте на одинаковом маршруте при неизменных настройках с выключенным, затем с включённым и прогретым кэшем. Сравнивайте время кадра и число попаданий. Для отдельного замера CPU используйте `cargo test --release --locked -p larp-gpu --features v8-texture-cache-v2-bcn --lib warm_cpu_probe -- --ignored --nocapture`. Этот тест использует синтетические данные и собственный временный каталог.

При самостоятельной сборке оставьте только `v8-texture-cache-v2-bcn`, если NTC не нужен. При прямом запуске движка параметр `ABCENT_TEXTURE_CACHE_V2_REQUEST_V1=1` учитывается только для исполняемого запуска распознанной игры. При обычном запуске через лаунчер переменная передаётся дочернему процессу автоматически.

## Что изменено

- Сохранён расчёт бюджета VRAM из 0.7.6 с учётом уже зарезервированной памяти. Перед передачей текстуры проверяется, что и приёмник, и задание загрузки ещё актуальны. Повторное ожидание того же завершённого задания прерывается.
- Ожидания CPU при сбое очереди подгрузки делят один лимит в 10 секунд. При смене разрешения с генерацией кадров обе очереди делят 30 секунд. Потеря устройства прерывает ожидание. Эти лимиты относятся к исключительным ситуациям.
- При задержках от 50 мс ищите в логах `deferred lists: submission time on the calling thread`. Поле `total_us` показывает общее время, `sleep_us` — время ожидания, `inline_us` — время работы в вызывающем потоке. Все значения в микросекундах. Эти записи не измеряют время всего кадра или чистое время GPU. Переменная среды `LARP_THIN_TRACE_MS=0` отключает замер. Положительное число задаёт собственный порог и включает более подробный сбор данных.
- Лаунчер использует штатные команды запуска и подготовки шейдеров Vodka 0.7.6. Добавлены оформление Absidian, переключение языка и отдельное имя ярлыка.

## Сборка из корня репозитория

Проверенная среда использует Rust 1.98.1, MSVC x64, Windows SDK с DXC, Node.js 24 и pnpm 11.25. Понадобится консоль разработчика PowerShell с доступными cargo, dxc и pnpm. Для повторной сборки с уже скачанными зависимостями можно заменить `--locked` на `--frozen` в командах Cargo.

```powershell
$env:VODKA_BUILD_ID = 'absidian-076-local-cav2-r7'
$env:VODKA_SOURCE_COMMIT = (git rev-parse HEAD)
$env:DXC = (Get-Command dxc.exe).Source
$env:CARGO_ENCODED_RUSTFLAGS = $null
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
$env:CARGO_PROFILE_RELEASE_LTO = 'fat'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
cargo build --locked --release --target x86_64-pc-windows-msvc -p larp --features ntc-onload,v8-texture-cache-v2-bcn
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
cargo test --locked -p larp-gpu --lib --test v072_cache_compat --features ntc-onload,v8-texture-cache-v2-bcn
cargo test --locked -p larp-gpu --lib --test v072_cache_compat --features v8-texture-cache-v2-bcn
cargo test --locked -p larp-gpu --lib --features v8-texture-route-seam,abcent-private-playtest nvprofile
```

В отдельном каталоге с ресурсами версии 0.7.6 разместите собранные `vodka.exe` и `larp-launcher.exe`. Последний должен называться `vodka-launcher.exe`. Создайте рядом пустой файл `vodka-portable.txt`. Сохранения, настройки, сторонние библиотеки и кеш в Git не входят.
