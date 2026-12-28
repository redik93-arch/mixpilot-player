#!/usr/bin/env python3
# Чужие библиотеки в готовых программах: список с лицензиями и тексты лицензий одним файлом.
# Copyright (C) 2026 MixPilot authors. GPL-3.0-or-later, см. LICENSE.
#
# Запуск из корня репозитория:
#   python tools/third_party.py dist/THIRD-PARTY.txt                    программы плеера
#   python tools/third_party.py --editor dist-editor/THIRD-PARTY.txt    редактор и программа, которая слушает записи
#   python tools/third_party.py --student dist-student/THIRD-PARTY.txt  окно ученика
# Ключ --mac впереди — те же программы для Mac.
# Берёт у cargo те библиотеки, которые попадают в программы при сборке для Windows или для Mac
# (инструменты сборки и тестов в программы не входят и в список не идут), и складывает их файлы
# лицензий. Одинаковые тексты печатаются один раз.
import hashlib
import json
import subprocess
import sys
from pathlib import Path

WINDOWS = ["x86_64-pc-windows-msvc"]
MAC = ["aarch64-apple-darwin", "x86_64-apple-darwin"]
LICENSE_NAMES = ("license", "licence", "copying", "notice", "copyright", "unlicense")
# Папки внутри пакета, где лежат лицензии вложенных в него чужих файлов (например, шрифтов).
LICENSE_FOLDERS = ("fonts", "licenses", "LICENSES", "lame")

# Шрифты, вшитые в программы с окном.
FONTS = [
    ("Шрифт Tilda Sans 1.009", "OFL-1.1", "https://tilda.cc/lp/tildasans/", "crates/ui/assets/fonts/OFL.txt"),
    ("Шрифт Inter 4.0", "OFL-1.1", "https://github.com/rsms/inter", "crates/ui/assets/fonts/OFL.txt"),
]
FONTS_NOTE = [
    "В программу вшиты шрифты: Tilda Sans (надписи окна), Inter (стрелки и знаки) и шрифты библиотеки egui (Ubuntu Light,",
    "Hack, Noto Emoji, значки). Их лицензии приведены ниже вместе с лицензиями библиотек.",
]

# Библиотеки C и C++, которые вошли в mixpilot-listen: сборка берёт их готовыми вместе с sherpa-onnx 2.0.4.
LISTEN = "crates/listen/licenses"
LISTEN_LIBS = [
    ("ONNX Runtime 1.28.2", "MIT", "https://github.com/microsoft/onnxruntime", f"{LISTEN}/onnxruntime.txt"),
    ("Библиотеки внутри ONNX Runtime", "у каждой своя", "https://github.com/microsoft/onnxruntime",
     f"{LISTEN}/onnxruntime-third-party.txt"),
    ("Eigen 5.0.1", "MPL-2.0", "https://gitlab.com/libeigen/eigen", f"{LISTEN}/onnxruntime-third-party.txt"),
    ("kaldi-decoder 0.6.5", "Apache-2.0", "https://github.com/k2-fsa/kaldi-decoder", f"{LISTEN}/apache-2.0.txt"),
    ("kaldi-hmm-gmm 1.4.0", "Apache-2.0", "https://github.com/csukuangfj/kaldi-hmm-gmm", f"{LISTEN}/kaldi.txt"),
    ("kaldi-native-fbank 1.23.3", "Apache-2.0", "https://github.com/csukuangfj/kaldi-native-fbank",
     f"{LISTEN}/apache-2.0.txt"),
    ("kaldi_native_io 1.23.2", "Apache-2.0", "https://github.com/csukuangfj/kaldi_native_io", f"{LISTEN}/kaldi.txt"),
    ("kaldifst 1.9.2", "Apache-2.0", "https://github.com/k2-fsa/kaldifst", f"{LISTEN}/kaldi.txt"),
    ("OpenFst 1.8.5", "Apache-2.0", "https://github.com/csukuangfj/openfst", f"{LISTEN}/openfst.txt"),
    ("simple-sentencepiece 0.7", "Apache-2.0", "https://github.com/pkufool/simple-sentencepiece",
     f"{LISTEN}/apache-2.0.txt"),
    ("KISS FFT", "BSD-3-Clause", "https://github.com/mborgerding/kissfft", f"{LISTEN}/kissfft.txt"),
    ("utf8proc 2.12.0", "MIT", "https://github.com/JuliaStrings/utf8proc", f"{LISTEN}/utf8proc.txt"),
    ("JSON for Modern C++ 3.12.0", "MIT", "https://github.com/nlohmann/json", f"{LISTEN}/json.txt"),
    ("hclust-cpp", "BSD-2-Clause", "https://github.com/csukuangfj/hclust-cpp", f"{LISTEN}/hclust-cpp.txt"),
]

# Что собирается: программы, с какими возможностями, и что сказать о них в начале файла.
# «extra» — то, что вошло в программу не библиотекой Rust: (название, лицензия, откуда, файл с текстом).
# «mac» — чем отличается сборка для Mac.
SETS = {
    "player": {
        "programs": {"mixpilot-audio", "mixpilot-probe"},
        "features": "mixpilot-audio/asio,mixpilot-probe/asio",
        "title": "Чужие библиотеки в программах mixpilot-audio и mixpilot-probe",
        "own": "Сами программы",
        "listed": "библиотеки, которые вошли в программы",
        "notes": [
            "Сборка для Windows с ASIO включает код Steinberg ASIO SDK, использованный на условиях GPLv3.",
            "ASIO is a trademark and software of Steinberg Media Technologies GmbH.",
        ],
        "extra": [],
        "mac": {
            "programs": {"mixpilot-audio"},
            "features": "",
            "title": "Чужие библиотеки в программе mixpilot-audio",
            "own": "Сама программа",
            "listed": "библиотеки, которые вошли в программу",
            "notes": [],
        },
    },
    "editor": {
        "programs": {"mixpilot-editor", "mixpilot-listen"},
        "features": "",
        "title": "Чужие библиотеки и шрифты в программах mixpilot-editor и mixpilot-listen",
        "own": "Сами программы",
        "listed": "шрифты и библиотеки, которые вошли в программы",
        "notes": [
            "В программу mixpilot-editor вшиты шрифты: Tilda Sans (надписи окна), Inter (стрелки и знаки) и шрифты библиотеки",
            "egui (Ubuntu Light, Hack, Noto Emoji, значки). Их лицензии приведены ниже вместе с лицензиями библиотек.",
            "Файлы mp3 делает LAME, код которой собран вместе с программой (библиотека mp3lame-sys).",
            "Записи не в WAV читает FFmpeg: в программу вошла его часть, которая распаковывает звук. Её исходники лежат в",
            "репозитории программы, в crates/ffmpeg/vendor, без правок, рядом — как её собирают.",
            "",
            "Модели, которыми mixpilot-listen слушает записи, в программы не входят: Studio скачивает их отдельно, когда они",
            "понадобятся, с https://github.com/k2-fsa/sherpa-onnx/releases. Слова — GigaAM v4 (Сбер, MIT), вид звука — CED-mini",
            "(Xiaomi, Apache-2.0), голоса — CAM++ из проекта 3D-Speaker (Alibaba, Apache-2.0).",
        ],
        "extra": [
            *FONTS,
            ("FFmpeg 9.0.3 (часть, которая распаковывает звук)", "LGPL-2.1-or-later", "https://ffmpeg.org",
             "crates/ffmpeg/vendor/COPYING.LGPLv2.1"),
            *LISTEN_LIBS,
        ],
    },
    "student": {
        "programs": {"mixpilot-student"},
        "features": "",
        "title": "Чужие библиотеки и шрифты в программе mixpilot-student",
        "own": "Сама программа",
        "listed": "шрифты и библиотеки, которые вошли в программу",
        "notes": [
            *FONTS_NOTE,
            "Полный пульт в уроке показывает Microsoft Edge WebView2 — часть Windows. В программе только его загрузчик",
            "из WebView2 SDK.",
        ],
        "extra": [
            *FONTS,
            ("Загрузчик WebView2 из Microsoft Edge WebView2 SDK 1.0.3800.47", "BSD-3-Clause",
             "https://www.nuget.org/packages/Microsoft.Web.WebView2", "crates/webview/assets/WebView2-SDK-LICENSE.txt"),
        ],
        "mac": {"notes": FONTS_NOTE, "extra": FONTS},
    },
}


def license_files(folder: Path):
    """Файлы лицензий пакета: в его корне и в папках с вложенными чужими файлами."""
    found = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(LICENSE_NAMES)]
    for name in LICENSE_FOLDERS:
        sub = folder / name
        if sub.is_dir():
            found += [f for f in sorted(sub.iterdir())
                      if f.is_file() and (f.suffix.lower() in (".txt", ".md") or f.name.lower().startswith(LICENSE_NAMES))]
    return found


def main() -> int:
    # В окне сборки Windows кодировка вывода может не знать кириллицы.
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    args = sys.argv[1:]
    mac = args[:1] == ["--mac"]
    if mac:
        args = args[1:]
    kind = "player"
    if args and args[0] in ("--editor", "--student"):
        kind = args[0][2:]
        args = args[1:]
    if len(args) != 1 or args[0].startswith("--"):
        print("запуск: third_party.py [--mac] [--editor | --student] <куда записать файл>", file=sys.stderr)
        return 2
    out = Path(args[0])
    what = {**SETS[kind], **(SETS[kind].get("mac", {}) if mac else {})}
    programs = what["programs"]
    command = ["cargo", "metadata", "--format-version", "1", "--locked"]
    for target in MAC if mac else WINDOWS:
        command += ["--filter-platform", target]
    if what["features"]:
        command += ["--features", what["features"]]
    cargo = subprocess.run(command, check=True, stdout=subprocess.PIPE)
    meta = json.loads(cargo.stdout.decode("utf-8"))
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    ours = set(meta["workspace_members"])

    # Обход от программ по обычным зависимостям: то, что линкуется в exe.
    linked = set()
    stack = [i for i in ours if packages[i]["name"] in programs]
    if len(stack) != len(programs):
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

    def cite(files, user):
        """Учесть тексты лицензий и вернуть их номера."""
        refs = []
        for f in files:
            text = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            if not text:
                continue
            key = hashlib.sha256(" ".join(text.split()).encode("utf-8")).hexdigest()
            if key not in texts:
                texts[key] = (len(texts) + 1, f.name, text, [])
            number, _, _, users = texts[key]
            # один и тот же текст у пакета дважды: два одинаковых файла, а в Windows ещё и папки
            # licenses и LICENSES, которые там одна папка
            if number not in refs:
                users.append(user)
                refs.append(number)
        return refs

    rows = []    # (название с версией, лицензия, откуда, [номера текстов])
    without = []
    for name, license_name, origin, file in what["extra"]:
        refs = cite([Path(file)], name)
        if not refs:
            print(f"нет текста лицензии: {file}", file=sys.stderr)
            return 1
        rows.append((name, license_name, origin, refs))
    for p in foreign:
        refs = cite(license_files(Path(p["manifest_path"]).parent), f"{p['name']} {p['version']}")
        if not refs:
            without.append(p["name"])
        rows.append((f"{p['name']} {p['version']}", p.get("license") or "лицензия не указана",
                     p.get("repository") or "репозиторий не указан", refs))

    lines = [
        what["title"],
        "=" * len(what["title"]),
        "",
        f"{what['own']}: GNU General Public License версии 3 или более поздней, текст в LICENSE.txt.",
        "Исходный код: https://github.com/redik93-arch/mixpilot-player",
        "",
        *what["notes"],
        "",
        f"Ниже {what['listed']}, их лицензии и где взят текст лицензии",
        "(номер в квадратных скобках, сами тексты в конце файла).",
        "",
    ]
    for name, license_name, origin, refs in rows:
        where = " ".join(f"[{n}]" for n in refs) if refs else "текст в пакет не вложен, см. репозиторий"
        lines.append(f"{name} | {license_name} | {origin} | {where}")
    lines += ["", "", "Тексты лицензий", "==============="]
    for number, name, text, users in sorted(texts.values()):
        lines += ["", "-" * 78, f"[{number}] {name}: {', '.join(users)}", "-" * 78, "", text]
    out.parent.mkdir(parents=True, exist_ok=True)
    # Байтами: в Windows запись текста сама превратила бы каждый перевод строки в два.
    # С меткой UTF-8 в начале, чтобы Блокнот старых Windows 10 и TextEdit не гадали кодировку.
    end = "\n" if mac else "\r\n"
    text = end.join("\n".join(lines).split("\n")) + end
    out.write_bytes(text.encode("utf-8-sig"))
    print(f"{out}: библиотек {len(rows)}, разных текстов лицензий {len(texts)}")
    if without:
        print("без вложенного текста лицензии: " + ", ".join(without))
    return 0


if __name__ == "__main__":
    sys.exit(main())
