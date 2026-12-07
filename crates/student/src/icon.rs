//! Значок окна — тот же, что у файла программы (`assets/mixpilot.ico`, его вписывает `build.rs`).
//! Без него eframe ставит окну свой значок, и на панели задач было бы чужое «e».

/// Значок MixPilot в формате Windows: внутри картинки PNG от 16 до 256 точек.
const ICO: &[u8] = include_bytes!("../assets/mixpilot.ico");

/// Значок для окна, панели задач и Alt+Tab: самая крупная картинка, меньшие Windows делает сама.
pub fn window_icon() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(largest_png(ICO)?).ok()
}

/// Самая крупная картинка PNG в файле `.ico`: заголовок 6 байт, дальше по 16 байт на картинку —
/// ширина (0 значит 256), …, размер и место данных.
fn largest_png(ico: &[u8]) -> Option<&[u8]> {
    let count = usize::from(u16::from_le_bytes([*ico.get(4)?, *ico.get(5)?]));
    (0..count)
        .filter_map(|i| {
            let entry = ico.get(6 + 16 * i..6 + 16 * (i + 1))?;
            let width = if entry[0] == 0 { 256 } else { u32::from(entry[0]) };
            let size = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
            let offset = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
            let image = ico.get(offset..offset.checked_add(size)?)?;
            image.starts_with(b"\x89PNG").then_some((width, image))
        })
        .max_by_key(|(width, _)| *width)
        .map(|(_, image)| image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_gets_the_largest_picture_of_the_program_icon() {
        let icon = window_icon().expect("значок читается");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        // не пустая картинка: в середине значка — непрозрачный цвет
        let middle = (128 * 256 + 128) * 4;
        assert_eq!(icon.rgba[middle + 3], 255);
    }

    #[test]
    fn a_broken_icon_file_gives_no_picture() {
        assert_eq!(largest_png(b""), None);
        assert_eq!(largest_png(&ICO[..40]), None);
        // запись указывает за конец файла
        let mut cut = ICO.to_vec();
        cut.truncate(ICO.len() - 1);
        assert!(largest_png(&cut).is_some_and(|png| png.len() < 1000));
    }
}
