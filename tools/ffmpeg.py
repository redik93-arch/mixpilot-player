#!/usr/bin/env python3
# Исходники FFmpeg для crates/ffmpeg: взять из полного выпуска только то, что нужно для чтения звука.
# Copyright (C) 2026 MixPilot authors. GPL-3.0-or-later, см. LICENSE.
#
# Нужен, только когда меняется выпуск FFmpeg или список форматов: сборка программ берёт то, что уже
# лежит в crates/ffmpeg/vendor и crates/ffmpeg/config, и ничего не скачивает.
#
# Запуск на Linux из корня репозитория (нужны gcc и make):
#   python3 tools/ffmpeg.py <папка с распакованным FFmpeg> <рабочая папка>
# Скрипт собирает FFmpeg со списком форматов отсюда, смотрит, какие файлы из него понадобились прослойке
# crates/ffmpeg/shim, и заменяет ими vendor. Готовые списки форматов он кладёт в config. Файл
# config/config.h написан руками, один на все системы: скрипт проверяет, что в нём есть всё, о чём
# спрашивают исходники, и говорит, где наши ответы отличаются от ответов самого FFmpeg на Linux.
import os
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

# Выпуск FFmpeg: https://github.com/FFmpeg/FFmpeg/releases/tag/n9.0.3
VERSION = "9.0.3"

# Чем сжат звук. Там, где распаковщиков два, взят тот, что считает числами с плавающей точкой.
DECODERS = """
    mp1float mp2float mp3float mp3adufloat mp3on4float
    aac aac_latm ac3 eac3 dca truehd mlp
    alac als flac ape tak tta wavpack shorten wmalossless ralf dst
    vorbis opus speex
    wmav1 wmav2 wmapro wmavoice
    amrnb amrwb gsm gsm_ms g723_1 g729 qcelp evrc ilbc truespeech dss_sp
    atrac1 atrac3 atrac3al atrac3p atrac3pal atrac9
    cook sipr ra_144 ra_288
    mpc7 mpc8 qdm2 qdmc mace3 mace6 nellymoser twinvq metasound qoa sbc dvaudio
    dsd_lsbf dsd_msbf dsd_lsbf_planar dsd_msbf_planar
    adpcm_ms adpcm_ima_wav adpcm_ima_qt adpcm_yamaha adpcm_swf adpcm_ct adpcm_g722 adpcm_g726
    adpcm_g726le adpcm_sbpro_2 adpcm_sbpro_3 adpcm_sbpro_4 adpcm_xa
    pcm_alaw pcm_mulaw pcm_vidc pcm_bluray pcm_dvd
    pcm_f16le pcm_f24le pcm_f32be pcm_f32le pcm_f64be pcm_f64le
    pcm_s8 pcm_s8_planar pcm_s16be pcm_s16be_planar pcm_s16le pcm_s16le_planar
    pcm_s24be pcm_s24le pcm_s24le_planar pcm_s32be pcm_s32le pcm_s32le_planar pcm_s64be pcm_s64le
    pcm_u8 pcm_u16be pcm_u16le pcm_u24be pcm_u24le pcm_u32be pcm_u32le
"""
# В каких файлах он лежит: звук и видео, из которого берётся звук.
DEMUXERS = """
    aac ac3 aea aiff amr amrnb amrwb ape asf au avi caf dsf dss dts dtshd dv eac3 flac flv
    g722 g723_1 g726 g729 gsm iff ilbc ircam loas matroska mlp mov mp3 mpc mpc8 mpegps mpegts mxf
    nistsphere ogg oma qcp qoa rm sbc shorten sox spdif tak truehd tta voc vqf w64 wav wtv wv xwma
"""
PARSERS = "aac aac_latm ac3 amr cook dca dvaudio flac g723_1 g729 gsm mlp mpegaudio opus sbc sipr tak vorbis"

OPTIONS = [
    "--disable-everything", "--disable-programs", "--disable-doc", "--disable-network", "--disable-autodetect",
    "--disable-avdevice", "--disable-avfilter", "--disable-swscale", "--disable-debug",
    # без ассемблера: одинаковые исходники и одинаковый звук на всех компьютерах, nasm для сборки не нужен
    "--disable-asm", "--disable-x86asm", "--disable-inline-asm",
    "--enable-protocol=file",
]

# Списки форматов, которые пишет configure. На всех системах они одинаковы.
LISTS = [
    "config_components.h",
    "libavcodec/bsf_list.c", "libavcodec/codec_list.c", "libavcodec/parser_list.c",
    "libavformat/demuxer_list.c", "libavformat/muxer_list.c", "libavformat/protocol_list.c",
    "libavutil/avconfig.h", "libavutil/ffversion.h",
]
# То, что нужно не на Linux: замены заголовков для Windows и Mac.
ELSEWHERE = [
    "compat/atomics/win32/stdatomic.h", "compat/dispatch_semaphore/semaphore.h", "compat/stdbit/stdbit.h",
    "compat/w32pthreads.h", "libavutil/wchar_filename.h",
]
LICENSES = ["COPYING.LGPLv2.1", "LICENSE.md", "RELEASE"]

ROOT = Path("crates/ffmpeg")


def run(command, folder):
    done = subprocess.run(command, cwd=folder, capture_output=True, text=True)
    if done.returncode:
        sys.exit(f"{' '.join(command)[:200]}\n{done.stdout[-2000:]}{done.stderr[-4000:]}")
    return done.stdout


def configure(source: Path, build: Path):
    lists = [f"--enable-{kind}={','.join(names.split())}"
             for kind, names in (("decoder", DECODERS), ("demuxer", DEMUXERS), ("parser", PARSERS))]
    build.mkdir(parents=True, exist_ok=True)
    run([str(source / "configure"), *OPTIONS, *lists], build)
    # configure молчит, если имени из списка не знает: сверяемся с тем, что вышло
    components = (build / "config_components.h").read_text()
    for kind, names in (("DECODER", DECODERS), ("DEMUXER", DEMUXERS), ("PARSER", PARSERS)):
        for name in names.split():
            if f"#define CONFIG_{name.upper()}_{kind} 1\n" not in components:
                sys.exit(f"у FFmpeg {VERSION} нет {kind.lower()} {name}")


def objects(source: Path, build: Path):
    """Какие файлы .c вошли в программу, которая только открывает файлы через прослойку."""
    run(["make", f"-j{os.cpu_count()}"], build)
    main = build / "main.c"
    main.write_text('#include "sound.h"\n'
                    "int main(void) { return !mp_sound_open(0, 0, 0, 0, 0, 0, 0) + mp_sound_next(0, 0); }\n")
    libraries = [f"lib{name}/lib{name}.a" for name in ("avformat", "avcodec", "swresample", "avutil")]
    shim = (ROOT / "shim").resolve()
    run(["gcc", "-O2", f"-I{build}", f"-I{source}", f"-I{shim}", str(main), str(shim / "sound.c"), "-o", "main",
         "-Wl,-Map=main.map", *libraries, "-lm", "-pthread"], build)
    # в библиотеке лежат имена без папок: папку находим по собранным файлам
    places = {}
    for file in build.glob("lib*/**/*.o"):
        name = file.relative_to(build).with_suffix("")
        places.setdefault((name.parts[0], name.name), []).append(name.as_posix())
    linked = set(re.findall(r"^(lib\w+)/lib\w+\.a\(([\w-]+)\.o\)", (build / "main.map").read_text(), re.M))
    return sorted(place for pair in linked for place in places[pair])


def needed(source: Path, build: Path, names):
    """Эти файлы, прослойка и всё, что они включают."""
    def includes(command):
        text = run(["gcc", "-MM", "-MT", "x", f"-I{build}", f"-I{source}", f"-I{source}/compat/stdbit",
                    "-D_GNU_SOURCE", *command], build)
        return [Path(os.path.normpath(build / word)) for word in text.replace("\\\n", " ").split()[1:]]

    commands = [["-DHAVE_AV_CONFIG_H", str(source / f"{name}.c")] for name in names]
    commands.append([str((ROOT / "shim" / "sound.c").resolve())])
    found = set()
    with ThreadPoolExecutor() as pool:
        for files in pool.map(includes, commands):
            found.update(file.relative_to(source) for file in files if file.is_relative_to(source))
    return sorted(found | {Path(name) for name in ELSEWHERE + LICENSES})


def macros(text: str):
    return dict(re.findall(r"^#define (\w+)[ \t]*(.*?)[ \t]*$", text, re.M))


def check_config(build: Path, files):
    """В config.h есть всё, о чём спрашивают исходники, и на Linux ответы те же, что у FFmpeg."""
    ours = run(["gcc", "-dM", "-E", str(ROOT.resolve() / "config" / "config.h")], build)
    ours = macros(ours)
    theirs = macros((build / "config.h").read_text())
    words = set()
    for file in files:
        words.update(re.findall(r"\b[A-Z]\w+\b", (ROOT / "vendor" / file).read_text(errors="replace")))
    lost = sorted(name for name in set(theirs) & words if name not in ours)
    if lost:
        sys.exit(f"в config.h нет: {', '.join(lost)}")
    # отличия, на которые мы идём: они перечислены в config.h
    for name in sorted(set(theirs) & words):
        if name.startswith(("HAVE_", "ARCH_", "CONFIG_")) and ours[name] != theirs[name]:
            print(f"  у нас {name} {ours[name]}, у FFmpeg {theirs[name]}")


def main() -> int:
    if len(sys.argv) != 3:
        print("запуск: ffmpeg.py <папка с FFmpeg> <рабочая папка>", file=sys.stderr)
        return 2
    source, build = (Path(name).resolve() for name in sys.argv[1:])
    release = (source / "RELEASE").read_text().strip()
    if release != VERSION:
        print(f"в папке FFmpeg {release}, а нужен {VERSION}", file=sys.stderr)
        return 1
    configure(source, build)
    names = objects(source, build)
    files = needed(source, build, names)
    vendor, config = ROOT / "vendor", ROOT / "config"
    shutil.rmtree(vendor, ignore_errors=True)
    for file in files:
        (vendor / file).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / file, vendor / file)
    for name in LISTS:
        (config / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(build / name, config / name)
    (ROOT / "sources.txt").write_text("".join(f"{name}.c\n" for name in names))
    print(f"FFmpeg {VERSION}: файлов {len(files)}, из них собирается {len(names)}, "
          f"{sum((vendor / file).stat().st_size for file in files) / 1e6:.1f} МБ")
    check_config(build, files)
    return 0


if __name__ == "__main__":
    sys.exit(main())
