//! Лес, кусты и валуны в горах за краем старой карты — вокруг игрока, участками.
//!
//! На старой карте растения расставлены раз и навсегда (`level/city/outside.rs`). Горы за ней —
//! десятки километров, там столько деревьев сразу не поставить. Поэтому они растут участками
//! вокруг камеры: подошёл — участок засажен, ушёл — убран. Где расти, решает та же густота
//! леса, по которой дальняя земля вдали красится тёмным пологом бора
//! (`mountains::forest`, `far_alpine` в surface.wesl): издали видна тёмная полоса леса, а
//! подошёл — те же деревья на том же месте. Расстановка детерминированная (от номера
//! участка): у всех игроков и при каждом возвращении деревья те же.
//!
//! Расставляют участки фоновые потоки (`patches.rs`), а сами деревья заводит и убирает растительность, как в
//! рощах старой карты (`vegetation::plant_cell`): понемногу, пока их не видно, и вдали — одним импостером.
//! Раньше кадр ставил по три участка сразу, у каждого дерева все пять его ступеней, и на бегу у гор запинался.

use crate::level::{PlantKind, mountains};
use crate::patches::{Area, Patches};
use crate::vegetation::{PlantModels, plant_cell};
use bevy::prelude::*;

/// Сторона участка, м.
const TILE: f32 = 64.0;
/// Шаг сетки посадки, м (в каждой клетке — не больше одного дерева).
const CELL: f32 = 7.0;
/// Докуда сажать деревья (дальше лес — полог на земле, см. `far_alpine`).
const RADIUS: f32 = 760.0;
/// Импостер дерева виден до сюда (полог на земле проступает с 620 м и полный к 820 м).
const TREE_FAR: f32 = 780.0;

pub struct HighlandFloraPlugin;

impl Plugin for HighlandFloraPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, stream);
    }
}

/// Какие участки нужны, если деревья видны до `radius` м: и те, что заходят в этот круг только краем.
fn area(radius: f32) -> Area {
    Area { side: TILE, radius: radius + TILE * 0.7, dense: 0.0, at_once: 12.0 }
}

/// Ближе этого деревья участка ставятся все разом (вход в игру, телепорт), дальше — понемногу. На ходу новый
/// участок появляется чуть дальше (см. [`area`]).
fn at_once(radius: f32) -> f32 {
    radius - 5.0
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash(x: i32, z: i32, s: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374761393).rotate_left(13) ^ (z as u32).wrapping_mul(668265263) ^ s.wrapping_mul(2246822519).rotate_left(7);
    h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    (h & 0xFFFFFF) as f32 / 16777216.0
}

/// Растения участка (за краем старой карты; внутри неё — свои).
pub fn tile_plants(t: (i32, i32)) -> Vec<crate::level::Plant> {
    let mut out = Vec::new();
    let rect = crate::far_terrain::map_rect();
    let n = (TILE / CELL) as i32;
    let (x0, z0) = (t.0 as f32 * TILE, t.1 as f32 * TILE);
    for j in 0..n {
        for i in 0..n {
            let (gx, gz) = (t.0 * n + i, t.1 * n + j);
            let r = |s: u32| hash(gx, gz, s);
            let x = x0 + (i as f32 + 0.15 + 0.7 * r(1)) * CELL;
            let z = z0 + (j as f32 + 0.15 + 0.7 * r(2)) * CELL;
            if x > rect.x - 2.0 && x < rect.y + 2.0 && z > rect.z - 2.0 && z < rect.w + 2.0 {
                continue;
            }
            let y = crate::level::height_at(x, z);
            if y < crate::level::WATER_Y + 1.5 {
                continue;
            }
            let e = 2.0;
            let gxd = crate::level::height_at(x + e, z) - crate::level::height_at(x - e, z);
            let gzd = crate::level::height_at(x, z + e) - crate::level::height_at(x, z - e);
            let nrm = Vec3::new(-gxd, 2.0 * e, -gzd).normalize();
            let slope = 1.0 - nrm.y;
            let f = mountains::forest(x, z, y, slope);
            let line = mountains::treeline(Vec2::new(x, z));
            let roll = r(3);
            let yaw = r(4) * std::f32::consts::TAU;
            let variant = (r(5) * 64.0) as u32;
            let size = r(6);
            // Ниже границы леса — к ней деревья мельчают.
            let shrink = 1.0 - 0.55 * smoothstep(line - 450.0, line, y);
            if roll < f * 0.75 {
                // В бору: до ~1,5 км — крымская сосна (сосняк), с дубом на низком плато; выше —
                // стройная горная сосна до самой границы леса; у границы — можжевельник.
                let (kind, h) = if y < 380.0 && r(7) < 0.35 {
                    (PlantKind::Oak, 6.0 + size * 5.0)
                } else if y < 1500.0 && r(7) < 0.62 {
                    (PlantKind::Pine, (8.0 + size * 7.0) * shrink)
                } else if y > line - 220.0 && r(7) < 0.4 {
                    (PlantKind::Juniper, 1.8 + size * 2.4)
                } else {
                    (PlantKind::Fir, (10.0 + size * 12.0 + if variant % 5 == 0 { 4.0 } else { 0.0 }) * shrink)
                };
                out.push(crate::level::Plant { kind, pos: Vec3::new(x, y - 0.15, z), height: h, yaw, variant });
            } else if roll < f * 0.75 + 0.07 * (1.0 - f) && slope < 0.5 && y < line + 250.0 {
                // На опушках и полянах — кусты.
                out.push(crate::level::Plant { kind: PlantKind::Shrub, pos: Vec3::new(x, y - 0.05, z), height: 0.8 + size * 1.2, yaw, variant });
            } else if roll < f * 0.75 + 0.07 * (1.0 - f) + 0.12 * smoothstep(0.2, 0.4, slope) * (1.0 - smoothstep(line - 200.0, line, y)) && slope < 0.8 && y < line + 40.0 {
                // На каменистых крутых склонах — стелющийся можжевельник в расщелинах.
                out.push(crate::level::Plant { kind: PlantKind::Juniper, pos: Vec3::new(x, y - 0.1, z), height: 0.9 + size * 1.6, yaw, variant });
            }
            // Валуны: на осыпях и альпийских склонах чаще, в лесу реже; на крутом — выходы
            // скал (крупные глыбы, наполовину в склоне).
            let stony = if y > line { 0.06 } else { 0.016 } * (0.4 + 2.0 * slope.min(0.6));
            if r(8) < stony && slope < 0.8 {
                let crag = smoothstep(0.3, 0.55, slope) * r(10);
                let s = 0.6 + r(9) * r(9) * 3.2 + crag * crag * 5.0;
                out.push(crate::level::Plant { kind: PlantKind::Rock, pos: Vec3::new(x + 2.0, crate::level::height_at(x + 2.0, z + 1.5) - s * (0.18 + 0.15 * crag), z + 1.5), height: s, yaw, variant });
            }
        }
    }
    out
}

fn stream(
    mut commands: Commands,
    mut tiles: Local<Patches<Vec<crate::level::Plant>>>,
    mut planted_for: Local<(f32, f32)>,
    lib: Option<Res<PlantModels>>,
    settings: Res<crate::settings::Settings>,
    time: Res<Time>,
    eyes: Query<(&GlobalTransform, &Camera), With<Camera3d>>,
) {
    if lib.is_none() {
        return;
    }
    let Some(eye) = crate::graphics::active_camera(&eyes).map(|c| c.translation().xz()) else { return };
    // Дальше купола неба деревьев не видно (там их закрывает дальняя земля, её полог крон
    // проступает раньше — `far_alpine`), так что и сажать их дальше незачем.
    let dome = crate::graphics::sky_dome_radius(&settings);
    let (radius, tree_far) = (RADIUS.min(dome + 20.0), TREE_FAR.min(dome));
    // Дальности зашиты в ячейки: сменилась настройка — сажаем заново. Дальнюю землю выключили — горный лес
    // тоже убираем.
    let same = std::mem::replace(&mut *planted_for, (radius, tree_far)) == (radius, tree_far);
    let eye = (same && crate::far_terrain::far_active()).then_some(eye);
    let build = |k, _| Some(tile_plants(k)).filter(|plants| !plants.is_empty());
    tiles.follow(&mut commands, &area(radius), eye, time.delta_secs(), build, |commands, plants| {
        commands.spawn(plant_cell(plants, at_once(radius), Some(tree_far))).id()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// В горах лес есть, выше границы леса деревьев нет, а внутри старой карты участки пусты.
    #[test]
    fn forest_follows_treeline() {
        let mut low = 0;
        let mut high = 0;
        for t in [(60, 70), (61, 70), (-40, 60), (110, 140), (112, 141)] {
            for pl in tile_plants(t) {
                if pl.kind == PlantKind::Rock || pl.kind == PlantKind::Shrub {
                    continue;
                }
                let line = mountains::treeline(Vec2::new(pl.pos.x, pl.pos.z));
                assert!(pl.pos.y < line + 60.0, "дерево выше границы леса: {:?}", pl.pos);
                if pl.pos.y < 1200.0 { low += 1 } else { high += 1 }
            }
        }
        assert!(low + high > 50, "в горах нет леса ({low} + {high})");
        assert!(tile_plants((0, 0)).is_empty());
    }

    /// На ходу участок появляется дальше, чем деревья ставятся все разом: они прибывают понемногу.
    #[test]
    fn new_tiles_start_out_of_sight() {
        for radius in [RADIUS, 365.0] {
            let area = area(radius);
            for x in 0..200 {
                for z in 0..200 {
                    let (near, eye) = (Vec2::new(x as f32, z as f32) * 5.0, Vec2::ZERO);
                    // Середина участка в `near + TILE / 2`; только что вошёл в круг.
                    let d = (near + TILE * 0.5).distance(eye);
                    if (area.radius - 3.0..=area.radius).contains(&d) {
                        assert!(near.length() > at_once(radius), "{near}: до края {} м", near.length());
                    }
                }
            }
        }
    }
}
