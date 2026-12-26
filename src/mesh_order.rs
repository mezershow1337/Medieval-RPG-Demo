//! Порядок треугольников под кэш вершин видеокарты.
//!
//! Видеокарта помнит полтора десятка последних посчитанных вершин. Делят ли соседние в списке
//! треугольники вершины — каждая считается один раз; идут ли треугольники вразброс — вершина
//! считается заново почти для каждого. В файлах моделей они лежат так, как их выдал Blender: на
//! треугольник людей, вещей и мебели приходилось 1,15 посчитанной вершины вместо 0,8. А вершина
//! человека — это четыре матрицы костей, цели формы, и в проходе глубины всё дважды (поза этого
//! кадра и прошлого).
//!
//! Меняется только порядок в списке: вершины, сами треугольники и картинка те же. Прозрачного
//! (стекло склянок) не трогаем: оно смешивается в том порядке, в каком рисуется.
//!
//! Модели переставляются, как только загрузились, — раньше, чем их увидят те, кто строит из них
//! копии, и видеокарта.

use bevy::asset::{AssetTrackingSystems, handle_internal_asset_events};
use bevy::gltf::{GltfMaterial, GltfMesh};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::collections::HashSet;

/// Меньше этого (треугольников) не переставляем: считать почти нечего.
const MIN_TRIS: usize = 32;
/// Новый порядок берём, если вершин считается меньше хотя бы на столько.
const MIN_GAIN: f32 = 0.98;

/// Сколько вершин посчитает видеокарта AMD: очередь на 14 вершин, вершины считаются по 64, а после
/// каждых 128 треугольников очередь пуста (числа — из meshoptimizer).
fn computed(idx: &[u32], vertices: usize) -> u32 {
    meshopt::analyze_vertex_cache(idx, vertices, 14, 64, 128).vertices_transformed
}

/// Те же треугольники в порядке, при котором вершины считаются реже. `None` — порядок и так хорош.
pub fn better(idx: &[u32], vertices: usize) -> Option<Vec<u32>> {
    if idx.len() < MIN_TRIS * 3 || !idx.len().is_multiple_of(3) {
        return None;
    }
    let new = meshopt::optimize_vertex_cache(idx, vertices);
    (computed(&new, vertices) as f32 <= MIN_GAIN * computed(idx, vertices) as f32).then_some(new)
}

/// Переставляет треугольники меша; `false` — оставил как были.
pub fn order(mesh: &mut Mesh) -> bool {
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return false;
    }
    let vertices = mesh.count_vertices();
    match mesh.indices_mut() {
        Some(Indices::U16(idx)) => {
            let wide: Vec<u32> = idx.iter().map(|&i| i as u32).collect();
            let Some(new) = better(&wide, vertices) else { return false };
            idx.iter_mut().zip(new).for_each(|(i, n)| *i = n as u16);
        }
        Some(Indices::U32(idx)) => {
            let Some(new) = better(idx, vertices) else { return false };
            *idx = new;
        }
        None => return false,
    }
    true
}

pub struct MeshOrderPlugin;

impl Plugin for MeshOrderPlugin {
    fn build(&self, app: &mut App) {
        // Загруженное уже лежит в ассетах, а то, что никому не нужно, ещё не выброшено: у вещи берут
        // сцену, и описание её мешей (`GltfMesh`) не доживает до конца этого же шага.
        app.add_systems(PreUpdate, order_models.after(handle_internal_asset_events).before(AssetTrackingSystems).run_if(resource_exists_and_changed::<Assets<GltfMesh>>));
    }
}

/// Только что загруженные модели.
fn order_models(models: Res<Assets<GltfMesh>>, materials: Res<Assets<GltfMaterial>>, mut meshes: ResMut<Assets<Mesh>>, mut known: Local<HashSet<AssetId<GltfMesh>>>) {
    let fresh: Vec<_> = models.iter().filter(|(id, _)| known.insert(*id)).collect();
    if fresh.is_empty() {
        return;
    }
    let started = std::time::Instant::now();
    let solid = |p: &bevy::gltf::GltfPrimitive| p.material.as_ref().and_then(|m| materials.get(m)).is_none_or(|m| matches!(m.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_)));
    let mut parts: Vec<(AssetId<Mesh>, Mesh)> = Vec::new();
    for p in fresh.iter().flat_map(|(_, m)| &m.primitives).filter(|p| solid(p)) {
        // Без отметки «изменён»: видеокарта этот меш ещё не получала.
        if let Some(mesh) = meshes.get_mut_untracked(&p.mesh) {
            parts.push((p.mesh.id(), std::mem::replace(mesh, Mesh::new(PrimitiveTopology::TriangleList, default()))));
        }
    }
    let done: usize = bevy::tasks::ComputeTaskPool::get()
        .scope(|s| {
            for part in &mut parts {
                s.spawn(async move { order(&mut part.1) as usize });
            }
        })
        .into_iter()
        .sum();
    let all = parts.len();
    for (id, mesh) in parts {
        if let Some(place) = meshes.get_mut_untracked(id) {
            *place = mesh;
        }
    }
    debug!("Порядок треугольников: {done} мешей из {all} за {:.0} мс", started.elapsed().as_secs_f32() * 1000.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;

    /// Сетка `n`×`n` клеток с треугольниками вразброс.
    fn grid(n: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
        let row = n + 1;
        let pos = (0..row * row).map(|i| [(i % row) as f32, 0.0, (i / row) as f32]).collect();
        let mut tris: Vec<[u32; 3]> = (0..n * n).map(|c| c / n * row + c % n).flat_map(|v| [[v, v + row, v + 1], [v + 1, v + row, v + row + 1]]).collect();
        let len = tris.len();
        for i in 0..len {
            tris.swap(i, (i * 7919 + 13) % len);
        }
        (pos, tris.concat())
    }

    /// Треугольники как множество: каждый начат с меньшей вершины (обход тот же).
    fn set(idx: &[u32]) -> Vec<[u32; 3]> {
        let mut out: Vec<[u32; 3]> = idx
            .chunks_exact(3)
            .map(|t| {
                let k = (0..3).min_by_key(|&k| t[k]).unwrap();
                [t[k], t[(k + 1) % 3], t[(k + 2) % 3]]
            })
            .collect();
        out.sort();
        out
    }

    /// Треугольники и их обход те же, вершин считается куда меньше; второй раз переставлять нечего.
    #[test]
    fn same_triangles_fewer_vertices() {
        let (pos, idx) = grid(40);
        for wide in [true, false] {
            let indices = if wide { Indices::U32(idx.clone()) } else { Indices::U16(idx.iter().map(|&i| i as u16).collect()) };
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()).with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos.clone()).with_inserted_indices(indices);
            assert!(order(&mut mesh));
            assert_eq!(matches!(mesh.indices(), Some(Indices::U32(_))), wide);
            let new: Vec<u32> = mesh.indices().unwrap().iter().map(|i| i as u32).collect();
            assert_eq!(set(&new), set(&idx));
            assert!(computed(&new, pos.len()) * 2 < computed(&idx, pos.len()), "{} из {}", computed(&new, pos.len()), computed(&idx, pos.len()));
            assert!(!order(&mut mesh));
        }
        assert!(better(&idx[..30], pos.len()).is_none());
    }

    /// Модели переставляются по одному разу и до рассылки событий (видеокарта увидит уже новый
    /// порядок); стекло остаётся как было.
    #[test]
    fn loaded_models_are_ordered_except_glass() {
        let (pos, idx) = grid(20);
        let mut world = World::new();
        bevy::tasks::ComputeTaskPool::get_or_init(Default::default);
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<GltfMaterial>::default();
        let mut models = Assets::<GltfMesh>::default();
        let part = |meshes: &mut Assets<Mesh>, material: Handle<GltfMaterial>| {
            let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()).with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos.clone()).with_inserted_indices(Indices::U32(idx.clone()));
            bevy::gltf::GltfPrimitive { index: 0, parent_mesh_index: 0, name: String::new(), mesh: meshes.add(mesh), material: Some(material), extras: None, material_extras: None }
        };
        let clay = part(&mut meshes, materials.add(GltfMaterial::default()));
        let glass = part(&mut meshes, materials.add(GltfMaterial { alpha_mode: AlphaMode::Blend, ..default() }));
        let (clay_mesh, glass_mesh) = (clay.mesh.clone(), glass.mesh.clone());
        let _model = models.add(GltfMesh { index: 0, name: String::new(), primitives: vec![clay, glass], extras: None });
        world.insert_resource(meshes);
        world.insert_resource(materials);
        world.insert_resource(models);
        world.run_system_cached(order_models).unwrap();
        let read = |world: &World, h: &Handle<Mesh>| world.resource::<Assets<Mesh>>().get(h).unwrap().indices().unwrap().iter().map(|i| i as u32).collect::<Vec<_>>();
        let once = read(&world, &clay_mesh);
        assert_ne!(once, idx);
        assert_eq!(set(&once), set(&idx));
        assert_eq!(read(&world, &glass_mesh), idx);
        world.run_system_cached(order_models).unwrap();
        assert_eq!(read(&world, &clay_mesh), once);
    }
}
