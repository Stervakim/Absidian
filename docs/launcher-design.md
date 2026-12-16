# Absidian interface / Интерфейс Absidian

[English](../README.md) · [Русский](../README.ru.md)

The editable launcher lives in [launcher/](../launcher/). Its source version follows the underlying VODKA tree. The release archive has a separate version and different features. Screenshots in the project overview use a browser test fixture with simulated Tauri responses.

Рабочая версия находится в [launcher/](../launcher/). Она сохраняет нумерацию исходного дерева VODKA. У архива релиза своя версия и другой набор функций. В снимках интерфейса для README браузер подставляет тестовые ответы вместо данных Tauri.

## Frontend / Веб-интерфейс

Use Node.js 24 and pnpm 11. Run from the repository root. / Нужны Node.js 24 и pnpm 11. Команды выполняются из корня репозитория.

```sh
cd launcher
pnpm install --frozen-lockfile
pnpm run build
pnpm test
```

The desktop shell supplies the launcher state. A standalone Vite tab does not provide native commands. The Windows build also needs Rust, MSVC, the Windows SDK, DXC and WebView2. Run `./scripts/check.ps1 -Scope Launcher` in PowerShell from the repository root for the Windows checks.

Данные окна и команды предоставляет Tauri. Обычная вкладка Vite не подключена к системе. Для проверки Windows-сборки также нужны Rust, MSVC, Windows SDK, DXC и WebView2. В PowerShell из корня проекта выполните `./scripts/check.ps1 -Scope Launcher`.

## Archived interface / Архивный интерфейс

To try the visual layer on the existing branded source, run this from the repository root with Python 3.9+. Choose a new destination. The script verifies the ZIP, extracts the source and adds the stylesheet and assets to the copy only. Native feature flags, the Play restriction and texture status logic stay intact. The original checksums describe the unmodified files only.

Чтобы примерить оформление на фирменный интерфейс из архива, запустите команду из корня проекта с Python 3.9+. Укажите новую папку. Скрипт проверит ZIP, распакует исходники и подключит стили и графику только в копии. Флаги сборки, блокировка запуска и логика статусов текстур сохранятся. Исходные контрольные суммы относятся только к файлам до изменений.

```sh
python scripts/preview-absidian.py ../absidian-ui
cd ../absidian-ui/launcher
pnpm install --frozen-lockfile --ignore-scripts
pnpm run build
pnpm test
```

See the extracted `README-ALPHA.md` for native build constraints. Keep these modified sources separate from the published release. / Ограничения нативной сборки описаны в распакованном `README-ALPHA.md`. Храните изменённые исходники отдельно от релиза.

## Assets / Графика

The interface reuses the project's [vector mark](../launcher/src/absidian.svg). The obsidian artwork was generated for this design. The banner uses Archivo under its [font license](../launcher/src/fonts/).

В интерфейсе использован [фирменный знак](../launcher/src/absidian.svg) проекта. Иллюстрация обсидиана сгенерирована для этого оформления. В обложке использован шрифт [Archivo](../launcher/src/fonts/).
