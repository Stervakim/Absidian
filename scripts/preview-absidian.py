"""Stage the new visual layer on a fresh copy of the archived launcher sources."""
import argparse
from hashlib import sha256
from pathlib import Path
from shutil import copyfile
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[1]
ARCHIVE = ROOT / "downloads/Absidian-v0.0.8-Alpha-Launcher-Corresponding-Source.zip"
DIGEST = "385e105335255b1d80decb53807bed3618cf2e0f20c230893cacf3369a4d8b4b"


def stage(destination: Path) -> None:
    if sha256(ARCHIVE.read_bytes()).hexdigest() != DIGEST:
        raise SystemExit("Unexpected source archive. Check downloads/SHA256SUMS.")
    destination.mkdir(parents=True, exist_ok=False)
    with ZipFile(ARCHIVE) as source:
        source.extractall(destination)
    # The archived checksums describe only the untouched inputs.
    (destination / "SHA256SUMS").rename(destination / "SHA256SUMS.original")
    ui = destination / "launcher/src"
    for asset in ("absidian.css", "absidian.svg", "obsidian.webp"):
        copyfile(ROOT / "launcher/src" / asset, ui / asset)
    with (ui / "main.ts").open("a", encoding="utf-8") as entry:
        entry.write("\nimport './absidian.css'\n")
    print(f"Design preview staged in {ui.parent}. The release ZIP is unchanged.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="New directory for the preview")
    stage(parser.parse_args().destination)
