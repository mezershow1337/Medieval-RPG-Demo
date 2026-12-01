//! Претория комита в цитадели: покои его семьи и двора и места, где они бывают.
//!
//! Перистильный дом у северной стены цитадели (`public::praetorium_rect`): вокруг двора с
//! портиком — спальня комита, казна сакеллария, покой трибуна, караульня у входа, кухня и
//! покой госпожи с сыном; угловые комнаты без дверей — глухие кладовые. Во дворе — мраморная
//! чаша фонтана, два цветника с розами, стол под западным портиком (там обедают), крест на
//! северной стене портика (утренняя молитва дома с пресвитером). Принимает комит в зале
//! приёмов (`aula.rs`); там у двора свои места на время приёма.
//!
//! Распорядок людей двора — `court.rs`, мебель здесь ставится вокруг их мест.

use super::interior::{self, extras};
use super::kit::{self, Rect, Rng, Side};
use super::*;
use crate::collision::Aabb;
use crate::court::Courtier;
use crate::items::LootTableId as L;
use crate::level::Role;

/// Глубина корпусов вокруг двора, высота стен и число комнат (N, S, W, E) — как строит `public`.
pub(super) const DEPTH: f32 = 6.0;
pub(super) const ROOMS: [usize; 4] = [2, 2, 1, 1];

/// Куда смотрит стоящий лицом в сторону `dir` (как `yaw` жителей).
fn face(dir: Vec3) -> f32 {
    crate::daily_life::yaw_to(Vec3::ZERO, dir)
}

/// Комнаты претории (внутренние грани, как их даёт `public::peristyle`).
#[derive(Clone, Copy, Debug)]
pub struct Rooms {
    /// Двор (внутренние грани корпусов).
    pub court: Rect,
    /// Северный корпус: спальня комита и казна.
    pub bedroom: Rect,
    pub treasury: Rect,
    /// Южный корпус: покой трибуна и караульня (через неё вход с плаца).
    pub tribune: Rect,
    pub guardroom: Rect,
    /// Западный корпус — кухня, восточный — покой госпожи.
    pub kitchen: Rect,
    pub lady: Rect,
}

/// Комнаты претории по тем же правилам, что у `public::peristyle` (проверяет тест).
pub fn rooms() -> Rooms {
    let outer = super::public::praetorium_rect();
    let (ot, it) = (0.7, 0.5);
    let court = outer.inset(DEPTH);
    // Комнаты северного и южного корпусов, выходящие во двор, — между углами двора.
    let half = court.w() / 2.0;
    let ns = |z0: f32, z1: f32| [Rect::new(court.x0, z0, court.x0 + half, z1).inset(it / 2.0), Rect::new(court.x0 + half, z0, court.x1, z1).inset(it / 2.0)];
    let [bedroom, treasury] = ns(outer.z0 + ot, court.z0);
    let [tribune, guardroom] = ns(court.z1, outer.z1 - ot);
    Rooms {
        court,
        bedroom,
        treasury,
        tribune,
        guardroom,
        kitchen: Rect::new(outer.x0 + ot, court.z0, court.x0, court.z1).inset(it / 2.0),
        lady: Rect::new(court.x1, court.z0, outer.x1 - ot, court.z1).inset(it / 2.0),
    }
}

/// Места, где бывают люди двора (их распорядок — `court::day_plan`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Seat {
    /// Утренняя молитва дома: пресвитер перед крестом и молящиеся за ним.
    Altar,
    Prayer(u8),
    /// Северный и южный портики: разговоры.
    PorticoSouthA,
    PorticoSouthB,
    /// Восточный портик: протевон ждёт приёма, препозит смотрит за домом.
    PorticoEast,
    /// У фонтана: госпожа и сын.
    FountainA,
    FountainB,
    /// Где мальчик играет.
    Play,
    /// Стол под западным портиком (0 — во главе, комит) и слуга у стола.
    Table(u8),
    TableServe,
    /// Казна: стол сакеллария.
    TreasuryDesk,
    /// Покой трибуна: стол с донесениями.
    TribuneTable,
    /// Покой госпожи: ткацкий стан.
    Loom,
    /// Кухня: очаг и разговор у стола (препозит и кухарка).
    KitchenHearth,
    KitchenTalkA,
    KitchenTalkB,
    /// Зал приёмов: сакелларий, трибун, препозит у двери, протевон и просители.
    HallTreasurer,
    HallTribune,
    HallUsher,
    HallPetition,
    HallPetitioner(u8),
}

/// Все места (для проверок).
#[cfg(test)]
pub fn all_seats() -> Vec<Seat> {
    use Seat::*;
    let mut v = vec![Altar, PorticoSouthA, PorticoSouthB, PorticoEast, FountainA, FountainB, Play, TableServe, TreasuryDesk, TribuneTable, Loom, KitchenHearth, KitchenTalkA, KitchenTalkB, HallTreasurer, HallTribune, HallUsher, HallPetition];
    v.extend((0..4).map(Prayer));
    v.extend((0..5).map(Table));
    v.extend((0..2).map(HallPetitioner));
    v
}

/// Середина двора — у фонтана.
fn fountain_center() -> Vec3 {
    rooms().court.center(0.0)
}

/// Стол под западным портиком (вдоль Z) и его высота.
fn dining_table() -> Rect {
    let c = rooms().court;
    Rect::new(c.x0 + 1.15, c.cz() - 1.1, c.x0 + 1.95, c.cz() + 1.1)
}
const TABLE_H: f32 = 0.75;
/// Насколько скамеечка позади места за столом (таз сидящего — над ней).
pub const STOOL_BACK: f32 = 0.35;

/// Куда лицом сидит место `k` за столом.
fn stool_dir(k: u8) -> Vec3 {
    match k {
        0 => Vec3::Z,
        1 | 2 => Vec3::NEG_X,
        _ => Vec3::X,
    }
}

/// Ткацкий стан в покое госпожи: где стоит ткачиха.
fn loom_spot() -> Vec3 {
    let r = rooms().lady;
    Vec3::new(r.x1 - 1.3, 0.0, r.z0 + 1.4)
}

/// Очаг кухни.
fn hearth() -> Vec3 {
    let r = rooms().kitchen;
    Vec3::new(r.x0 + 1.5, 0.0, r.z1 - 0.8)
}

/// Стол сакеллария (перед ним — его место).
fn treasury_table() -> Rect {
    let r = rooms().treasury;
    Rect::new(r.cx() - 1.3, r.z0 + 1.05, r.cx() + 0.3, r.z0 + 1.85)
}

/// Стол трибуна.
fn tribune_table() -> Rect {
    let r = rooms().tribune;
    Rect::new(r.x1 - 2.2, r.z1 - 1.0, r.x1 - 0.8, r.z1 - 0.3)
}

/// Место и куда смотреть.
pub fn seat(s: Seat) -> (Vec3, f32) {
    let rm = rooms();
    let c = rm.court;
    let v = |x: f32, z: f32| Vec3::new(x, 0.0, z);
    let fc = fountain_center();
    let t = dining_table();
    match s {
        // Крест — на северной стене портика; пресвитер перед ним лицом к дому.
        Seat::Altar => (v(c.cx() - 2.2, c.z0 + 0.75), face(Vec3::Z)),
        Seat::Prayer(k) => (v(c.cx() - 3.7 + k as f32 * 1.0, c.z0 + 1.95), face(Vec3::NEG_Z)),
        Seat::PorticoSouthA => (v(c.cx() - 2.6, c.z1 - 1.3), face(Vec3::X)),
        Seat::PorticoSouthB => (v(c.cx() - 1.3, c.z1 - 1.3), face(Vec3::NEG_X)),
        Seat::PorticoEast => (v(c.x1 - 1.25, c.cz() - 0.9), face(Vec3::NEG_X)),
        Seat::FountainA => (v(fc.x - 1.3, fc.z), face(Vec3::X)),
        Seat::FountainB => (v(fc.x + 1.3, fc.z), face(Vec3::NEG_X)),
        Seat::Play => (v(c.x1 - 1.4, c.z1 - 1.2), face(Vec3::NEG_X)),
        // Во главе стола — у северного торца; по сторонам — по двое.
        Seat::Table(0) => (v(t.cx(), t.z0 - 0.45), face(Vec3::Z)),
        // 1, 2 — с восточной стороны (ближе ко двору), 3, 4 — с западной.
        Seat::Table(k) => {
            let east = k <= 2;
            let z = if k % 2 == 1 { t.cz() - 0.55 } else { t.cz() + 0.55 };
            let x = if east { t.x1 + 0.4 } else { t.x0 - 0.4 };
            (v(x, z), face(if east { Vec3::NEG_X } else { Vec3::X }))
        }
        Seat::TableServe => (v(t.cx(), t.z1 + 0.6), face(Vec3::NEG_Z)),
        Seat::TreasuryDesk => {
            let d = treasury_table();
            (v(d.cx(), d.z1 + 0.45), face(Vec3::NEG_Z))
        }
        Seat::TribuneTable => {
            let d = tribune_table();
            (v(d.cx(), d.z0 - 0.45), face(Vec3::Z))
        }
        Seat::Loom => (loom_spot(), face(Vec3::X)),
        Seat::KitchenHearth => {
            let h = hearth();
            (v(h.x, h.z - 1.0), face(Vec3::Z))
        }
        Seat::KitchenTalkA => (v(rm.kitchen.x0 + 2.9, rm.kitchen.z0 + 2.2), face(Vec3::Z)),
        Seat::KitchenTalkB => (v(rm.kitchen.x0 + 2.9, rm.kitchen.z0 + 3.5), face(Vec3::NEG_Z)),
        Seat::HallTreasurer | Seat::HallTribune | Seat::HallUsher | Seat::HallPetition | Seat::HallPetitioner(_) => hall_seat(s),
    }
}

/// Места в зале приёмов — от кресла комита и места просителя (`aula.rs`).
fn hall_seat(s: Seat) -> (Vec3, f32) {
    let th = super::aula::throne_seat();
    let p = super::aula::petitioner_spot();
    let h = super::aula::hall_rect();
    let v = |x: f32, z: f32| Vec3::new(x, 0.0, z);
    match s {
        // Справа от трибунала (секретарь — слева): трибун ближе, сакелларий у стены.
        Seat::HallTribune => (v(th.x + 3.2, p.z - 0.7), face(Vec3::NEG_X)),
        Seat::HallTreasurer => (v(th.x + 4.6, p.z - 0.4), face(Vec3::NEG_X)),
        // Препозит — у двери, лицом в зал.
        Seat::HallUsher => (v(h.cx() + 2.0, h.z1 - 2.0), face(Vec3::NEG_Z)),
        // Протевон — за просителем, ждёт своей очереди; другие — дальше.
        Seat::HallPetition => (v(p.x - 1.4, p.z + 1.0), face(Vec3::NEG_Z)),
        Seat::HallPetitioner(k) => (v(p.x + 1.4 - k as f32 * 1.4, p.z + 2.4 + k as f32 * 0.6), face(Vec3::NEG_Z)),
        _ => unreachable!(),
    }
}

/// Где гости претории (пресвитер, протевон, просители) появляются и куда уходят: у ворот
/// цитадели, изнутри.
fn gate_in(k: usize) -> Vec3 {
    let x = super::public::citadel_gate_x();
    Vec3::new(x - 3.0 + k as f32 * 1.2, 0.0, CITADEL.z1 - 3.0)
}

/// Где живёт (стоит дома) каждый из двора, у кого в претории своё место. Комит, хартуларий
/// (секретарь) и щитоносцы — жители самой претории и зала (`public::citadel`, `aula.rs`).
pub fn court_posts() -> Vec<(Courtier, Vec3, f32)> {
    let r = rooms();
    let v = |x: f32, z: f32| Vec3::new(x, 0.0, z);
    vec![
        (Courtier::Wife, v(r.lady.x0 + 2.0, r.lady.z0 + 2.6), face(Vec3::X)),
        (Courtier::Son, v(r.lady.x0 + 2.2, r.lady.z1 - 2.6), face(Vec3::NEG_Z)),
        (Courtier::Sacellarius, v(r.treasury.x0 + 1.0, r.treasury.z1 - 0.9), face(Vec3::NEG_Z)),
        (Courtier::Tribune, v(r.tribune.x0 + 2.0, r.tribune.z0 + 1.0), face(Vec3::Z)),
        (Courtier::Praepositus, v(r.kitchen.x1 - 1.3, r.kitchen.z0 + 1.4), face(Vec3::NEG_X)),
        (Courtier::Cook, v(r.kitchen.x0 + 2.6, r.kitchen.z1 - 2.0), face(Vec3::NEG_X)),
        (Courtier::Presbyter, gate_in(0), face(Vec3::NEG_Z)),
        (Courtier::Protevon, gate_in(2), face(Vec3::NEG_Z)),
        (Courtier::Petitioner(0), gate_in(3), face(Vec3::NEG_Z)),
        (Courtier::Petitioner(1), gate_in(4), face(Vec3::NEG_Z)),
    ]
}

/// Роль жителя для каждого из двора (от неё — фракция, добыча, поведение в драке).
pub fn role_of(c: Courtier) -> Role {
    match c {
        Courtier::Comes => Role::Komes,
        Courtier::Tribune => Role::Officer,
        Courtier::Wife => Role::Housewife,
        Courtier::Son => Role::Child,
        Courtier::Chartularius | Courtier::Sacellarius => Role::Secretary,
        Courtier::Praepositus => Role::Servant,
        Courtier::Presbyter => Role::Priest,
        Courtier::Cook => Role::Cook,
        Courtier::Guard(_) => Role::Guardsman,
        Courtier::Protevon | Courtier::Petitioner(_) => Role::Householder,
    }
}

// ---------------------------------------------------------------------------------------------
// Обстановка
// ---------------------------------------------------------------------------------------------

/// Обставить преторию (стены и портик уже поставил `public::peristyle`) и поселить двор.
pub(super) fn furnish(b: &mut Builder, peri: &super::public::Peri, rng: &mut Rng) {
    let rm = rooms();
    let court = peri.court;
    b.decor([court.x0, 0.0, court.z0], [court.x1, 0.03, court.z1], Mat::Paving);
    // Глухие угловые кладовые (без дверей): амфоры и сундуки на осаду, людей там нет.
    for (side, room) in &peri.rooms {
        let corner = matches!(side, Side::N | Side::S) && (room.cx() < court.x0 || room.cx() > court.x1);
        if corner {
            for k in 0..3 {
                kit::amphora(b, Vec3::new(room.x0 + 0.5 + k as f32 * 0.6, 0.0, room.z0 + 0.5), 1.0, k);
            }
        }
    }
    bedroom(b, rm.bedroom, rng);
    treasury(b, rm.treasury, rng);
    tribune_room(b, rm.tribune, rng);
    guardroom(b, rm.guardroom, rng);
    kitchen(b, rm.kitchen, rng);
    lady_chamber(b, rm.lady, rng);
    courtyard(b, rng);
    for (c, pos, yaw) in court_posts() {
        b.resident(pos, yaw, role_of(c));
    }
}

/// Спальня комита: ложе с покрывалом, ларец, шкаф с бумагами; сам он живёт здесь.
fn bedroom(b: &mut Builder, r: Rect, rng: &mut Rng) {
    let c = r.center(0.0);
    let bed = Rect::new(r.x0 + 0.1, r.z0 + 0.2, r.x0 + 1.5, r.z0 + 2.3);
    interior::bed(b, bed, rng);
    b.loot(L::Wealthy);
    interior::chest(b, Rect::new(r.x1 - 1.1, r.z0 + 0.1, r.x1 - 0.1, r.z0 + 0.7), "Ларец комита");
    interior::rug(b, Rect::new(r.x0 + 1.8, r.z0 + 0.9, r.x1 - 1.3, r.z1 - 1.5), Mat::Rug);
    interior::lampstand(b, Vec3::new(bed.x1 + 0.3, 0.0, bed.z0 + 0.2), true);
    interior::wall_cross(b, Vec3::new(r.x0 + 0.01, 1.9, bed.cz()), Vec3::X);
    extras(b, r, L::Wealthy, &["Шкаф с бумагами"], &[(Role::Komes, c + Vec3::Z * 1.0, c)], rng);
}

/// Казна сакеллария: окованные сундуки, стол с весами и стопками монет, его ложе.
fn treasury(b: &mut Builder, r: Rect, rng: &mut Rng) {
    b.loot(L::Wealthy);
    for k in 0..3 {
        let x = r.x0 + 0.35 + k as f32 * 1.35;
        strongbox(b, Rect::new(x, r.z0 + 0.1, x + 1.1, r.z0 + 0.72));
    }
    let t = treasury_table();
    kit::table(b, t, 0.8);
    interior::stool(b, seat(Seat::TreasuryDesk).0 + Vec3::new(0.0, 0.0, 0.05));
    // Безмен с чашами и стопки монет: золотые солиды и медные фоллисы с «М».
    let top = t.center(0.8);
    let m = b.mesh(Mat::Bronze);
    m.beam(top + Vec3::new(-0.45, 0.0, 0.0), top + Vec3::new(-0.45, 0.42, 0.0), 0.012, 0.012, Vec3::X);
    m.beam(top + Vec3::new(-0.7, 0.42, 0.0), top + Vec3::new(-0.2, 0.42, 0.0), 0.008, 0.008, Vec3::Y);
    for dx in [-0.7, -0.2] {
        m.lathe(top + Vec3::new(dx, 0.18, 0.0), &[(0.0, 0.0), (0.09, 0.01), (0.1, 0.03), (0.0, 0.03)], 10);
        m.beam(top + Vec3::new(dx, 0.21, 0.0), top + Vec3::new(dx, 0.42, 0.0), 0.003, 0.003, Vec3::X);
    }
    for k in 0..5 {
        let q = top + Vec3::new(0.05 + k as f32 * 0.1, 0.0, -0.15 + (k % 2) as f32 * 0.25);
        let n = 3 + k % 4;
        let mat = if k % 2 == 0 { Mat::Gold } else { Mat::Bronze };
        b.mesh(mat).lathe(q, &[(0.0, 0.0), (0.022, 0.0), (0.022, 0.006 * n as f32), (0.0, 0.006 * n as f32)], 10);
    }
    b.mesh(Mat::Leather).lathe(top + Vec3::new(0.6, 0.0, 0.2), &[(0.0, 0.0), (0.09, 0.02), (0.1, 0.1), (0.04, 0.16), (0.06, 0.19), (0.0, 0.19)], 9);
    interior::bed(b, Rect::new(r.x1 - 0.95, r.z1 - 2.3, r.x1 - 0.1, r.z1 - 0.3), rng);
    interior::lampstand(b, Vec3::new(t.x1 + 0.35, 0.0, t.z0 + 0.1), true);
    b.lamp(r.center(2.6), Color::srgb(1.0, 0.72, 0.45), 3_000.0, 6.0);
}

/// Окованный железом сундук казны с замком.
fn strongbox(b: &mut Builder, f: Rect) {
    let c = f.center(0.0);
    let (hx, hz) = (f.w() / 2.0, f.d() / 2.0);
    b.solid([c.x - hx, 0.0, c.z - hz], [c.x + hx, 0.62, c.z + hz], Mat::Wood);
    let m = b.mesh(Mat::Iron);
    for y in [0.08, 0.5] {
        m.cuboid(Vec3::new(c.x - hx - 0.01, y, c.z - hz - 0.01), Vec3::new(c.x + hx + 0.01, y + 0.05, c.z + hz + 0.01));
    }
    for s in [-0.6f32, 0.0, 0.6] {
        let x = c.x + s * hx;
        m.cuboid(Vec3::new(x - 0.03, 0.0, c.z - hz - 0.012), Vec3::new(x + 0.03, 0.63, c.z + hz + 0.012));
    }
    m.cuboid(Vec3::new(c.x - 0.06, 0.34, c.z + hz), Vec3::new(c.x + 0.06, 0.48, c.z + hz + 0.04));
    b.container(c + Vec3::Y * 0.8, "Казна претории");
}

/// Покой трибуна: ложе, стол с донесениями, стойка с копьями.
fn tribune_room(b: &mut Builder, r: Rect, rng: &mut Rng) {
    interior::bed(b, Rect::new(r.x0 + 0.1, r.z1 - 2.2, r.x0 + 1.0, r.z1 - 0.2), rng);
    let t = tribune_table();
    kit::table(b, t, 0.78);
    interior::desk_codex(b, t);
    interior::stool(b, seat(Seat::TribuneTable).0 - Vec3::new(0.0, 0.0, 0.05));
    interior::weapon_rack(b, Rect::new(r.x1 - 0.45, r.z0 + 0.4, r.x1 - 0.05, r.z0 + 2.0), Side::E);
    b.loot(L::Barracks);
    interior::chest(b, Rect::new(r.x0 + 0.1, r.z0 + 0.15, r.x0 + 1.0, r.z0 + 0.7), "Сундук трибуна");
    b.lamp(r.center(2.6), Color::srgb(1.0, 0.72, 0.45), 2_500.0, 6.0);
}

/// Караульня у входа: через неё проходят с плаца во двор; ложе, стойка с копьями, двое щитоносцев.
fn guardroom(b: &mut Builder, r: Rect, rng: &mut Rng) {
    interior::bed(b, Rect::new(r.x0 + 0.1, r.z0 + 0.2, r.x0 + 1.0, r.z0 + 2.2), rng);
    interior::weapon_rack(b, Rect::new(r.x1 - 0.45, r.z0 + 0.4, r.x1 - 0.05, r.z0 + 2.0), Side::E);
    let c = r.center(0.0);
    extras(b, r, L::Barracks, &["Сундук"], &[(Role::Guardsman, c + Vec3::new(-1.2, 0.0, 0.0), c), (Role::Guardsman, c + Vec3::new(1.2, 0.0, 0.0), c)], rng);
}

/// Кухня: очаг с котлом на треноге, стол, полки, амфоры, рыба на шнуре, лежанки кухарки и препозита.
fn kitchen(b: &mut Builder, r: Rect, rng: &mut Rng) {
    let h = hearth();
    kit::hearth(b, h);
    interior::tripod_cauldron(b, h);
    b.invisible.push(Aabb::new(h - Vec3::new(0.55, 0.0, 0.55), h + Vec3::new(0.55, 0.6, 0.55)));
    b.lamp(h + Vec3::Y * 0.7, Color::srgb(1.0, 0.55, 0.25), 3_000.0, 5.0);
    interior::bed(b, Rect::new(r.x0 + 0.05, r.z0 + 0.1, r.x0 + 0.95, r.z0 + 2.0), rng);
    interior::bed(b, Rect::new(r.x0 + 1.15, r.z0 + 0.1, r.x0 + 2.05, r.z0 + 2.0), rng);
    kit::shelf(b, Rect::new(r.x1 - 0.4, r.z0 + 0.2, r.x1 - 0.05, r.z0 + 1.8), 3, rng, Mat::Ceramic);
    let t = Rect::new(r.x0 + 0.3, r.z0 + 3.4, r.x0 + 1.1, r.z0 + 4.6);
    kit::table(b, t, 0.8);
    super::cozy::loaf(b, t.center(0.8) + Vec3::new(0.0, 0.0, -0.25));
    super::cozy::mortarium(b, t.center(0.8) + Vec3::new(0.1, 0.0, 0.25));
    for k in 0..3 {
        kit::amphora(b, Vec3::new(r.x1 - 0.35, 0.0, r.z1 - 2.4 + k as f32 * 0.55), 1.0, k);
    }
    super::cozy::hanging_fish(b, Vec3::new(r.x0 + 0.15, 2.0, r.z0 + 2.4), Vec3::new(r.x0 + 0.15, 2.0, r.z0 + 3.2), 4);
    b.loot(L::Kitchen);
    interior::basket(b, Vec3::new(r.x0 + 0.45, 0.0, r.z1 - 0.45), 0.25, 0.4, Mat::Canvas, Some("Корзина с припасами"));
}

/// Покой госпожи: мозаичный пол, ткацкий стан, корзины с пряжей, её ложе и постель сына,
/// сундук, умывальник, ковёр, светильник.
fn lady_chamber(b: &mut Builder, r: Rect, rng: &mut Rng) {
    b.decor([r.x0, 0.0, r.z0], [r.x1, 0.03, r.z1], Mat::Mosaic);
    let lp = loom_spot();
    kit::loom(b, Vec3::new(lp.x + 0.75, 0.0, lp.z), false);
    for k in 0..3 {
        interior::basket(b, Vec3::new(r.x1 - 0.35, 0.0, lp.z + 1.3 + k as f32 * 0.55), 0.22, 0.32, if k == 0 { Mat::Banner } else { Mat::Cloth }, None);
    }
    let bed = Rect::new(r.x0 + 0.15, r.z1 - 2.3, r.x0 + 1.5, r.z1 - 0.1);
    interior::bed(b, bed, rng);
    b.mesh(Mat::Cloth).cuboid(Vec3::new(bed.x0 + 0.02, 0.66, bed.z0 + 0.6), Vec3::new(bed.x1 - 0.02, 0.69, bed.z1 - 0.02));
    // Постель сына — поменьше, у восточной стены.
    interior::bed(b, Rect::new(r.x1 - 1.0, r.z1 - 1.75, r.x1 - 0.15, r.z1 - 0.1), rng);
    super::cozy::toys(b, Vec3::new(r.x1 - 1.5, 0.0, r.z1 - 0.5), rng);
    b.loot(L::Wealthy);
    interior::chest(b, Rect::new(r.x0 + 1.7, r.z1 - 0.65, r.x0 + 2.6, r.z1 - 0.05), "Сундук госпожи");
    super::cozy::wash_stand(b, Vec3::new(r.x0 + 0.4, 0.0, r.z0 + 0.5), true);
    interior::rug(b, Rect::new(r.x0 + 1.0, r.z0 + 3.0, r.x1 - 1.2, r.z1 - 2.6), Mat::Rug);
    interior::lampstand(b, Vec3::new(bed.x1 + 0.3, 0.0, bed.z0 - 0.2), true);
}

/// Двор: фонтан, два цветника с розами, стол со скамеечками под западным портиком, крест
/// на северной стене портика.
fn courtyard(b: &mut Builder, rng: &mut Rng) {
    let rm = rooms();
    let c = rm.court;
    let fc = fountain_center();
    fountain(b, fc, 0.7);
    for s in [-1.0f32, 1.0] {
        let x = fc.x + s * 2.8;
        flower_bed(b, Rect::new(x - 0.6, fc.z - 0.9, x + 0.6, fc.z + 0.9), rng);
    }
    let t = dining_table();
    kit::table(b, t, TABLE_H);
    interior::table_setting(b, t.inset(0.1), TABLE_H, rng);
    // Скамеечки — позади мест: сидящий стоит ногами у стола, таз над сиденьем.
    for k in 0..5u8 {
        let (p, _) = seat(Seat::Table(k));
        interior::stool(b, p - stool_dir(k) * STOOL_BACK);
    }
    // Крест на стене и лампада перед ним.
    let (ap, _) = seat(Seat::Altar);
    interior::wall_cross(b, Vec3::new(ap.x, 1.9, c.z0 + 0.01), Vec3::Z);
    b.lamp(Vec3::new(ap.x, 2.2, c.z0 + 0.4), Color::srgb(1.0, 0.7, 0.4), 1_200.0, 4.0);
}

/// Мраморная чаша фонтана с бронзовым соском.
fn fountain(b: &mut Builder, p: Vec3, r: f32) {
    b.mesh(Mat::Marble).lathe(p, &[(0.0, 0.0), (r, 0.0), (r, 0.5), (r + 0.12, 0.55), (r + 0.12, 0.62), (r - 0.12, 0.62), (r - 0.12, 0.25)], 16);
    b.mesh(Mat::Water).disc(p + Vec3::Y * 0.48, r - 0.12, 16, true);
    b.mesh(Mat::Marble).lathe(p, &[(0.18, 0.0), (0.14, 0.9), (0.12, 1.0), (0.4, 1.12), (0.44, 1.18), (0.34, 1.2), (0.1, 1.16)], 12);
    b.mesh(Mat::Water).disc(p + Vec3::Y * 1.16, 0.32, 12, true);
    b.mesh(Mat::Bronze).lathe(p + Vec3::Y * 1.16, &[(0.1, 0.0), (0.03, 0.18), (0.06, 0.22), (0.0, 0.3)], 8);
    b.invisible.push(Aabb::new(p - Vec3::new(r + 0.12, 0.0, r + 0.12), p + Vec3::new(r + 0.12, 0.62, r + 0.12)));
}

/// Цветник: бордюр из известняка, земля, низкие кусты и розы.
fn flower_bed(b: &mut Builder, r: Rect, rng: &mut Rng) {
    let m = b.mesh(Mat::Limestone);
    m.cuboid(Vec3::new(r.x0, 0.0, r.z0), Vec3::new(r.x1, 0.22, r.z0 + 0.1));
    m.cuboid(Vec3::new(r.x0, 0.0, r.z1 - 0.1), Vec3::new(r.x1, 0.22, r.z1));
    m.cuboid(Vec3::new(r.x0, 0.0, r.z0 + 0.1), Vec3::new(r.x0 + 0.1, 0.22, r.z1 - 0.1));
    m.cuboid(Vec3::new(r.x1 - 0.1, 0.0, r.z0 + 0.1), Vec3::new(r.x1, 0.22, r.z1 - 0.1));
    b.decor([r.x0 + 0.1, 0.0, r.z0 + 0.1], [r.x1 - 0.1, 0.16, r.z1 - 0.1], Mat::Earth);
    let n = ((r.w() * r.d()) / 0.35).ceil() as usize;
    for _ in 0..n {
        let p = Vec3::new(rng.range(r.x0 + 0.3, r.x1 - 0.3), 0.16, rng.range(r.z0 + 0.3, r.z1 - 0.3));
        if rng.chance(0.45) {
            kit::shrub(b, p, rng.range(0.4, 0.7));
        } else {
            rose(b, p, rng);
        }
    }
    b.invisible.push(Aabb::new(r.min3(0.0), r.max3(0.5)));
}

/// Розовый куст: зелень и цветки.
fn rose(b: &mut Builder, p: Vec3, rng: &mut Rng) {
    let h = rng.range(0.4, 0.65);
    b.mesh(Mat::HerbGreen).lathe(p, &[(0.0, 0.0), (0.12, 0.05), (0.24, h * 0.55), (0.18, h * 0.9), (0.0, h)], 7);
    let petal = if rng.chance(0.6) { Mat::PetalRed } else if rng.chance(0.5) { Mat::PetalPink } else { Mat::PetalWhite };
    for k in 0..6 {
        let a = k as f32 * 1.05 + rng.range(0.0, 0.5);
        let q = p + Vec3::new(a.cos() * 0.17, h * rng.range(0.55, 0.95), a.sin() * 0.17);
        b.mesh(petal).lathe(q, &[(0.0, 0.0), (0.045, 0.02), (0.05, 0.05), (0.0, 0.065)], 6);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Комнаты здесь — те же, что строит `public::peristyle`.
    #[test]
    fn rooms_match_the_peristyle() {
        let mut b = Builder::new();
        let peri = super::super::public::peristyle(&mut b, super::super::public::praetorium_rect(), DEPTH, 4.8, Mat::OpusMixtum, &[], ROOMS, true);
        let rm = rooms();
        let same = |a: &Rect, c: &Rect| (a.x0 - c.x0).abs() < 1e-3 && (a.x1 - c.x1).abs() < 1e-3 && (a.z0 - c.z0).abs() < 1e-3 && (a.z1 - c.z1).abs() < 1e-3;
        for r in [rm.bedroom, rm.treasury, rm.tribune, rm.guardroom, rm.kitchen, rm.lady] {
            assert!(peri.rooms.iter().any(|(_, p)| same(p, &r)), "нет такой комнаты: {r:?}");
        }
        assert!(same(&peri.court, &rm.court));
    }
}
