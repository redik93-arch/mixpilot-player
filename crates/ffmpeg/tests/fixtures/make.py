#!/usr/bin/env python3
# Пробные записи для проверок crates/ffmpeg: одна и та же секунда звука в разных форматах.
# Copyright (C) 2026 MixPilot authors. GPL-3.0-or-later, см. LICENSE.
#
# Звук посчитан, чужих записей здесь нет: слева тон ползёт вверх, справа вниз, оба с редкими щелчками, по
# которым видно любой сдвиг. Нужны программы ffmpeg и lame:
#   python3 crates/ffmpeg/tests/fixtures/make.py
import array
import math
import subprocess
import sys
import wave
from pathlib import Path

HERE = Path(__file__).parent
RATE = 44100
QUIET = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y"]
# движущаяся картинка, 10 кадров в секунду
PICTURE = ["-f", "lavfi", "-i", "testsrc=size=64x64:rate=10"]


def sound():
    left = right = 0.0
    for n in range(RATE):
        share = n / RATE
        left += 2 * math.pi * (200 + 3000 * share) / RATE
        right += 2 * math.pi * (2500 - 2000 * share) / RATE
        # тон то громче, то тише: по одному ровному тону сдвиг не увидеть
        loud = 0.35 + 0.25 * math.sin(2 * math.pi * 3 * share)
        click = 0.3 if n % 11025 in (3000, 3001, 3002) else 0.0
        for value in (loud * math.sin(left) + click, loud * math.sin(right) - click):
            yield round(value * 32767)


def run(*command):
    done = subprocess.run(command, cwd=HERE, capture_output=True, text=True)
    if done.returncode:
        sys.exit(f"{' '.join(command)}\n{done.stderr}")


def encode(name, *options):
    run(*QUIET, "-i", "original.wav", *options, "-bitexact", name)


with wave.open(str(HERE / "original.wav"), "wb") as out:
    out.setnchannels(2)
    out.setsampwidth(2)
    out.setframerate(RATE)
    out.writeframes(array.array("h", sound()).tobytes())

# mp3 с названием и обложкой, как из магазина
run(*QUIET, *PICTURE, "-frames:v", "1", "cover.png")
run("lame", "--quiet", "-b", "128", "--tt", "Проба", "--ti", "cover.png", "original.wav", "tone.mp3")
(HERE / "cover.png").unlink()
encode("tone.m4a", "-c:a", "aac", "-b:a", "128k")
encode("tone.ogg", "-c:a", "libvorbis", "-q:a", "4")
encode("tone.opus", "-c:a", "libopus", "-b:a", "96k")
encode("tone.wma", "-c:a", "wmav2", "-b:a", "128k")
# без потерь: 16 бит и 24 бита
encode("exact.flac", "-c:a", "flac")
encode("exact.m4a", "-c:a", "alac")
encode("exact24.flac", "-af", "volume=0.7", "-c:a", "flac", "-sample_fmt", "s32")
# звук фильма: шесть каналов, слева и справа — наша секунда, в остальных тихо
encode("film.ac3", "-af", "pan=5.1|FL=c0|FR=c1", "-c:a", "ac3", "-b:a", "192k")
# видео со звуком и без него
encode("video.mp4", *PICTURE, "-t", "1", "-c:v", "mpeg4", "-c:a", "aac", "-b:a", "128k")
run(*QUIET, *PICTURE, "-t", "0.3", "-c:v", "mpeg4", "-bitexact", "silent.mp4")
