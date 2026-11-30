//! Зал приёмов комита (σέκρετον) в цитадели: здесь начальник Херсона судит, принимает
//! прошения и посольства. По образцу позднеримских судебных залов наместников: прямоугольный
//! зал смешанной кладки с апсидой, в апсиде на мраморном трибунале — кресло судьи; рядом —
//! стол под покровом с кодициллами (грамотой о назначении, ср. инсигнии в Notitia Dignitatum),
//! по сторонам — знамёна гарнизона, вдоль стен — скамьи для просителей; у входа — портик.

use super::kit::{self, Op, Rect};
use super::public::column;
use super::*;
use crate::collision::Aabb;
use crate::level::{MeshBuilder as Mb, Role};
use std::f32::consts::{PI, TAU};

/// Наружные грани стен зала (на месте прежнего горреума у северной стены цитадели).
pub fn hall_rect() -> Rect {
    let c = CITADEL;
    Rect::new(c.x0 + 46.0, c.z0 + 4.6, c.x0 + 64.0, c.z0 + 17.6)
}

const WALL_T: f32 = 0.9;
const HALL_H: f32 = 8.0;
/// Радиус апсиды (внутренний) и высота её стены до конхи.
const APSE_R: f32 = 3.0;
const APSE_H: f32 = 5.0;
/// Высота трибунала (помоста) и ширина его передней части в зале.
/// Не выше 0,4 м: выше сетка жителей считает уже не полом, а лавкой.
const DAIS_H: f32 = 0.39;

/// Середина северной стены (центр апсиды).
fn apse_center() -> Vec3 {
    let h = hall_rect();
    Vec3::new(h.cx(), 0.0, h.z0 + WALL_T / 2.0)
}

/// Передний край трибунала в зале (откуда начинаются ступени).
/// Передний край трибунала. Стоит на границе клеток сетки жителей (`daily_life::NAV_PHASE`), как и
/// подступенки: тогда середины клеток на каждой ступени отстоят от подступенка на 0,25 м,
/// и сетка проходит на трибунал по ступеням.
fn dais_front() -> f32 {
    let (cell, phase) = (crate::daily_life::CELL, crate::daily_life::NAV_PHASE.y);
    ((hall_rect().z0 + WALL_T + 1.5 - phase) / cell).round() * cell + phase
}

/// Где сидит комит: на трибунале перед креслом, лицом ко входу (+Z).
pub fn throne_seat() -> Vec3 {
    let a = apse_center();
    Vec3::new(a.x, DAIS_H, a.z - 0.55)
}

/// Посты телохранителей у кресла (слева и справа от комита), лицом в зал.
pub fn throne_guards() -> [Vec3; 2] {
    let s = throne_seat();
    [Vec3::new(s.x - 2.1, DAIS_H, s.z + 1.3), Vec3::new(s.x + 2.1, DAIS_H, s.z + 1.3)]
}

/// Конторка секретаря: у западного края трибунала, лицом к ней (на восток).
pub fn secretary_desk() -> (Vec3, f32) {
    let s = throne_seat();
    (Vec3::new(s.x - 4.6, 0.0, dais_front() + 1.2), -std::f32::consts::FRAC_PI_2)
}

/// Посты стражи у входа: под портиком, по сторонам двери, лицом наружу (+Z).
pub fn door_guards() -> [Vec3; 2] {
    let h = hall_rect();
    [Vec3::new(h.cx() - 2.0, 0.0, h.z1 + 1.0), Vec3::new(h.cx() + 2.0, 0.0, h.z1 + 1.0)]
}

/// Где проситель стоит перед комитом (у ступеней трибунала).
pub fn petitioner_spot() -> Vec3 {
    let s = throne_seat();
    Vec3::new(s.x, 0.0, dais_front() + 1.6)
}

/// Середина зала (для места «aula» и подсказок).
pub fn hall_point() -> Vec3 {
    let h = hall_rect();
    Vec3::new(h.cx(), 0.0, h.cz() + 2.0)
}

/// Зал приёмов.
pub fn hall(b: &mut Builder) {
    let h = hall_rect();
    b.at(h.cx(), h.cz());
    let t = WALL_T;
    let mat = Mat::OpusMixtum;
    let lime = Mat::Limestone;
    let cx = h.cx();
    let inner = h.inset(t);

    // --- Стены. Южная: широкая дверь (днём открыта) и окно над ней, по сторонам — окна.
    let south = [
        Op::Door { s: cx, w: 2.6, h: 3.9 },
        Op::Window { s: cx, w: 1.5, sill: 5.1, top: 7.0 },
        Op::Window { s: cx - 5.2, w: 1.1, sill: 4.6, top: 6.6 },
        Op::Window { s: cx + 5.2, w: 1.1, sill: 4.6, top: 6.6 },
    ];
    kit::wall(b, kit::fx(), h.x0, h.x1, h.z1 - t, h.z1, 0.0, HALL_H, &south, mat, lime);
    // Восток и запад: высокие окна второго света (свет падает в зал сверху, мимо голов).
    let side: Vec<Op> = [3.2, 6.5, 9.8].iter().map(|dz| Op::Window { s: h.z0 + t + *dz, w: 1.1, sill: 4.4, top: 6.8 }).collect();
    kit::wall(b, kit::fz(), h.z0 + t, h.z1 - t, h.x0, h.x0 + t, 0.0, HALL_H, &side, mat, lime);
    kit::wall(b, kit::fz(), h.z0 + t, h.z1 - t, h.x1 - t, h.x1, 0.0, HALL_H, &side, mat, lime);
    // Северная: арка в апсиду, мраморные откосы.
    kit::wall(b, kit::fx(), h.x0, h.x1, h.z0, h.z0 + t, 0.0, HALL_H, &[Op::Arch { s: cx, w: 2.0 * APSE_R - 0.2, spring: 4.0 }], mat, Mat::Marble);
    for (x, z) in [(h.x0, h.z0), (h.x1, h.z0), (h.x0, h.z1), (h.x1, h.z1)] {
        let sx = if x > cx { -1.0 } else { 1.0 };
        let sz = if z > h.cz() { -1.0 } else { 1.0 };
        kit::quoins(b, x + sx * t / 2.0, z + sz * t / 2.0, sx, sz, HALL_H, t);
    }
    // Карниз под крышей и пояс над окнами — тёсаный известняк.
    let m = b.mesh(lime);
    for y in [HALL_H - 0.28, 3.95] {
        let (a, c) = (y, y + if y > 4.0 { 0.28 } else { 0.18 });
        m.cuboid(Vec3::new(h.x0 - 0.12, a, h.z1), Vec3::new(h.x1 + 0.12, c, h.z1 + 0.12));
        m.cuboid(Vec3::new(h.x0 - 0.12, a, h.z0 + 0.0), Vec3::new(h.x0, c, h.z1));
        m.cuboid(Vec3::new(h.x1, a, h.z0 + 0.0), Vec3::new(h.x1 + 0.12, c, h.z1));
    }

    // --- Апсида: полукруг наружу, к морю; внутри оштукатурена, конха под черепицей.
    let ac = apse_center();
    let ro = APSE_R + 0.7;
    b.mesh(mat).lathe_arc(ac, &[(ro, 0.0), (ro, APSE_H)], PI, TAU, 16, false);
    b.mesh(Mat::Plaster).lathe_arc(ac, &[(APSE_R, DAIS_H), (APSE_R, APSE_H)], PI, TAU, 16, true);
    b.mesh(mat).lathe_arc(ac + Vec3::Y * APSE_H, &[(ro, 0.0), (APSE_R, 0.0)], PI, TAU, 16, false);
    b.mesh(Mat::Plaster).dome(ac + Vec3::Y * APSE_H, APSE_R, PI, TAU, 14, 0.0);
    b.roof(Mat::Tile, |m| m.dome(ac + Vec3::Y * APSE_H, ro + 0.1, PI, TAU, 14, 0.05));
    // Цоколь апсиды снаружи — как у стен.
    b.mesh(lime).lathe_arc(ac, &[(ro + 0.05, -0.15), (ro + 0.05, 0.42), (ro, 0.42)], PI, TAU, 16, false);
    for k in 0..10 {
        let a = PI + PI * (k as f32 + 0.5) / 10.0;
        let q = ac + Vec3::new(a.cos() * (APSE_R + 0.35), 0.0, a.sin() * (APSE_R + 0.35));
        b.invisible.push(Aabb::new(q - Vec3::new(0.55, 0.0, 0.55), q + Vec3::new(0.55, APSE_H, 0.55)));
    }

    // --- Полы: крупные плиты проконнесского мрамора вперевязку (свой материал из Blender),
    // кайма тёмного камня; трибунал — те же плиты. Пол — сетка вершин с контактной тенью:
    // у стен, под скамьями, у ножек кресла, стола, стягов и светильников мрамор темнее.
    let df = dais_front();
    let step = crate::daily_life::CELL;
    let seat = Vec3::new(ac.x, DAIS_H, ac.z - 1.0);
    let table = Rect::new(cx + 1.2, ac.z - 1.3, cx + 2.2, ac.z - 0.6);
    let (desk, _) = secretary_desk();
    let desk_r = Rect::new(desk.x + 0.4, desk.z - 0.55, desk.x + 1.0, desk.z + 0.55);
    let chest_r = Rect::new(inner.x0 + 0.25, df - 0.05, inner.x0 + 0.85, df + 0.95);
    let benches: Vec<Rect> = [inner.x0 + 0.6, inner.x1 - 0.6]
        .iter()
        .flat_map(|x| (0..2).map(move |k| Rect::new(x - 0.22, df + 2.0 + k as f32 * 3.6, x + 0.22, df + 4.8 + k as f32 * 3.6)))
        .collect();
    let lights_floor = [-1.0f32, 1.0].map(|s| Vec3::new(cx + s * 3.0, 0.0, df + 1.3));
    let light_dais = Vec3::new(cx - 1.8, DAIS_H, ac.z - 1.0);
    let cols = [-1.0f32, 1.0].map(|s| Vec2::new(cx + s * 3.9, h.z0 + t + 0.45));
    let dais = Rect::new(cx - 3.6, h.z0 + t, cx + 3.6, df);
    let steps = [Rect::new(cx - 2.4, df, cx + 2.4, df + step), Rect::new(cx - 2.4, df + step, cx + 2.4, df + 2.0 * step)];
    let mut floor_occ = vec![
        Occ::Walls(inner, 0.55, 1.0),
        Occ::Rect(dais, 0.45, 0.35),
        Occ::Rect(steps[1], 0.3, 0.22),
        Occ::Rect(chest_r, 0.75, 0.4),
        Occ::Rect(desk_r, 0.5, 0.45),
    ];
    floor_occ.extend(benches.iter().map(|r| Occ::Rect(*r, 0.55, 0.42)));
    floor_occ.extend(lights_floor.iter().map(|p| Occ::Disc(Vec2::new(p.x, p.z), 0.2, 0.6, 0.32)));
    floor_occ.extend(cols.iter().map(|c| Occ::Disc(*c, 0.3, 0.55, 0.45)));
    // Стража у дверей и проситель стоят на своих местах подолгу — под ногами чуть темнее.
    floor_occ.push(Occ::Disc(Vec2::new(petitioner_spot().x, petitioner_spot().z), 0.1, 0.25, 0.3));
    floor_occ.push(Occ::Disc(Vec2::new(desk.x, desk.z), 0.12, 0.3, 0.3));
    floor_grid(b, Mat::HallFloor, inner, 0.02, 0.2, |_| 1.0, &floor_occ);
    let mut band = Mb::default();
    for (lo, hi) in [
        ([inner.x0, 0.0, inner.z0], [inner.x1, 0.035, inner.z0 + 0.5]),
        ([inner.x0, 0.0, inner.z1 - 0.5], [inner.x1, 0.035, inner.z1]),
        ([inner.x0, 0.0, inner.z0], [inner.x0 + 0.5, 0.035, inner.z1]),
        ([inner.x1 - 0.5, 0.0, inner.z0], [inner.x1, 0.035, inner.z1]),
    ] {
        band.cuboid(Vec3::from(lo), Vec3::from(hi));
    }
    // Кайма и так тёмная: полная тень у стены делала её чёрной щелью.
    band.occlude_from(0, |p| 0.45 * occlusion(p, &floor_occ));
    b.mesh(Mat::DarkStone).append(band);
    // Ковровая дорожка от двери к ступеням.
    super::interior::rug(b, Rect::new(cx - 0.9, dais_front() + 1.1, cx + 0.9, inner.z1 - 0.7), Mat::Rug);

    // --- Трибунал: полукруг в апсиде, проход под аркой и передняя часть в зале; две ступени.
    let marble = Mat::Marble;
    let slabs = Mat::HallFloor;
    // Коробки трибунала (они же пол для ходьбы).
    let steps_r = [(3.0, 1.2), (2.65, 1.9), (2.0, 2.5), (1.1, 2.9)];
    for (hw, back) in steps_r {
        b.solid([cx - hw, 0.0, ac.z - back], [cx + hw, DAIS_H, ac.z], slabs);
    }
    b.solid([cx - 2.9, 0.0, ac.z], [cx + 2.9, DAIS_H, h.z0 + t], slabs);
    b.solid([cx - 3.6, 0.0, h.z0 + t], [cx + 3.6, DAIS_H, df], slabs);
    // Две ступени по 13 см с проступью в клетку сетки (0,5 м).
    b.solid([cx - 2.4, 0.0, df], [cx + 2.4, DAIS_H * 2.0 / 3.0, df + step], slabs);
    b.solid([cx - 2.4, 0.0, df + step], [cx + 2.4, DAIS_H / 3.0, df + 2.0 * step], slabs);
    // Верх трибунала — сетка плит с контактной тенью поверх коробок (они под ней невидимы):
    // полукруг апсиды, проход и передняя часть.
    let top_shape = |p: Vec3| -> f32 {
        let q = Vec2::new(p.x, p.z);
        let apse = ((q - Vec2::new(ac.x, ac.z)).length() - APSE_R).max(q.y - ac.z);
        let pass = rect_sdf(q, Rect::new(cx - 2.9, ac.z - 0.01, cx + 2.9, h.z0 + t + 0.01));
        -apse.min(pass).min(rect_sdf(q, dais))
    };
    let thr = throne_footprint(seat);
    let mut dais_occ = vec![
        Occ::Ring(Vec2::new(ac.x, ac.z), APSE_R, 0.55, 0.6),
        Occ::Rect(Rect::new(inner.x0, h.z0, cx - 2.9, h.z0 + t), 0.5, 0.6),
        Occ::Rect(Rect::new(cx + 2.9, h.z0, inner.x1, h.z0 + t), 0.5, 0.6),
        Occ::Rect(thr.0, 0.8, 0.55),
        Occ::Rect(thr.1, 0.7, 0.32),
        Occ::Rect(table, 0.8, 0.5),
        Occ::Disc(Vec2::new(light_dais.x, light_dais.z), 0.2, 0.6, 0.32),
    ];
    dais_occ.extend([-1.0f32, 1.0].map(|s| Occ::Disc(Vec2::new(cx + s * 1.25, ac.z - 2.3), 0.2, 0.6, 0.35)));
    dais_occ.extend(throne_guards().map(|g| Occ::Disc(Vec2::new(g.x, g.z), 0.12, 0.4, 0.35)));
    dais_occ.extend(cols.iter().map(|c| Occ::Disc(*c, 0.3, 0.55, 0.45)));
    for s in [-1.0f32, 1.0] {
        dais_occ.push(Occ::Rect(Rect::new(cx + s * 3.0 - 0.03, h.z0 + t + 0.22, cx + s * 3.0 + 0.03, h.z0 + t + 1.42), 0.35, 0.15));
    }
    floor_grid(b, slabs, Rect::new(cx - APSE_R - 0.6, ac.z - APSE_R, cx + 3.6, df), DAIS_H + 0.003, 0.15, top_shape, &dais_occ);
    // Проступи ступеней: у подступенка выше — тень в углу.
    floor_grid(b, slabs, steps[0], DAIS_H * 2.0 / 3.0 + 0.003, 0.125, |_| 1.0, &[Occ::Rect(dais, 0.4, 0.18)]);
    floor_grid(b, slabs, steps[1], DAIS_H / 3.0 + 0.003, 0.125, |_| 1.0, &[Occ::Rect(steps[0], 0.4, 0.18)]);
    // Профилированный край помоста (полка) и тонкий бронзовый барьер по бокам ступеней.
    b.mesh(marble).cuboid(Vec3::new(cx - 3.65, DAIS_H - 0.06, df - 0.02), Vec3::new(cx + 3.65, DAIS_H, df + 0.05));
    for s in [-1.0f32, 1.0] {
        let x = cx + s * 3.0;
        let mb = b.mesh(Mat::Bronze);
        for k in 0..4 {
            let z = h.z0 + t + 0.25 + k as f32 * 0.38;
            mb.lathe(Vec3::new(x, DAIS_H, z), &[(0.025, 0.0), (0.02, 0.85), (0.04, 0.9), (0.0, 0.95)], 8);
        }
        mb.beam(Vec3::new(x, DAIS_H + 0.85, h.z0 + t + 0.25), Vec3::new(x, DAIS_H + 0.85, h.z0 + t + 1.39), 0.018, 0.018, Vec3::Y);
        kit::hidden(b, Vec3::new(x - 0.05, DAIS_H, h.z0 + t + 0.2), Vec3::new(x + 0.05, DAIS_H + 0.95, h.z0 + t + 1.45));
    }

    // --- Колонны у арки апсиды и пилястры по стенам.
    for s in [-1.0f32, 1.0] {
        column(b, Vec3::new(cx + s * 3.9, 0.0, h.z0 + t + 0.45), 4.6, 0.26, marble);
    }

    // --- Кресло комита (кафедра судьи) с подножием и подушкой, позади — завеса.
    throne(b, seat);
    // Завеса (velum) по всей стене апсиды от откоса до откоса: шерсть, крашенная мареной, с
    // медальонами; висит складками на кольцах бронзового прута, над ним — мраморный карниз.
    apse_curtain(b, ac);
    // Знамёна гарнизона по сторонам трибунала.
    for s in [-1.0f32, 1.0] {
        vexillum(b, Vec3::new(cx + s * 1.25, DAIS_H, ac.z - 2.3));
    }
    // Стол с кодициллами под покровом и подсвечниками — справа от кресла.
    insignia_table(b, table);
    // Конторка секретаря у края трибунала.
    super::interior::desk_codex(b, desk_r);
    b.loot(crate::items::LootTableId::Library);
    super::interior::chest(b, chest_r, "Ларь с прошениями");

    // --- Скамьи просителей вдоль стен, светильники, поликандила.
    for r in &benches {
        kit::bench(b, *r);
    }
    // Бронзовые канделябры: два у ступеней, один на трибунале слева от кресла.
    for p in lights_floor {
        candelabrum(b, p, 1.75, true);
    }
    candelabrum(b, light_dais, 1.5, true);
    super::public::polycandelon(b, Vec3::new(cx, 4.6, h.cz() + 0.4), HALL_H - 0.4);
    super::public::polycandelon(b, Vec3::new(cx, 4.9, h.cz() + 4.0), HALL_H - 0.4);
    b.lamp(Vec3::new(ac.x, 3.2, ac.z - 1.6), Color::srgb(1.0, 0.74, 0.45), 14_000.0, 8.0);
    for z in [inner.z0 + 4.8, inner.z1 - 2.0] {
        b.torch(inner.x0 + 0.05, 2.6, z, Vec3::X);
        b.torch(inner.x1 - 0.05, 2.6, z, Vec3::NEG_X);
    }

    // --- Потолок: деревянный, балки поперёк зала.
    let m = b.mesh(Mat::Wood);
    m.cuboid(Vec3::new(inner.x0, HALL_H - 0.12, inner.z0), Vec3::new(inner.x1, HALL_H, inner.z1));
    let beams = 7;
    for k in 0..=beams {
        let z = inner.z0 + 0.3 + (inner.d() - 0.6) * k as f32 / beams as f32;
        m.cuboid(Vec3::new(inner.x0, HALL_H - 0.45, z - 0.13), Vec3::new(inner.x1, HALL_H - 0.12, z + 0.13));
    }
    kit::gable_roof(b, h, HALL_H, 2.3, true, 0.5, mat);

    // --- Портик у входа: две колонны, фронтон, ступень-стилобат.
    let pr = Rect::new(cx - 3.2, h.z1, cx + 3.2, h.z1 + 3.0);
    b.decor([pr.x0, 0.0, pr.z0], [pr.x1, 0.04, pr.z1], Mat::Paving);
    for s in [-1.0f32, 1.0] {
        column(b, Vec3::new(cx + s * 2.7, 0.0, pr.z1 - 0.4), 4.2, 0.24, marble);
    }
    // Архитрав над колоннами и балки к стене.
    let m = b.mesh(lime);
    m.cuboid(Vec3::new(pr.x0, 4.2, pr.z1 - 0.7), Vec3::new(pr.x1, 4.62, pr.z1 - 0.1));
    for s in [-1.0f32, 1.0] {
        m.cuboid(Vec3::new(cx + s * 2.7 - 0.2, 4.2, pr.z0), Vec3::new(cx + s * 2.7 + 0.2, 4.6, pr.z1 - 0.7));
    }
    kit::gable_roof(b, Rect::new(pr.x0, pr.z0, pr.x1, pr.z1 - 0.1), 4.62, 1.25, false, 0.25, lime);
    b.torch(cx - 1.75, 3.0, h.z1 + 0.05, Vec3::Z);
    b.torch(cx + 1.75, 3.0, h.z1 + 0.05, Vec3::Z);

    // --- Люди: комит живёт в претории, здесь — стража у дверей и секретарь.
    for p in door_guards() {
        b.resident(p, PI, Role::Guardsman);
    }
    let (desk, yaw) = secretary_desk();
    b.resident(desk, yaw, Role::Secretary);
}

/// Что заслоняет пол от рассеянного света (для контактной тени, см. [`occlusion`]): форма,
/// сила тени под самим предметом (0..1) и ширина полутени вокруг, м.
#[derive(Clone, Copy)]
enum Occ {
    /// Предмет с прямоугольным следом (скамья, ларь, кресло, ступень выше).
    Rect(Rect, f32, f32),
    /// Круглый след: центр, радиус.
    Disc(Vec2, f32, f32, f32),
    /// Стены вокруг прямоугольника пола: тень у их подножия.
    Walls(Rect, f32, f32),
    /// Стена апсиды изнутри (центр, радиус) — только в полукруге к северу от центра.
    Ring(Vec2, f32, f32, f32),
}

/// Расстояние от точки до прямоугольника (внутри — отрицательное).
fn rect_sdf(q: Vec2, r: Rect) -> f32 {
    let c = Vec2::new(r.cx(), r.cz());
    let d = (q - c).abs() - Vec2::new(r.w() / 2.0, r.d() / 2.0);
    d.max(Vec2::ZERO).length() + d.x.max(d.y).min(0.0)
}

/// Контактная тень в точке пола: 0 — открыто, 1 — тёмный угол.
fn occlusion(p: Vec3, occ: &[Occ]) -> f32 {
    let q = Vec2::new(p.x, p.z);
    let mut open = 1.0f32;
    for o in occ {
        let (d, k, f) = match *o {
            Occ::Rect(r, k, f) => (rect_sdf(q, r).max(0.0), k, f),
            Occ::Disc(c, r, k, f) => (((q - c).length() - r).max(0.0), k, f),
            Occ::Walls(r, k, f) => ((q.x - r.x0).min(r.x1 - q.x).min(q.y - r.z0).min(r.z1 - q.y).max(0.0), k, f),
            Occ::Ring(c, r, k, f) => {
                if q.y > c.y {
                    continue;
                }
                ((r - (q - c).length()).max(0.0), k, f)
            }
        };
        let g = 1.0 - (d / f).clamp(0.0, 1.0);
        open *= 1.0 - k * g * g * (3.0 - 2.0 * g);
    }
    1.0 - open
}

/// Плиточный пол сеткой вершин (шаг `cell`) на высоте `y` в пределах `r`, обрезанный по
/// `keep(p) >= 0`, с контактной тенью от `occ`.
fn floor_grid(b: &mut Builder, mat: Mat, r: Rect, y: f32, cell: f32, keep: impl Fn(Vec3) -> f32, occ: &[Occ]) {
    let (nx, nz) = ((r.w() / cell).ceil().max(1.0) as usize, (r.d() / cell).ceil().max(1.0) as usize);
    let mut g = Mb::default();
    for i in 0..nx {
        for j in 0..nz {
            let x0 = r.x0 + r.w() * i as f32 / nx as f32;
            let x1 = r.x0 + r.w() * (i + 1) as f32 / nx as f32;
            let z0 = r.z0 + r.d() * j as f32 / nz as f32;
            let z1 = r.z0 + r.d() * (j + 1) as f32 / nz as f32;
            g.quad([Vec3::new(x0, y, z0), Vec3::new(x1, y, z0), Vec3::new(x1, y, z1), Vec3::new(x0, y, z1)], Vec3::Y);
        }
    }
    let mut g = g.clipped(keep);
    g.occlude_from(0, |p| occlusion(p, occ));
    b.mesh(mat).append(g);
}

/// След кресла и подножия на полу трибунала (для теней).
fn throne_footprint(p: Vec3) -> (Rect, Rect) {
    let (hw, hd) = (0.36, 0.3);
    let fz = p.z + hd + 0.25;
    (Rect::new(p.x - hw, p.z - hd - 0.06, p.x + hw, p.z + hd + 0.04), Rect::new(p.x - 0.34, fz - 0.19, p.x + 0.34, fz + 0.19))
}

/// Глубина складки 0..1 вдоль полотна длиной `len` в точке `s` (м): ровно `n` складок, на
/// концах — 0 (полотно касается откоса), глубина складок чуть разная.
fn fold(s: f32, len: f32, n: f32) -> f32 {
    let f = 0.5 - 0.5 * (s / len * n * TAU).cos();
    f * (0.85 + 0.2 * (s * 2.1 + 0.7).sin() + 0.08 * (s * 5.3).sin())
}

/// Завеса апсиды: одно полотно по полукругу от откоса до откоса, вертикальные складки (к низу
/// глубже), кольца на бронзовом пруте с кронштейнами, над прутом — мраморный карниз.
/// Развёртка ткани: u — вдоль полотна, v — вниз, в метрах (медальоны 0,6 м не растянуты).
fn apse_curtain(b: &mut Builder, ac: Vec3) {
    let rc = APSE_R - 0.1;
    let (y0, y1) = (DAIS_H + 0.015, 3.43);
    let rod_y = 3.46;
    let len = PI * rc;
    let n_folds = (len / 0.3).round();
    let cols = (n_folds * 8.0) as usize;
    let rows = 14usize;
    let depth = |y: f32| 0.07 + 0.045 * (1.0 - (y - y0) / (y1 - y0));
    let at = |s: f32, y: f32| -> Vec3 {
        let th = PI + s / rc;
        let r = rc - depth(y) * fold(s, len, n_folds);
        ac + Vec3::new(th.cos() * r, y, th.sin() * r)
    };
    let mut m = Mb::default();
    let mut idx = Vec::with_capacity((cols + 1) * (rows + 1));
    for i in 0..=cols {
        let s = len * i as f32 / cols as f32;
        for j in 0..=rows {
            let y = y0 + (y1 - y0) * j as f32 / rows as f32;
            let p = at(s, y);
            let (e, ey) = (0.004, 0.01);
            let ds = at((s + e).min(len), y) - at((s - e).max(0.0), y);
            let dy = at(s, (y + ey).min(y1)) - at(s, (y - ey).max(y0));
            let mut n = ds.cross(dy).normalize_or_zero();
            let inward = Vec3::new(ac.x - p.x, 0.0, ac.z - p.z);
            if n.dot(inward) < 0.0 {
                n = -n;
            }
            idx.push(m.vert(p, n, Vec2::new(s, y1 - y)));
        }
    }
    for i in 0..cols {
        for j in 0..rows {
            let a = idx[i * (rows + 1) + j];
            let c = idx[(i + 1) * (rows + 1) + j];
            let a1 = idx[i * (rows + 1) + j + 1];
            let c1 = idx[(i + 1) * (rows + 1) + j + 1];
            // Лицом к оси апсиды (в зал).
            m.index_tri(a, c, a1);
            m.index_tri(c, c1, a1);
        }
    }
    // Ложбины складок у стены темнее гребней, у самого пола — тоже.
    let center = Vec2::new(ac.x, ac.z);
    m.occlude_from(0, |p| {
        let r = (Vec2::new(p.x, p.z) - center).length();
        let crest = ((rc - r) / 0.09).clamp(0.0, 1.0);
        0.55 * (1.0 - crest).powf(1.5) + 0.25 * (1.0 - ((p.y - y0) / 0.4).clamp(0.0, 1.0))
    });
    b.mesh(Mat::Velum).append(m);

    // Прут, кольца в ложбинах складок, кронштейны из стены.
    let rod: Vec<Vec3> = (0..=32).map(|k| {
        let th = PI + PI * k as f32 / 32.0;
        ac + Vec3::new(th.cos() * rc, rod_y, th.sin() * rc)
    }).collect();
    let bronze = b.mesh(Mat::Bronze);
    bronze.beam_path(&rod, 0.016, 0.016, Vec3::Y);
    for k in 0..=n_folds as usize {
        let th = PI + (len * k as f32 / n_folds) / rc;
        let out = Vec3::new(th.cos(), 0.0, th.sin());
        let c = ac + out * rc + Vec3::Y * rod_y;
        let ring: Vec<Vec3> = (0..=8).map(|q| {
            let a = q as f32 / 8.0 * TAU;
            c + (out * a.cos() + Vec3::Y * a.sin()) * 0.03
        }).collect();
        bronze.beam_path(&ring, 0.005, 0.005, Vec3::new(-out.z, 0.0, out.x));
    }
    for k in 1..6 {
        let th = PI + PI * k as f32 / 6.0;
        let out = Vec3::new(th.cos(), 0.0, th.sin());
        let wall = ac + out * APSE_R + Vec3::Y * (rod_y + 0.06);
        bronze.beam(wall, ac + out * (rc - 0.01) + Vec3::Y * (rod_y + 0.02), 0.012, 0.012, Vec3::Y);
        bronze.cuboid(wall - Vec3::new(0.04, 0.08, 0.04), wall + Vec3::new(0.04, 0.03, 0.04));
    }
    // Мраморный карниз над прутом — граница завесы и конхи, упирается в откосы арки.
    b.mesh(Mat::Marble).lathe_arc(
        ac,
        &[(APSE_R, 3.55), (APSE_R - 0.04, 3.58), (APSE_R - 0.07, 3.64), (APSE_R - 0.1, 3.7), (APSE_R - 0.1, 3.76), (APSE_R, 3.76)],
        PI,
        TAU,
        32,
        true,
    );
}

/// Сторона покрова стола: полотно от угла `c0` до угла `c1` (верхний край на высоте `y1`,
/// подол — `y0`), складки и раструб наружу (`out`) растут к полу, у углов полотно заходит за
/// угол на ширину раструба (стыкуется с соседним). Строит часть полотна от `ylo` до `yhi`,
/// отодвинутую на `lift` наружу (тесьма поверх ткани), и пишет тень ложбин.
#[allow(clippy::too_many_arguments)]
fn cover_side(m: &mut Mb, c0: Vec3, c1: Vec3, out: Vec3, y0: f32, y1: f32, ylo: f32, yhi: f32, lift: f32, seed: f32) {
    let len = (c1 - c0).length();
    let dir = (c1 - c0) / len;
    let n = (len / 0.21).round().max(2.0);
    let t_of = |y: f32| ((y1 - y) / (y1 - y0)).clamp(0.0, 1.0);
    let flare = |t: f32| 0.035 * t.powf(1.6);
    // Глубина складки 0..1 (у углов складок нет — там полотно огибает угол).
    let fold_at = |s: f32| {
        let ph = s / len * n * TAU + 0.55 * (s * 6.1 + seed).sin();
        let env = ((s / 0.08).clamp(0.0, 1.0) * ((len - s) / 0.08).clamp(0.0, 1.0)).sqrt();
        (0.5 - 0.5 * ph.cos()) * env * (0.8 + 0.25 * (s * 3.7 + seed * 1.3).sin())
    };
    // Колонки: до угла (u = 1 → 0), вдоль стороны, за углом (u = 0 → 1).
    let main = (n * 8.0) as usize;
    let mut cols: Vec<(i8, f32)> = vec![(-1, 1.0), (-1, 0.5)];
    cols.extend((0..=main).map(|i| (0, len * i as f32 / main as f32)));
    cols.extend([(1, 0.5), (1, 1.0)]);
    let rows = if yhi - ylo > 0.2 { 12 } else { 2 };
    let at = |c: (i8, f32), y: f32| -> (Vec3, f32, f32) {
        let t = t_of(y);
        let fl = flare(t);
        let amp = 0.006 + 0.05 * t.powf(1.4);
        let (base, s, f) = match c.0 {
            -1 => (c0 - dir * (c.1 * fl), -c.1 * fl, 0.0),
            1 => (c1 + dir * (c.1 * fl), len + c.1 * fl, 0.0),
            _ => (c0 + dir * c.1, c.1, fold_at(c.1)),
        };
        // Подол чуть приподнят в ложбинах: ткань там уходит внутрь и короче до пола.
        let yy = if y <= y0 + 1e-4 { y0 + 0.006 + 0.012 * (1.0 - f) } else { y };
        // Тень ложбины: чем глубже складка (к полу), тем темнее; у углов ложбин нет.
        let shade = if c.0 == 0 { 0.5 * (1.0 - f) * t.powf(0.7) } else { 0.0 };
        (base + out * (fl + amp * f + lift) + Vec3::Y * (yy - c0.y), s, shade)
    };
    let ys: Vec<f32> = (0..=rows).map(|j| ylo + (yhi - ylo) * j as f32 / rows as f32).collect();
    let grid: Vec<Vec<(Vec3, f32, f32)>> = cols.iter().map(|&c| ys.iter().map(|&y| at(c, y)).collect()).collect();
    let mut idx = vec![vec![0u32; ys.len()]; cols.len()];
    for i in 0..cols.len() {
        for j in 0..ys.len() {
            let (p, s, shade) = grid[i][j];
            let a = grid[i.saturating_sub(1)][j].0;
            let c = grid[(i + 1).min(cols.len() - 1)][j].0;
            let lo = grid[i][j.saturating_sub(1)].0;
            let hi = grid[i][(j + 1).min(ys.len() - 1)].0;
            let mut nn = (c - a).cross(hi - lo).normalize_or_zero();
            if nn.dot(out) < 0.0 {
                nn = -nn;
            }
            if nn == Vec3::ZERO {
                nn = out;
            }
            let v = m.vert(p, nn, Vec2::new(s, y1 - ys[j]));
            let floor = 0.3 * (1.0 - ((ys[j] - y0) / 0.22).clamp(0.0, 1.0));
            m.occlude_from(v, |_| shade + floor);
            idx[i][j] = v;
        }
    }
    for i in 0..cols.len() - 1 {
        for j in 0..ys.len() - 1 {
            let (a, c, a1, c1) = (idx[i][j], idx[i + 1][j], idx[i][j + 1], idx[i + 1][j + 1]);
            // Лицом наружу: сверяем с нормалью треугольника.
            let pa = grid[i][j].0;
            let nt = (grid[i + 1][j].0 - pa).cross(grid[i][j + 1].0 - pa);
            if nt.dot(out) >= 0.0 {
                m.index_tri(a, c, a1);
                m.index_tri(c, c1, a1);
            } else {
                m.index_tri(a, a1, c);
                m.index_tri(c, a1, c1);
            }
        }
    }
}

/// Покров стола: верх и четыре свисающих до пола полотнища — складки к полу глубже и шире,
/// у углов ткань ложится раструбом; по краю верха и над подолом — тканая золотая тесьма.
fn draped_cover(b: &mut Builder, r: Rect, y: f32, top: f32) {
    let o = 0.03;
    let m = b.mesh(Mat::Velum);
    m.cuboid(Vec3::new(r.x0 - o, top - 0.02, r.z0 - o), Vec3::new(r.x1 + o, top, r.z1 + o));
    let (y0, y1) = (y, top - 0.02);
    let c = [Vec3::new(r.x0 - o, y1, r.z1 + o), Vec3::new(r.x1 + o, y1, r.z1 + o), Vec3::new(r.x1 + o, y1, r.z0 - o), Vec3::new(r.x0 - o, y1, r.z0 - o)];
    let outs = [Vec3::Z, Vec3::X, Vec3::NEG_Z, Vec3::NEG_X];
    let mut skirt = Mb::default();
    let mut braid = Mb::default();
    for k in 0..4 {
        let (a, z) = (c[k], c[(k + 1) % 4]);
        let seed = k as f32 * 1.7;
        cover_side(&mut skirt, a, z, outs[k], y0, y1, y0, y1, 0.0, seed);
        // Тесьма поверх ткани: сукно в игре сдвинуто по нормали на 18 мм, золото — на 12
        // (graphics::depth_rank), поэтому отступ 12 мм — это 6 мм над тканью.
        cover_side(&mut braid, a, z, outs[k], y0, y1, y1 - 0.05, y1 - 0.02, 0.012, seed);
        cover_side(&mut braid, a, z, outs[k], y0, y1, y0 + 0.07, y0 + 0.11, 0.012, seed);
    }
    b.mesh(Mat::Velum).append(skirt);
    b.mesh(Mat::Gold).append(braid);
}

/// Бронзовый канделябр (λυχνία) высотой `h`: три львиные лапы, ваза-втулка, ствол с
/// позолоченными перехватами, капитель-чаша и двухрожковый светильник с огнём.
fn candelabrum(b: &mut Builder, p: Vec3, h: f32, light: bool) {
    let m = b.mesh(Mat::Bronze);
    for k in 0..3 {
        let a = k as f32 * TAU / 3.0 + 0.5;
        let d = Vec3::new(a.cos(), 0.0, a.sin());
        let leg = [p + Vec3::Y * 0.3 + d * 0.03, p + Vec3::Y * 0.25 + d * 0.11, p + Vec3::Y * 0.13 + d * 0.19, p + Vec3::Y * 0.06 + d * 0.23];
        m.beam_path(&leg, 0.013, 0.017, Vec3::Y);
        // Лапа: подушечка и когти.
        m.lathe(p + d * 0.24, &[(0.0, 0.0), (0.034, 0.003), (0.04, 0.025), (0.028, 0.055), (0.016, 0.07), (0.0, 0.075)], 10);
        for c in [-0.35f32, 0.0, 0.35] {
            let cd = Vec3::new((a + c).cos(), 0.0, (a + c).sin());
            m.beam(p + d * 0.24 + cd * 0.025 + Vec3::Y * 0.012, p + d * 0.24 + cd * 0.05 + Vec3::Y * 0.004, 0.007, 0.006, Vec3::Y);
        }
    }
    m.lathe(p + Vec3::Y * 0.2, &[(0.0, 0.0), (0.05, 0.0), (0.075, 0.05), (0.065, 0.12), (0.035, 0.17), (0.026, 0.21)], 14);
    let shaft = h - 0.62;
    m.lathe(p + Vec3::Y * 0.4, &[(0.026, 0.0), (0.02, shaft * 0.5), (0.024, shaft)], 12);
    let gold = b.mesh(Mat::Gold);
    for f in [0.05f32, 0.38, 0.7, 1.0] {
        let y = 0.4 + shaft * f;
        gold.lathe(p + Vec3::Y * (y - 0.025), &[(0.022, 0.0), (0.038, 0.012), (0.045, 0.025), (0.038, 0.038), (0.022, 0.05)], 14);
    }
    // Капитель (опрокинутый колокол) и чаша-поддон.
    let cap = p + Vec3::Y * (h - 0.2);
    b.mesh(Mat::Bronze).lathe(cap, &[(0.024, 0.0), (0.04, 0.05), (0.08, 0.1), (0.13, 0.14), (0.15, 0.15), (0.15, 0.17), (0.0, 0.18)], 18);
    // Светильник на чаше: тулово, два рожка, ручка-кольцо, огоньки.
    let top = cap + Vec3::Y * 0.18;
    let m = b.mesh(Mat::Bronze);
    m.lathe(top, &[(0.0, 0.0), (0.06, 0.0), (0.08, 0.025), (0.07, 0.05), (0.03, 0.06), (0.025, 0.07), (0.0, 0.07)], 14);
    for s in [-1.0f32, 1.0] {
        b.mesh(Mat::Bronze).beam(top + Vec3::new(s * 0.06, 0.03, 0.0), top + Vec3::new(s * 0.15, 0.04, 0.0), 0.02, 0.013, Vec3::Y);
        b.mesh(Mat::Coals).lathe(top + Vec3::new(s * 0.15, 0.052, 0.0), &[(0.0, 0.0), (0.012, 0.012), (0.0, 0.05)], 6);
    }
    let ring: Vec<Vec3> = (0..=10).map(|q| {
        let a = q as f32 / 10.0 * TAU;
        top + Vec3::new(0.0, 0.1 + a.sin() * 0.035, -0.07 + a.cos() * 0.035)
    }).collect();
    b.mesh(Mat::Bronze).beam_path(&ring, 0.006, 0.006, Vec3::X);
    if light {
        b.lamp(top + Vec3::Y * 0.25, Color::srgb(1.0, 0.68, 0.38), 2_800.0, 6.0);
    }
    kit::hidden(b, p - Vec3::new(0.16, 0.0, 0.16), p + Vec3::new(0.16, h, 0.16));
}

/// Кресло судьи: высокая спинка с позолоченными навершиями, подлокотники, точёные ножки,
/// подушка и подножие (суппеданий). `p` — середина сиденья на полу, спинкой на север.
fn throne(b: &mut Builder, p: Vec3) {
    let wood = Mat::Wood;
    let seat_y = 0.5;
    let (hw, hd) = (0.36, 0.3);
    let m = b.mesh(wood);
    // Сиденье — короб с филёнками.
    m.cuboid(p + Vec3::new(-hw, 0.12, -hd), p + Vec3::new(hw, seat_y - 0.06, hd));
    m.cuboid(p + Vec3::new(-hw - 0.03, seat_y - 0.06, -hd - 0.03), p + Vec3::new(hw + 0.03, seat_y, hd + 0.03));
    // Точёные ножки по углам.
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let q = p + Vec3::new(sx * (hw - 0.03), 0.0, sz * (hd - 0.03));
        m.lathe(q, &[(0.05, 0.0), (0.06, 0.04), (0.04, 0.08), (0.045, 0.12)], 8);
    }
    // Спинка: стойки до 1,55 м, перекладина, филёнка.
    let back_z = p.z - hd;
    for sx in [-1.0f32, 1.0] {
        let q = Vec3::new(p.x + sx * (hw - 0.02), p.y, back_z);
        b.mesh(wood).lathe(q + Vec3::Y * seat_y, &[(0.04, 0.0), (0.035, 0.95), (0.05, 1.0), (0.04, 1.05)], 8);
        b.mesh(Mat::Gold).lathe(q + Vec3::Y * (seat_y + 1.05), &[(0.04, 0.0), (0.06, 0.05), (0.05, 0.1), (0.0, 0.17)], 10);
    }
    let m = b.mesh(wood);
    m.cuboid(Vec3::new(p.x - hw, p.y + seat_y, back_z - 0.04), Vec3::new(p.x + hw, p.y + seat_y + 0.88, back_z + 0.02));
    m.cuboid(Vec3::new(p.x - hw - 0.02, p.y + seat_y + 0.88, back_z - 0.06), Vec3::new(p.x + hw + 0.02, p.y + seat_y + 0.98, back_z + 0.04));
    // Подлокотники на точёных стойках.
    for sx in [-1.0f32, 1.0] {
        let x = p.x + sx * (hw - 0.02);
        b.mesh(wood).cuboid(Vec3::new(x - 0.04, p.y + seat_y + 0.22, back_z), Vec3::new(x + 0.04, p.y + seat_y + 0.28, p.z + hd + 0.04));
        b.mesh(wood).lathe(Vec3::new(x, p.y + seat_y, p.z + hd - 0.02), &[(0.025, 0.0), (0.03, 0.1), (0.02, 0.22)], 8);
        b.mesh(Mat::Gold).lathe(Vec3::new(x, p.y + seat_y + 0.28, p.z + hd + 0.01), &[(0.035, 0.0), (0.03, 0.03), (0.0, 0.06)], 8);
    }
    // Позолоченная накладка-орнамент на спинке и кайма сиденья.
    let g = b.mesh(Mat::Gold);
    g.cuboid(Vec3::new(p.x - 0.2, p.y + seat_y + 0.55, back_z + 0.02), Vec3::new(p.x + 0.2, p.y + seat_y + 0.58, back_z + 0.035));
    g.cuboid(Vec3::new(p.x - 0.02, p.y + seat_y + 0.36, back_z + 0.02), Vec3::new(p.x + 0.02, p.y + seat_y + 0.78, back_z + 0.035));
    g.cuboid(Vec3::new(p.x - hw - 0.035, p.y + seat_y - 0.05, p.z + hd + 0.03), Vec3::new(p.x + hw + 0.035, p.y + seat_y - 0.01, p.z + hd + 0.045));
    // Подушка и покров спинки.
    b.mesh(Mat::Rug).cuboid(Vec3::new(p.x - hw + 0.03, p.y + seat_y, p.z - hd + 0.04), Vec3::new(p.x + hw - 0.03, p.y + seat_y + 0.08, p.z + hd));
    b.mesh(Mat::Rug).cuboid(Vec3::new(p.x - 0.26, p.y + seat_y + 0.08, back_z + 0.02), Vec3::new(p.x + 0.26, p.y + seat_y + 0.5, back_z + 0.05));
    // Подножие (на нём стоят ноги сидящего).
    suppedaneum(b, Vec3::new(p.x, p.y, p.z + hd + 0.25));
    kit::hidden(b, Vec3::new(p.x - hw, p.y, back_z - 0.06), Vec3::new(p.x + hw, p.y + seat_y + 1.2, p.z + hd + 0.04));
}

/// Подножие кресла (суппеданий, как на диптихах консулов): рама на бронзовых ножках-
/// «луковках», филёнки, позолоченная кромка и гвоздики по переду, сверху — подушка из той же
/// тканой шерсти с кистями по углам. Верх подушки — `life_client::FOOT_REST` над полом.
fn suppedaneum(b: &mut Builder, c: Vec3) {
    let (hx, hz) = (0.34, 0.19);
    let wood = Mat::Wood;
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let q = c + Vec3::new(sx * (hx - 0.045), 0.0, sz * (hz - 0.045));
        b.mesh(Mat::Bronze).lathe(q, &[(0.0, 0.0), (0.026, 0.0), (0.034, 0.01), (0.03, 0.026), (0.022, 0.033), (0.03, 0.037), (0.0, 0.037)], 12);
    }
    let m = b.mesh(wood);
    // Нижняя обвязка, угловые стойки (выступают), филёнки между ними (утоплены).
    m.cuboid(c + Vec3::new(-hx + 0.01, 0.035, -hz + 0.01), c + Vec3::new(hx - 0.01, 0.05, hz - 0.01));
    m.cuboid(c + Vec3::new(-hx + 0.03, 0.05, -hz + 0.03), c + Vec3::new(hx - 0.03, 0.1, hz - 0.03));
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let q = c + Vec3::new(sx * (hx - 0.035), 0.0, sz * (hz - 0.035));
        m.cuboid(q + Vec3::new(-0.025, 0.035, -0.025), q + Vec3::new(0.025, 0.105, 0.025));
    }
    // Верхняя доска с профилем: шире рамы.
    m.cuboid(c + Vec3::new(-hx, 0.1, -hz), c + Vec3::new(hx, 0.12, hz));
    // Позолоченная кромка по низу доски спереди и с боков, гвоздики по передней филёнке.
    let g = b.mesh(Mat::Gold);
    g.cuboid(c + Vec3::new(-hx - 0.003, 0.101, hz - 0.004), c + Vec3::new(hx + 0.003, 0.108, hz + 0.003));
    for sx in [-1.0f32, 1.0] {
        g.cuboid(c + Vec3::new(sx * hx - 0.003, 0.101, -hz), c + Vec3::new(sx * hx + 0.003, 0.108, hz));
    }
    for k in 0..7 {
        let x = -0.21 + 0.07 * k as f32;
        g.obox(c + Vec3::new(x, 0.075, hz - 0.027), Vec3::new(0.007, 0.007, 0.004), 0.0);
    }
    for sx in [-1.0f32, 1.0] {
        for k in 0..3 {
            let z = -0.08 + 0.08 * k as f32;
            g.obox(c + Vec3::new(sx * (hx - 0.027), 0.075, z), Vec3::new(0.004, 0.007, 0.007), 0.0);
        }
    }
    // Подушка: края 1,2 см, к середине пухлее (верх — FOOT_REST над полом).
    let top = crate::life_client::FOOT_REST;
    let (ax, az) = (hx - 0.02, hz - 0.02);
    let y_at = |u: f32, v: f32| 0.12 + 0.012 + (top - 0.134) * (1.0 - u.powi(4)) * (1.0 - v.powi(4));
    let pos = |u: f32, v: f32| c + Vec3::new(ax * u, y_at(u, v), az * v);
    let mut pm = Mb::default();
    let nseg = 16usize;
    let mut idx = vec![vec![0u32; nseg + 1]; nseg + 1];
    for i in 0..=nseg {
        for j in 0..=nseg {
            let (u, v) = (-1.0 + 2.0 * i as f32 / nseg as f32, -1.0 + 2.0 * j as f32 / nseg as f32);
            let e = 0.01;
            let du = pos((u + e).min(1.0), v) - pos((u - e).max(-1.0), v);
            let dv = pos(u, (v + e).min(1.0)) - pos(u, (v - e).max(-1.0));
            let mut n = dv.cross(du).normalize_or(Vec3::Y);
            if n.y < 0.0 {
                n = -n;
            }
            idx[i][j] = pm.vert(pos(u, v), n, Vec2::new(ax * u, az * v));
        }
    }
    // Обход граней — лицом вверх (сверяем с нормалью треугольника).
    let (p00, p10, p01) = (pos(-1.0, -1.0), pos(-1.0 + 2.0 / nseg as f32, -1.0), pos(-1.0, -1.0 + 2.0 / nseg as f32));
    let up = (p01 - p00).cross(p10 - p00).y > 0.0;
    for i in 0..nseg {
        for j in 0..nseg {
            let (a, bb, cc, d) = (idx[i][j], idx[i + 1][j], idx[i + 1][j + 1], idx[i][j + 1]);
            if up {
                pm.index_tri(a, d, bb);
                pm.index_tri(bb, d, cc);
            } else {
                pm.index_tri(a, bb, d);
                pm.index_tri(bb, cc, d);
            }
        }
    }
    // Бока подушки: от кромки верха вниз до доски, чуть навыпуск.
    let rim: Vec<(f32, f32)> = (0..nseg).map(|i| (-1.0 + 2.0 * i as f32 / nseg as f32, -1.0))
        .chain((0..nseg).map(|j| (1.0, -1.0 + 2.0 * j as f32 / nseg as f32)))
        .chain((0..nseg).map(|i| (1.0 - 2.0 * i as f32 / nseg as f32, 1.0)))
        .chain((0..nseg).map(|j| (-1.0, 1.0 - 2.0 * j as f32 / nseg as f32)))
        .collect();
    let mut side = Vec::new();
    let mut run = 0.0;
    for (k, &(u, v)) in rim.iter().enumerate() {
        let p_top = pos(u, v);
        let side_of = |w: f32| if w.abs() > 0.999 { w.signum() } else { 0.0 };
        let out = Vec3::new(side_of(u), 0.0, side_of(v)).normalize_or(Vec3::Z);
        let p_mid = Vec3::new(p_top.x, c.y + 0.126, p_top.z) + out * 0.005;
        let p_bot = Vec3::new(p_top.x, c.y + 0.1205, p_top.z) - out * 0.002;
        if k > 0 {
            run += (p_top - pos(rim[k - 1].0, rim[k - 1].1)).length();
        }
        let a = pm.vert(p_top, (out + Vec3::Y * 0.5).normalize(), Vec2::new(run, 0.0));
        let bm = pm.vert(p_mid, out, Vec2::new(run, 0.008));
        let cb = pm.vert(p_bot, (out - Vec3::Y * 0.3).normalize(), Vec2::new(run, 0.014));
        side.push((a, bm, cb));
    }
    // Бок лицом наружу: первая грань (у заднего края, наружу −Z) решает обход.
    let (q0, q1) = (pos(rim[0].0, rim[0].1), pos(rim[1].0, rim[1].1));
    let outward = (Vec3::NEG_Y * 0.01).cross(q1 - q0).z < 0.0;
    for k in 0..side.len() {
        let (a0, b0, c0) = side[k];
        let (a1, b1, c1) = side[(k + 1) % side.len()];
        if outward {
            pm.index_tri(a0, b0, a1);
            pm.index_tri(a1, b0, b1);
            pm.index_tri(b0, c0, b1);
            pm.index_tri(b1, c0, c1);
        } else {
            pm.index_tri(a0, a1, b0);
            pm.index_tri(a1, b1, b0);
            pm.index_tri(b0, b1, c0);
            pm.index_tri(b1, c1, c0);
        }
    }
    b.mesh(Mat::Velum).append(pm);
    // Кисти по углам подушки.
    for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let q = c + Vec3::new(sx * (ax + 0.004), 0.083, sz * (az + 0.004));
        b.mesh(Mat::Gold).lathe(q, &[(0.0, 0.0), (0.011, 0.002), (0.009, 0.03), (0.004, 0.036), (0.006, 0.042), (0.0, 0.045)], 8);
    }
}

/// Стяг (вексиллум): древко с перекладиной, квадратное полотнище с бахромой и позолоченный
/// наконечник — знамя части, при котором совершались присяга и суд.
fn vexillum(b: &mut Builder, foot: Vec3) {
    let top = 3.25;
    // Подставка: бронзовая тумба.
    b.mesh(Mat::Bronze).lathe(foot, &[(0.2, 0.0), (0.2, 0.06), (0.12, 0.1), (0.06, 0.3), (0.05, 0.34)], 12);
    b.mesh(Mat::Wood).lathe(foot, &[(0.03, 0.0), (0.028, top)], 8);
    let tip = foot + Vec3::Y * top;
    b.mesh(Mat::Gold).lathe(tip, &[(0.035, 0.0), (0.05, 0.04), (0.03, 0.08), (0.06, 0.16), (0.0, 0.36)], 8);
    let bar = tip - Vec3::Y * 0.25;
    b.mesh(Mat::Wood).beam(bar - Vec3::X * 0.45, bar + Vec3::X * 0.45, 0.018, 0.018, Vec3::Y);
    for s in [-1.0f32, 1.0] {
        b.mesh(Mat::Gold).lathe(bar + Vec3::X * (s * 0.46) - Vec3::Y * 0.02, &[(0.025, 0.0), (0.03, 0.02), (0.0, 0.05)], 6);
    }
    // Полотнище — две стороны, с лёгким изгибом, и бахрома снизу.
    let (w, hgt) = (0.42, 0.85);
    let m = b.mesh(Mat::Banner);
    let n = 4;
    for k in 0..n {
        let (a, c) = (k as f32 / n as f32, (k + 1) as f32 / n as f32);
        let x = |f: f32| bar.x - w + 2.0 * w * f;
        let z = |f: f32| bar.z + 0.035 * (f * PI).sin() - 0.03;
        let (p0, p1) = (Vec3::new(x(a), bar.y - 0.03, z(a)), Vec3::new(x(c), bar.y - 0.03, z(c)));
        let (q0, q1) = (p0 - Vec3::Y * hgt, p1 - Vec3::Y * hgt);
        m.quad([q0, q1, p1, p0], Vec3::Z);
        m.quad([q1, q0, p0, p1], Vec3::NEG_Z);
    }
    let fr = b.mesh(Mat::Gold);
    for k in 0..12 {
        let x = bar.x - w + 0.035 + k as f32 * (2.0 * w - 0.07) / 11.0;
        let z = bar.z + 0.035 * (((x - bar.x + w) / (2.0 * w)) * PI).sin() - 0.03;
        fr.beam(Vec3::new(x, bar.y - 0.03 - hgt, z), Vec3::new(x, bar.y - 0.03 - hgt - 0.07, z), 0.006, 0.006, Vec3::Z);
    }
    kit::hidden(b, foot - Vec3::new(0.2, 0.0, 0.2), foot + Vec3::new(0.2, 1.0, 0.2));
}

/// Стол с инсигниями: покров до пола, раскрытые кодициллы в окладе, свечи.
fn insignia_table(b: &mut Builder, r: Rect) {
    let y = DAIS_H;
    let top = y + 0.82;
    kit::hidden(b, Vec3::new(r.x0, y, r.z0), Vec3::new(r.x1, top - 0.02, r.z1));
    // Покров из той же тканой шерсти, что и завеса: свисает до пола мягкими складками.
    draped_cover(b, r, y, top);
    // Кодициллы: две створки в золотом окладе, стоят наклонно.
    let c = r.center(top);
    let m = b.mesh(Mat::Gold);
    m.obox(c + Vec3::new(-0.12, 0.13, 0.0), Vec3::new(0.11, 0.15, 0.012), 0.0);
    m.obox(c + Vec3::new(0.12, 0.13, 0.0), Vec3::new(0.11, 0.15, 0.012), 0.0);
    b.mesh(Mat::Wood).cuboid(c + Vec3::new(-0.24, 0.0, 0.03), c + Vec3::new(0.24, 0.03, 0.12));
    b.mesh(Mat::Leather).cuboid(c + Vec3::new(-0.23, 0.0, -0.06), c + Vec3::new(0.23, 0.02, 0.03));
    for dx in [-0.42f32, 0.42] {
        let q = c + Vec3::new(dx, 0.0, 0.05);
        b.mesh(Mat::Bronze).lathe(q, &[(0.06, 0.0), (0.06, 0.015), (0.015, 0.03), (0.012, 0.22), (0.04, 0.24), (0.04, 0.26)], 8);
        b.mesh(Mat::Marble).lathe(q + Vec3::Y * 0.26, &[(0.018, 0.0), (0.018, 0.1), (0.0, 0.1)], 8);
        b.mesh(Mat::Coals).lathe(q + Vec3::Y * 0.36, &[(0.0, 0.0), (0.008, 0.01), (0.0, 0.035)], 4);
    }
    b.lamp(c + Vec3::new(0.0, 0.4, 0.0), Color::srgb(1.0, 0.7, 0.4), 1_500.0, 3.5);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hall_floor_has_contact_shadow() {
        let layout = crate::level::city::city_layout();
        let seat = Vec3::new(apse_center().x, DAIS_H, apse_center().z - 1.0);
        let (_, stool) = throne_footprint(seat);
        let mut near = Vec::new();
        for ((mat, _), mb) in &layout.decor {
            if *mat != Mat::HallFloor {
                continue;
            }
            let mesh = mb.clone().build();
            let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { continue };
            let Some(bevy::mesh::VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1) else { panic!("у пола нет второго набора UV") };
            for (p, o) in pos.iter().zip(uv) {
                let q = Vec2::new(p[0], p[2]);
                if (p[1] - DAIS_H).abs() < 0.02 && rect_sdf(q, stool).abs() < 0.05 {
                    near.push(o[1]);
                }
            }
        }
        assert!(!near.is_empty(), "нет вершин пола у подножия");
        let mean = near.iter().sum::<f32>() / near.len() as f32;
        assert!(mean > 0.3, "тень у подножия слабая: {mean}");
    }
}
