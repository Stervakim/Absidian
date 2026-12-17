# Absidian R11 · лаунчер 0.0.9 Beta · ядро 0.7.7 NTC

Локальная сборка для Windows x64 на основе [Vodka v0.7.7](https://github.com/skuza-oss/vodka/tree/6a4f304a73eb96a7ba3504a956ec93f4d6527614). Патч GPU и оформление перенесены из [Absidian 0.0.8 Alpha](https://github.com/Stervakim/Absidian/tree/ee41dabfbdf8b092c85dccae371da77953f53047). Сохранена интеграция [DualSense PS5 Parity](https://github.com/Chris346logo/dualsense-ps5-parity) из локальной Vodka. Исходный код распространяется по условиям GPL, см. LICENSE и уведомления авторов в файлах. У внешних библиотек свои лицензии.

## Запуск

Откройте `AbsidianLauncher.exe` из каталога этой сборки. В боковой панели указана версия лаунчера 0.0.9-beta. Ядро в Windows-архиве называется `Absidian.exe`; старые архивы остаются совместимыми. Перед игрой закройте другую запущенную копию игры. Для локальной R11 обновление из публичных выпусков отключено. Подготовьте шейдеры заново в отдельном каталоге кэша R11.

Файл `vodka-portable.txt` указывает лаунчеру хранить настройки рядом с EXE. В поставленной копии пути к `data`, `cache` и `shader-replace` заданы в `launcher-config.json`. После перемещения каталога проверьте абсолютные пути в настройках. Лаунчер открывает исходные файлы установленной игры. Сейвы в папке `data` независимы с момента копирования. Для переноса более свежего прогресса используйте импорт сохранений, предварительно сделав резервную копию.

### Профили R11

В дополнительных настройках выберите профиль перед запуском. Balanced ограничивает число фоновых потоков перевода команд шестью. Smooth отключает отложенную обработку списков. Adaptive повышает приоритет потоков при отставании. Stock возвращает штатный выбор числа потоков и отключает настройку по модели CPU. Остальные изменения R11 сохраняются. Явные параметры LARP имеют приоритет.

По умолчанию в режиме Auto работает модуль SDL с USB-рацией и вибрацией двигателя. Дополнительные эффекты DualSense переключают Auto на HID. Функции старого модуля в этом режиме недоступны. Чтобы вернуть их, отключите дополнительные эффекты и выберите Auto или SDL.

Ветка объединяет изменения Vodka 0.7.7 с нашими патчами. Источники дополнительных изменений: vodka-rdna #236 (CPU), Vodka #3604 (приоритет), #3555 (замеры PSO) и #3695 (DualSense).

### Счётчик текстур NTC

В режимах «Сбор текстур» и «Вкл.» справа вверху видны число найденных текстур, общее количество в архивах игры, процент и остаток (`left`). В разделе «Играть» лаунчер отдельно показывает, для скольких текстур собраны все блоки. Подробности см. в [описании счётчика](tools/ntc/README.ru.md#счётчик-текстур).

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
- Лаунчер использует штатные команды запуска и подготовки шейдеров Vodka 0.7.7. Добавлены оформление Absidian, переключение языка и отдельное имя ярлыка.

### Как собрана локальная R11

Родитель ветки — R10 (66db048). Из Absidian взята версия 0.0.9 Beta (7695523), затем применена разница между тегами Vodka v0.7.6 и v0.7.7 (6a4f304). Дополнительно перенесены изменения 6516ca7, 8474772, ffc65e6 и 08a7328.

Игровой транслятор и его зависимости совпадают с Vodka 0.7.7. Команда `Absidian.exe shader-key` проверяет встроенные таблицы. Патч LF1024 применяется только в отдельной лабораторной копии и меняет ключ кэша.

Локальное ядро собрано с PGO. Для обучения использованы загрузка исполняемого файла без выполнения игры, перевод встроенных шейдеров и выборки из 1 564 программ shaders.rpf, проверки очередей, кэша и пять тестов D3D12. Поездки и боевые сцены в этот профиль не входят. Та же версия драйвера и подготовленные шейдеры важны для сравнения времени кадра.

Команды ниже дают обычную релизную сборку. Для PGO сначала соберите обучающее ядро с дополнительным флагом `-Cprofile-generate=<абсолютный каталог>` и отдельным CARGO_TARGET_DIR. На этапе обучения используйте Thin LTO и 12 блоков генерации кода. Запустите загрузку без `--execute`, перевод шейдеров и выбранные проверки. Объедините локальные файлы .profraw через `llvm-profdata merge -o r11.profdata` из версии LLVM, соответствующей rustc. В финальной сборке замените параметр генерации профиля на `-Cprofile-use=<абсолютный путь к r11.profdata>` и верните Fat LTO. Для лаунчера очистите RUSTFLAGS, сохранив тот же идентификатор сборки.

## Сборка из корня репозитория

Проверенная среда использует Rust 1.98.1, MSVC x64, Windows SDK с DXC, Node.js 24 и pnpm 11.25. Понадобится консоль разработчика PowerShell с доступными cargo, dxc и pnpm. Для повторной сборки с уже скачанными зависимостями можно заменить `--locked` на `--frozen` в командах Cargo.

```powershell
$env:VODKA_SOURCE_COMMIT = (git rev-parse HEAD)
$env:VODKA_BUILD_ID = $env:VODKA_SOURCE_COMMIT.Substring(0,12) + '-' + (Get-Date).ToUniversalTime().ToString('yyyyMMddHHmmss')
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

В отдельном каталоге с ресурсами версии 0.7.7 разместите собранные `vodka.exe` и `larp-launcher.exe`. В Windows-архиве используйте `Absidian.exe` для ядра и `AbsidianLauncher.exe` для лаунчера. Создайте рядом пустой файл `vodka-portable.txt`. Сохранения, настройки, сторонние библиотеки и кеш в Git не входят.

## Состав архива 0.0.8 Beta

Публичная бета собрана кросс-компиляцией с Linux для `x86_64-pc-windows-gnu`. Для воспроизведения используйте Rust 1.98.1, MinGW-w64 GCC 14.2, DXC 1.10.2611, Node.js 24 и pnpm 11.25. Лаунчер и ядро должны иметь один идентификатор сборки. Скрипт PowerShell выше описывает вариант MSVC для Windows.

```bash
export VODKA_SOURCE_COMMIT=$(git rev-parse HEAD)
export VODKA_BUILD_ID="$(git rev-parse --short=12 HEAD)-$(date -u +%Y%m%d%H%M%S)"
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=debuginfo
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
target=x86_64-pc-windows-gnu
features=ntc-onload,v8-texture-cache-v2-bcn
mkdir -p target/static
cp "$(x86_64-w64-mingw32-g++ -print-file-name=libstdc++.a)" target/static/
printf 'EXPORTS\nD3D12SDKPath DATA\nD3D12SDKVersion DATA\n' > target/agility.def
RUSTFLAGS="-C target-cpu=x86-64-v3 -C link-arg=$PWD/target/agility.def -C link-arg=-static" \
  cargo rustc --release --locked --target "$target" -p larp --features "$features" --bin vodka -- -L "native=$PWD/target/static"
RUSTFLAGS="-C target-cpu=x86-64-v3 -C link-arg=-static" \
  cargo rustc --release --locked --target "$target" -p larp-gpu --features "$features" --example ntc_archive -- -L "native=$PWD/target/static"
(cd launcher && pnpm install --frozen-lockfile && pnpm run build && pnpm test)
(cd launcher/src-tauri && CARGO_PROFILE_RELEASE_OPT_LEVEL=2 cargo build --locked --release --target "$target")
```

В архив входят оба EXE, WebView2Loader.dll x64 из webview2-com-sys 0.39.1, ntc_archive.exe, файлы shader-replace, маркер vodka-portable.txt, документация и лицензии. В каталоге ntc находятся скрипты из tools/ntc. Для ntc/runtime использован [встраиваемый Python 3.12.10 x64](https://www.python.org/ftp/python/3.12.10/python-3.12.10-embed-amd64.zip) с Windows-версиями библиотек из requirements.txt. В python312._pth перечислены python312.zip, точка и две точки на отдельных строках. Комплект NVIDIA RTXNTC устанавливается отдельно. Сбор образцов и отображение счётчика обходятся без него.

### Что перенесено в 0.0.9 Beta

Из коммитов [R9](https://github.com/Stervakim/Absidian/commit/4cbcfc30617b7aa1f517e8bbb372558657eaf4e9) и [R10](https://github.com/Stervakim/Absidian/commit/66db04840edf198add7dacaf26b21052e7fd7f8c) перенесены только изменения движка. R9 хранит проверенные записи Texture Cache v2 в ограниченном объёме ОЗУ; режим по-прежнему включается отдельно. R10 экспериментирует с приоритетами потоков, уступкой DirectStorage, параллельной подготовкой представлений буферов и объединением соседних отправок. Выигрыш FPS пока не заявляем.

Техническое авторство R9/R10 сохранено в связанных коммитах. Для R10 соавтор указал подход [VIctory Bogdy](https://github.com/ByBogdy/victory-bogdy), наработки [vodka-rdna](https://github.com/VGLALALA/vodka-rdna/tree/870ddd8a195a184873a14b19ea05d5803a7005b3) и идею из [DarlingLucia](https://github.com/Praisser/DarlingLucia/commit/c75b97f02678feb2dee9f722404ea145a3cb12ec).

### Публикация следующего обновления

Создайте выпуск в Stervakim/Absidian с тегом вида `v0.0.9-beta` (предрелиз), `v0.0.9-beta.2` или `v0.0.9` (стабильный). Версия в лаунчере должна совпадать с тегом без префикса v. Приложите `absidian-win64.zip` и `SHA256SUMS.txt`. Если загрузка вложений недоступна, разместите оба файла в `downloads/` отдельной ветки этого же репозитория и укажите в описании выпуска отдельную строку `<!-- absidian-package:COMMIT -->`, заменив COMMIT полным 40-значным SHA коммита с архивом. Этот вариант работает только у выпусков без вложений. Проверки SHA-256, парности EXE и версии обязательны в обоих случаях.
