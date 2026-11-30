//! Готовые деревенские постройки — пресеты. Каждая собрана и проверена один раз (рост
//! человека, закрытые фронтоны, проёмы, пол), а по карте ставится с вариациями: размер,
//! разворот, материал фронтона, проёмы, обстановка (её добавляет тот, кто ставит).
//!
//! Раньше каждая хижина собиралась у себя заново, и косяки расходились по копиям: где низкая
//! дверь, где фронтон листом в одну сторону. Теперь пастушья хижина, рыбацкая лачуга и готские
//! мазанки — один пресет [`stone_cottage`], избушка рудокопов — свой сруб (`mines::models::dugout`).

use super::kit::{self, Op, Rect, Side};
use super::outside::thatch_roof;
use super::{Builder, Mat};
use bevy::prelude::*;

/// Ниже стены не бывают: под стрехой человек (1,7–1,8 м) проходит, не пригибаясь.
pub const MIN_WALL_H: f32 = 2.4;
/// Ниже двери не бывают.
pub const MIN_DOOR_H: f32 = 1.95;

/// Мазанка из бутового камня под соломой (камышом).
#[derive(Clone, Copy, Debug)]
pub struct Cottage {
    /// Наружные размеры по X и Z.
    pub w: f32,
    pub d: f32,
    /// Высота стен до стрехи и их толщина.
    pub wall_h: f32,
    pub wt: f32,
    /// Кладка стен и щит фронтона (кладка или доски).
    pub wall: Mat,
    pub gable: Mat,
    /// Подъём кровли над стрехой, свес, конёк вдоль X.
    pub rise: f32,
    pub over: f32,
    pub ridge_x: bool,
    /// Дверь: стена, смещение от середины стены, ширина.
    pub door: (Side, f32, f32),
    /// Окна: стена и смещение от середины стены (оконце 0,6 × 0,5 м).
    pub windows: [Option<(Side, f32)>; 3],
}

impl Cottage {
    /// Обычная мазанка `w` × `d`: стены 2,5 м, дверь в середине южной стены, без окон.
    pub fn new(w: f32, d: f32) -> Self {
        Self { w, d, wall_h: 2.5, wt: 0.6, wall: Mat::Rubble, gable: Mat::Rubble, rise: 1.9, over: 0.55, ridge_x: w >= d, door: (Side::S, 0.0, 1.05), windows: [None; 3] }
    }

    /// Наружный прямоугольник в своих координатах (середина — 0, 0).
    pub fn rect(&self) -> Rect {
        Rect::new(-self.w / 2.0, -self.d / 2.0, self.w / 2.0, self.d / 2.0)
    }

    /// Пол внутри стен.
    pub fn floor(&self) -> Rect {
        self.rect().inset(self.wt)
    }
}

/// Строит мазанку в своих координатах (пол на y = 0, середина — 0, 0): четыре стены с
/// проёмами, кровлю с закрытыми с обеих сторон фронтонами, земляной пол.
pub fn stone_cottage(t: &mut Builder, c: &Cottage) {
    let r = c.rect();
    let (h, wt) = (c.wall_h.max(MIN_WALL_H), c.wt);
    let ops = |side: Side| -> Vec<Op> {
        let mut v = Vec::new();
        if c.door.0 == side {
            v.push(Op::Door { s: c.door.1, w: c.door.2.max(0.9), h: MIN_DOOR_H.max(h - 0.45).min(2.1) });
        }
        for (s, off) in c.windows.iter().flatten() {
            if *s == side {
                v.push(Op::Window { s: *off, w: 0.6, sill: 1.1, top: 1.6 });
            }
        }
        v
    };
    kit::wall_x(t, r.x0, r.x1, r.z0 + wt / 2.0, wt, h, &ops(Side::N), c.wall);
    kit::wall_x(t, r.x0, r.x1, r.z1 - wt / 2.0, wt, h, &ops(Side::S), c.wall);
    kit::wall_z(t, r.z0 + wt, r.z1 - wt, r.x0 + wt / 2.0, wt, h, &ops(Side::W), c.wall);
    kit::wall_z(t, r.z0 + wt, r.z1 - wt, r.x1 - wt / 2.0, wt, h, &ops(Side::E), c.wall);
    thatch_roof(t, r, h, c.rise, c.ridge_x, c.over, c.gable);
    let f = c.floor();
    t.decor([f.x0, 0.0, f.z0], [f.x1, 0.03, f.z1], Mat::Earth);
}
