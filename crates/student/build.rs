//! Сведения о программе для Windows. Диспетчер задач на вкладке «Процессы» называет программу по
//! её описанию в файле, а без описания — по имени файла: окно ученика там «MixPilot», а не
//! «mixpilot-student.exe». У файла значок MixPilot — его видно в проводнике и в свойствах. Для macOS здесь
//! только ключ компоновщика.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/mixpilot.ico");
    let system = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if system == "macos" {
        // Библиотека звука cpal ссылается на функцию, которая есть только с macOS 14.2. Окно её не зовёт, но с
        // обычной ссылкой на неё системы постарше программу не открыли бы. Слабая ссылка там просто пуста.
        println!("cargo:rustc-link-arg-bins=-Wl,-weak_framework,CoreAudio");
    }
    if system != "windows" {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("assets/mixpilot.ico")
        .set("FileDescription", "MixPilot")
        .set("ProductName", "MixPilot")
        .set("CompanyName", "MixPilot")
        .set("LegalCopyright", "GPL-3.0-or-later")
        .set("OriginalFilename", "mixpilot-student.exe")
        .set("InternalName", "mixpilot-student");
    // Только в саму программу: тестам окна сведения не нужны. Не вписались — сборка падает, а не
    // выходит программа, которую диспетчер задач назовёт по имени файла.
    if let Err(error) = resource.compile_for("mixpilot-student") {
        panic!("не удалось вписать в программу её имя и значок: {error}");
    }
}
