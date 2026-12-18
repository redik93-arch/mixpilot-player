//! Кадр 4:2:0 (NV12 или I420) в RGBA. Обычно цвет переводит обработчик видео Windows; этот
//! перевод — запасной, когда декодер отдаёт кадр только в YUV.

/// Как устроены плоскости цветности.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Planes {
    /// Яркость, потом U и V через байт в одной плоскости с тем же шагом строки.
    Nv12,
    /// Яркость, потом плоскость U и плоскость V с половинным шагом строки.
    I420,
}

/// Формулы цвета: старое телевидение (BT.601) или HD (BT.709).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
}

/// Кадр в буфере декодера.
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub planes: Planes,
    /// Шаг строки яркости, байт.
    pub stride: usize,
    /// Строк в плоскости яркости (у декодера бывает больше видимых: 1088 на 1080).
    pub rows: usize,
    /// Видимая часть: левый верхний угол, ширина, высота.
    pub visible: (usize, usize, usize, usize),
    pub matrix: Matrix,
    /// Яркость 0…255, а не 16…235.
    pub full_range: bool,
}

impl Layout {
    /// Сколько байт занимает кадр.
    pub fn bytes(&self) -> usize {
        self.stride * self.rows * 3 / 2
    }
}

/// Перевести кадр в RGBA; `None` — буфер короче, чем должен быть.
pub fn to_rgba(data: &[u8], layout: &Layout) -> Option<Vec<u8>> {
    let (x0, y0, w, h) = layout.visible;
    if data.len() < layout.bytes() || x0 + w > layout.stride || y0 + h > layout.rows {
        return None;
    }
    // коэффициенты ×1024: R = Y + v·rv, G = Y − u·gu − v·gv, B = Y + u·bu
    let (rv, gu, gv, bu) = match layout.matrix {
        Matrix::Bt601 => (1.402, 0.344_136, 0.714_136, 1.772),
        Matrix::Bt709 => (1.5748, 0.187_324, 0.468_124, 1.8556),
    };
    let (luma_scale, chroma_scale, black) = if layout.full_range {
        (1.0, 1.0, 0)
    } else {
        (255.0 / 219.0, 255.0 / 224.0, 16)
    };
    let fixed = |v: f64| (v * 1024.0).round() as i32;
    let (ky, rv, gu, gv, bu) = (
        fixed(luma_scale),
        fixed(rv * chroma_scale),
        fixed(gu * chroma_scale),
        fixed(gv * chroma_scale),
        fixed(bu * chroma_scale),
    );
    let luma = &data[..layout.stride * layout.rows];
    let chroma = &data[layout.stride * layout.rows..];
    let half = layout.stride / 2;
    let quarter = half * (layout.rows / 2);
    let mut rgba = vec![0u8; w * h * 4];
    for (row, out) in rgba.chunks_exact_mut(w * 4).enumerate() {
        let y = y0 + row;
        let luma_row = &luma[y * layout.stride..];
        for (col, px) in out.chunks_exact_mut(4).enumerate() {
            let x = x0 + col;
            let (u, v) = match layout.planes {
                Planes::Nv12 => {
                    let at = (y / 2) * layout.stride + (x / 2) * 2;
                    (chroma[at], chroma[at + 1])
                }
                Planes::I420 => {
                    let at = (y / 2) * half + x / 2;
                    (chroma[at], chroma[quarter + at])
                }
            };
            let l = (i32::from(luma_row[x]) - black) * ky;
            let (u, v) = (i32::from(u) - 128, i32::from(v) - 128);
            let clamp = |value: i32| ((value + 512) >> 10).clamp(0, 255) as u8;
            px[0] = clamp(l + rv * v);
            px[1] = clamp(l - gu * u - gv * v);
            px[2] = clamp(l + bu * u);
            px[3] = 255;
        }
    }
    Some(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// YUV по RGB тем же стандартом (ограниченный диапазон).
    fn yuv(rgb: [u8; 3], matrix: Matrix) -> [u8; 3] {
        let (kr, kb) = match matrix {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
        };
        let [r, g, b] = rgb.map(|c| f64::from(c) / 255.0);
        let y = kr * r + (1.0 - kr - kb) * g + kb * b;
        let u = (b - y) / (2.0 * (1.0 - kb));
        let v = (r - y) / (2.0 * (1.0 - kr));
        [16.0 + 219.0 * y, 128.0 + 224.0 * u, 128.0 + 224.0 * v].map(|c| c.round() as u8)
    }

    /// Кадр 4×2 одного цвета в нужной раскладке, шаг строки 6, видимая часть 4×2 со сдвигом 2.
    fn frame(rgb: [u8; 3], planes: Planes, matrix: Matrix) -> (Vec<u8>, Layout) {
        let [y, u, v] = yuv(rgb, matrix);
        let layout = Layout {
            planes,
            stride: 6,
            rows: 2,
            visible: (2, 0, 4, 2),
            matrix,
            full_range: false,
        };
        let mut data = vec![y; 12];
        match planes {
            Planes::Nv12 => data.extend([u, v, u, v, u, v]),
            Planes::I420 => data.extend([u, u, u, v, v, v]),
        }
        (data, layout)
    }

    #[test]
    fn colours_come_back() {
        for matrix in [Matrix::Bt601, Matrix::Bt709] {
            for planes in [Planes::Nv12, Planes::I420] {
                for rgb in [
                    [255, 0, 0],
                    [0, 255, 0],
                    [0, 0, 255],
                    [128, 128, 128],
                    [200, 128, 55],
                    [0, 0, 0],
                    [255, 255, 255],
                ] {
                    let (data, layout) = frame(rgb, planes, matrix);
                    let rgba = to_rgba(&data, &layout).expect("кадр");
                    assert_eq!(rgba.len(), 4 * 2 * 4);
                    for px in rgba.chunks_exact(4) {
                        for (got, want) in px[..3].iter().zip(rgb) {
                            assert!(
                                (i32::from(*got) - i32::from(want)).abs() <= 2,
                                "{matrix:?} {planes:?} {rgb:?} → {px:?}"
                            );
                        }
                        assert_eq!(px[3], 255);
                    }
                }
            }
        }
    }

    #[test]
    fn a_short_buffer_is_refused() {
        let (data, layout) = frame([1, 2, 3], Planes::Nv12, Matrix::Bt601);
        assert!(to_rgba(&data[..data.len() - 1], &layout).is_none());
        let wide = Layout {
            visible: (3, 0, 4, 2),
            ..layout
        };
        assert!(to_rgba(&data, &wide).is_none(), "видимая часть шире строки");
    }
}
