//! Тень города в самой дальней карте солнца — лёгкой сеткой.
//!
//! Дальний каскад теней накрывает полгорода: с площади в него попадает двадцать тысяч мешей и под
//! четыре миллиона треугольников. А точка этой карты — 26 см (на средних настройках — 15): горшок или
//! резьбу в ней не разглядеть, но видеокарта рисует каждый меш отдельным вызовом, и вершину каждого
//! угла — трижды: у граней свои нормали и развёртка, а тени они ни к чему.
//!
//! Поэтому всё непрозрачное, что стоит в городе, собрано для этой карты в плитки [`SIDE`] × [`SIDE`] м.
//! В них только точки поверхности, каждая один раз, и поверхность упрощена так, что отходит не больше
//! чем на [`error_for`] м — меньше половины точки карты. В ближних картах, в тенях факелов и на глаз — те же
//! меши, что и раньше, а плиток там нет.
//!
//! Плитки считаются в фоне, пока грузится уровень; пока они не в видеокарте, тень дают сами меши.
//!
//! `MRPG_SHADOW_TILES=0` — как раньше (для замеров «до/после»).

use super::{DecorMesh, Mat, par_map};
use crate::person_shadow::ShadowStep;
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::MeshAabb;
use bevy::camera::visibility::NoAutoAabb;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Сторона плитки, м: мельче — лишние вызовы, крупнее — лишние треугольники за краем карты.
const SIDE: f32 = 32.0;
/// На сколько поверхность плитки может отойти от настоящей, м, — меньше половины точки самой
/// дальней карты (на высоких настройках она 26 см, на средних и низких 15).
fn error_for(shadows: u8) -> Option<f32> {
    match shadows {
        0 => None,
        1 | 2 => Some(0.07),
        _ => Some(0.12),
    }
}
/// Вершины ближе друг к другу — одна вершина: на столько долей метра делится координата.
const WELD: f32 = 1000.0;
/// Сколько фоновых потоков строят плитки.
const TASKS: usize = 2;

/// Допуск плиток, что уже в видеокарте, мм (0 — их пока нет).
static READY: AtomicU32 = AtomicU32::new(0);
/// Плитки ещё строятся (обход для снимков и замеров ждёт).
static BUILDING: AtomicBool = AtomicBool::new(false);

/// Меш, который в самой дальней карте солнца заменяет плитка.
#[derive(Component)]
pub struct InShadowTile;

/// Включены ли плитки. Проверки видимости Bevy (`MRPG_VIEWS`, `MRPG_CASCADES`) о них не знают.
fn enabled() -> bool {
    let is = |k: &str, v: &str| std::env::var(k).is_ok_and(|x| x.trim() == v);
    !is("MRPG_SHADOW_TILES", "0") && !is("MRPG_VIEWS", "bevy") && !is("MRPG_CASCADES", "bevy")
}

pub fn building() -> bool {
    BUILDING.load(Ordering::Relaxed)
}

/// Рисовать ли плитки в самую дальнюю карту, если её точка — `texel` м. После смены настроек теней
/// плитки могут оказаться грубее новой карты: тогда в ней рисуются обычные меши.
pub fn fit(texel: f32) -> bool {
    let error = READY.load(Ordering::Relaxed);
    error > 0 && texel * 1000.0 >= 2.0 * error as f32 && !OFF.load(Ordering::Relaxed)
}

static OFF: AtomicBool = AtomicBool::new(false);

/// Самую дальнюю карту рисуют сами меши, как раньше, — для снимка сравнения (`MRPG_TOUR_AB=far`).
pub fn set_off(off: bool) {
    OFF.store(off, Ordering::Relaxed);
}

/// Входит ли меш в плитки: непрозрачный и стоит в городе (земля за городом — сплошной ковёр).
pub(super) fn covers(part: &DecorMesh) -> bool {
    part.cell && !matches!(part.mat, Mat::Water | Mat::Terrain | Mat::Leaves | Mat::Conifer | Mat::HerbGreen | Mat::HerbSilver | Mat::Glass | Mat::Coals)
}

/// Сырьё плитки: точки всего, что в ней стоит, треугольники и сколько допуска осталось.
pub(super) struct Raw {
    origin: Vec3,
    pos: Vec<[f32; 3]>,
    idx: Vec<u32>,
    left: f32,
}

/// Раскладывает меши уровня по плиткам.
pub(super) fn gather(parts: &[DecorMesh], tolerance: f32) -> Vec<Raw> {
    let mut tiles: BTreeMap<(i32, i32), Vec<&DecorMesh>> = BTreeMap::new();
    for p in parts.iter().filter(|p| covers(p)) {
        tiles.entry(((p.origin.x / SIDE).floor() as i32, (p.origin.z / SIDE).floor() as i32)).or_default().push(p);
    }
    par_map(tiles.into_iter().collect(), |((x, z), parts): ((i32, i32), Vec<&DecorMesh>)| raw(Vec3::new((x as f32 + 0.5) * SIDE, 0.0, (z as f32 + 0.5) * SIDE), &parts, tolerance))
}

/// Всё, что стоит в плитке, — одной сеткой; общие точки соседних граней слиты. Берём готовую
/// упрощённую копию меша, если на неё уходит не больше половины допуска.
fn raw(origin: Vec3, parts: &[&DecorMesh], tolerance: f32) -> Raw {
    let (mut pos, mut idx): (Vec<[f32; 3]>, Vec<u32>) = Default::default();
    let mut at: HashMap<[i32; 3], u32> = HashMap::new();
    let mut spent = 0.0f32;
    for p in parts {
        let (error, mesh) = p.lods.iter().take_while(|(e, _)| *e <= 0.5 * tolerance).last().map_or((0.0, Some(&p.mesh)), |(e, m)| (*e, m.as_ref()));
        spent = spent.max(error);
        let Some(mesh) = mesh else { continue };
        let (Some(VertexAttributeValues::Float32x3(points)), Some(indices)) = (mesh.attribute(Mesh::ATTRIBUTE_POSITION), mesh.indices()) else { continue };
        let map: Vec<u32> = points
            .iter()
            .map(|q| {
                let q = (Vec3::from(*q) + (p.origin - origin)).to_array();
                *at.entry(q.map(|x| (x * WELD).round() as i32)).or_insert_with(|| {
                    pos.push(q);
                    pos.len() as u32 - 1
                })
            })
            .collect();
        let corners: Vec<u32> = indices.iter().map(|i| map[i]).collect();
        idx.extend(corners.chunks_exact(3).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).flatten());
    }
    Raw { origin, pos, idx, left: tolerance - spent }
}

/// Готовая плитка: где стоит и меш (`None` — всё в ней мельче допуска).
fn tile(raw: Raw) -> Option<(Vec3, Mesh)> {
    let options = meshopt::SimplifyOptions::ErrorAbsolute | meshopt::SimplifyOptions::Prune;
    let idx = meshopt::simplify_decoder(&raw.idx, &raw.pos, 0, raw.left, options, None);
    if idx.is_empty() {
        return None;
    }
    let mut idx = meshopt::optimize_vertex_cache(&idx, raw.pos.len());
    // Вершины — в том порядке, в котором их читает видеокарта, без лишних.
    let mut to = vec![u32::MAX; raw.pos.len()];
    let mut pos: Vec<[f32; 3]> = Vec::new();
    for i in &mut idx {
        let slot = &mut to[*i as usize];
        if *slot == u32::MAX {
            *slot = pos.len() as u32;
            pos.push(raw.pos[*i as usize]);
        }
        *i = *slot;
    }
    let indices = if pos.len() < u16::MAX as usize { Indices::U16(idx.iter().map(|&i| i as u16).collect()) } else { Indices::U32(idx) };
    let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD).with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos).with_inserted_indices(indices);
    Some((raw.origin, mesh))
}

/// Плитки, что строятся в фоне, а потом едут в видеокарту.
#[derive(Resource)]
pub(super) struct Tiles {
    running: Vec<Task<Vec<Option<(Vec3, Mesh)>>>>,
    meshes: Vec<Handle<Mesh>>,
    /// Сколько кадров все меши плиток уже отданы видеокарте.
    frames: u8,
    triangles: usize,
    since: std::time::Instant,
    /// Допуск, м.
    error: f32,
}

/// Начинает строить плитки для мешей уровня под настройку теней `shadows`.
pub(super) fn start(parts: &[DecorMesh], shadows: u8) -> Option<Tiles> {
    READY.store(0, Ordering::Relaxed);
    let error = error_for(shadows).filter(|_| enabled())?;
    BUILDING.store(true, Ordering::Relaxed);
    let since = std::time::Instant::now();
    // Тяжёлые плитки центра — рядом: раздаём по одной.
    let mut lots: Vec<Vec<Raw>> = (0..TASKS).map(|_| Vec::new()).collect();
    for (i, raw) in gather(parts, error).into_iter().enumerate() {
        lots[i % TASKS].push(raw);
    }
    let pool = AsyncComputeTaskPool::get();
    let running = lots.into_iter().map(|lot| pool.spawn(async move { lot.into_iter().map(tile).collect() })).collect();
    Some(Tiles { running, meshes: Vec::new(), frames: 0, triangles: 0, since, error })
}

pub struct ShadowTilesPlugin;

impl Plugin for ShadowTilesPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, finish.run_if(resource_exists::<Tiles>));
    }
}

/// Готовые плитки — в видеокарту; когда она их получила, они заменяют меши в дальней карте.
fn finish(mut commands: Commands, mut tiles: ResMut<Tiles>, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<StandardMaterial>>, mut material: Local<Option<Handle<StandardMaterial>>>) {
    if !tiles.running.is_empty() {
        let Some(i) = tiles.running.iter().position(|t| t.is_finished()) else { return };
        let material = material.get_or_insert_with(|| materials.add(StandardMaterial::default())).clone();
        for (origin, mesh) in block_on(tiles.running.swap_remove(i)).into_iter().flatten() {
            tiles.triangles += mesh.indices().map_or(0, Indices::len) / 3;
            let aabb = mesh.get_aabb();
            let mesh = meshes.add(mesh);
            tiles.meshes.push(mesh.clone());
            let mut e = commands.spawn((Mesh3d(mesh), MeshMaterial3d(material.clone()), Transform::from_translation(origin), ShadowStep::TILE, NoAutoAabb, crate::settings::NoDetailRange));
            if let Some(aabb) = aabb {
                e.insert(aabb);
            }
        }
        if tiles.running.is_empty() {
            info!("Тень города для дальней карты: {} плиток, {} тыс. треугольников, {:.1} с", tiles.meshes.len(), tiles.triangles / 1000, tiles.since.elapsed().as_secs_f32());
        }
        return;
    }
    if tiles.meshes.iter().all(|h| meshes.get(h).is_none_or(|m| m.asset_usage.contains(RenderAssetUsages::RENDER_WORLD))) {
        tiles.frames += 1;
    }
    if tiles.frames >= 3 {
        READY.store((tiles.error * 1000.0).round() as u32, Ordering::Relaxed);
        BUILDING.store(false, Ordering::Relaxed);
        commands.remove_resource::<Tiles>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Меш клетки из коробок (угол, угол) вокруг `origin` — как у уровня: у каждой грани свои вершины.
    fn cell(origin: Vec3, boxes: &[(Vec3, Vec3)]) -> DecorMesh {
        let (mut pos, mut idx): (Vec<[f32; 3]>, Vec<u32>) = Default::default();
        for (a, b) in boxes {
            let c: Vec<Vec3> = (0..8).map(|i| Vec3::new(if i & 1 == 0 { a.x } else { b.x }, if i & 2 == 0 { a.y } else { b.y }, if i & 4 == 0 { a.z } else { b.z }) - origin).collect();
            for f in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
                let n = pos.len() as u32;
                pos.extend(f.map(|i: usize| c[i].to_array()));
                idx.extend([n, n + 1, n + 2, n, n + 2, n + 3]);
            }
        }
        let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()).with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos).with_inserted_indices(Indices::U32(idx));
        DecorMesh { mat: Mat::Limestone, origin, mesh, cell: true, lods: Vec::new(), half: Vec3::ONE, shell: false, things: Vec::new() }
    }

    /// Дом и ящик разных мешей одной плитки: углы слиты, рамка на месте, а мелочь тоньше допуска
    /// пропала.
    #[test]
    fn tile_keeps_shape_and_drops_crumbs() {
        let house = (Vec3::new(3.0, 0.0, 5.0), Vec3::new(11.0, 6.0, 13.0));
        let shed = (Vec3::new(20.0, 0.0, 5.0), Vec3::new(23.0, 2.5, 8.0));
        let crumb = (Vec3::new(15.0, 0.0, 15.0), Vec3::new(15.02, 0.02, 15.02));
        let parts = [cell(Vec3::new(7.0, 3.0, 9.0), &[house]), cell(Vec3::new(21.0, 1.0, 6.0), &[shed, crumb])];
        let raws = gather(&parts, 0.12);
        assert_eq!(raws.len(), 1);
        assert_eq!(raws[0].pos.len(), 24, "у коробки восемь углов");
        let (origin, mesh) = tile(raws.into_iter().next().unwrap()).unwrap();
        assert_eq!(origin, Vec3::new(16.0, 0.0, 16.0));
        assert_eq!(mesh.indices().unwrap().len(), 2 * 12 * 3);
        assert_eq!(mesh.count_vertices(), 16);
        let aabb = mesh.get_aabb().unwrap();
        let (lo, hi) = (Vec3::from(aabb.min()) + origin, Vec3::from(aabb.max()) + origin);
        assert!(lo.distance(Vec3::new(3.0, 0.0, 5.0)) < 1e-3 && hi.distance(Vec3::new(23.0, 6.0, 13.0)) < 1e-3, "{lo} {hi}");
    }

    /// Плитки — только для карт с точкой вдвое крупнее их допуска.
    #[test]
    fn only_coarse_maps_take_tiles() {
        // Точка самой дальней карты: низкие и средние — 15 см, высокие — 26,5 см.
        for (shadows, texel) in [(1, 0.15), (2, 0.15), (3, 0.265)] {
            READY.store((error_for(shadows).unwrap() * 1000.0).round() as u32, Ordering::Relaxed);
            assert!(fit(texel), "{shadows}");
            assert!(!fit(0.089));
        }
        assert!(!fit(0.15), "плитки высоких настроек на средних слишком грубы");
        READY.store(0, Ordering::Relaxed);
        assert!(!fit(0.265));
    }
}
