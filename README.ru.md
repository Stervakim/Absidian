# Absidian 0.1.6

**[Скачать для Windows x64](https://github.com/Stervakim/Absidian/releases/download/v0.1.6/absidian-win64.zip)** · [English](README.md) · [Описание релиза](https://github.com/Stervakim/Absidian/releases/tag/v0.1.6) · [SHA-256](https://github.com/Stervakim/Absidian/releases/download/v0.1.6/SHA256SUMS.txt)

Absidian объединяет неофициальный лаунчер для Windows и ядро совместимости с GTA VI на базе [VODKA](https://github.com/skuza-oss/vodka). Проект не связан с Rockstar Games. Файлы игры в архив не входят.

**Помоги сделать езду по городу плавнее.** Тестируем оптимизации процессорной части, сохраняя Texture Cache v2, NTC и три режима экономии видеопамяти.

## Что нового в 0.1.6

- **Адаптивные пакеты команд:** ядро подбирает размер порции команд по числу рабочих потоков.
- **Распределение нагрузки:** если есть свободный поток, ему можно отдать крупный список графических команд, а на вызывающем потоке обработать меньший. Порядок отправки на GPU не меняется.
- **Copy Memo:** результаты поиска буферов переиспользуются при копировании дескрипторов внутри одного списка команд.

## Как установить или обновить

- **С 0.1.5:** закройте игру и откройте «Обновления» в лаунчере.
- **При первой установке, со старой версии или если кнопки нет:** распакуйте `absidian-win64.zip` в отдельную папку с правом записи и запустите `AbsidianLauncher.exe`. Не удаляйте старую установку, пока не проверите настройки и сохранения.

## Помоги протестировать Absidian

Проедь один и тот же маршрут на одинаковых настройках в Absidian и VODKA или сравни 0.1.6 с 0.1.5. В **[отчёте о тесте](https://github.com/Stervakim/Absidian/issues/new?template=playtest_report.yml)** укажи железо и настройки, отметь, где игра подтормаживала, и по возможности приложи журнал лаунчера и FPS без генерации кадров.

## Исходники и разработка

[Исходники v0.1.6](https://github.com/Stervakim/Absidian/tree/v0.1.6) · [Инструкция по сборке](https://github.com/Stervakim/Absidian/blob/v0.1.6/SOURCE.md#windows-x64-build) · [Руководство](https://github.com/Stervakim/Absidian/blob/v0.1.6/ABSIDIAN.ru.md) · [Предыдущие релизы](https://github.com/Stervakim/Absidian/releases) · [Разработка NTC и Texture Cache v2](engineering/) · [Как помочь](CONTRIBUTING.md) · [GPL-3.0](LICENSE)
