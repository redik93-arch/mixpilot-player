//! Площадка: план сверху в метрах (x — поперёк зала, y — от сцены к задней стене, z — высота), стены с
//! материалом (сколько сигнала проходит насквозь и сколько отражается), зоны (сцена, зрители, пульт),
//! источники шума (LED-экран), ТВ-каналы города и шум эфира. Отражения от стен и пола дают замирания.
//!
//! Сами площадки присылает программа MixPilot (`Pack`): здесь только их устройство.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pt3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Pt3 {
    pub fn xy(&self) -> Pt {
        Pt { x: self.x, y: self.y }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Material {
    Brick,
    Concrete,
    Plaster,
    Glass,
    Wood,
    Metal,
    Fabric,
}

/// Сколько сигнала стена забирает насквозь и какую долю поля отражает.
pub struct MaterialInfo {
    pub name: &'static str,
    pub pass_db: f64,
    pub reflect: f64,
}

impl Material {
    pub fn info(self) -> MaterialInfo {
        let (name, pass_db, reflect) = match self {
            Material::Brick => ("кирпич", 10.0, 0.45),
            Material::Concrete => ("бетон с арматурой", 15.0, 0.55),
            Material::Plaster => ("гипсокартон", 3.0, 0.25),
            Material::Glass => ("стекло", 3.0, 0.3),
            Material::Wood => ("дерево", 4.0, 0.25),
            Material::Metal => ("металл", 30.0, 0.9),
            Material::Fabric => ("ткань", 0.5, 0.05),
        };
        MaterialInfo {
            name,
            pass_db,
            reflect,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wall {
    pub id: String,
    pub name: String,
    pub a: Pt,
    pub b: Pt,
    pub material: Material,
    /// От пола до, м (по умолчанию — вся высота).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z0: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z1: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AreaKind {
    Stage,
    Audience,
    Foh,
    Rack,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Area {
    pub id: String,
    pub kind: AreaKind,
    pub name: String,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    /// Высота пола зоны (сцена).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_z: Option<f64>,
    /// Заполненность зрителями 0…1: толпа поглощает сигнал, если антенны ниже голов.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occupancy: Option<f64>,
}

impl Area {
    pub fn contains(&self, p: Pt) -> bool {
        p.x >= self.x0 && p.x <= self.x1 && p.y >= self.y0 && p.y <= self.y1
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoiseSource {
    pub id: String,
    pub name: String,
    /// led, psu, dimmer
    pub kind: String,
    pub pos: Pt3,
    /// Уровень в полосе канала 200 кГц на расстоянии 1 м.
    pub dbm_at_1m: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TvStation {
    pub n: i32,
    /// Уровень на антенне 0 dBi в полосе канала 200 кГц.
    pub dbm: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Venue {
    pub id: String,
    pub name: String,
    pub outdoor: bool,
    pub width: f64,
    pub depth: f64,
    pub height: f64,
    pub walls: Vec<Wall>,
    pub areas: Vec<Area>,
    pub noise: Vec<NoiseSource>,
    /// Отражение от пола (со сменой фазы).
    pub floor_reflect: f64,
    /// Шум эфира площадки в полосе канала на антенне 0 dBi.
    pub ambient_dbm: f64,
    /// Занятые ТВ-каналы города.
    pub tv: Vec<TvStation>,
    /// Рассеянный сигнал от мелких отражений относительно прямого, дБ (больше — меньше рассеяния).
    pub diffuse_db: f64,
}

impl Venue {
    pub fn area_of(&self, p: Pt, kind: Option<AreaKind>) -> Option<&Area> {
        self.areas
            .iter()
            .find(|a| kind.is_none_or(|k| a.kind == k) && a.contains(p))
    }
    /// Высота пола в точке (сцена приподнята).
    pub fn floor_z(&self, p: Pt) -> f64 {
        self.area_of(p, Some(AreaKind::Stage))
            .and_then(|a| a.floor_z)
            .unwrap_or(0.0)
    }
    /// Высота стены: от пола до потолка, если не сказано иначе.
    pub fn wall_span(&self, w: &Wall) -> (f64, f64) {
        (w.z0.unwrap_or(0.0), w.z1.unwrap_or(self.height))
    }
}
