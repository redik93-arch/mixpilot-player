#!/usr/bin/env python3
# Готовые библиотеки sherpa-onnx для mixpilot-listen: скачать для этой системы и сверить SHA-256.
# Copyright (C) 2026 MixPilot authors. GPL-3.0-or-later, см. LICENSE.
#
# Запуск из корня репозитория:
#   python tools/sherpa.py <папка>
# Печатает SHERPA_ONNX_ARCHIVE_DIR=<папка>: с этой переменной cargo берёт библиотеки из папки. Без неё он
# скачивает их с GitHub сам, но суммы не сверяет; для работы над кодом этого достаточно.
import hashlib
import re
import sys
import urllib.request
from pathlib import Path

ARCHIVES = {
    "win32": {
        "win-x64-static-MT-Release-lib": "e20324f24f74efd6977b7b17bd21f0304e019c49f57f03fc81b40302c29a2be3",
    },
    "linux": {
        "linux-x64-static-lib": "26b2dcc7d07885bf3d0662c656bd6f8bdd24f83dad024fead68b1571aba052ed",
    },
    # программы для Mac собираются сразу для обоих процессоров
    "darwin": {
        "osx-arm64-static-lib": "9ad41dac6b0dec78a6750a494eb596c9eadce91e0f232bfe1b361b1ced7cd25e",
        "osx-x64-static-lib": "70a47de34c8a1708d80720940b3f197fefef690fd6837e1cbb1772527041a9a2",
    },
}


def version() -> str:
    """Версия из Cargo.lock: библиотеки берутся той же."""
    lock = Path("Cargo.lock").read_text(encoding="utf-8")
    return re.search(r'name = "sherpa-onnx-sys"\nversion = "([^"]+)"', lock.replace("\r\n", "\n")).group(1)


def main() -> int:
    if len(sys.argv) != 2:
        print("запуск: sherpa.py <папка>", file=sys.stderr)
        return 2
    folder = Path(sys.argv[1]).resolve()
    folder.mkdir(parents=True, exist_ok=True)
    release = f"https://github.com/k2-fsa/sherpa-onnx/releases/download/v{version()}"
    for name, want in ARCHIVES[sys.platform].items():
        file = folder / f"sherpa-onnx-v{version()}-{name}.tar.bz2"
        if not file.exists():
            part = file.with_suffix(".part")
            urllib.request.urlretrieve(f"{release}/{file.name}", part)
            part.replace(file)
        got = hashlib.sha256(file.read_bytes()).hexdigest()
        if got != want:
            file.unlink()
            print(f"{file.name}: SHA-256 {got}, а ждали {want}", file=sys.stderr)
            return 1
        print(f"{file.name}: сумма сошлась", file=sys.stderr)
    print(f"SHERPA_ONNX_ARCHIVE_DIR={folder}")
    return 0


if __name__ == "__main__":
    # В окне сборки Windows кодировка вывода может не знать кириллицы.
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    sys.exit(main())
