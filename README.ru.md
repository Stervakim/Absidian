# Absidian 0.1.2

**[Скачать для Windows x64](https://github.com/Stervakim/Absidian/releases/download/v0.1.2/absidian-win64.zip)** · [English](README.md) · [Описание релиза](https://github.com/Stervakim/Absidian/releases/tag/v0.1.2) · [SHA-256](https://github.com/Stervakim/Absidian/releases/download/v0.1.2/SHA256SUMS.txt)

Absidian объединяет неофициальный лаунчер для Windows и ядро совместимости с GTA VI на базе [VODKA](https://github.com/skuza-oss/vodka). Проект не связан с Rockstar Games. Файлы игры в архив не входят.

**Та же картинка. Плавнее езда. Проверь Absidian на своём ПК.** В Absidian 0.1.2 мы разгрузили CPU при подготовке графических команд, объединили отправку готовых команд на GPU и сохранили собственный Texture Cache v2. Ядро продолжаем дорабатывать, и нам нужны тестеры.

**[Скачать 0.1.2](https://github.com/Stervakim/Absidian/releases/tag/v0.1.2) · [Прислать отчёт](https://github.com/Stervakim/Absidian/issues/new?template=playtest_report.yml).** Проедь один и тот же маршрут в Absidian и VODKA на одинаковых настройках. Напиши, на каком железе тестировал, где стало плавнее и где ещё фризит.

## Как установить или обновить

- **С версии 0.1.1, 0.1.0 или 0.0.9A** — закройте игру, нажмите «Обновления» в лаунчере и подтвердите перезапуск.
- **При первой установке или если кнопки нет** — распакуйте `absidian-win64.zip` в новую папку с правом записи и откройте `AbsidianLauncher.exe`. Сохраните прежнюю папку, пока не проверите настройки и сохранения.

## Что нового

В 0.1.2 исправили недогрузку текстур, сократили число обращений к таблице текстур и объединили отправку готовых команд на GPU. В лаунчере и меню F10 появилась анизотропная фильтрация 16×. Она применяется после перезапуска. Режим «Авто» сохраняет прежний ключ кэша конвейеров. Доступны все три режима экономии VRAM, Texture Cache v2 и NTC.

## Исходники и разработка

Для сборки опубликованной версии используйте [исходники v0.1.2](https://github.com/Stervakim/Absidian/tree/v0.1.2) и [инструкцию по сборке](https://github.com/Stervakim/Absidian/blob/v0.1.2/SOURCE.md). В ветке по умолчанию находятся описание проекта и материалы разработки.

[Руководство](https://github.com/Stervakim/Absidian/blob/v0.1.2/ABSIDIAN.ru.md) · [Предыдущие релизы](https://github.com/Stervakim/Absidian/releases) · [Разработка NTC и Texture Cache v2](engineering/) · [Как помочь](CONTRIBUTING.md) · [GPL-3.0](LICENSE)
