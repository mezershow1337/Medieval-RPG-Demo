//! Зал приёмов комита (σέκρετον) в цитадели: здесь начальник Херсона судит, принимает
//! прошения и посольства. По образцу позднеримских судебных залов наместников: прямоугольный
//! зал смешанной кладки с апсидой, в апсиде на мраморном трибунале — кресло судьи; рядом —
//! стол под покровом с кодициллами (грамотой о назначении, ср. инсигнии в Notitia Dignitatum),
//! по сторонам — знамёна гарнизона, вдоль стен — скамьи для просителей; у входа — портик.

use super::kit::{self, Op, Rect};
use super::public::column;
use super::*;
use crate::collision::Aabb;
use crate::level::Role;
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
        kit::quoins(b, x + sx * t / 2.0, z + sz * t / 2.0, HALL_H, t);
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

    // --- Полы: мраморные плиты (opus sectile залов претории), кайма тёмного камня;
    // трибунал — мрамор.
    b.decor([inner.x0, 0.0, inner.z0], [inner.x1, 0.03, inner.z1], Mat::Marble);
    let m = b.mesh(Mat::DarkStone);
    for (lo, hi) in [
        ([inner.x0, 0.0, inner.z0], [inner.x1, 0.035, inner.z0 + 0.5]),
        ([inner.x0, 0.0, inner.z1 - 0.5], [inner.x1, 0.035, inner.z1]),
        ([inner.x0, 0.0, inner.z0], [inner.x0 + 0.5, 0.035, inner.z1]),
        ([inner.x1 - 0.5, 0.0, inner.z0], [inner.x1, 0.035, inner.z1]),
    ] {
        m.cuboid(Vec3::from(lo), Vec3::from(hi));
    }
    // Ковровая дорожка от двери к ступеням.
    super::interior::rug(b, Rect::new(cx - 0.9, dais_front() + 1.1, cx + 0.9, inner.z1 - 0.7), Mat::Rug);

    // --- Трибунал: полукруг в апсиде, проход под аркой и передняя часть в зале; две ступени.
    let df = dais_front();
    let marble = Mat::Marble;
    b.mesh(marble).lathe_arc(ac, &[(0.0, DAIS_H), (APSE_R, DAIS_H)], PI, TAU, 16, false);
    // Коробки трибунала (они же пол для ходьбы).
    let steps_r = [(3.0, 1.2), (2.65, 1.9), (2.0, 2.5), (1.1, 2.9)];
    for (hw, back) in steps_r {
        b.solid([cx - hw, 0.0, ac.z - back], [cx + hw, DAIS_H, ac.z], marble);
    }
    b.solid([cx - 2.9, 0.0, ac.z], [cx + 2.9, DAIS_H, h.z0 + t], marble);
    b.solid([cx - 3.6, 0.0, h.z0 + t], [cx + 3.6, DAIS_H, df], marble);
    // Две ступени по 13 см с проступью в клетку сетки (0,5 м).
    let step = crate::daily_life::CELL;
    b.solid([cx - 2.4, 0.0, df], [cx + 2.4, DAIS_H * 2.0 / 3.0, df + step], marble);
    b.solid([cx - 2.4, 0.0, df + step], [cx + 2.4, DAIS_H / 3.0, df + 2.0 * step], marble);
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
    throne(b, Vec3::new(ac.x, DAIS_H, ac.z - 1.0));
    // Завеса (вела) по стене апсиды за креслом: шерсть, крашенная мареной, на бронзовом пруте.
    let rod_y = 3.4;
    let curtain: Vec<Vec3> = (0..=10).map(|k| {
        let a = PI + 0.35 + (PI - 0.7) * k as f32 / 10.0;
        ac + Vec3::new(a.cos() * (APSE_R - 0.12), rod_y, a.sin() * (APSE_R - 0.12))
    }).collect();
    b.mesh(Mat::Bronze).beam_path(&curtain, 0.018, 0.018, Vec3::Y);
    for w in curtain.windows(2) {
        let (p, q) = (w[0], w[1]);
        let mid = (p + q) / 2.0;
        let n = Vec3::new(ac.x - mid.x, 0.0, ac.z - mid.z).normalize() * 0.06;
        // Складки: середина пролёта чуть отступает от стены.
        let top = [p, mid + n, q];
        let m = b.mesh(Mat::Rug);
        for k in 0..2 {
            let (a, c) = (top[k], top[k + 1]);
            let (a0, c0) = (Vec3::new(a.x, DAIS_H + 0.02, a.z), Vec3::new(c.x, DAIS_H + 0.02, c.z));
            m.quad([a0, c0, c, a], Vec3::new(ac.x - (a.x + c.x) / 2.0, 0.0, ac.z - (a.z + c.z) / 2.0));
        }
    }
    // Знамёна гарнизона по сторонам трибунала.
    for s in [-1.0f32, 1.0] {
        vexillum(b, Vec3::new(cx + s * 1.25, DAIS_H, ac.z - 2.3));
    }
    // Стол с кодициллами под красным покровом и подсвечниками — справа от кресла.
    insignia_table(b, Rect::new(cx + 1.2, ac.z - 1.3, cx + 2.2, ac.z - 0.6));
    // Конторка секретаря у края трибунала.
    let (desk, _) = secretary_desk();
    super::interior::desk_codex(b, Rect::new(desk.x + 0.4, desk.z - 0.55, desk.x + 1.0, desk.z + 0.55));
    b.loot(crate::items::LootTableId::Library);
    super::interior::chest(b, Rect::new(inner.x0 + 0.25, df - 0.05, inner.x0 + 0.85, df + 0.95), "Ларь с прошениями");

    // --- Скамьи просителей вдоль стен, светильники, поликандила.
    for x in [inner.x0 + 0.6, inner.x1 - 0.6] {
        for k in 0..2 {
            let z0 = df + 2.0 + k as f32 * 3.6;
            kit::bench(b, Rect::new(x - 0.22, z0, x + 0.22, z0 + 2.8));
        }
    }
    for s in [-1.0f32, 1.0] {
        super::interior::lampstand(b, Vec3::new(cx + s * 3.0, 0.0, df + 1.3), true);
    }
    super::interior::lampstand(b, Vec3::new(cx - 1.8, DAIS_H, ac.z - 1.0), false);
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
    let fz = p.z + hd + 0.25;
    b.mesh(wood).cuboid(Vec3::new(p.x - 0.32, p.y, fz - 0.17), Vec3::new(p.x + 0.32, p.y + 0.12, fz + 0.17));
    b.mesh(Mat::Gold).cuboid(Vec3::new(p.x - 0.33, p.y + 0.09, fz + 0.17), Vec3::new(p.x + 0.33, p.y + 0.115, fz + 0.18));
    kit::hidden(b, Vec3::new(p.x - hw, p.y, back_z - 0.06), Vec3::new(p.x + hw, p.y + seat_y + 1.2, p.z + hd + 0.04));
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
    b.solid([r.x0, y, r.z0], [r.x1, top - 0.02, r.z1], Mat::Rug);
    // Покров свисает и ложится складками у пола.
    let m = b.mesh(Mat::Rug);
    m.cuboid(Vec3::new(r.x0 - 0.03, top - 0.02, r.z0 - 0.03), Vec3::new(r.x1 + 0.03, top, r.z1 + 0.03));
    let gold = b.mesh(Mat::Gold);
    gold.cuboid(Vec3::new(r.x0 - 0.035, top - 0.16, r.z1 + 0.025), Vec3::new(r.x1 + 0.035, top - 0.12, r.z1 + 0.04));
    gold.cuboid(Vec3::new(r.x0 - 0.035, y + 0.05, r.z1 + 0.025), Vec3::new(r.x1 + 0.035, y + 0.09, r.z1 + 0.04));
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
