//! Люди вдали проще (ЛОД толпы): на агоре, в порту и на главной улице в кадре бывает по
//! сотне жителей, а каждый — до 16 отдельных деталей (голова, кисти, глаза, брови, пояс,
//! туника, штаны, обувь, волосы и борода с прядями-лентами) и до 70 тыс. треугольников. Всё это
//! рисовалось и в кадр, и в предпроход, и в каждый каскад теней — отсюда просадки FPS.
//!
//! Что меняется с расстоянием от камеры (с запасом, чтобы детали не мигали на границе):
//! - ближе [`SHELL_FAR`] — человек целиком;
//! - дальше — без прижатых прядей-лент волос и бороды (`.l1`): с такого расстояния их не
//!   разглядеть, остаётся основа причёски того же цвета и свисающие пряди (`.drape`);
//! - дальше [`FINE_FAR`] — без глаз, бровей, пояса и щетины (это пара пикселей);
//! - дальше [`SHADOW_FAR`] — тело не отбрасывает тень (её там почти не видно, а каскад
//!   теней рисует каждого заново).
//!
//! Тело, причёски и одежда вблизи (ступень 0, ближе [`SHELL_FAR`]) — из сглаженной сетки
//! (детали `<имя>.lod0` в glb, подразделение Катмулла — Кларка): плавные плечи, рукава, подол,
//! уши и пальцы. Дальше — прежние детали, в четыре раза легче: на таком расстоянии разницы
//! не видно, а толпа в сотню человек не просаживает кадр.
//!
//! Верхние слои волос, глаза, брови, пояс и щетина теней не дают никогда: они лежат на
//! теле или внутри головы, и их тень ничего не добавляет.
//!
//! Кроме того, каждая видимая деталь вдали подменяется упрощённой копией с отличием меньше
//! полпикселя (см. `person_lod`), а тень вместо деталей отбрасывает одна лёгкая фигура
//! (`person_shadow`).

use bevy::camera::visibility::VisibilitySystems;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;

use crate::person_lod::{PartBase, PersonSteps};
use crate::person_shadow::{ShadowFigure, ShadowStep};
use crate::rig::SitMorph;
use crate::self_body::Shade;

/// Ближе этого — все слои волос и бороды.
pub const SHELL_FAR: f32 = 14.0;
/// Дальше этого — без глаз, бровей, пояса и щетины.
pub const FINE_FAR: f32 = 30.0;
/// Дальше этого тело не отбрасывает тень.
pub const SHADOW_FAR: f32 = 45.0;
/// Ступень тела, от которого видна только тень (своё тело от первого лица): отличие до 4 мм
/// (`person_lod::ERRORS`) — меньше половины точки карты теней (~1 см у ног на высоких).
const SHADOW_LEVEL: u8 = crate::person_lod::level_of(0.004);
/// Запас на границах: деталь пропадает на `X + HYST`, а возвращается на `X − HYST`.
const HYST: f32 = 1.5;

/// Что за деталь тела (ставится при создании детали в `rig`).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartLod {
    /// Тело, одежда, доспех, шлем, нижний слой волос и бороды.
    Core,
    /// Прижатые пряди-ленты волос и бороды (материалы `*.l1`).
    Shell,
    /// Глаза, брови, пояс, щетина.
    Fine,
}

impl PartLod {
    /// Вид детали по имени детали в glb и имени материала примитива.
    pub fn of(part: &str, material: &str) -> Self {
        if material.ends_with(".l1") || material.ends_with(".l2") {
            PartLod::Shell
        } else if matches!(part, "eyes" | "belt" | "beard.stubble") || part.starts_with("brows") {
            PartLod::Fine
        } else {
            PartLod::Core
        }
    }

    /// Даёт ли деталь тень хоть когда-нибудь.
    pub fn casts_shadow(self) -> bool {
        self == PartLod::Core
    }

    /// Видна ли деталь на ступени `tier`.
    fn shown(self, tier: u8) -> bool {
        match self {
            PartLod::Core => true,
            PartLod::Shell => tier < 1,
            PartLod::Fine => tier < 2,
        }
    }
}

/// Ступень детализации у детали, у которой их две: ближняя (сглаженная сетка) видна на
/// ступени толпы 0, дальняя (прежняя сетка) — дальше.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailStep {
    Near,
    Far,
}

impl DetailStep {
    fn shown(self, tier: u8) -> bool {
        (self == DetailStep::Near) == (tier == 0)
    }
}

/// Видна ли деталь вида `lod` (со ступенью `step`, если их у неё две) на ступени толпы `tier`.
pub fn part_shown(lod: PartLod, step: Option<DetailStep>, tier: u8) -> bool {
    lod.shown(tier) && step.is_none_or(|s| s.shown(tier))
}

/// Тень детали снята ЛОДом (а не кем-то ещё — например, своим телом от первого лица):
/// возвращаем только такие.
#[derive(Component)]
struct LodShadowOff;

/// Текущая ступень детализации человека (на корне скелета): какие детали видны (`tier`) и
/// какая упрощённая копия у видимых (`level`, см. `person_lod::level_for`). `figure` — тень
/// отбрасывает фигура (`person_shadow`), а не сами детали.
#[derive(Component, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct CrowdTier {
    pub tier: u8,
    pub level: u8,
    pub figure: bool,
}

/// Ступень по расстоянию с учётом прежней (запас против мигания).
pub fn tier_for(dist: f32, prev: u8) -> u8 {
    const EDGES: [f32; 3] = [SHELL_FAR, FINE_FAR, SHADOW_FAR];
    let mut tier = prev.min(3);
    // Дальше: переходим, только отойдя за край с запасом.
    while tier < 3 && dist > EDGES[tier as usize] + HYST {
        tier += 1;
    }
    // Ближе: возвращаемся, только подойдя к краю с запасом.
    while tier > 0 && dist < EDGES[tier as usize - 1] - HYST {
        tier -= 1;
    }
    tier
}

/// ЛОД толпы включён (по умолчанию да). `MRPG_CROWD_LOD=0` — как было раньше: все детали
/// всегда, тени от всех, рамки по суставам каждый кадр (для сравнения FPS).
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("MRPG_CROWD_LOD").map_or(true, |v| v != "0"))
}

pub struct CrowdLodPlugin;

impl Plugin for CrowdLodPlugin {
    fn build(&self, app: &mut App) {
        if enabled() {
            app.add_systems(PostUpdate, crowd_lod.after(bevy::transform::TransformSystems::Propagate).before(VisibilitySystems::VisibilityPropagate));
            if crate::person_lod::enabled() {
                app.add_plugins(crate::person_lod::PersonLodPlugin);
            }
        }
    }
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn crowd_lod(
    mut commands: Commands,
    cameras: Query<(&Camera, &Projection, &GlobalTransform), With<Camera3d>>,
    steps: Option<Res<PersonSteps>>,
    mut seen_steps: Local<u32>,
    mut roots: Query<(Entity, &GlobalTransform, &Children, Option<&mut CrowdTier>, Option<&Shade>, Option<&ShadowFigure>), With<crate::rig::Rig>>,
    fresh: Query<&ChildOf, Added<PartLod>>,
    mut parts: Query<(&PartLod, Option<&DetailStep>, &mut Visibility, Has<NotShadowCaster>, Has<LodShadowOff>, Option<&PartBase>, &mut Mesh3d, Has<SitMorph>)>,
    mut figures: Query<&mut Visibility, (With<ShadowStep>, Without<PartLod>)>,
) {
    // Расстояние — до ближней активной камеры, угол пикселя — у самой «зоркой» (как у мелочи
    // уровня, см. `detail_lod`).
    let mut eyes: Vec<Vec3> = Vec::with_capacity(2);
    let mut px = f32::INFINITY;
    for (camera, projection, transform) in &cameras {
        if !camera.is_active {
            continue;
        }
        eyes.push(transform.translation());
        if let (Projection::Perspective(p), Some(size)) = (projection, camera.physical_viewport_size()) {
            px = px.min(2.0 * (p.fov * 0.5).tan() / size.y.max(1) as f32);
        }
    }
    if eyes.is_empty() {
        return;
    }
    let near = |at: Vec3| eyes.iter().map(|e| e.distance(at)).fold(f32::INFINITY, f32::min);
    // Появились новые упрощённые копии — меши пересчитывают все.
    let generation = steps.as_ref().map_or(0, |s| s.generation());
    let all = generation != *seen_steps;
    *seen_steps = generation;
    // Новые детали (скелет только собран или переодет) получают ступень своего человека.
    let mut dirty: Vec<Entity> = fresh.iter().map(|c| c.parent()).collect();
    dirty.sort_unstable();
    dirty.dedup();
    for (root, at, children, state, shade, figure) in &mut roots {
        let prev = state.as_deref().copied();
        let tier = tier_for(near(at.translation()), prev.map_or(0, |t| t.tier));
        let level = if steps.is_some() { crate::person_lod::level_for(near(at.transform_point(crate::person_lod::CENTER)), px, prev.map_or(0, |t| t.level)) } else { 0 };
        // Своё тело, от которого видна только тень: различить можно не больше полточки карты теней.
        let shadow_only = shade == Some(&Shade::ShadowOnly);
        let level = if shadow_only && steps.is_some() { level.max(SHADOW_LEVEL) } else { level };
        let figure = figure.is_some_and(ShadowFigure::ready);
        let want = CrowdTier { tier, level, figure };
        if prev == Some(want) && !all && dirty.binary_search(&root).is_err() {
            continue;
        }
        match state {
            Some(mut t) => *t = want,
            None => {
                commands.entity(root).insert(want);
            }
        }
        for child in children.iter() {
            if let Ok(mut vis) = figures.get_mut(child) {
                vis.set_if_neq(if figure && tier < 3 { Visibility::Inherited } else { Visibility::Hidden });
                continue;
            }
            let Ok((lod, step, mut vis, no_shadow, lod_off, base, mut mesh, sits)) = parts.get_mut(child) else { continue };
            // Ткань, что ложится иначе, когда человек сидит, в фигуру не входит.
            let in_figure = figure && !sits;
            let shown = part_shown(*lod, step.copied(), tier) && !(shadow_only && in_figure);
            vis.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
            // Меш ступени — только у видимых: спрятанная получит свой, когда появится.
            if let (true, Some(base), Some(steps)) = (shown, base, &steps) {
                let h = steps.mesh_for(&base.0, level);
                if mesh.0 != *h {
                    mesh.0 = h.clone();
                }
            }
            if !lod.casts_shadow() {
                continue;
            }
            let shadow = tier < 3 && !in_figure;
            if !shadow && !no_shadow {
                commands.entity(child).insert((NotShadowCaster, LodShadowOff));
            } else if shadow && lod_off {
                commands.entity(child).remove::<(NotShadowCaster, LodShadowOff)>();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_follow_distance_with_hysteresis() {
        assert_eq!(tier_for(5.0, 0), 0);
        assert_eq!(tier_for(20.0, 0), 1);
        assert_eq!(tier_for(35.0, 0), 2);
        assert_eq!(tier_for(80.0, 0), 3);
        assert_eq!(tier_for(3.0, 3), 0);
        // У самой границы ступень не скачет туда-сюда.
        assert_eq!(tier_for(SHELL_FAR + 1.0, 0), 0);
        assert_eq!(tier_for(SHELL_FAR - 1.0, 1), 1);
        assert_eq!(tier_for(SHADOW_FAR + 1.0, 2), 2);
        assert_eq!(tier_for(SHADOW_FAR - 1.0, 3), 3);
    }

    #[test]
    fn parts_are_sorted() {
        assert_eq!(PartLod::of("hair.long", "hair_long"), PartLod::Core);
        assert_eq!(PartLod::of("hair.long", "hair_long.l1"), PartLod::Shell);
        assert_eq!(PartLod::of("beard.full", "beard_full.l2"), PartLod::Shell);
        assert_eq!(PartLod::of("eyes", "eyes"), PartLod::Fine);
        assert_eq!(PartLod::of("beard.stubble", "beard_stubble"), PartLod::Fine);
        assert_eq!(PartLod::of("brows.thick", "brows_thick"), PartLod::Fine);
        // Свисающие пряди (концы бороды, длинные волосы, коса) видны всегда, прижатые — вблизи.
        assert_eq!(PartLod::of("beard.long", "beard_long.drape"), PartLod::Core);
        assert_eq!(PartLod::of("hair.bowl", "hair_bowl.l1"), PartLod::Shell);
        assert_eq!(PartLod::of("tunic.byz", "tunic_byz.skirt"), PartLod::Core);
        assert!(!PartLod::Shell.shown(1) && PartLod::Shell.shown(0));
        assert!(PartLod::Fine.shown(1) && !PartLod::Fine.shown(2));
        assert!(PartLod::Core.shown(3));
    }

    #[test]
    fn exactly_one_detail_step_is_shown() {
        for tier in 0..4 {
            let near = part_shown(PartLod::Core, Some(DetailStep::Near), tier);
            let far = part_shown(PartLod::Core, Some(DetailStep::Far), tier);
            assert!(near != far, "ступень {tier}: видны обе или ни одной");
            assert_eq!(near, tier == 0);
        }
        // Верхний слой волос ближней ступени — только вблизи, как и раньше.
        assert!(part_shown(PartLod::Shell, Some(DetailStep::Near), 0));
        assert!(!part_shown(PartLod::Shell, Some(DetailStep::Near), 1));
        // Деталь без второй ступени ведёт себя как прежде.
        assert!(part_shown(PartLod::Core, None, 3));
    }
}

#[cfg(test)]
mod crowd_spots {
    /// Где днём толпа: `cargo test --release crowd_spots -- --ignored --nocapture`
    /// (места для замера FPS в толпе).
    #[test]
    #[ignore]
    fn print_crowd_spots() {
        use bevy::math::Vec3Swizzles;
        let town = crate::daily_life::test_town();
        let plans = town.plan_day(3);
        for hour in [8.0, 10.0, 12.0, 15.0, 18.0, 20.0] {
            let pts: Vec<_> = plans.people.iter().filter_map(|p| p.state(hour * 3600.0)).filter(|s| s.act != crate::daily_life::Act::Away).map(|s| s.pos).collect();
            let mut best: Vec<(usize, bevy::math::Vec3)> = pts.iter().map(|&c| (pts.iter().filter(|p| p.xz().distance(c.xz()) < 25.0).count(), c)).collect();
            best.sort_by(|a, b| b.0.cmp(&a.0));
            let mut shown: Vec<bevy::math::Vec3> = Vec::new();
            for (n, c) in best {
                if shown.iter().any(|s| s.xz().distance(c.xz()) < 40.0) {
                    continue;
                }
                shown.push(c);
                eprintln!("{hour:>4} ч: {n} человек в 25 м от {c:.0}");
                if shown.len() == 4 {
                    break;
                }
            }
        }
    }
}
