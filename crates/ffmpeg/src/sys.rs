//! Прослойка `shim/sound.h` глазами Rust.

use std::ffi::{c_char, c_int, c_void};

pub const OK: c_int = 0;
pub const NOT_SOUND: c_int = 1;
pub const NO_SOUND: c_int = 2;
pub const NO_DECODER: c_int = 3;
pub const PROTECTED: c_int = 4;
pub const NO_MEMORY: c_int = 6;
pub const READ_FAILED: c_int = 7;

pub const S16: i32 = 0;
pub const S24: i32 = 1;

pub type Read = extern "C" fn(file: *mut c_void, buffer: *mut u8, size: c_int) -> c_int;
pub type Seek = extern "C" fn(file: *mut c_void, offset: i64) -> i64;
pub type Size = extern "C" fn(file: *mut c_void) -> i64;

#[repr(C)]
pub struct MpInfo {
    pub rate: i32,
    pub channels: i32,
    pub samples: i32,
    pub file_rate: i32,
    pub file_channels: i32,
    pub frames: i64,
    pub container: [c_char; 32],
    pub codec: [c_char; 32],
}

/// Открытый файл: что внутри, знает только C.
#[repr(C)]
pub struct MpSound {
    _inside: [u8; 0],
}

extern "C" {
    pub fn mp_sound_open(
        file: *mut c_void,
        read: Read,
        seek: Seek,
        size: Size,
        name: *const c_char,
        sound: *mut *mut MpSound,
        info: *mut MpInfo,
    ) -> c_int;
    pub fn mp_sound_next(sound: *mut MpSound, data: *mut *const u8) -> c_int;
    pub fn mp_sound_damaged(sound: *const MpSound) -> i64;
    pub fn mp_sound_close(sound: *mut MpSound);
}
