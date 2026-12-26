//! Облик человека: причёска, борода, брови, цвет волос и кожи, телосложение и черты лица.
//!
//! Игрок выбирает облик в главном меню («Облик»), он хранится в settings.txt и едет на сервер
//! в профиле подключения (`estates::pack_profile`), а оттуда — всем в `Gear::look`. Жители, торговцы
//! и враги получают облик по своему номеру (`Look::random`): кто-то бородат, кто-то брит, у кого-то
//! усы; кожа, волосы и сложение — по народу (ромеи, готы, аланы, гунны, заморские купцы).
//!
//! Телосложение и черты лица — цели формы (морфы) в `assets/models/humans.glb`
//! (`tools/models/build_humans.py`, цели MakeHuman CC0): `thin`, `heavy` и лицевые
//! `rugged`, `longnose`, `steppe`, `square`, `brow`, `broad`, `round`, `aged`. Причёски, бороды
//! и брови — детали `assets/models/hair.glb` (`tools/models/hair.py`).

use crate::rig::{Beard, Brows, Hair};
use bevy::color::Color;
use serde::{Deserialize, Serialize};

/// Облик. `set == false` — не выбран (бот, старый клиент): берётся `Look::random` по номеру.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Look {
    pub set: bool,
    /// Номер в `HAIR_STYLES`.
    pub hair: u8,
    /// Номер в `BEARD_STYLES`.
    pub beard: u8,
    /// Номер в `BROW_STYLES`.
    pub brows: u8,
    /// Номер в `HAIR_COLORS`.
    pub hair_color: u8,
    /// Номер в `SKIN_TONES`.
    pub skin: u8,
    /// Номер в `BUILDS`.
    pub build: u8,
    /// Номер в `FACES`.
    pub face: u8,
}

/// Новые виды — в конце списков: номера прежних видов в settings.txt не меняются.
pub const HAIR_STYLES: [(Hair, &str); 9] = [
    (Hair::Short, "Короткая стрижка"),
    (Hair::Cropped, "Под машинку"),
    (Hair::Long, "Длинные волосы"),
    (Hair::Balding, "Лысеющий"),
    (Hair::Shaved, "Бритая голова"),
    (Hair::Bowl, "Под горшок"),
    (Hair::Curly, "Кудри"),
    (Hair::Braid, "Коса"),
    (Hair::Tonsure, "Тонзура"),
];

pub const BEARD_STYLES: [(Beard, &str); 9] = [
    (Beard::Short, "Короткая борода"),
    (Beard::Full, "Окладистая борода"),
    (Beard::Moustache, "Усы"),
    (Beard::Stubble, "Щетина"),
    (Beard::None, "Гладко выбрит"),
    (Beard::Long, "Длинная борода"),
    (Beard::Pointed, "Борода клином"),
    (Beard::Goatee, "Бородка"),
    (Beard::Drooping, "Вислые усы"),
];

pub const BROW_STYLES: [(Brows, &str); 5] = [
    (Brows::Natural, "Обычные"),
    (Brows::Thick, "Густые"),
    (Brows::Thin, "Тонкие"),
    (Brows::Unibrow, "Сросшиеся"),
    (Brows::Arched, "Дугой"),
];

/// Цвет волос (оттенок текстуры со средней яркостью 1).
pub const HAIR_COLORS: [([f32; 3], &str); 9] = [
    ([0.13, 0.1, 0.085], "Чёрные"),
    ([0.17, 0.11, 0.07], "Тёмно-каштановые"),
    ([0.24, 0.155, 0.095], "Каштановые"),
    ([0.36, 0.2, 0.1], "Рыжевато-каштановые"),
    ([0.48, 0.36, 0.22], "Русые"),
    ([0.7, 0.56, 0.36], "Светлые"),
    ([0.52, 0.23, 0.1], "Рыжие"),
    ([0.42, 0.4, 0.38], "С проседью"),
    ([0.76, 0.74, 0.71], "Седые"),
];

/// Цвет кожи: множитель к текстуре (её основа ≈ srgb 0.80, 0.60, 0.48).
pub const SKIN_TONES: [([f32; 3], &str); 7] = [
    ([1.0, 1.0, 1.02], "Бледная"),
    ([0.97, 0.955, 0.96], "Светлая"),
    ([0.92, 0.88, 0.85], "Смуглая"),
    ([0.85, 0.79, 0.72], "Оливковая"),
    ([0.76, 0.68, 0.6], "Загорелая"),
    ([0.63, 0.55, 0.48], "Тёмная"),
    ([0.45, 0.38, 0.34], "Очень тёмная"),
];

/// Телосложение: (худоба, полнота/мощь) — веса целей формы `thin` и `heavy`.
pub const BUILDS: [((f32, f32), &str); 5] = [
    ((1.0, 0.0), "Худой"),
    ((0.5, 0.0), "Поджарый"),
    ((0.0, 0.0), "Обычный"),
    ((0.0, 0.5), "Крепкий"),
    ((0.0, 1.0), "Здоровяк"),
];

/// Варианты лица: веса лицевых целей формы (порядок — как в строке-подписи ниже) и название в редакторе.
/// `rugged` с минусом уводит подбородок назад (13 мм за единицу веса): ниже −0,3 он сливается с шеей.
pub const FACES: [([f32; 8], &str); 11] = [
    //  rugged longnose steppe square brow broad round aged
    ([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], "Обычное"),
    ([0.9, 0.0, 0.0, 0.2, 0.3, 0.0, 0.0, 0.0], "Грубое, скуластое"),
    ([-0.3, 0.6, 0.0, -0.3, 0.0, 0.0, 0.0, 0.0], "Тонкое, длинный нос"),
    ([0.3, 1.0, 0.0, 0.0, 0.2, 0.0, 0.0, 0.0], "Горбоносое"),
    ([-0.25, -0.6, 0.0, 0.0, 0.0, 0.0, 0.4, 0.0], "Мягкое, курносое"),
    ([0.3, -0.2, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0], "Степное"),
    ([0.3, 0.0, 0.0, 1.0, 0.9, 0.0, 0.0, 0.0], "Тяжёлая челюсть"),
    ([0.0, -0.2, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0], "Широконосое, губастое"),
    ([-0.3, -0.3, 0.0, 0.0, 0.0, 0.2, 1.0, 0.0], "Круглое, полное"),
    ([-0.1, 0.3, 0.0, -0.7, 0.0, 0.0, 0.0, 0.0], "Узкое, острое"),
    ([0.2, 0.3, 0.0, 0.0, 0.2, 0.0, 0.0, 1.0], "Старческое"),
];

/// Номер старческого лица в `FACES` (его чаще получают седые горожане).
pub const AGED_FACE: u8 = 10;

/// Веса целей формы модели (их имена — как в build_humans.py).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    pub thin: f32,
    pub heavy: f32,
    pub rugged: f32,
    pub longnose: f32,
    pub steppe: f32,
    pub square: f32,
    pub brow: f32,
    pub broad: f32,
    pub round: f32,
    pub aged: f32,
}

impl Shape {
    pub fn weight(&self, target: &str) -> f32 {
        match target {
            "thin" => self.thin,
            "heavy" => self.heavy,
            "rugged" => self.rugged,
            "longnose" => self.longnose,
            "steppe" => self.steppe,
            "square" => self.square,
            "brow" => self.brow,
            "broad" => self.broad,
            "round" => self.round,
            "aged" => self.aged,
            _ => 0.0,
        }
    }
}

/// Народ: от него зависят кожа, волосы и привычки в бороде.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Folk {
    /// Ромеи Херсонеса: греки, смуглые и оливковые, тёмные волосы.
    Romaioi,
    /// Крымские готы: светлая кожа, русые и светлые волосы, длинные волосы, усы.
    Goths,
    /// Аланы: светлая и смуглая кожа, тёмные и русые волосы, бороды.
    Alans,
    /// Гунны и другие кочевники: степные черты, бритые головы, редкие бороды.
    Nomads,
    /// Заморские купцы и моряки (Сирия, Египет, Понт): от смуглых до очень тёмных.
    Overseas,
}

/// Детерминированная «случайность» по номеру и соли: 0..1.
fn rnd(seed: u64, salt: u64) -> f32 {
    let mut h = seed ^ salt.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    h = (h ^ (h >> 32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h = (h ^ (h >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    ((h >> 40) % 10_000) as f32 / 10_000.0
}

/// Выбор по весам: `weights[i]` — относительная частота варианта i.
fn pick(r: f32, weights: &[f32]) -> u8 {
    let total: f32 = weights.iter().sum();
    let mut acc = 0.0;
    for (i, w) in weights.iter().enumerate() {
        acc += w / total;
        if r < acc {
            return i as u8;
        }
    }
    (weights.len() - 1) as u8
}

impl Look {
    /// Облик по умолчанию для нового игрока.
    pub const PLAYER_DEFAULT: Look = Look { set: true, hair: 0, beard: 0, brows: 0, hair_color: 2, skin: 2, build: 2, face: 0 };

    /// Облик человека по номеру и народу. Возраст (седина, лысина) тоже случайный.
    pub fn random(seed: u64, folk: Folk) -> Look {
        let r = |s| rnd(seed, s);
        // Порядок весов — как в HAIR_STYLES / BEARD_STYLES / BROW_STYLES / HAIR_COLORS / SKIN_TONES / BUILDS / FACES.
        #[allow(clippy::type_complexity)]
        let (hair, beard, brows, colors, skin, face): (&[f32], &[f32], &[f32], &[f32], &[f32], &[f32]) = match folk {
            // Короткая, под машинку, длинные, лысеющий, бритый, под горшок, кудри, коса, тонзура.
            // Короткая борода, окладистая, усы, щетина, выбрит, длинная, клином, бородка, вислые усы.
            // Брови: обычные, густые, тонкие, сросшиеся, дугой.
            Folk::Romaioi => (&[5.0, 2.0, 0.6, 1.4, 0.4, 0.8, 1.6, 0.0, 0.0], &[3.0, 2.0, 0.8, 2.0, 2.2, 0.5, 0.8, 0.8, 0.0], &[4.0, 1.5, 1.0, 1.2, 1.5], &[3.0, 4.0, 3.0, 1.0, 0.6, 0.0, 0.2, 0.0, 0.0], &[0.2, 1.0, 3.0, 3.0, 2.0, 0.5, 0.0], &[3.0, 1.0, 2.0, 2.0, 1.0, 0.0, 1.0, 0.6, 1.2, 1.2, 0.0]),
            // Готы — длинные волосы и косы, усы (в том числе вислые).
            Folk::Goths => (&[2.0, 0.5, 4.0, 0.8, 0.0, 1.2, 0.6, 2.0, 0.0], &[1.5, 2.0, 2.0, 1.0, 0.8, 0.8, 0.5, 0.3, 1.5], &[4.0, 2.0, 1.0, 0.3, 1.0], &[0.0, 0.5, 1.5, 2.0, 4.0, 3.0, 1.2, 0.0, 0.0], &[3.0, 3.0, 1.0, 0.2, 0.3, 0.0, 0.0], &[3.0, 2.0, 1.0, 0.5, 1.5, 0.0, 2.5, 0.2, 1.5, 0.8, 0.0]),
            // Аланы — бороды, в том числе клином, косы; густые и сросшиеся брови.
            Folk::Alans => (&[3.0, 1.0, 1.5, 0.8, 0.5, 0.6, 0.8, 1.2, 0.0], &[2.0, 3.0, 1.2, 1.0, 0.5, 0.8, 1.5, 0.8, 0.8], &[3.0, 2.5, 0.5, 1.5, 1.0], &[1.5, 3.0, 2.5, 1.0, 1.5, 0.5, 0.3, 0.0, 0.0], &[0.8, 2.0, 2.5, 1.5, 1.5, 0.2, 0.0], &[2.0, 2.0, 1.0, 2.0, 0.5, 1.0, 1.5, 0.3, 0.8, 1.0, 0.0]),
            // Гунны — бритые головы и косы, вислые усы, редкие бороды.
            Folk::Nomads => (&[0.5, 1.5, 1.0, 0.3, 4.0, 0.0, 0.0, 1.5, 0.0], &[1.0, 0.3, 2.0, 2.0, 2.0, 0.0, 0.3, 0.6, 2.5], &[4.0, 1.5, 1.5, 0.5, 1.0], &[5.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], &[0.0, 0.5, 2.0, 2.0, 3.0, 1.0, 0.0], &[0.3, 1.0, 0.0, 0.0, 0.3, 6.0, 1.0, 0.3, 1.0, 0.2, 0.0]),
            Folk::Overseas => (&[4.0, 3.0, 1.0, 1.0, 1.0, 0.0, 2.0, 0.0, 0.0], &[2.5, 2.0, 1.5, 2.0, 1.5, 0.6, 0.8, 1.0, 0.3], &[3.0, 2.5, 0.8, 1.5, 1.2], &[5.0, 4.0, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], &[0.0, 0.0, 1.0, 2.0, 2.5, 2.5, 1.5], &[2.0, 1.5, 2.0, 2.5, 1.0, 0.0, 0.8, 2.5, 1.0, 1.0, 0.0]),
        };
        let mut look = Look {
            set: true,
            hair: pick(r(1), hair),
            beard: pick(r(2), beard),
            brows: pick(r(11), brows),
            hair_color: pick(r(3), colors),
            skin: pick(r(4), skin),
            build: pick(r(5), &[0.7, 2.0, 3.0, 2.0, 0.8]),
            face: pick(r(6), face),
        };
        // Каждый седьмой — в годах: седина, а у кого-то и лысина.
        if r(7) < 0.15 {
            look.hair_color = if r(8) < 0.6 { 7 } else { 8 };
            if look.hair == 0 && r(9) < 0.5 {
                look.hair = 3;
            }
            // У стариков чаще длинная борода.
            if look.beard == 1 && r(12) < 0.4 {
                look.beard = 5;
            }
            if r(10) < 0.6 {
                look.face = AGED_FACE;
            }
        }
        look
    }

    pub fn hair_style(&self) -> Hair {
        HAIR_STYLES[self.hair as usize % HAIR_STYLES.len()].0
    }
    pub fn beard_style(&self) -> Beard {
        BEARD_STYLES[self.beard as usize % BEARD_STYLES.len()].0
    }
    pub fn brows_style(&self) -> Brows {
        BROW_STYLES[self.brows as usize % BROW_STYLES.len()].0
    }
    pub fn hair_tint(&self) -> Color {
        let c = HAIR_COLORS[self.hair_color as usize % HAIR_COLORS.len()].0;
        Color::srgb(c[0], c[1], c[2])
    }
    pub fn skin_tint(&self) -> Color {
        let c = SKIN_TONES[self.skin as usize % SKIN_TONES.len()].0;
        Color::srgb(c[0], c[1], c[2])
    }
    pub fn shape(&self) -> Shape {
        let (thin, heavy) = BUILDS[self.build as usize % BUILDS.len()].0;
        let [rugged, longnose, steppe, square, brow, broad, round, aged] = FACES[self.face as usize % FACES.len()].0;
        Shape { thin, heavy, rugged, longnose, steppe, square, brow, broad, round, aged }
    }

    /// Число вариантов и подпись каждого поля (для окна облика).
    pub fn field(&self, f: LookField) -> (u8, usize, &'static str) {
        match f {
            LookField::Hair => (self.hair, HAIR_STYLES.len(), HAIR_STYLES[self.hair as usize % HAIR_STYLES.len()].1),
            LookField::Beard => (self.beard, BEARD_STYLES.len(), BEARD_STYLES[self.beard as usize % BEARD_STYLES.len()].1),
            LookField::Brows => (self.brows, BROW_STYLES.len(), BROW_STYLES[self.brows as usize % BROW_STYLES.len()].1),
            LookField::HairColor => (self.hair_color, HAIR_COLORS.len(), HAIR_COLORS[self.hair_color as usize % HAIR_COLORS.len()].1),
            LookField::Skin => (self.skin, SKIN_TONES.len(), SKIN_TONES[self.skin as usize % SKIN_TONES.len()].1),
            LookField::Build => (self.build, BUILDS.len(), BUILDS[self.build as usize % BUILDS.len()].1),
            LookField::Face => (self.face, FACES.len(), FACES[self.face as usize % FACES.len()].1),
        }
    }

    /// Следующий/предыдущий вариант поля (по кругу).
    pub fn step(&mut self, f: LookField, d: i32) {
        let (v, n, _) = self.field(f);
        let v = (v as i32 + d).rem_euclid(n as i32) as u8;
        match f {
            LookField::Hair => self.hair = v,
            LookField::Beard => self.beard = v,
            LookField::Brows => self.brows = v,
            LookField::HairColor => self.hair_color = v,
            LookField::Skin => self.skin = v,
            LookField::Build => self.build = v,
            LookField::Face => self.face = v,
        }
        self.set = true;
    }

    /// Строка для settings.txt: `причёска 0, борода 2, …` — порядок полей как в `LookField::ALL`.
    pub fn to_text(&self) -> String {
        LookField::ALL.iter().map(|f| format!("{} {}", f.key(), self.field(*f).0)).collect::<Vec<_>>().join(", ")
    }

    pub fn from_text(text: &str) -> Option<Look> {
        let mut look = Look::PLAYER_DEFAULT;
        let mut any = false;
        for part in text.split(',') {
            let mut it = part.split_whitespace();
            let (Some(k), Some(v)) = (it.next(), it.next()) else { continue };
            let Ok(v) = v.parse::<u8>() else { continue };
            let Some(f) = LookField::ALL.iter().find(|f| f.key() == k) else { continue };
            let n = look.field(*f).1 as u8;
            let v = v.min(n - 1);
            match f {
                LookField::Hair => look.hair = v,
                LookField::Beard => look.beard = v,
                LookField::Brows => look.brows = v,
                LookField::HairColor => look.hair_color = v,
                LookField::Skin => look.skin = v,
                LookField::Build => look.build = v,
                LookField::Face => look.face = v,
            }
            any = true;
        }
        any.then_some(look)
    }

    /// Упаковка в 8 байт (профиль подключения). Брови — последним байтом: в 7-байтовом облике
    /// прежних версий там 0 (обычные брови).
    pub fn pack(&self) -> [u8; 8] {
        [self.set as u8, self.hair, self.beard, self.hair_color, self.skin, self.build, self.face, self.brows]
    }

    pub fn unpack(b: &[u8]) -> Look {
        if b.len() < 7 || b[0] != 1 {
            return Look::default();
        }
        let clamp = |v: u8, n: usize| v.min(n as u8 - 1);
        Look {
            set: true,
            hair: clamp(b[1], HAIR_STYLES.len()),
            beard: clamp(b[2], BEARD_STYLES.len()),
            brows: clamp(b.get(7).copied().unwrap_or(0), BROW_STYLES.len()),
            hair_color: clamp(b[3], HAIR_COLORS.len()),
            skin: clamp(b[4], SKIN_TONES.len()),
            build: clamp(b[5], BUILDS.len()),
            face: clamp(b[6], FACES.len()),
        }
    }
}

/// Поля окна облика.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookField {
    Hair,
    HairColor,
    Beard,
    Brows,
    Skin,
    Build,
    Face,
}

impl LookField {
    pub const ALL: [LookField; 7] = [LookField::Hair, LookField::HairColor, LookField::Beard, LookField::Brows, LookField::Skin, LookField::Build, LookField::Face];

    pub fn title(&self) -> &'static str {
        match self {
            LookField::Hair => "Причёска",
            LookField::HairColor => "Цвет волос",
            LookField::Beard => "Борода",
            LookField::Brows => "Брови",
            LookField::Skin => "Кожа",
            LookField::Build => "Сложение",
            LookField::Face => "Лицо",
        }
    }

    fn key(&self) -> &'static str {
        match self {
            LookField::Hair => "причёска",
            LookField::HairColor => "волосы",
            LookField::Beard => "борода",
            LookField::Brows => "брови",
            LookField::Skin => "кожа",
            LookField::Build => "сложение",
            LookField::Face => "лицо",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_bytes_round_trip() {
        let mut l = Look::PLAYER_DEFAULT;
        l.step(LookField::Beard, 2);
        l.step(LookField::Skin, -1);
        l.step(LookField::Face, 5);
        assert_eq!(Look::from_text(&l.to_text()), Some(l));
        l.step(LookField::Brows, 3);
        assert_eq!(Look::unpack(&l.pack()), l);
        assert_eq!(Look::unpack(&[0; 7]), Look::default());
        // Облик прежних версий (7 байт, без бровей) читается с обычными бровями.
        let old = &l.pack()[..7];
        assert_eq!(Look::unpack(old), Look { brows: 0, ..l });
        // Мусор и числа вне списка не ломают облик.
        let g = Look::from_text("причёска 99, кожа abc, ???").unwrap();
        assert_eq!(g.hair as usize, HAIR_STYLES.len() - 1);
        assert_eq!(g.skin, Look::PLAYER_DEFAULT.skin);
    }

    #[test]
    fn every_face_target_is_in_the_model() {
        // Имена целей формы в humans.glb должны совпадать с теми, что читает `Shape::weight`.
        let glb = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/models/humans.glb")).unwrap();
        let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let json = String::from_utf8_lossy(&glb[20..20 + len]);
        let all = Shape { thin: 1.0, heavy: 1.0, rugged: 1.0, longnose: 1.0, steppe: 1.0, square: 1.0, brow: 1.0, broad: 1.0, round: 1.0, aged: 1.0 };
        for name in ["thin", "heavy", "rugged", "longnose", "steppe", "square", "brow", "broad", "round", "aged"] {
            assert!(json.contains(&format!("\"{name}\"")), "нет цели {name} в humans.glb");
            assert_eq!(all.weight(name), 1.0, "Shape::weight не знает {name}");
        }
        // Все варианты лица различаются.
        for (i, a) in FACES.iter().enumerate() {
            for b in &FACES[i + 1..] {
                assert!(a.0.iter().zip(b.0).map(|(x, y)| (x - y).abs()).sum::<f32>() > 0.5, "{} ~ {}", a.1, b.1);
            }
        }
    }

    #[test]
    fn people_are_varied() {
        // Среди сотни горожан есть бородатые, бритые, усатые, разные причёски, кожа и сложение.
        use std::collections::HashSet;
        let looks: Vec<Look> = (0..100).map(|i| Look::random(i, Folk::Romaioi)).collect();
        let distinct = |f: fn(&Look) -> u8| looks.iter().map(f).collect::<HashSet<_>>().len();
        assert!(distinct(|l| l.beard) >= 7);
        assert!(distinct(|l| l.hair) >= 6);
        assert!(distinct(|l| l.brows) >= 4);
        assert!(distinct(|l| l.skin) >= 4);
        assert!(distinct(|l| l.build) >= 4);
        assert!(distinct(|l| l.face) >= 4);
        assert!(looks.iter().collect::<HashSet<_>>().len() > 80, "почти все разные");
        // Гунны чаще бритоголовые и со степными чертами, готы светлее ромеев.
        let huns: Vec<Look> = (0..100).map(|i| Look::random(i, Folk::Nomads)).collect();
        assert!(huns.iter().filter(|l| l.face == 5).count() > 40);
        let goths: Vec<Look> = (0..100).map(|i| Look::random(i, Folk::Goths)).collect();
        let avg = |v: &[Look]| v.iter().map(|l| l.skin as f32).sum::<f32>() / v.len() as f32;
        assert!(avg(&goths) + 1.0 < avg(&looks));
    }
}
