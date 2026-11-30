//! Загородные дороги и тропы нарисованы самой землёй, а не лентами поверх неё.
//!
//! Раньше дорога была лентой из плиток по 4 м, поднятой на 10 см над землёй, а в каждом
//! изломе лежал диск. Земля между узлами сетки (6 м) выгибается не так, как прямая плитка:
//! на буграх трава проступала сквозь дорогу острыми клиньями, в ложбинах лента висела над
//! землёй, а диски и плитки на стыках спорили за пиксель — дорога рябила и «мерцала».
//!
//! Теперь дороги запекаются в карту ([`RoadMask`]) с шагом 0,5 м, а шейдер земли рисует по ней
//! дорогу прямо на рельефе — со скруглёнными стыками, рваной кромкой, колеями, травой между
//! колеями и заплатками, где люди подсыпали щебень или где дорогу затянула трава: её строили
//! и чинили сами жители, как придётся. Карта едет в шейдер текстурой, а трава на земле
//! (`vegetation.rs`) читает ту же карту: пучки растут на травяных островках посреди дороги,
//! но не на колеях.
//!
//! Каналы карты (RGBA8, линейные):
//! * R — расстояние до края дороги со знаком (внутри дороги меньше нуля), ±[`RANGE`] м;
//! * G — насколько далеко от оси (0 — ось, 1 — край, до 1,5 — за краем);
//! * B — какая дорога: 1 — тележная, 0,6 — горная тропа, 0,3 — тропинка (у рудника);
//! * A — подсыпка: щебень, которым латали дорогу (у троп — камни под ногами).

use super::*;
use std::sync::OnceLock;
use terrain::{fbm, smoothstep};

/// Шаг карты дорог, м.
pub const MASK_STEP: f32 = 0.5;
/// Расстояние до края дороги в карте — от −RANGE до +RANGE, м.
pub const RANGE: f32 = 4.0;
/// Расстояние от оси в карте (канал G) — до этого, м.
pub const AXIS_RANGE: f32 = 4.0;
/// Колеи телеги — в стольких метрах от оси (колея ~1,4 м; шейдер: ROAD_RUT).
pub const RUT_OFF: f32 = 0.7;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RoadKind {
    /// Тележная грунтовка между городом, сёлами и станами (4 м).
    Cart,
    /// Горная тропа (1,6 м).
    Trail,
    /// Натоптанная тропинка у рудника.
    Footpath,
}

impl RoadKind {
    fn code(self) -> f32 {
        match self {
            RoadKind::Cart => 1.0,
            RoadKind::Trail => 0.6,
            RoadKind::Footpath => 0.3,
        }
    }
}

/// Дорога: ось, полуширина, вид.
#[derive(Clone, Debug)]
pub struct RoadSpec {
    pub pts: Vec<Vec2>,
    pub half: f32,
    pub kind: RoadKind,
}

/// Запечённая карта дорог (см. описание модуля). Хранится плитками по [`TILE`] текселей:
/// дороги занимают малую долю карты (горные тропы уходят на два километра к югу), сплошная
/// карта с шагом 0,5 м весила бы сотни мегабайт, а плиток вдоль дорог — несколько сотен.
pub struct RoadMask {
    /// Мировые (x, z) центра текселя (0, 0).
    pub origin: Vec2,
    /// Плиток по x и z.
    pub tiles: (u32, u32),
    /// Плитка (x, z) → её тексели (TILE × TILE, построчно).
    data: std::collections::HashMap<(u32, u32), Vec<[u8; 4]>>,
}

/// Сторона плитки карты в текселях.
pub const TILE: u32 = 64;
/// Тексель вдали от дорог.
const EMPTY: [u8; 4] = [255, 255, 0, 0];

/// Одна точка карты (до упаковки в байты).
#[derive(Clone, Copy)]
struct Near {
    /// До края дороги со знаком, м.
    sd: f32,
    /// От оси, доля полуширины.
    across: f32,
    /// От оси, м.
    d: f32,
    /// Расстояние вдоль дороги от её начала, м.
    s: f32,
    kind: RoadKind,
    road: u32,
}

/// Полуширина дороги в точке `s` вдоль неё: кромка не по линейке, дорога то шире, то уже.
/// `dead` — тупиковые концы (начало, конец): там дорога сходит на нет клином, а не
/// обрывается круглым «языком» (облёт QA: road0208, road0283).
fn half_at(spec: &RoadSpec, s: f32, id: u32, total: f32, dead: (bool, bool)) -> f32 {
    let seed = 7100 + id * 13;
    let reach = match spec.kind {
        RoadKind::Cart => 16.0,
        _ => 7.0,
    };
    let fade = |d: f32| 0.08 + 0.92 * smoothstep(0.0, reach, d);
    let end = if dead.0 { fade(s) } else { 1.0 } * if dead.1 { fade(total - s) } else { 1.0 };
    end * match spec.kind {
        RoadKind::Cart => spec.half * (0.86 + 0.32 * fbm(s * 0.045, 3.1, seed)),
        RoadKind::Trail | RoadKind::Footpath => {
            // Как у прежней ленты тропы: ширина гуляет и сходит на нет к концам.
            let t = (s / total.max(1e-3)).clamp(0.0, 1.0);
            let taper = smoothstep(0.0, 0.08, t) * smoothstep(0.0, 0.08, 1.0 - t);
            spec.half * (0.6 + 0.8 * fbm(s * 0.28, 1.7, seed)) * (0.3 + 0.7 * taper)
        }
    }
}

/// Траву посреди дороги и подсыпку считаем в мире (одинаково для карты и проверок).
fn islands(n: &Near, p: Vec2) -> f32 {
    let city = super::terrain::city_distance(p.x, p.y);
    // У ворот дорогу держат в порядке: травы на ней нет.
    let kept = smoothstep(25.0, 70.0, city);
    match n.kind {
        RoadKind::Cart => {
            // Грива между колеями: трава полосой по оси дороги, местами (где реже ездят).
            let run = fbm(n.s * 0.022, n.road as f32 * 3.7, 7301);
            // Грива узкая, 30–45 см, и не сплошная: где ездят чаще, её выбивают, сходит на нет
            // плавно (сужается), а не обрывается.
            let fade = smoothstep(0.46, 0.58, run);
            let wm = (0.16 + 0.07 * fbm(p.x * 0.9, p.y * 0.9, 7303)) * fade;
            let median = wm - n.d - (1.0 - fade) * 0.3;
            // Островки и «укусы» травы с краёв: дорогу тут давно не подновляли.
            // Поперёк всей дороги трава не встаёт (ездят же), поэтому к оси островки сходят на нет.
            let blob = (fbm(p.x * 0.21, p.y * 0.21, 7307) + 0.18 * fbm(p.x * 0.9, p.y * 0.9, 7309) - 0.66) * 7.0 - (RUT_OFF + 0.55 - n.d).max(0.0) * 8.0;
            // Мелкие выщербины травы по кромке — и у ворот тоже: края никто не ровнял.
            let bite = (n.across - 0.86 + (fbm(p.x * 0.45, p.y * 0.45, 7323) - 0.5) * 0.55) * 5.0;
            (median.max(blob) - (1.0 - kept) * 3.0).max(bite)
        }
        RoadKind::Trail => (fbm(p.x * 0.3, p.y * 0.3, 7311) - 0.69) * 5.0 - (1.0 - kept) * 3.0,
        RoadKind::Footpath => -1.0,
    }
}

/// Подсыпка: щебень, которым засыпали ямы и топкие места (0..1).
fn gravel(n: &Near, p: Vec2) -> f32 {
    let city = super::terrain::city_distance(p.x, p.y);
    match n.kind {
        RoadKind::Cart => {
            let patch = smoothstep(0.6, 0.68, fbm(p.x * 0.09 + 3.0, p.y * 0.09, 7313) + 0.12 * fbm(p.x * 0.7, p.y * 0.7, 7317));
            // У ворот дорога засыпана щебнем сплошь.
            // У ворот подсыпано чаще, но тоже пятнами: где возили, там и сыпали.
            let near = 1.0 - smoothstep(30.0, 90.0, city);
            patch.max(near * smoothstep(0.38, 0.62, fbm(p.x * 0.16 + 1.7, p.y * 0.16, 7321)))
        }
        RoadKind::Trail => 0.35 + 0.5 * smoothstep(0.45, 0.7, fbm(p.x * 0.4, p.y * 0.4, 7319)),
        RoadKind::Footpath => 0.15,
    }
}

/// Карта дорог текущего уровня (у замка дорог нет — `None`).
pub fn road_mask() -> Option<&'static RoadMask> {
    static MASK: OnceLock<Option<RoadMask>> = OnceLock::new();
    MASK.get_or_init(|| {
        let specs = match active() {
            LevelKind::Chersonesus => city::outside::road_specs(),
            LevelKind::Castle => Vec::new(),
        };
        (!specs.is_empty()).then(|| bake(&specs))
    })
    .as_ref()
}

fn bake(specs: &[RoadSpec]) -> RoadMask {
    let started = std::time::Instant::now();
    let pad = RANGE + 4.0;
    let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    for s in specs {
        for p in &s.pts {
            lo = lo.min(*p - Vec2::splat(s.half * 1.5 + pad));
            hi = hi.max(*p + Vec2::splat(s.half * 1.5 + pad));
        }
    }
    let origin = (lo / MASK_STEP).floor() * MASK_STEP;
    let tile_m = TILE as f32 * MASK_STEP;
    let tiles = (((hi.x - origin.x) / tile_m).ceil() as u32 + 1, ((hi.y - origin.y) / tile_m).ceil() as u32 + 1);
    // Отрезки всех дорог: (дорога, a, c, s в начале отрезка, полная длина дороги).
    struct Seg {
        road: u32,
        a: Vec2,
        c: Vec2,
        s0: f32,
        total: f32,
        dead: (bool, bool),
    }
    // Конец дороги тупиковый, если рядом нет другой дороги (иначе он вливается в неё).
    let joins = |id: usize, p: Vec2| {
        specs.iter().enumerate().any(|(k, o)| {
            k != id
                && o.pts.windows(2).any(|w| {
                    let (a, c) = (w[0], w[1]);
                    let l = a.distance(c).max(1e-3);
                    let t = ((p - a).dot(c - a) / (l * l)).clamp(0.0, 1.0);
                    p.distance(a + (c - a) * t) < o.half + specs[id].half + 1.0
                })
        })
    };
    let mut segs = Vec::new();
    for (id, spec) in specs.iter().enumerate() {
        let total: f32 = spec.pts.windows(2).map(|w| w[0].distance(w[1])).sum();
        let dead = match (spec.pts.first(), spec.pts.last()) {
            // У городских ворот дорога входит в город во всю ширину.
            (Some(a), Some(c)) => (!joins(id, *a) && terrain::city_distance(a.x, a.y) > 25.0, !joins(id, *c) && terrain::city_distance(c.x, c.y) > 25.0),
            _ => (false, false),
        };
        let mut s0 = 0.0;
        for w in spec.pts.windows(2) {
            if w[0].distance(w[1]) > 1e-3 {
                segs.push(Seg { road: id as u32, a: w[0], c: w[1], s0, total, dead });
            }
            s0 += w[0].distance(w[1]);
        }
    }
    // Какие отрезки задевают плитку (с запасом на ширину дороги и RANGE).
    let mut per_tile: std::collections::HashMap<(u32, u32), Vec<u32>> = std::collections::HashMap::new();
    for (i, sg) in segs.iter().enumerate() {
        let reach = specs[sg.road as usize].half * 1.5 + RANGE + MASK_STEP;
        let (a, b) = (sg.a.min(sg.c) - Vec2::splat(reach) - origin, sg.a.max(sg.c) + Vec2::splat(reach) - origin);
        for tz in (a.y / tile_m).floor().max(0.0) as u32..=((b.y / tile_m).floor() as u32).min(tiles.1 - 1) {
            for tx in (a.x / tile_m).floor().max(0.0) as u32..=((b.x / tile_m).floor() as u32).min(tiles.0 - 1) {
                per_tile.entry((tx, tz)).or_default().push(i as u32);
            }
        }
    }
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let data = per_tile
        .into_iter()
        .map(|((tx, tz), list)| {
            let mut texels = vec![EMPTY; (TILE * TILE) as usize];
            for j in 0..TILE {
                for i in 0..TILE {
                    let p = origin + Vec2::new((tx * TILE + i) as f32, (tz * TILE + j) as f32) * MASK_STEP;
                    let mut best: Option<Near> = None;
                    for &k in &list {
                        let sg = &segs[k as usize];
                        let spec = &specs[sg.road as usize];
                        let len = sg.a.distance(sg.c);
                        let dir = (sg.c - sg.a) / len;
                        let t = (p - sg.a).dot(dir).clamp(0.0, len);
                        let d = p.distance(sg.a + dir * t);
                        if d > spec.half * 1.5 + RANGE {
                            continue;
                        }
                        let s = sg.s0 + t;
                        let half = half_at(spec, s, sg.road, sg.total, sg.dead);
                        let sd = d - half;
                        if best.is_none_or(|n| sd < n.sd) {
                            best = Some(Near { sd, across: d / half.max(0.05), d, s, kind: spec.kind, road: sg.road });
                        }
                    }
                    let Some(n) = best else { continue };
                    // Кромка рваная и на крупном шаге: дорогу то подъедает трава, то её разъезжают шире.
                    let wobble = match n.kind {
                        RoadKind::Cart => (fbm(p.x * 0.33, p.y * 0.33, 7321) - 0.47) * 0.9,
                        _ => (fbm(p.x * 0.6, p.y * 0.6, 7323) - 0.47) * 0.35,
                    };
                    let sd = (n.sd + wobble).max(islands(&n, p));
                    texels[(j * TILE + i) as usize] = [byte(0.5 + sd / (2.0 * RANGE)), byte(n.d / AXIS_RANGE), byte(n.kind.code()), byte(gravel(&n, p))];
                }
            }
            ((tx, tz), texels)
        })
        .collect::<std::collections::HashMap<_, _>>();
    info!("Карта дорог: {} плиток из {}×{}, запечена за {:.2} с", data.len(), tiles.0, tiles.1, started.elapsed().as_secs_f32());
    RoadMask { origin, tiles, data }
}

impl RoadMask {
    /// Тексель (i, j) карты (вне плиток — вдали от дорог).
    fn texel(&self, i: i64, j: i64) -> [u8; 4] {
        if i < 0 || j < 0 {
            return EMPTY;
        }
        let (i, j) = (i as u32, j as u32);
        self.data.get(&(i / TILE, j / TILE)).map_or(EMPTY, |t| t[((j % TILE) * TILE + i % TILE) as usize])
    }

    /// Канал `c` карты в точке мира (билинейно, как в шейдере), 0..1.
    pub fn sample(&self, x: f32, z: f32, c: usize) -> f32 {
        let f = (Vec2::new(x, z) - self.origin) / MASK_STEP;
        let (ix, iz) = (f.x.floor() as i64, f.y.floor() as i64);
        let (tx, tz) = (f.x - ix as f32, f.y - iz as f32);
        let at = |x: i64, z: i64| self.texel(x, z)[c] as f32 / 255.0;
        let top = at(ix, iz) * (1.0 - tx) + at(ix + 1, iz) * tx;
        let bot = at(ix, iz + 1) * (1.0 - tx) + at(ix + 1, iz + 1) * tx;
        top * (1.0 - tz) + bot * tz
    }

    /// Расстояние до края дороги со знаком (внутри — меньше нуля), м.
    pub fn edge_distance(&self, x: f32, z: f32) -> f32 {
        (self.sample(x, z, 0) - 0.5) * 2.0 * RANGE
    }
}

/// Картинки карты дорог для видеокарты: атлас плиток (у каждой — рамка в тексель из соседних,
/// чтобы билинейная выборка у края плитки не брала чужую), карта «плитка → место в атласе»
/// (0 — пустая плитка, она лежит в атласе первой) и параметры для шейдера:
/// (x0, z0 центра текселя (0, 0), шаг, плиток по x), (плиток по z, плиток в ряду атласа, сторона атласа в пикселях, 0).
pub struct RoadImages {
    pub atlas: Image,
    pub index: Image,
    pub params: [Vec4; 2],
}

/// Сторона плитки в атласе (с рамкой).
pub const SLOT: u32 = TILE + 2;

pub fn road_images() -> RoadImages {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    let mask = road_mask();
    let mut keys: Vec<(u32, u32)> = mask.map(|m| m.data.keys().copied().collect()).unwrap_or_default();
    keys.sort_unstable();
    let slots = keys.len() as u32 + 1;
    let cols = (slots as f32).sqrt().ceil() as u32;
    let rows = slots.div_ceil(cols);
    let size = (cols * SLOT, rows * SLOT);
    let mut atlas = vec![EMPTY; (size.0 * size.1) as usize];
    let (tiles_x, tiles_z) = mask.map_or((1, 1), |m| m.tiles);
    let mut index = vec![0u16; (tiles_x * tiles_z) as usize];
    if let Some(m) = mask {
        for (k, &(tx, tz)) in keys.iter().enumerate() {
            let slot = k as u32 + 1;
            index[(tz * tiles_x + tx) as usize] = slot as u16;
            let (sx, sy) = ((slot % cols) * SLOT, (slot / cols) * SLOT);
            for j in 0..SLOT {
                for i in 0..SLOT {
                    let (gi, gj) = ((tx * TILE + i) as i64 - 1, (tz * TILE + j) as i64 - 1);
                    atlas[((sy + j) * size.0 + sx + i) as usize] = m.texel(gi, gj);
                }
            }
        }
    }
    let mut atlas = Image::new(
        Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        atlas.into_iter().flatten().collect(),
        TextureFormat::Rgba8Unorm,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    atlas.sampler = bevy::image::ImageSampler::linear();
    let index = Image::new(
        Extent3d { width: tiles_x, height: tiles_z, depth_or_array_layers: 1 },
        TextureDimension::D2,
        index.iter().flat_map(|v| v.to_le_bytes()).collect(),
        TextureFormat::R16Uint,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    let origin = mask.map_or(Vec2::splat(1.0e6), |m| m.origin);
    RoadImages { atlas, index, params: [Vec4::new(origin.x, origin.y, MASK_STEP, tiles_x as f32), Vec4::new(tiles_z as f32, cols as f32, size.0 as f32, size.1 as f32)] }
}

/// Насколько далеко точка от края дороги (со знаком, м); без дорог — далеко.
pub fn road_edge_distance(x: f32, z: f32) -> f32 {
    road_mask().map_or(RANGE, |m| m.edge_distance(x, z))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Дорога в готское селение не идёт сквозь ограду загона (облёт QA, кадр town3418).
    #[test]
    fn goth_road_misses_the_pen() {
        let m = road_mask().expect("у Херсонеса есть дороги");
        let pen = city::outside::goth_pen();
        for k in 0..=40 {
            let t = k as f32 / 40.0;
            for p in [
                Vec2::new(pen.x0 + (pen.x1 - pen.x0) * t, pen.z0),
                Vec2::new(pen.x0 + (pen.x1 - pen.x0) * t, pen.z1),
                Vec2::new(pen.x0, pen.z0 + (pen.z1 - pen.z0) * t),
                Vec2::new(pen.x1, pen.z0 + (pen.z1 - pen.z0) * t),
            ] {
                assert!(m.edge_distance(p.x, p.y) > 0.5, "ограда загона на дороге у {p}");
            }
        }
    }

    /// Тупиковые концы дорог: `cargo test print_dead_ends -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_dead_ends() {
        let specs = city::outside::road_specs();
        let m = road_mask().expect("дороги");
        for s in &specs {
            for p in [s.pts[0], *s.pts.last().unwrap()] {
                // Тупик: в 1 м за концом уже не дорога, а в 6 м до конца — ещё дорога.
                println!("{:?} end {:.1},{:.1} at_end {:.2} city {:.1}", s.kind, p.x, p.y, m.edge_distance(p.x, p.y), terrain::city_distance(p.x, p.y));
            }
        }
    }

    #[test]
    fn roads_are_baked_into_the_ground() {
        let m = road_mask().expect("у Херсонеса есть дороги");
        let specs = city::outside::road_specs();
        // На оси тележной дороги, вдали от трав, — дорога; в 6 м от оси — уже нет.
        let (mut on, mut edge_grass, mut total) = (0, 0, 0);
        for s in specs.iter().filter(|s| s.kind == RoadKind::Cart) {
            for w in s.pts.windows(2) {
                let (a, c) = (w[0], w[1]);
                for k in 1..8 {
                    let p = a + (c - a) * (k as f32 / 8.0);
                    let side = (c - a).normalize().perp();
                    total += 1;
                    // Колея (RUT_OFF от оси) травой не зарастает: по ней ездят.
                    let rut = p + side * RUT_OFF;
                    if m.edge_distance(rut.x, rut.y) < 0.0 {
                        on += 1;
                    }
                    // А у края (1,6 м от оси) — островки и выщербины травы.
                    let e = p + side * 1.6;
                    if m.edge_distance(e.x, e.y) > 0.0 {
                        edge_grass += 1;
                    }
                    let far = p + side * 6.5;
                    if super::super::road_distance(far.x, far.y) > 6.0 {
                        assert!(m.edge_distance(far.x, far.y) > 0.5, "дорога шире, чем должна, у {far}");
                    }
                }
            }
        }
        let share = on as f32 / total as f32;
        assert!(share > 0.97, "колеи заросли: дорога на колее только в {share:.2}");
        // Травы у края — заметно, но дорога остаётся дорогой.
        let grass = edge_grass as f32 / total as f32;
        assert!((0.08..0.6).contains(&grass), "у края дороги травы нет вовсе или она съела дорогу: {grass:.2}");
    }

    /// Где на дорогах травяные островки (для снимков): `cargo test print_road_islands -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_road_islands() {
        let m = road_mask().unwrap();
        println!("плиток {}×{}, с дорогами {}, от {}", m.tiles.0, m.tiles.1, m.data.len(), m.origin);
        println!("термы {:?}", crate::level::place_pos("thermae"));
        for s in city::outside::road_specs().iter().filter(|s| s.kind == RoadKind::Cart).take(3) {
            for w in s.pts.windows(2) {
                let (a, c) = (w[0], w[1]);
                let n = (a.distance(c) / 2.0) as usize;
                let grass = (0..n).filter(|k| {
                    let p = a + (c - a) * (*k as f32 / n as f32);
                    m.edge_distance(p.x, p.y) > 0.0
                }).count();
                println!("  {a} -> {c}: травы на оси {grass} из {n}");
            }
        }
    }
}
