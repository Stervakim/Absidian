"""Offline pack step for the portable Windows test build."""
import argparse
from pathlib import Path
import json
import subprocess
import sys


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--retry-rejected", action="store_true", help="повторить ранее отклонённые образцы")
    options = parser.parse_args()
    root = Path(__file__).resolve().parent
    work = root / "incoming"
    if not work.is_dir() or not any(work.glob("*.bc")):
        print("Нет образцов. Включи NTC или «Сбор текстур», поиграй и закрой игру.")
        return 2
    print("Сжимаю до 64 текстур. Прогресс и причины пропусков сохраняются в ntc/prepare.jsonl.")
    cmd = [sys.executable, "-B", str(root / "pack.py"), "--root", str(root),
           "--limit", "64", "--steps", "4000", "--bpp", "2.0", "--min-psnr", "35"]
    if options.retry_rejected:
        cmd.append("--retry-rejected")
    summary = None
    with subprocess.Popen(cmd, stdout=subprocess.PIPE, text=True) as proc:
        for line in proc.stdout:
            item = json.loads(line)
            if "packed" in item:
                summary = item
            elif item.get("status") == "packed":
                print(f"{item['width']}×{item['height']}  {item['bc_bytes']} → {item['ntc_bytes']} байт")
            else:
                print("Пропуск.", item["reason"][:150])
    if not summary or proc.returncode not in (0, 1):
        print("Не удалось подготовить набор. Проверь сообщения выше.")
        return proc.returncode or 2
    print(f"Готово новых файлов {summary['packed']}. Уже были готовы {summary['skipped']}. "
          f"Отклонено {summary['rejected']}. Некорректных файлов {summary['invalid']}.")
    print(f"Меньше 32 КиБ пропущено {summary['small']}. Ранее отклонено {summary['previous']}.")
    if summary["remaining"]:
        print(f"В очереди ещё {summary['remaining']}. Снова запусти Pack-NTC.cmd после выхода из игры.")
    if summary["packed"] + summary["skipped"]:
        print("В лаунчере выбери «Дополнительно» → NTC → «Вкл.» и повтори тот же маршрут.")
        return 1 if summary["invalid"] else 0
    print("Ни один образец не прошёл проверку. Игра продолжит использовать BCn.")
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
