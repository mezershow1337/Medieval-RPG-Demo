//! Участки травы, водорослей и горного леса вокруг камеры: каких не хватает и какие уже далеко. Сами участки строят
//! фоновые потоки.
//!
//! Раньше их строил сам кадр, по три раз в 0,2 с, и три участка занимали до 40 мс: на бегу по степи игра
//! мелко подёргивалась, а после телепорта трава вырастала четыре секунды. В фоне участок готов через
//! кадр-другой, и кадр его не ждёт.

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use std::collections::HashMap;

/// Номер участка: его место в сетке.
pub type Key = (i32, i32);

/// Какие участки нужны; расстояния — от камеры до середины участка, м.
pub struct Area {
    /// Сторона участка.
    pub side: f32,
    /// Докуда участки стоят.
    pub radius: f32,
    /// Докуда они густые.
    pub dense: f32,
    /// Сколько участков строится сразу при 60 кадрах в секунду (кадр длиннее — больше).
    pub at_once: f32,
}

/// Насколько дальше границы густоты участок перестраивается, м: на самой границе он не меняется туда-сюда.
const SLACK: f32 = 6.0;

impl Area {
    fn distance(&self, k: Key, eye: Vec2) -> f32 {
        ((IVec2::from(k).as_vec2() + 0.5) * self.side).distance(eye)
    }

    /// Стоящий участок ещё нужен: убираем с запасом, чтобы на границе он не строился заново.
    fn keeps(&self, k: Key, eye: Vec2) -> bool {
        self.distance(k, eye) <= self.radius + self.side
    }
}

/// Участки одного вида растений; `T` — то, что фоновый поток строит для участка.
pub struct Patches<T> {
    /// Что стоит: сущность (нет — здесь ничего не растёт) и густой ли участок.
    standing: HashMap<Key, (Option<Entity>, bool)>,
    building: Vec<(Key, bool, Task<Option<T>>)>,
}

impl<T> Default for Patches<T> {
    fn default() -> Self {
        Self { standing: HashMap::new(), building: Vec::new() }
    }
}

impl Patches<Mesh> {
    /// [`Patches::follow`], когда участок — один меш без тени.
    #[allow(clippy::too_many_arguments)]
    pub fn follow_meshes<M: Material>(
        &mut self,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        material: &Handle<M>,
        area: &Area,
        eye: Option<Vec2>,
        seconds: f32,
        build: impl Fn(Key, bool) -> Option<Mesh> + Clone + Send + 'static,
    ) {
        self.follow(commands, area, eye, seconds, build, |commands, mesh| {
            commands.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(material.clone()), Transform::IDENTITY, NotShadowCaster)).id()
        });
    }
}

impl<T: Send + 'static> Patches<T> {
    /// Раз в кадр: готовые участки — на место, дальние — убрать, недостающие — в работу. `eye` — над какой
    /// точкой земли камера (`None` — участки не нужны), `seconds` — сколько длился кадр, `build` строит
    /// участок по номеру и густоте, `place` ставит готовый.
    pub fn follow(
        &mut self,
        commands: &mut Commands,
        area: &Area,
        eye: Option<Vec2>,
        seconds: f32,
        build: impl Fn(Key, bool) -> Option<T> + Clone + Send + 'static,
        mut place: impl FnMut(&mut Commands, T) -> Entity,
    ) {
        let near = |k: Key| eye.is_some_and(|eye| area.keeps(k, eye));
        for (k, dense, task) in self.building.extract_if(.., |b| b.2.is_finished()) {
            let new = block_on(task).filter(|_| near(k)).map(|built| place(commands, built));
            // Прежний участок уходит в том же кадре, в каком встаёт новый: голой земли между ними нет.
            if let Some((Some(old), _)) = self.standing.insert(k, (new, dense)) {
                commands.entity(old).despawn();
            }
        }
        self.standing.retain(|k, (entity, _)| {
            let stays = near(*k);
            if let (false, Some(e)) = (stays, *entity) {
                commands.entity(e).despawn();
            }
            stays
        });
        let Some(eye) = eye else { return };
        let room = (area.at_once * (seconds * 60.0).clamp(1.0, 12.0)) as usize;
        for (k, dense) in self.missing(area, eye).into_iter().take(room.saturating_sub(self.building.len())) {
            let build = build.clone();
            self.building.push((k, dense, AsyncComputeTaskPool::get().spawn(async move { build(k, dense) })));
        }
    }

    /// Каких участков нет или у каких сменилась густота, ближние — первыми. Что уже строится, не в счёт.
    fn missing(&self, area: &Area, eye: Vec2) -> Vec<(Key, bool)> {
        let at = (eye / area.side).floor().as_ivec2();
        let r = (area.radius / area.side).ceil() as i32;
        let mut out = Vec::new();
        for z in at.y - r..=at.y + r {
            for x in at.x - r..=at.x + r {
                let (k, d) = ((x, z), area.distance((x, z), eye));
                let dense = d < area.dense;
                let missing = match self.standing.get(&k) {
                    Some((_, was)) => *was != dense && (d - area.dense).abs() > SLACK,
                    None => d <= area.radius,
                };
                if missing && !self.building.iter().any(|b| b.0 == k) {
                    out.push((d, k, dense));
                }
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.into_iter().map(|(_, k, dense)| (k, dense)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Area = Area { side: 16.0, radius: 72.0, dense: 30.0, at_once: 3.0 };

    /// Участки ставит система, как в игре; `Eye` — где камера.
    #[derive(Resource)]
    struct Eye(Option<Vec2>);

    #[derive(Resource, Default)]
    struct Field(Patches<Mesh>);

    fn field() -> App {
        let mut app = App::new();
        app.add_plugins((bevy::app::TaskPoolPlugin::default(), AssetPlugin::default()));
        app.init_asset::<Mesh>().insert_resource(Eye(Some(Vec2::ZERO))).init_resource::<Field>();
        app.add_systems(Update, |mut commands: Commands, mut field: ResMut<Field>, mut meshes: ResMut<Assets<Mesh>>, eye: Res<Eye>| {
            // На восточных участках ничего не растёт.
            let build = |k: Key, _: bool| (k.0 < 3).then(|| Mesh::from(Rectangle::new(1.0, 1.0)));
            field.0.follow_meshes(&mut commands, &mut meshes, &Handle::<StandardMaterial>::default(), &AREA, eye.0, 0.0, build);
        });
        app
    }

    /// Крутит кадры, пока всё не построится; `each` — после каждого кадра.
    fn settle(app: &mut App, mut each: impl FnMut(&mut App)) {
        for _ in 0..10_000 {
            app.update();
            each(app);
            let (field, eye) = (&app.world().resource::<Field>().0, app.world().resource::<Eye>().0);
            if field.building.is_empty() && eye.is_none_or(|eye| field.missing(&AREA, eye).is_empty()) {
                return;
            }
            std::thread::yield_now();
        }
        panic!("участки так и не построились");
    }

    fn entities(app: &mut App) -> usize {
        app.world_mut().query::<&Mesh3d>().iter(app.world()).count()
    }

    /// Ближние — первыми, каждый один раз, дальше радиуса — ни одного.
    #[test]
    fn nearest_patches_come_first() {
        let eye = Vec2::new(-5.0, 130.0);
        let todo = Patches::<Mesh>::default().missing(&AREA, eye);
        let d: Vec<f32> = todo.iter().map(|t| AREA.distance(t.0, eye)).collect();
        assert!(d.is_sorted() && *d.last().unwrap() <= AREA.radius, "{d:?}");
        assert!(todo.iter().zip(&d).all(|(t, d)| t.1 == (*d < AREA.dense)));
        // Площадь круга в участках: ни пропусков, ни повторов.
        let all = (-20..20).flat_map(|x| (-20..20).map(move |z| (x, z))).filter(|k| AREA.distance(*k, eye) <= AREA.radius).count();
        assert_eq!(todo.len(), all);
    }

    /// Камера идёт по степи: участок, однажды вставший рядом, не пропадает и при смене густоты, а сущностей
    /// ровно столько, сколько участков с травой.
    #[test]
    fn patches_follow_the_camera_without_gaps() {
        let mut app = field();
        settle(&mut app, |_| ());
        for step in 1..=40 {
            let eye = Vec2::new(-4.0 * step as f32, 1.5 * step as f32);
            let was: Vec<Key> = app.world().resource::<Field>().0.standing.keys().copied().collect();
            app.world_mut().resource_mut::<Eye>().0 = Some(eye);
            settle(&mut app, |app| {
                let field = &app.world().resource::<Field>().0;
                assert!(was.iter().all(|k| !AREA.keeps(*k, eye) || field.standing.contains_key(k)), "шаг {step}");
                let grown = field.standing.values().filter(|s| s.0.is_some()).count();
                assert_eq!(entities(app), grown, "шаг {step}");
            });
            let field = &app.world().resource::<Field>().0;
            assert!(field.standing.iter().all(|(k, s)| s.0.is_some() == (k.0 < 3)));
            assert!(field.standing.iter().all(|(k, s)| {
                let d = AREA.distance(*k, eye);
                s.1 == (d < AREA.dense) || (d - AREA.dense).abs() <= SLACK
            }));
        }
        app.world_mut().resource_mut::<Eye>().0 = None;
        settle(&mut app, |_| ());
        app.update();
        assert_eq!(entities(&mut app), 0);
    }
}
