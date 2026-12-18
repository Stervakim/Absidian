# Absidian 0.1.1

**[Скачать для Windows x64](https://github.com/Stervakim/Absidian/releases/download/v0.1.1/absidian-win64.zip)** · [English](README.md) · [Описание релиза](https://github.com/Stervakim/Absidian/releases/tag/v0.1.1) · [SHA-256](https://github.com/Stervakim/Absidian/releases/download/v0.1.1/SHA256SUMS.txt)

Absidian объединяет неофициальный лаунчер для Windows и ядро совместимости с GTA VI на базе [VODKA](https://github.com/skuza-oss/vodka). Проект не связан с Rockstar Games. Файлы игры в архив не входят.

## Как установить или обновить

- **С версии 0.1.0 или 0.0.9A** — закройте игру, нажмите «Обновления» в лаунчере и подтвердите перезапуск.
- **При первой установке или если кнопки нет** — распакуйте `absidian-win64.zip` в новую папку с правом записи и откройте `AbsidianLauncher.exe`. Сохраните прежнюю папку, пока не проверите настройки и сохранения.

## Что нового

В 0.1.1 повысили приоритет потоков, которые переводят графические команды, когда игра ждёт их выполнения. Сократили блокировки при поиске текстур, повторные ожидания копирования и выделения памяти. Сохранили три режима экономии VRAM, Texture Cache v2 и поддержку NTC. При первом появлении нового графического конвейера возможны задержки.

## Исходники и разработка

Для сборки опубликованной версии используйте [исходники v0.1.1](https://github.com/Stervakim/Absidian/tree/v0.1.1) и [инструкцию по сборке](https://github.com/Stervakim/Absidian/blob/v0.1.1/SOURCE.md). В ветке по умолчанию находятся описание проекта и материалы разработки.

[Руководство](https://github.com/Stervakim/Absidian/blob/v0.1.1/ABSIDIAN.ru.md) · [Предыдущие релизы](https://github.com/Stervakim/Absidian/releases) · [Разработка NTC и Texture Cache v2](engineering/) · [Как помочь](CONTRIBUTING.md) · [GPL-3.0](LICENSE)
