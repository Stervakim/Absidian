"""Offline pack step for the portable Windows test build."""
from pathlib import Path
import json
import subprocess
import sys


def main():
    root = Path(__file__).resolve().parent
    work = root / "incoming"
    if not work.is_dir() or not any(work.glob("*.bc")):
        print("Нет образцов. Включи «Сбор текстур», поиграй и закрой игру.")
        return 2
    print("Сжимаю до 64 текстур. Прогресс и причины пропусков сохраняются в ntc/prepare.jsonl.")
    cmd = [sys.executable, "-B", str(root / "pack.py"), "--root", str(root),
           "--limit", "64", "--steps", "4000", "--bpp", "2.0", "--min-psnr", "35"]
    summary = None
    with (root / "prepare.jsonl").open("a", encoding="utf-8") as log, \
            subprocess.Popen(cmd, stdout=subprocess.PIPE, text=True) as proc:
        for line in proc.stdout:
            log.write(line)
            log.flush()
            item = json.loads(line)
            if "packed" in item:
                summary = item
            elif item.get("status") == "packed":
                print(f"{item['width']}×{item['height']}  {item['bc_bytes']} → {item['ntc_bytes']} байт")
            else:
                print("Пропуск.", item["reason"][:150])
    if not summary:
        print("Не удалось подготовить набор. Проверь сообщения выше.")
        return proc.returncode or 2
    print(f"Готово новых файлов {summary['packed']}. Уже были готовы {summary['skipped']}. "
          f"Отклонено {summary['rejected']}.")
    if summary["packed"] + summary["skipped"]:
        print("В лаунчере выбери «Дополнительно» → NTC → «Вкл.» и повтори тот же маршрут.")
        return 0
    print("Ни один образец не прошёл проверку. Игра продолжит использовать BCn.")
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
