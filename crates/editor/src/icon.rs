//! Значок окна — тот же, что у файла программы (`assets/mixpilot-studio.ico`, его вписывает
//! `build.rs`). Без него eframe ставит окну свой значок, и на панели задач было бы чужое «e».

/// Значок MixPilot Studio в формате Windows: внутри картинки PNG от 16 до 256 точек.
const ICO: &[u8] = include_bytes!("../assets/mixpilot-studio.ico");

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
    fn the_icon_file_has_every_size_windows_asks_for() {
        let count = usize::from(u16::from_le_bytes([ICO[4], ICO[5]]));
        let widths: Vec<u32> = (0..count)
            .map(|i| {
                let w = ICO[6 + 16 * i];
                if w == 0 {
                    256
                } else {
                    u32::from(w)
                }
            })
            .collect();
        // проводник, панель задач и Alt+Tab берут свои размеры: без мелких значок мылится
        for size in [16, 24, 32, 48, 256] {
            assert!(
                widths.contains(&size),
                "в значке нет картинки {size} точек: {widths:?}"
            );
        }
    }

    #[test]
    fn a_broken_icon_file_gives_no_picture() {
        assert_eq!(largest_png(b""), None);
        assert_eq!(largest_png(&ICO[..40]), None);
        // запись самой крупной картинки указывает за конец файла: берётся следующая по размеру
        let count = usize::from(u16::from_le_bytes([ICO[4], ICO[5]]));
        let big = (0..count)
            .find(|i| ICO[6 + 16 * i] == 0)
            .expect("в значке есть картинка 256 точек");
        let mut broken = ICO.to_vec();
        broken[6 + 16 * big + 8..6 + 16 * big + 12].copy_from_slice(&u32::MAX.to_le_bytes());
        let smaller =
            eframe::icon_data::from_png_bytes(largest_png(&broken).expect("остальные картинки целы"))
                .expect("картинка читается");
        assert!(smaller.width < 256, "взята картинка {} точек", smaller.width);
    }
}
