"""Bundle the installed Windows Python 3.12 runtime and two pinned NTC libraries."""
import importlib.metadata
from pathlib import Path
import shutil
import sys
import zipfile


def install(target):
    if sys.platform != "win32" or sys.version_info[:2] != (3, 12):
        raise SystemExit("use the Python 3.12 Windows venv from requirements.txt")
    source = Path(sys.base_prefix)
    target.mkdir(parents=True, exist_ok=False)
    for name in ("python.exe", "python3.dll", "python312.dll", "LICENSE.txt",
                 "vcruntime140.dll", "vcruntime140_1.dll"):
        shutil.copy2(source / name, target / name)
    for pattern in ("*.pyd", "*.dll"):
        for path in (source / "DLLs").glob(pattern):
            if not path.name.startswith(("_tkinter", "tk86", "tcl86", "_test")):
                shutil.copy2(path, target)
    lib = source / "Lib"
    with zipfile.ZipFile(target / "python312.zip", "w", zipfile.ZIP_DEFLATED) as z:
        for path in lib.rglob("*.py"):
            rel = path.relative_to(lib)
            if not {"test", "tests", "site-packages", "idlelib", "tkinter", "ensurepip"}.intersection(rel.parts):
                z.write(path, rel.as_posix())
    for line in Path(__file__).with_name("requirements.txt").read_text().splitlines():
        name, version = line.split("==")
        dist = importlib.metadata.distribution(name)
        if dist.version != version:
            raise ValueError(f"{name} must be {version}")
        for item in dist.files:
            if ".." in item.parts or item.is_absolute() or item.suffix == ".pyc":
                continue
            dst = target / item
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(dist.locate_file(item), dst)
    (target / "python312._pth").write_text("python312.zip\n.\n..\n", encoding="ascii")


if __name__ == "__main__":
    install(Path(sys.argv[1]))
