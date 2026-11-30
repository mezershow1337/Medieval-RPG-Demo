//! Порт в Карантинной бухте: каменная набережная за восточной стеной, деревянные причалы,
//! торговый корабль (по образцу затонувших судов VI–VII вв.: ~20 м, одна мачта с латинским
//! парусом, два рулевых весла, камбуз с черепичной крышей), рыбацкие лодки, кран, грузы;
//! внутри стен — торг (эмпорий), таможня (коммеркиарий) и склады-горреумы.

use super::kit::{self, Op, Rect, Rng, Side};
use super::public::{column, peristyle, stall};
use super::*;
use super::ships;
use super::interior::{self, extras};
use crate::items::LootTableId as L;
use crate::level::Role;
use std::f32::consts::FRAC_PI_2;

pub const QUAY_TOP: f32 = 0.0;
pub const PIER_Z: [f32; 3] = [-70.0, 30.0, 110.0];
const PIER_LEN: f32 = 38.0;
const PIER_W: f32 = 4.0;
/// Сходни: причал, сторона (−1 — к меньшему z), отступ от края набережной.
const GANGWAYS: [(f32, f32, f32); 4] = [(PIER_Z[1], -1.0, 16.0), (PIER_Z[1], 1.0, 18.0), (PIER_Z[0], 1.0, 18.0), (PIER_Z[2], -1.0, 17.0)];

/// Тыльный край мощения набережной (в своих координатах порта): дальше к обрыву — утоптанная
/// земля со складами и навесами.
const QUAY_BACK: f32 = 271.0;
/// Уровень воды в своих координатах порта.
const WATER: f32 = terrain::WATER_Y - terrain::PORT_SHIFT.y;

/// Точка порта (в его своих координатах) на карте.
pub fn on_map(p: Vec3) -> Vec3 {
    p + terrain::PORT_SHIFT
}

pub fn port(b: &mut Builder) {
    b.moved(terrain::PORT_SHIFT, |b| {
        quay(b);
        backyard(b);
    });
    market(b);
    customs(b);
    horrea(b);
}

fn quay(b: &mut Builder) {
    let edge = terrain::QUAY_EDGE;
    let (z0, z1) = terrain::QUAY_Z;
    let mut rng = Rng::new(285);
    let mut z = z0;
    while z < z1 {
        let zz = (z + 32.0).min(z1);
        b.at(edge - 6.0, (z + zz) / 2.0);
        // Лицевая стенка набережной из крупных блоков и мощение.
        b.solid([edge - 1.2, -6.0, z], [edge, QUAY_TOP, zz], Mat::Limestone);
        b.decor([QUAY_BACK, QUAY_TOP, z], [edge - 1.2, QUAY_TOP + 0.04, zz], Mat::Paving);
        b.mesh(Mat::Limestone).cuboid(Vec3::new(edge - 1.3, QUAY_TOP, z), Vec3::new(edge + 0.05, QUAY_TOP + 0.2, zz));
        // Края нет: с набережной можно спрыгнуть в воду (выбраться — Пробел у стенки).
        z = zz;
    }
    // Тумбы для швартовки.
    let mut z = z0 + 6.0;
    while z < z1 - 4.0 {
        let p = Vec3::new(edge - 0.6, QUAY_TOP, z);
        b.mesh(Mat::Limestone).lathe(p, &[(0.25, 0.0), (0.22, 0.6), (0.3, 0.7), (0.0, 0.75)], 10);
        kit::hidden(b, p - Vec3::new(0.25, 0.0, 0.25), p + Vec3::new(0.25, 0.75, 0.25));
        z += 14.0;
    }
    // Причалы на сваях.
    for &pz in &PIER_Z {
        b.at(edge + PIER_LEN / 2.0, pz);
        let r = Rect::new(edge, pz - PIER_W / 2.0, edge + PIER_LEN, pz + PIER_W / 2.0);
        b.solid([r.x0, QUAY_TOP - 0.25, r.z0], [r.x1, QUAY_TOP, r.z1], Mat::Wood);
        let m = b.mesh(Mat::Wood);
        let mut x = r.x0 + 2.0;
        while x < r.x1 {
            for zz in [r.z0 + 0.2, r.z1 - 0.2] {
                m.lathe(Vec3::new(x, -5.0, zz), &[(0.15, 0.0), (0.15, 5.4), (0.0, 5.45)], 6);
            }
            x += 3.0;
        }
        // Ограждения нет: с причала прыгают в воду. Под настилом между сваями — обшивка:
        // под причал не заплыть, а упёршись в край, пловец выбирается наверх.
        for (lo, hi) in [([r.x0, -4.0, r.z0], [r.x1, QUAY_TOP - 0.25, r.z0 + 0.25]), ([r.x0, -4.0, r.z1 - 0.25], [r.x1, QUAY_TOP - 0.25, r.z1]), ([r.x1 - 0.25, -4.0, r.z0], [r.x1, QUAY_TOP - 0.25, r.z1])] {
            b.invisible.push(crate::collision::Aabb::new(Vec3::from(lo), Vec3::from(hi)));
        }
        b.torch(r.x1 - 0.5, 1.6, r.z0 + 0.3, Vec3::ZERO);
    }
    moored_ships(b, edge);
    // Грузовая стрела у портовых ворот.
    b.at(edge - 4.0, 14.0);
    crane(b, Vec3::new(edge - 2.5, QUAY_TOP, 14.0));
    // Грузы на набережной: штабели амфор, тюки, сети.
    for (k, z) in [-40.0, -12.0, 22.0, 52.0, 80.0, 128.0].into_iter().enumerate() {
        b.at(edge - 6.0, z);
        let x0 = edge - 8.5;
        match k % 3 {
            0 => {
                for row in 0..3 {
                    for i in 0..8 - row * 2 {
                        let p = Vec3::new(x0 + 0.5 + i as f32 * 0.38 + row as f32 * 0.38, 0.17 + row as f32 * 0.3, z);
                        kit::amphora_lying(b, p, false, 1.0);
                    }
                }
                kit::hidden(b, Vec3::new(x0 + 0.2, 0.0, z - 0.4), Vec3::new(x0 + 3.6, 0.9, z + 0.4));
            }
            1 => {
                for i in 0..4 {
                    let p = Vec3::new(x0 + i as f32 * 1.0, 0.0, z + rng.range(-0.3, 0.3));
                    // Тюки шерсти и льна в мешковине, перетянутые верёвкой.
                    let (lo, hi) = (Vec3::new(p.x, 0.0, p.z - 0.45), Vec3::new(p.x + 0.9, 0.7, p.z + 0.45));
                    kit::bale(b, lo, hi, (i as u32) * 7 + rng.int(50) as u32);
                    kit::hidden(b, lo, hi);
                }
            }
            _ => {
                // Сети сушатся на жердях.
                let m = b.mesh(Mat::Wood);
                for x in [x0, x0 + 4.0] {
                    m.beam(Vec3::new(x, 0.0, z), Vec3::new(x, 2.0, z), 0.04, 0.04, Vec3::X);
                }
                let c = b.mesh(Mat::Canvas);
                let q = [Vec3::new(x0, 1.95, z), Vec3::new(x0 + 4.0, 1.95, z), Vec3::new(x0 + 4.0, 0.6, z + 0.1), Vec3::new(x0, 0.6, z + 0.1)];
                c.quad(q, Vec3::Z);
                c.quad(q, Vec3::NEG_Z);
            }
        }
    }
}

/// Склады-навесы под обрывом (в своих координатах порта): номер 0..5 с севера на юг.
fn shed_rect(k: usize) -> Rect {
    let z0 = -140.0 + k as f32 * 26.0;
    Rect::new(QUAY_BACK - 6.4, z0, QUAY_BACK - 0.4, z0 + 18.0)
}

/// Куда носильщики складывают груз: у среднего склада под обрывом.
pub fn sheds_point() -> Vec3 {
    let r = shed_rect(3);
    on_map(Vec3::new(r.x1 + 1.2, QUAY_TOP, r.cz()))
}

/// Задворки порта под обрывом: склады-навесы вдоль скалы, южнее — лодочный двор, где чинят
/// лодки, сушат сети и сложен корабельный лес.
fn backyard(b: &mut Builder) {
    let mut rng = Rng::new(2710);
    for k in 0..5 {
        let r = shed_rect(k);
        b.at(r.cx(), r.cz());
        let (t, h) = (0.6, 3.0);
        let (yh, yl) = (4.1, 3.05);
        // Три стены из бута, спереди — столбы с прогоном: грузы заносят прямо с набережной.
        kit::wall_z(b, r.z0, r.z1, r.x0 + t / 2.0, t, h, &[], Mat::Rubble);
        kit::wall_x(b, r.x0 + t, r.x1, r.z0 + t / 2.0, t, h, &[], Mat::Rubble);
        kit::wall_x(b, r.x0 + t, r.x1, r.z1 - t / 2.0, t, h, &[], Mat::Rubble);
        kit::lean_roof(b, r, Side::W, yh, yl, 0.7);
        kit::lean_fill(b, r, Side::W, yh, yl, t, h, &[(r.z0, r.z0 + t, h), (r.z1 - t, r.z1, h)], Mat::Rubble);
        for z in [r.z0 + 6.0, r.z1 - 6.0] {
            column(b, Vec3::new(r.x1 - 0.2, 0.0, z), h, 0.14, Mat::Wood);
        }
        b.mesh(Mat::Wood).beam(Vec3::new(r.x1 - 0.2, h - 0.08, r.z0 + t), Vec3::new(r.x1 - 0.2, h - 0.08, r.z1 - t), 0.1, 0.12, Vec3::Y);
        b.decor([r.x0 + t, 0.0, r.z0 + t], [r.x1, 0.03, r.z1 - t], Mat::Earth);
        // Внутри: пифосы у задней стены, штабель амфор, мешки, ларь.
        let mut z = r.z0 + 1.6;
        while z < r.z1 - 1.2 {
            match (k + (z * 0.37) as usize) % 3 {
                0 => kit::pithos(b, Vec3::new(r.x0 + t + 0.9, 0.0, z), 1.4, 0.0),
                1 => {
                    for q in 0..3 {
                        kit::amphora(b, Vec3::new(r.x0 + t + 0.4 + q as f32 * 0.45, 0.0, z + rng.range(-0.15, 0.15)), 1.0, rng.int(3) as u32);
                    }
                }
                _ => interior::sacks(b, Rect::new(r.x0 + t + 0.1, z - 0.8, r.x0 + t + 0.75, z + 0.8), &mut rng),
            }
            z += 2.3;
        }
        b.loot(L::Storehouse);
        interior::chest(b, Rect::new(r.x0 + t + 1.9, r.z1 - t - 0.7, r.x0 + t + 3.0, r.z1 - t - 0.1), "Портовый ларь");
        b.lamp(r.center(2.5), Color::srgb(1.0, 0.72, 0.45), 4_000.0, 8.0);
        if k % 2 == 1 {
            b.torch(r.x1 + 0.05, 2.4, r.z0 + 0.3, Vec3::X);
        }
    }
    // Лодочный двор: там, где карниз дороги сходит на берег, площадка под скалой шире.
    let yard = Rect::new(246.0, 62.0, QUAY_BACK - 2.0, 166.0);
    b.at(yard.cx(), yard.z0 + 12.0);
    ships::skiff(b, Vec3::new(yard.x0 + 8.0, 0.38, yard.z0 + 6.0), 0.5);
    for (dx, dz) in [(-1.2f32, -1.5f32), (1.4, -1.3), (-1.3, 1.6), (1.3, 1.7)] {
        let p = Vec3::new(yard.x0 + 8.0 + dx, 0.0, yard.z0 + 6.0 + dz);
        b.solid([p.x - 0.12, 0.0, p.z - 0.12], [p.x + 0.12, 0.5, p.z + 0.12], Mat::Wood);
    }
    kit::woodpile(b, Rect::new(yard.x0 + 2.0, yard.z0 + 16.0, yard.x0 + 6.5, yard.z0 + 17.4), 1.1);
    for k in 0..4 {
        let z = yard.z0 + 22.0 + k as f32 * 0.55;
        kit::log(b, Vec3::new(yard.x0 + 2.0, 0.22, z), Vec3::new(yard.x0 + 10.5, 0.22, z + 0.1), 0.2, 0.17, 40 + k);
    }
    kit::hidden(b, Vec3::new(yard.x0 + 2.0, 0.0, yard.z0 + 21.7), Vec3::new(yard.x0 + 10.5, 0.45, yard.z0 + 24.0));
    b.at(yard.cx(), yard.z0 + 44.0);
    ships::skiff(b, Vec3::new(yard.x0 + 12.0, 0.38, yard.z0 + 40.0), -0.3);
    kit::hearth(b, Vec3::new(yard.x0 + 16.0, 0.0, yard.z0 + 30.0));
    for k in 0..5 {
        kit::amphora(b, Vec3::new(yard.x0 + 3.0 + k as f32 * 0.5, 0.0, yard.z0 + 48.0), 1.0, k as u32 % 3);
    }
    for (k, z) in [yard.z0 + 60.0, yard.z0 + 78.0].into_iter().enumerate() {
        b.at(yard.cx(), z);
        let m = b.mesh(Mat::Wood);
        let x0 = yard.x0 + 5.0 + k as f32 * 4.0;
        for x in [x0, x0 + 5.0] {
            m.beam(Vec3::new(x, 0.0, z), Vec3::new(x, 2.0, z), 0.05, 0.05, Vec3::X);
        }
        m.beam(Vec3::new(x0 - 0.2, 1.97, z), Vec3::new(x0 + 5.2, 1.97, z), 0.035, 0.035, Vec3::Y);
        let c = b.mesh(Mat::Leather);
        let q = [Vec3::new(x0, 1.95, z), Vec3::new(x0 + 5.0, 1.95, z), Vec3::new(x0 + 5.0, 0.5, z + 0.12), Vec3::new(x0, 0.5, z + 0.12)];
        c.quad(q, Vec3::Z);
        c.quad(q, Vec3::NEG_Z);
        for x in [x0, x0 + 5.0] {
            kit::hidden(b, Vec3::new(x - 0.08, 0.0, z - 0.08), Vec3::new(x + 0.08, 2.0, z + 0.08));
        }
    }
}

/// Суда у причалов и на рейде; сходни с причалов на палубы.
fn moored_ships(b: &mut Builder, edge: f32) {
    let w = WATER;
    let gap = 0.7;
    // Средний причал: с юга — навикулярий из Синопы, с севера — большой александриец с отданным парусом.
    let nav = ships::NAVICULARIUS;
    let z = PIER_Z[1] - PIER_W / 2.0 - gap - nav.beam / 2.0;
    let m = ships::ship(b, &nav, Vec3::new(edge + 19.0, w, z), 0.0);
    board(b, &m, PIER_Z[1] - PIER_W / 2.0, -1.0);
    let alx = ships::ALEXANDRIAN;
    let z = PIER_Z[1] + PIER_W / 2.0 + gap + alx.beam / 2.0;
    let m = ships::ship(b, &alx, Vec3::new(edge + 21.0, w, z), 0.0);
    board(b, &m, PIER_Z[1] + PIER_W / 2.0, 1.0);
    // Южный причал: кондура с Боспора и лодки.
    let kon = ships::KONDURA;
    let z = PIER_Z[0] + PIER_W / 2.0 + gap + kon.beam / 2.0;
    let m = ships::ship(b, &kon, Vec3::new(edge + 21.0, w, z), 0.0);
    board(b, &m, PIER_Z[0] + PIER_W / 2.0, 1.0);
    ships::skiff(b, Vec3::new(edge + 6.0, w, PIER_Z[0] + PIER_W / 2.0 + 1.6), 0.05);
    ships::skiff(b, Vec3::new(edge + 24.0, w, PIER_Z[0] - PIER_W / 2.0 - 1.4), -0.06);
    // Северный причал: лазский купец из Трапезунта с подобранным парусом и лодка.
    let laz = ships::Ship { len: 17.0, beam: 4.8, depth: 2.7, draft: 1.25, stripe: Mat::Cloth, cargo: 3, ..ships::NAVICULARIUS };
    let z = PIER_Z[2] - PIER_W / 2.0 - gap - laz.beam / 2.0;
    let m = ships::ship(b, &laz, Vec3::new(edge + 20.0, w, z), 0.0);
    board(b, &m, PIER_Z[2] - PIER_W / 2.0, -1.0);
    ships::skiff(b, Vec3::new(edge + 16.0, w, PIER_Z[2] + PIER_W / 2.0 + 1.5), 0.0);
    // Моряки на причалах у своих судов: чинят сети, перекатывают грузы (дальше — по распорядку дня).
    for &(pz, dir, gx) in &GANGWAYS {
        for dx in [-6.0f32, 7.0] {
            let p = Vec3::new(edge + gx + dx, QUAY_TOP, pz + dir * 1.1);
            let look = Vec3::new(edge + gx, QUAY_TOP, pz + dir * 3.0);
            let d = look - p;
            b.resident(p, (-d.x).atan2(-d.z), Role::Sailor);
        }
    }
    // На рейде: дромон флота на якоре, вдоль набережной, и рыбаки в лодках.
    ships::ship(b, &ships::DROMON, Vec3::new(edge + 62.0, w, 62.0), FRAC_PI_2);
    ships::skiff(b, Vec3::new(edge + 48.0, w, -28.0), 0.9);
    ships::skiff(b, Vec3::new(edge + 55.0, w, 150.0), -2.2);
}

/// Сходни с края причала `pier_z` на палубу судна, которое лежит по `dir` от причала.
fn board(b: &mut Builder, m: &ships::Moored, pier_z: f32, dir: f32) {
    let x = GANGWAYS.iter().find(|g| g.0 == pier_z.round() - dir * (PIER_W / 2.0) && g.1 == dir).map_or(m.mid.x - 3.0, |g| terrain::QUAY_EDGE + g.2);
    let from = Vec3::new(x, QUAY_TOP, pier_z - dir * 0.6);
    let to = Vec3::new(x, m.deck_y + 0.45, pier_z + dir * 1.5);
    ships::gangway(b, from, to);
}

/// Грузовая стрела: две наклонные ноги, растяжка, блок с канатом и подвешенной амфорой в сетке.
fn crane(b: &mut Builder, base: Vec3) {
    let m = b.mesh(Mat::Wood);
    let top = base + Vec3::new(3.4, 7.0, 0.0);
    for dz in [-1.6f32, 1.6] {
        m.beam(base + Vec3::new(0.0, 0.0, dz), top, 0.14, 0.14, Vec3::Y);
    }
    m.beam(top, base + Vec3::new(-4.0, 0.0, 0.0), 0.03, 0.03, Vec3::Z);
    m.beam(top, top - Vec3::Y * 4.0, 0.015, 0.015, Vec3::X);
    kit::amphora(b, top - Vec3::Y * 4.7, 1.0, 2);
    // Ворот у основания.
    let w = base + Vec3::new(-1.2, 0.6, 0.0);
    b.mesh(Mat::Wood).beam(w - Vec3::Z * 0.8, w + Vec3::Z * 0.8, 0.18, 0.18, Vec3::Y);
    for dz in [-0.9f32, 0.9] {
        b.solid([w.x - 0.15, 0.0, w.z + dz - 0.08], [w.x + 0.15, 0.8, w.z + dz + 0.08], Mat::Wood);
    }
    for dz in [-1.6f32, 1.6] {
        kit::hidden(b, base + Vec3::new(-0.2, 0.0, dz - 0.2), base + Vec3::new(0.2, 1.5, dz + 0.2));
    }
}

// ---------------- эмпорий, таможня, склады ----------------

pub fn market_rect() -> Rect {
    block(18, 1).inset(0.5)
}

/// Портовый торг: лавки вокруг двора с лотками; в одной из комнат — корчма для моряков.
fn market(b: &mut Builder) {
    let r = market_rect();
    b.at(r.cx(), r.cz());
    let mut rng = Rng::new(1818);
    let peri = peristyle(b, r, 6.0, 4.2, Mat::Rubble, &[(Side::N, r.cx()), (Side::E, r.cz())], [1, 2, 3, 3], false);
    b.decor([peri.court.x0, 0.0, peri.court.z0], [peri.court.x1, 0.03, peri.court.z1], Mat::Paving);
    let staffed = super::super::places::staffed_stalls("port_market");
    for (k, (p, facing)) in market_stalls().into_iter().enumerate().skip(staffed) {
        stall(b, p, facing, k + 1, &mut rng);
    }
    for (side, room) in &peri.rooms {
        match side {
            Side::S => {
                // Корчма: столы, скамьи, амфоры с вином, очаг.
                let c = room.center(0.0);
                kit::table(b, Rect::new(c.x - 1.0, c.z - 0.4, c.x + 1.0, c.z + 0.4), 0.8);
                kit::bench(b, Rect::new(c.x - 1.0, c.z + 0.7, c.x + 1.0, c.z + 1.1));
                kit::hearth(b, Vec3::new(room.x1 - 1.0, 0.0, room.cz()));
                for k in 0..4 {
                    kit::amphora(b, Vec3::new(room.x0 + 0.4 + k as f32 * 0.45, 0.0, room.z1 - 0.35), 1.0, k as u32);
                }
                b.lamp(c + Vec3::Y * 2.6, Color::srgb(1.0, 0.7, 0.4), 7_000.0, 7.0);
            }
            _ => {
                for k in 0..3 {
                    kit::amphora(b, Vec3::new(room.x0 + 0.5 + k as f32 * 0.45, 0.0, room.z0 + 0.4), 1.0, rng.int(3) as u32);
                }
            }
        }
    }
    // Лавочники в лавках, моряки в корчме.
    for (k, (side, room)) in peri.rooms.iter().enumerate() {
        let c = room.center(0.0);
        let court = peri.court.center(0.0);
        if *side == Side::S {
            extras(b, *room, L::Storehouse, &["Ларь корчмаря"], &[(Role::Sailor, c + Vec3::X * 1.6, c), (Role::Sailor, c - Vec3::X * 1.8, c)], &mut rng);
        } else {
            let mut rr = interior::Room::new(b, room.inset(0.05));
            if let Some((f, _)) = rr.take(1.2, 0.6, &[Side::N, Side::S, Side::W, Side::E], &mut rng) {
                interior::sacks(b, f, &mut rng);
            }
            let keeper: Vec<(Role, Vec3, Vec3)> = if k % 2 == 0 { vec![(Role::Shopkeeper, c, court)] } else { vec![] };
            extras(b, *room, L::Storehouse, &["Корзина с товаром", "Ларь"], &keeper, &mut rng);
        }
    }
}

pub fn tavern_port_point() -> Vec3 {
    // Южный корпус торга, сразу за дверью из двора (см. `market`).
    let c = market_rect().inset(6.0);
    Vec3::new(c.x0 + 2.5, 0.0, c.z1 + 0.9)
}

pub fn customs_point() -> Vec3 {
    let c = customs_rect().inset(6.5);
    Vec3::new(c.cx(), 0.0, c.z0 + 3.0)
}

/// Лотки портового торга: середина стола и куда он обращён. Двор узкий и длинный, поэтому
/// лотки стоят у западной и восточной стен лицом друг к другу — посередине остаётся проход
/// от северных ворот к корчме; ставятся между дверями лавок, чтобы их не загораживать.
pub fn market_stalls() -> [(Vec3, Vec3); 4] {
    let c = market_rect().inset(6.0);
    let (z0, z1) = (c.z0 + c.d() / 3.0, c.z0 + c.d() * 2.0 / 3.0);
    let w = c.x0 + 1.95;
    let e = c.x1 - 1.95;
    [
        (Vec3::new(w, 0.0, z0), Vec3::X),
        (Vec3::new(e, 0.0, z0), Vec3::NEG_X),
        (Vec3::new(w, 0.0, z1), Vec3::X),
        (Vec3::new(e, 0.0, z1), Vec3::NEG_X),
    ]
}

/// Прилавки навклиров на набережной у корней причалов, спиной к морю, лицом к городу:
/// александриец, лаз и боспорец — каждый у своего корабля. Отступы по Z — между тумбами.
pub fn quay_stalls() -> [(Vec3, Vec3); 3] {
    let x = terrain::QUAY_EDGE - 1.0 - super::super::places::SELLER_BEHIND;
    [
        (on_map(Vec3::new(x, QUAY_TOP, PIER_Z[1] + 4.5)), Vec3::NEG_X),
        (on_map(Vec3::new(x, QUAY_TOP, PIER_Z[2] - 5.5)), Vec3::NEG_X),
        (on_map(Vec3::new(x, QUAY_TOP, PIER_Z[0] + 5.0)), Vec3::NEG_X),
    ]
}

pub fn market_point() -> Vec3 {
    market_rect().inset(6.0).center(0.0)
}

pub fn customs_rect() -> Rect {
    block(19, 1).inset(0.5)
}

/// Таможня (коммеркиарий): здесь взимали пошлину, на которую при Зеноне чинили стены.
/// Стол мытаря, безмен-весы, свинцовые печати, сложенные товары.
fn customs(b: &mut Builder) {
    let r = customs_rect();
    b.at(r.cx(), r.cz());
    let mut rng = Rng::new(1919);
    let peri = peristyle(b, r, 6.5, 4.6, Mat::OpusMixtum, &[(Side::E, r.z0 + 10.0), (Side::N, r.cx())], [1, 2, 2, 2], false);
    b.decor([peri.court.x0, 0.0, peri.court.z0], [peri.court.x1, 0.03, peri.court.z1], Mat::Paving);
    let court = peri.court;
    if let Some((_, room)) = peri.rooms.iter().find(|(s, r)| *s == Side::N && r.cx() > court.x0 && r.cx() < court.x1) {
        let c = room.center(0.0);
        kit::table(b, Rect::new(c.x - 1.2, c.z - 0.5, c.x + 1.2, c.z + 0.5), 0.85);
        b.loot(L::Storehouse);
        kit::chest(b, Vec3::new(c.x + 2.0, 0.0, room.z0 + 0.5), true);
        b.lamp(c + Vec3::Y * 2.6, Color::srgb(1.0, 0.72, 0.45), 6_000.0, 7.0);
        interior::desk_codex(b, Rect::new(c.x - 2.6, room.z0 + 0.3, c.x - 1.6, room.z0 + 1.0));
        extras(b, *room, L::Wealthy, &["Ларь с пошлиной"], &[(Role::Officer, c + Vec3::Z * 1.0, c)], &mut rng);
    }
    // Безмен на треноге посреди двора.
    let s = peri.court.center(0.0);
    // Тренога из жердей, связанных у вершины.
    for k in 0..3 {
        let a = k as f32 * 2.094;
        kit::pole(b, Vec3::new(s.x + a.cos() * 1.0, -0.05, s.z + a.sin() * 1.0), s + Vec3::Y * 2.65 - Vec3::new(a.cos(), 0.0, a.sin()) * 0.04, 0.045);
    }
    let knot = s + Vec3::Y * 2.5;
    b.mesh(Mat::Thatch).lathe(knot - Vec3::Y * 0.06, &[(0.0, 0.0), (0.075, 0.0), (0.08, 0.06), (0.075, 0.12), (0.0, 0.12)], 10);
    b.mesh(Mat::Bronze).beam(s + Vec3::new(-0.8, 2.2, 0.0), s + Vec3::new(1.0, 2.25, 0.0), 0.025, 0.025, Vec3::Y);
    b.mesh(Mat::Bronze).lathe(s + Vec3::new(0.9, 1.6, 0.0), &[(0.0, 0.0), (0.12, 0.05), (0.1, 0.25), (0.0, 0.3)], 8);
    // Безмен висит на крюке под вершиной треноги; гиря и чаша — на цепочках.
    let iron = b.mesh(Mat::Iron);
    iron.beam(s + Vec3::Y * 2.62, s + Vec3::new(0.0, 2.2, 0.0), 0.008, 0.008, Vec3::X);
    iron.beam(s + Vec3::new(0.9, 2.26, 0.0), s + Vec3::new(0.9, 1.88, 0.0), 0.005, 0.005, Vec3::Z);
    for dz in [-0.12f32, 0.12] {
        iron.beam(s + Vec3::new(-0.75, 2.21, 0.0), s + Vec3::new(-0.75, 1.72, dz), 0.004, 0.004, Vec3::X);
    }
    b.mesh(Mat::Bronze).lathe(s + Vec3::new(-0.75, 1.68, 0.0), &[(0.0, 0.0), (0.12, 0.02), (0.16, 0.06), (0.15, 0.06), (0.0, 0.03)], 10);
    kit::hidden(b, s - Vec3::new(0.3, 0.0, 0.3), s + Vec3::new(0.3, 2.5, 0.3));
    for k in 0..5 {
        let p = Vec3::new(peri.court.x0 + 1.0, 0.0, peri.court.z0 + 1.0 + k as f32 * 1.0);
        let (lo, hi) = (Vec3::new(p.x, 0.0, p.z), Vec3::new(p.x + 0.9, 0.6 + rng.range(0.0, 0.4), p.z + 0.8));
        kit::bale(b, lo, hi, k as u32 * 13 + 5);
        kit::hidden(b, lo, hi);
    }
}

/// Склады-горреумы между главной улицей и цитаделью.
fn horrea(b: &mut Builder) {
    for i in 17..=19 {
        let r = block(i, 2).inset(0.5);
        b.at(r.cx(), r.cz());
        let mut rng = Rng::new(i as u32 * 31);
        kit::wall_x(b, r.x0, r.x1, r.z0 + 0.4, 0.8, 5.0, &[Op::Door { s: r.cx(), w: 2.6, h: 3.2 }], Mat::Limestone);
        kit::wall_x(b, r.x0, r.x1, r.z1 - 0.4, 0.8, 5.0, &[Op::Door { s: r.cx(), w: 2.6, h: 3.2 }], Mat::Limestone);
        kit::wall_z(b, r.z0 + 0.8, r.z1 - 0.8, r.x0 + 0.4, 0.8, 5.0, &[Op::Window { s: r.cz() - 8.0, w: 0.6, sill: 3.4, top: 4.4 }, Op::Window { s: r.cz() + 8.0, w: 0.6, sill: 3.4, top: 4.4 }], Mat::Limestone);
        kit::wall_z(b, r.z0 + 0.8, r.z1 - 0.8, r.x1 - 0.4, 0.8, 5.0, &[Op::Window { s: r.cz() - 8.0, w: 0.6, sill: 3.4, top: 4.4 }, Op::Window { s: r.cz() + 8.0, w: 0.6, sill: 3.4, top: 4.4 }], Mat::Limestone);
        kit::gable_roof(b, r, 5.0, 3.0, false, 0.5, Mat::Limestone);
        // Стропильные фермы на среднем ряду столбов: затяжка от стены до стены лежит на столбе,
        // бабка держит коньковый прогон, подкосы — стропильные ноги. Между фермами — стропила
        // через 0,7 м под дощатым настилом. Раньше столбы обрывались в пустоте под чёрным
        // потолком, а издали казались заваленными.
        let (eave, rise) = (5.0, 3.0);
        let half_w = r.w() / 2.0;
        let roof_under = |x: f32| eave + rise * (1.0 - (x - r.cx()).abs() / half_w) - 0.11 - 0.06;
        let ridge_y = roof_under(r.cx()) - 0.09;
        let tm = Mat::Timber;
        for k in 0..5 {
            let z = r.z0 + 6.0 + k as f32 * (r.d() - 12.0) / 4.0;
            column(b, Vec3::new(r.cx(), 0.0, z), eave - 0.16, 0.22, Mat::Wood);
            b.mesh(tm).beam(Vec3::new(r.x0 + 0.5, eave - 0.05, z), Vec3::new(r.x1 - 0.5, eave - 0.05, z), 0.11, 0.16, Vec3::Y);
            b.mesh(tm).beam(Vec3::new(r.cx(), eave + 0.1, z), Vec3::new(r.cx(), ridge_y + 0.05, z), 0.1, 0.1, Vec3::X);
            for s in [-1.0f32, 1.0] {
                let wall_x = r.cx() + s * (half_w - 0.85);
                b.mesh(tm).beam(Vec3::new(wall_x, eave + 0.08, z), Vec3::new(r.cx() + s * 0.12, roof_under(r.cx() + s * 0.12) - 0.04, z), 0.09, 0.11, Vec3::Z);
                let mid = r.cx() + s * half_w * 0.45;
                b.mesh(tm).beam(Vec3::new(r.cx() + s * 0.1, eave + 0.45, z), Vec3::new(mid, roof_under(mid) - 0.12, z), 0.06, 0.07, Vec3::Z);
            }
        }
        b.mesh(tm).beam(Vec3::new(r.cx(), ridge_y, r.z0 + 0.6), Vec3::new(r.cx(), ridge_y, r.z1 - 0.6), 0.12, 0.13, Vec3::Y);
        let mut zz = r.z0 + 1.1;
        while zz < r.z1 - 1.0 {
            for s in [-1.0f32, 1.0] {
                let wall_x = r.cx() + s * (half_w - 0.82);
                b.mesh(Mat::Wood).beam(Vec3::new(wall_x, roof_under(wall_x) - 0.03, zz), Vec3::new(r.cx() + s * 0.13, roof_under(r.cx() + s * 0.13) - 0.03, zz), 0.035, 0.05, Vec3::Y);
            }
            zz += 0.7;
        }
        // Дощатый настил по стропилам под черепицей: изнанка крыши смотрит нормалью вверх
        // и снизу была чёрной, свет светильников её не освещал.
        for s in [-1.0f32, 1.0] {
            let (xa, xb) = (r.cx(), r.cx() + s * (half_w - 0.8));
            let (ya, yb) = (roof_under(xa) + 0.0, roof_under(xb) + 0.0);
            let (z0, z1) = (r.z0 + 0.8, r.z1 - 0.8);
            b.mesh(Mat::Wood).quad([Vec3::new(xa, ya, z0), Vec3::new(xb, yb, z0), Vec3::new(xb, yb, z1), Vec3::new(xa, ya, z1)], Vec3::new(-s * rise / half_w, -1.0, 0.0).normalize());
        }
        // Пифосы и амфоры рядами вдоль стен, проход посередине.
        for k in 0..9 {
            let z = r.z0 + 4.0 + k as f32 * 4.4;
            if z > r.z1 - 3.0 {
                break;
            }
            kit::pithos(b, Vec3::new(r.x0 + 1.8, 0.0, z), 1.5, 0.0);
            if rng.chance(0.7) {
                kit::pithos(b, Vec3::new(r.x1 - 1.8, 0.0, z), 1.5, 0.0);
            } else {
                for q in 0..3 {
                    kit::amphora(b, Vec3::new(r.x1 - 1.2 - q as f32 * 0.45, 0.0, z), 1.0, q as u32);
                }
            }
        }
        // Светильники на затяжках вдоль прохода (и чтобы фермы под кровлей было видно).
        for f in [0.22f32, 0.5, 0.78] {
            b.lamp(Vec3::new(r.cx() + 1.2, 4.6, r.z0 + r.d() * f), Color::srgb(1.0, 0.72, 0.45), 14_000.0, 12.0);
        }
        let roles: Vec<(Role, Vec3, Vec3)> = if i == 18 { vec![(Role::Servant, r.center(0.0) + Vec3::new(-1.0, 0.0, 3.0), r.center(0.0))] } else { vec![] };
        extras(b, r.inset(0.85), L::Storehouse, &["Ларь", "Корзина", "Ларь"], &roles, &mut rng);
    }
}

#[cfg(test)]
mod probe {
    /// Где таможенный двор на карте (для снимков тюков и безмена).
    #[test]
    #[ignore]
    fn print_customs() {
        let c = super::customs_rect().inset(6.5);
        println!("customs court {:?} .. {:?}", super::on_map(bevy::prelude::Vec3::new(c.x0, 0.0, c.z0)), super::on_map(bevy::prelude::Vec3::new(c.x1, 0.0, c.z1)));
    }
}
