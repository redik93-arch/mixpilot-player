//! Сборка FFmpeg и прослойки к нему.
//!
//! Исходники лежат в `vendor`, настройки — в `config`, какие файлы собирать — в `sources.txt`: всё это
//! готовит `tools/ffmpeg.py`. Здесь ничего не скачивается и ничего, кроме компилятора C, не нужно.

use std::env;
use std::path::Path;

fn main() {
    for path in ["build.rs", "config", "shim", "sources.txt", "vendor"] {
        println!("cargo::rerun-if-changed={path}");
    }
    // прослойка — раньше библиотеки, которую она зовёт: так просят компоновщики Linux и MinGW
    let mut shim = compiler();
    shim.file("shim/sound.c").warnings(true).extra_warnings(true);
    // за заголовки FFmpeg мы не отвечаем
    shim.flag_if_supported("-Wno-unused-parameter")
        .flag_if_supported("-Wno-sign-compare");
    shim.compile("mixpilot_sound");

    let list = std::fs::read_to_string("sources.txt").expect("нет sources.txt: его пишет tools/ffmpeg.py");
    let mut ffmpeg = compiler();
    ffmpeg.warnings(false).define("HAVE_AV_CONFIG_H", None);
    for name in list.lines().filter(|name| !name.is_empty()) {
        ffmpeg.file(Path::new("vendor").join(name));
    }
    ffmpeg.compile("mixpilot_ffmpeg");
    if target("OS") == "linux" {
        println!("cargo::rustc-link-lib=m");
    }
}

fn target(what: &str) -> String {
    env::var(format!("CARGO_CFG_TARGET_{what}")).unwrap_or_default()
}

/// Компилятор с теми же ключами, которые дал бы ему configure.
fn compiler() -> cc::Build {
    let mut build = cc::Build::new();
    build
        .std("c17")
        // без оптимизации FFmpeg не собирается: он рассчитывает, что компилятор выбросит вызовы частей,
        // которые выключены
        .opt_level(3)
        .include("config")
        .include("vendor")
        .include("vendor/compat/stdbit")
        .define("_ISOC11_SOURCE", None)
        .define("_FILE_OFFSET_BITS", "64")
        .define("_LARGEFILE_SOURCE", None);
    if target("OS") == "windows" {
        build
            .define("WIN32_LEAN_AND_MEAN", None)
            .define("_WIN32_WINNT", "0x0600");
    }
    if target("ENV") == "msvc" {
        build
            .include("vendor/compat/atomics/win32")
            .define("_USE_MATH_DEFINES", None)
            .define("_CRT_SECURE_NO_WARNINGS", None)
            .define("_CRT_NONSTDC_NO_WARNINGS", None)
            .flag("/utf-8");
        return build;
    }
    if target("OS") == "macos" {
        build.include("vendor/compat/dispatch_semaphore");
    } else {
        build
            .define("_POSIX_C_SOURCE", "200112")
            .define("_XOPEN_SOURCE", "600");
    }
    if target("OS") == "windows" {
        build.flag("-U__STRICT_ANSI__");
    }
    build.flag("-fno-math-errno").flag("-fno-signed-zeros");
    build
}
