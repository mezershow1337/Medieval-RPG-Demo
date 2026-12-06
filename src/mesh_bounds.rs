//! Рамки мешей считаются один раз на меш, а не на каждую новую сущность.
//!
//! Bevy строит `Aabb` новой сущности из всех вершин её меша (`calculate_bounds`), если у меша
//! нет готовой рамки `final_aabb` — а она есть только у мешей, чьи данные целиком отданы в
//! видеокарту. Ячейки растительности при движении камеры создают сотни сущностей с одними и
//! теми же мешами деревьев (тысячи вершин), и каждая перебирала вершины заново: кадр с новой
//! ячейкой тормозил. Здесь рамка считается, когда меш появился или изменился, и кладётся в
//! `final_aabb` без отметки «изменён» (иначе меш заново ушёл бы в видеокарту).

use bevy::asset::{AssetEvent, AssetEventSystems};
use bevy::camera::visibility::VisibilitySystems;
use bevy::math::Vec3A;
use bevy::shape::Aabb3d;
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;

pub struct MeshBoundsPlugin;

impl Plugin for MeshBoundsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, cache_mesh_aabb.after(AssetEventSystems).before(VisibilitySystems::CalculateBounds));
    }
}

fn cache_mesh_aabb(mut events: MessageReader<AssetEvent<Mesh>>, mut meshes: ResMut<Assets<Mesh>>) {
    for ev in events.read() {
        let (AssetEvent::Added { id } | AssetEvent::Modified { id }) = ev else { continue };
        let Some(mesh) = meshes.get_mut_untracked(*id) else { continue };
        // Без вершин в основном мире (уже в видеокарте) рамку оставил Bevy — она верна.
        if let Some(aabb) = positions_aabb(mesh) {
            mesh.final_aabb = Some(aabb);
        }
    }
}

/// Рамка по вершинам (несжатые позиции); `None` — вершин нет или они сжаты.
fn positions_aabb(mesh: &Mesh) -> Option<Aabb3d> {
    let Ok(VertexAttributeValues::Float32x3(points)) = mesh.try_attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
    if points.is_empty() {
        return None;
    }
    let (mut min, mut max) = (Vec3A::splat(f32::MAX), Vec3A::splat(f32::MIN));
    for p in points {
        let p = Vec3A::from_array(*p);
        min = min.min(p);
        max = max.max(p);
    }
    Some(Aabb3d { min, max })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::camera::primitives::{Aabb, MeshAabb};
    use bevy::mesh::PrimitiveTopology;

    /// Рамка из кэша та же, что Bevy посчитал бы по вершинам.
    #[test]
    fn cached_box_matches_vertices() {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[-1.0, 0.5, 2.0], [3.0, -2.0, 0.0], [0.0, 4.0, -1.0]]);
        let by_vertices: Aabb = mesh.get_aabb().unwrap();
        mesh.final_aabb = positions_aabb(&mesh);
        let cached: Aabb = mesh.get_aabb().unwrap();
        assert_eq!(cached.center, by_vertices.center);
        assert_eq!(cached.half_extents, by_vertices.half_extents);
        assert_eq!(Vec3::from(cached.center), Vec3::new(1.0, 1.0, 0.5));
    }
}
