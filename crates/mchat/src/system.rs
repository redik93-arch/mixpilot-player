//! Сведения о компьютере: как он называется, какая Windows, где папка пользователя.

use std::path::{Path, PathBuf};

/// Имя компьютера, как его видит сеть: «DESKTOP-50EIORR».
pub fn computer_name() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};
        let mut buffer = [0u16; 256];
        let mut len = buffer.len() as u32;
        // SAFETY: системе переданы буфер и его длина
        let known =
            unsafe { GetComputerNameExW(ComputerNameDnsHostname, buffer.as_mut_ptr(), &mut len) } != 0;
        if known {
            return String::from_utf16_lossy(&buffer[..(len as usize).min(buffer.len())]);
        }
        variable("COMPUTERNAME").unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/proc/sys/kernel/hostname")
            .map(|name| name.trim().to_string())
            .unwrap_or_default()
    }
}

/// Имя пользователя системы.
pub fn user_name() -> Option<String> {
    ["USERNAME", "USER", "LOGNAME"].into_iter().find_map(variable)
}

/// Папка пользователя.
pub fn home() -> Option<PathBuf> {
    variable(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// Система одной строкой: «Windows 10 Pro (10.0.19045)».
pub fn os_label() -> String {
    let (release, name) = os_release();
    let label = if cfg!(windows) {
        format!("{name} ({release})")
    } else {
        format!("Linux {release}")
    };
    crate::text::cut(&label, 80).to_string()
}

/// Номер сборки системы и её название.
pub fn os_release() -> (String, String) {
    #[cfg(windows)]
    {
        let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let build = registry_text(key, "CurrentBuildNumber").unwrap_or_default();
        let major = if build.parse::<u32>().unwrap_or(0) >= 10240 {
            "10.0"
        } else {
            "6.3"
        };
        let name = registry_text(key, "ProductName").unwrap_or_else(|| "Windows".into());
        (format!("{major}.{build}"), name)
    }
    #[cfg(not(windows))]
    {
        let read = |path: &str| {
            std::fs::read_to_string(path)
                .map(|text| text.trim().to_string())
                .unwrap_or_default()
        };
        (read("/proc/sys/kernel/osrelease"), "Linux".into())
    }
}

/// Сколько памяти у компьютера, МБ. Ноль — система не сказала.
pub fn memory_mb() -> u64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: структуру заполняет система, её размер указан
        unsafe {
            let mut memory: MEMORYSTATUSEX = std::mem::zeroed();
            memory.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut memory) != 0 {
                memory.ullTotalPhys / 1_048_576
            } else {
                0
            }
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|text| {
                let line = text.lines().find(|line| line.starts_with("MemTotal:"))?;
                line.split_whitespace().nth(1)?.parse::<u64>().ok()
            })
            .map_or(0, |kb| kb / 1024)
    }
}

/// Сколько байтов свободно на диске, где лежит папка. `None` — система не сказала.
pub fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0u64;
        // SAFETY: строка кончается нулём, число заполняет система, остальное ей можно не давать
        let known = unsafe {
            GetDiskFreeSpaceExW(
                path.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (known != 0).then_some(free)
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        None
    }
}

/// Рабочий стол этого человека. Windows знает его сама: он бывает в OneDrive или переименован.
pub fn desktop() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath};
        let mut text: windows_sys::core::PWSTR = std::ptr::null_mut();
        // SAFETY: система кладёт в `text` строку с нулём в конце; память возвращаем ей же, и при
        // ошибке тоже
        let path = unsafe {
            let result = SHGetKnownFolderPath(&FOLDERID_Desktop, 0, std::ptr::null_mut(), &mut text);
            let path = (result >= 0 && !text.is_null()).then(|| {
                let length = (0..).take_while(|&k| *text.add(k) != 0).count();
                let units = std::slice::from_raw_parts(text, length);
                PathBuf::from(std::ffi::OsString::from_wide(units))
            });
            CoTaskMemFree(text.cast());
            path
        };
        if let Some(path) = path.filter(|path| path.is_dir()) {
            return Some(path);
        }
    }
    let home = home()?;
    ["Desktop", "OneDrive/Desktop", "Рабочий стол"]
        .iter()
        .map(|name| home.join(name))
        .find(|path| path.is_dir())
        .or(Some(home))
}

/// Логических процессоров.
pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |count| count.get())
}

/// Строка из реестра компьютера.
#[cfg(windows)]
fn registry_text(key: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
    let (key, value) = (wide(key), wide(value));
    let mut buffer = [0u16; 512];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: строки оканчиваются нулём, размер буфера передан в байтах
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let len = (size as usize / 2).saturating_sub(1).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_computer_has_a_name_and_a_system() {
        assert!(!computer_name().is_empty());
        assert!(!os_label().is_empty());
        assert!(memory_mb() > 0);
        assert!(cores() >= 1);
        assert!(home().is_some());
        if cfg!(windows) {
            let (release, name) = os_release();
            assert!(release.contains('.'), "{release}");
            assert!(name.contains("Windows"), "{name}");
        }
    }
}
