//! Сведения о компьютере: как он называется, какая на нём система, где папка пользователя.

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
    #[cfg(target_os = "macos")]
    {
        // в своей сети Mac называет себя «MacBook-Air.local»
        let name = kernel_text(c"kern.hostname").unwrap_or_default();
        name.strip_suffix(".local").unwrap_or(&name).to_string()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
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

/// Система одной строкой: «Windows 10 Pro (10.0.19045)», «macOS 27.3.1».
pub fn os_label() -> String {
    let (release, name) = os_release();
    let label = if cfg!(windows) {
        format!("{name} ({release})")
    } else {
        format!("{name} {release}")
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
    #[cfg(target_os = "macos")]
    {
        let release = kernel_text(c"kern.osproductversion").unwrap_or_default();
        (release, "macOS".into())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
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
    #[cfg(target_os = "macos")]
    {
        kernel_number(c"hw.memsize").map_or(0, |bytes| bytes / 1_048_576)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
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
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        // SAFETY: путь кончается нулём, структуру заполняет система
        unsafe {
            let mut disk: libc::statvfs = std::mem::zeroed();
            // типы полей у систем разные
            #[allow(clippy::unnecessary_cast)]
            (libc::statvfs(path.as_ptr(), &mut disk) == 0)
                .then(|| disk.f_bavail as u64 * disk.f_frsize as u64)
        }
    }
}

/// Рабочий стол этого человека.
pub fn desktop() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(path) = known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Desktop) {
        return Some(path);
    }
    let home = home()?;
    ["Desktop", "OneDrive/Desktop", "Рабочий стол"]
        .iter()
        .map(|name| home.join(name))
        .find(|path| path.is_dir())
        .or(Some(home))
}

/// Папка «Музыка» этого человека: сюда программы кладут звук, у которого ещё нет своего места.
pub fn music() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(path) = known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Music) {
        return Some(path);
    }
    Some(home()?.join("Music"))
}

/// Папка, про которую Windows знает сама: такие бывают в OneDrive, на другом диске или
/// переименованы. `None` — папки нет на месте.
#[cfg(windows)]
fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;
    let mut text: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: система кладёт в `text` строку с нулём в конце; память возвращаем ей же, и при
    // ошибке тоже
    let path = unsafe {
        let result = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut text);
        let path = (result >= 0 && !text.is_null()).then(|| {
            let length = (0..).take_while(|&k| *text.add(k) != 0).count();
            let units = std::slice::from_raw_parts(text, length);
            PathBuf::from(std::ffi::OsString::from_wide(units))
        });
        CoTaskMemFree(text.cast());
        path
    };
    path.filter(|path| path.is_dir())
}

/// Логических процессоров.
pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |count| count.get())
}

/// Как называется процессор: «Apple M5», «Intel(R) Core(TM) i5-1235U». Пусто — система не сказала.
pub fn processor() -> String {
    #[cfg(windows)]
    let name = registry_text(
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    );
    #[cfg(target_os = "macos")]
    let name = kernel_text(c"machdep.cpu.brand_string");
    #[cfg(not(any(windows, target_os = "macos")))]
    let name = std::fs::read_to_string("/proc/cpuinfo").ok().and_then(|text| {
        let line = text.lines().find(|line| line.starts_with("model name"))?;
        Some(line.split_once(':')?.1.to_string())
    });
    // названия дополнены пробелами: «AMD Ryzen 9 7950X 16-Core Processor            »
    let name = name.unwrap_or_default();
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Строка, которую знает ядро macOS: `kern.osproductversion`.
#[cfg(target_os = "macos")]
fn kernel_text(name: &std::ffi::CStr) -> Option<String> {
    let mut buffer = [0u8; 256];
    let mut size = buffer.len();
    // SAFETY: системе переданы имя с нулём на конце, буфер и его размер
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    let text = std::ffi::CStr::from_bytes_until_nul(&buffer).ok()?;
    (status == 0).then(|| text.to_string_lossy().into_owned())
}

/// Целое число, которое знает ядро macOS: `hw.memsize`.
#[cfg(target_os = "macos")]
fn kernel_number(name: &std::ffi::CStr) -> Option<u64> {
    let mut value = 0u64;
    let mut size = std::mem::size_of_val(&value);
    // SAFETY: системе переданы имя с нулём на конце, место под число и его размер
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::from_mut(&mut value).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && size == std::mem::size_of_val(&value)).then_some(value)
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
        assert_eq!(processor().trim(), processor());
        assert!(home().is_some());
        let (release, name) = os_release();
        assert!(release.contains('.'), "{release}");
        if cfg!(windows) {
            assert!(name.contains("Windows"), "{name}");
        }
        assert!(free_space(&std::env::temp_dir()).is_some());
        assert_eq!(free_space(Path::new("нет такой папки")), None);
    }
}
