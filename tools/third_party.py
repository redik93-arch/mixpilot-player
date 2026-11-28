#!/usr/bin/env python3
# Чужие библиотеки в готовых программах: список с лицензиями и тексты лицензий одним файлом.
# Copyright (C) 2026 MixPilot authors. GPL-3.0-or-later, см. LICENSE.
#
# Запуск из корня репозитория:  python tools/third_party.py dist/THIRD-PARTY.txt
# Берёт у cargo те библиотеки, которые попадают в mixpilot-audio и mixpilot-probe при сборке для
# Windows с ASIO (инструменты сборки и тестов в программы не входят и в список не идут), и
# складывает их файлы лицензий. Одинаковые тексты печатаются один раз.
import hashlib
import json
import subprocess
import sys
from pathlib import Path

TARGET = "x86_64-pc-windows-msvc"
FEATURES = "mixpilot-audio/asio,mixpilot-probe/asio"
PROGRAMS = {"mixpilot-audio", "mixpilot-probe"}
LICENSE_NAMES = ("license", "licence", "copying", "notice", "copyright", "unlicense")


def main() -> int:
    # В окне сборки Windows кодировка вывода может не знать кириллицы.
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    if len(sys.argv) != 2:
        print("нужен один аргумент: куда записать файл", file=sys.stderr)
        return 2
    out = Path(sys.argv[1])
    cargo = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked",
         "--filter-platform", TARGET, "--features", FEATURES],
        check=True, stdout=subprocess.PIPE,
    )
    meta = json.loads(cargo.stdout.decode("utf-8"))
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    ours = set(meta["workspace_members"])

    # Обход от программ по обычным зависимостям: то, что линкуется в exe.
    linked = set()
    stack = [i for i in ours if packages[i]["name"] in PROGRAMS]
    if len(stack) != len(PROGRAMS):
        print("в рабочем пространстве нет одной из программ", file=sys.stderr)
        return 1
    while stack:
        pkg = stack.pop()
        if pkg in linked:
            continue
        linked.add(pkg)
        for dep in nodes[pkg]["deps"]:
            if any(kind["kind"] is None for kind in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    foreign = sorted((packages[i] for i in linked - ours), key=lambda p: (p["name"], p["version"]))

    texts = {}   # отпечаток текста -> (номер, имя файла, текст, [кто ссылается])
    rows = []
    without = []
    for p in foreign:
        refs = []
        folder = Path(p["manifest_path"]).parent
        for f in sorted(folder.iterdir()):
            if not f.is_file() or not f.name.lower().startswith(LICENSE_NAMES):
                continue
            text = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            if not text:
                continue
            key = hashlib.sha256(" ".join(text.split()).encode("utf-8")).hexdigest()
            if key not in texts:
                texts[key] = (len(texts) + 1, f.name, text, [])
            texts[key][3].append(f"{p['name']} {p['version']}")
            refs.append(texts[key][0])
        if not refs:
            without.append(p["name"])
        rows.append((p, refs))

    lines = [
        "Чужие библиотеки в программах mixpilot-audio и mixpilot-probe",
        "=============================================================",
        "",
        "Сами программы: GNU General Public License версии 3 или более поздней, текст в LICENSE.txt.",
        "Исходный код: https://github.com/redik93-arch/mixpilot-player",
        "",
        "Сборка для Windows с ASIO включает код Steinberg ASIO SDK, использованный на условиях GPLv3.",
        "ASIO is a trademark and software of Steinberg Media Technologies GmbH.",
        "",
        "Ниже библиотеки, которые вошли в программы, их лицензии и где взят текст лицензии",
        "(номер в квадратных скобках, сами тексты в конце файла).",
        "",
    ]
    for p, refs in rows:
        where = " ".join(f"[{n}]" for n in refs) if refs else "текст в пакет не вложен, см. репозиторий"
        lines.append(f"{p['name']} {p['version']} | {p.get('license') or 'лицензия не указана'} | "
                     f"{p.get('repository') or 'репозиторий не указан'} | {where}")
    lines += ["", "", "Тексты лицензий", "==============="]
    for number, name, text, users in sorted(texts.values()):
        lines += ["", "-" * 78, f"[{number}] {name}: {', '.join(users)}", "-" * 78, "", text]
    out.parent.mkdir(parents=True, exist_ok=True)
    # Байтами: в Windows запись текста сама превратила бы каждый перевод строки в два.
    # С меткой UTF-8 в начале, чтобы Блокнот старых Windows 10 не гадал кодировку.
    text = "\r\n".join("\n".join(lines).split("\n")) + "\r\n"
    out.write_bytes(text.encode("utf-8-sig"))
    print(f"{out}: библиотек {len(rows)}, разных текстов лицензий {len(texts)}")
    if without:
        print("без вложенного текста лицензии: " + ", ".join(without))
    return 0


if __name__ == "__main__":
    sys.exit(main())
