//! Уровни: общий сборщик (коробки-коллизии, декоративные меши, свет), выбор уровня и его показ.
//!
//! Оси: X, Z — горизонталь, Y — вверх. 1 единица = 1 метр.
//! Уровень по умолчанию — Херсонес около 510 г. (`city`). Старый готический замок (`castle`)
//! включается переменной окружения `MEDIEVAL_LEVEL=castle` (одинаково на сервере и у клиентов).
//!
//! Коллизии — простые коробки (AABB) плюс карта высот холмов. Сложные декоративные детали
//! (арки, своды, крыши, колонны) рисуются отдельными мешами и в физике не участвуют.

// Построение геометрии естественно принимает много чисел (границы, высоты, толщины).
#![allow(clippy::too_many_arguments)]

pub mod audit;
mod castle;
mod city;
mod clusters;
pub mod cover;
/// Городская библиотека: план, пюпитры с книгами, служащие (для клиента и распорядка).
pub(crate) use city::library;
/// Претория комита: комнаты и места двора (для распорядка и разговоров).
pub(crate) use city::palace;
mod geom;
pub mod places;
mod spawns;
pub mod mountains;
pub use terrain::{CITY_RING, WORLD_HALF};
mod terrain;
pub mod roads;
pub mod shadow_tiles;
#[cfg(test)]
mod view_census;
#[cfg(test)]
mod zfight;

pub use places::*;
/// Полуширина главной улицы Херсона.
pub const MAIN_STREET_HALF: f32 = city::MAIN_HALF;
/// Виноградник клера и давильня (точки для `vineyard_client`).
pub(crate) use city::outside::vineyard;
pub(crate) use city::outside::{kleros_floor, kleros_yard};
pub use spawns::{SpawnChoice, pick_spawn, spawn_spot, spawn_spots};
pub use terrain::{PORT_SHIFT, SHORE_Y, WATER_Y, city_distance as city_wall_distance, fbm, ground_y, height_at, height_lod, inside_city, mesh_y, plain_y};

/// Расстояние от точки до ближайшей загородной дороги (для травы и т. п.).
pub fn road_distance(x: f32, z: f32) -> f32 {
    city::outside::road_distance_at(Vec2::new(x, z))
}

/// Голая земля без травы: кострища и натоптанные тропы рудника, площадка порта под обрывом.
pub fn bare_ground(x: f32, z: f32) -> bool {
    city::outside::mines::bare_ground(Vec2::new(x, z)) || terrain::port_ground(x, z) || city::outside::vineyard::bare(Vec2::new(x, z))
}

use crate::collision::{Aabb, HeightField, LevelColliders};
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
pub use geom::MeshBuilder;
use geom::{WallFrame, arch_height};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Mat {
    Grass,
    Cobble,
    /// Светлая тёсаная кладка.
    Stone,
    /// Тёмная кладка (башни, собор).
    DarkStone,
    /// Каменные плиты пола.
    Floor,
    Wood,
    Banner,
    Gold,
    /// Резной камень: колонны, обрамления, нервюры.
    Trim,
    /// Сланцевая черепица.
    Roof,
    Iron,
    /// Тлеющие угли горна.
    Coals,
    Water,
    /// Известняковые плиты мостовой.
    Paving,
    Leaves,
    // ---- Херсонес ----
    /// Местный известняк, крупные тёсаные блоки (крепостные стены, общественные здания).
    Limestone,
    /// Бутовая кладка жилых домов.
    Rubble,
    /// Побелённая штукатурка.
    Plaster,
    /// Керамическая черепица (тегулы и калиптеры).
    Tile,
    /// Плинфа (тонкий кирпич): печи, своды терм.
    Brick,
    /// Смешанная кладка: камень с поясами плинфы.
    OpusMixtum,
    /// Проконнесский мрамор: колонны, капители, алтарная преграда.
    Marble,
    /// Мозаичный пол.
    Mosaic,
    /// Утоптанная земля со щебнем: улицы, дворы.
    Earth,
    /// Рельеф за стенами: сухая трава, почва, известняковые выходы.
    Terrain,
    /// Розовая гидравлическая штукатурка с толчёной керамикой (цемянка): цистерны, бассейны.
    Signinum,
    /// Небелёный лён: навесы, паруса.
    Canvas,
    /// Войлок кочевых юрт.
    Felt,
    /// Шерсть, крашенная мареной: ковры, покрывала.
    Rug,
    /// Шерсть, крашенная вайдой: покрывала, занавеси.
    Cloth,
    /// Соломенная/камышовая кровля.
    Thatch,
    /// Обожжённая глина: амфоры, пифосы, горшки.
    Ceramic,
    Bronze,
    /// Хвоя можжевельника, кипариса, сосны.
    Conifer,
    HerbGreen,
    HerbSilver,
    PetalYellow,
    PetalPurple,
    PetalWhite,
    PetalRed,
    /// Розовые лепестки: прежние «шарики» шиповника и чабреца; теперь травы — модели (запас).
    #[allow(dead_code)]
    PetalPink,
    /// Дублёная кожа: обувь, ремни, мехи.
    Leather,
    /// Хлебная корка, лепёшки.
    Bread,
    /// Зеленоватое стекло: кубки, лампады, флаконы.
    Glass,
    /// Штукатурка, расписанная красной охрой: цоколь горницы, полосы.
    Ochre,
    /// Дикий камень: уступ рудника, стены штольни, каменоломня.
    Bedrock,
    /// Бурый железняк: ржаво-бурая рудная порода, куски руды.
    Limonite,
    /// Земля угольной площадки: чёрная от сажи и угольной мелочи.
    Soot,
    /// Береговой песок с галькой и ракушкой.
    Shingle,
    /// Круглый лес (окорённые брёвна крепи, срубов, воротов): волокна вдоль бревна по развёртке,
    /// на торцах — годичные кольца.
    Timber,
    /// Пергамент: листы книг, свитки, выделанные кожи.
    Parchment,
    /// Плетёнка из лозы: корзины, плетни, верши.
    Wicker,
    /// Свежая известковая побелка: фасады домов побогаче.
    Limewash,
    /// Побелка, подкрашенная жёлтой охрой.
    PlasterOchre,
    /// Побелка с толчёной керамикой: тёплая розоватая.
    PlasterRose,
    /// Створки крепостных ворот: дубовые доски с коваными гвоздями (своя текстура из Blender).
    GateOak,
    /// Пол парадного зала: крупные плиты проконнесского мрамора вперевязку, со швами.
    HallFloor,
    /// Завеса из шерсти, крашенной мареной, с вытканными медальонами (апсида зала комита).
    Velum,
    /// Мешковина из пеньки: мешки с зерном, тюки.
    Sacking,
    /// Живопись иконы: картина по UV 0..1 на доске (слой фото «icon»).
    Icon,
    /// Верёвка, бечёвка, шнур, леска: пенька. Без сдвига против мерцания (у ткани он до 1,8 см и
    /// раздувал тонкую верёвку в жердь).
    Rope,
    /// Вскопанная огородная земля: темнее и рыхлее утоптанной дворовой.
    Tilled,
    /// Свинец: скобы на треснувших пифосах, пломбы. Тусклый серый, не чёрное железо.
    Lead,
}

impl Mat {
    /// Оштукатуренная стена (любого тона): у неё гладкий цоколь, расписная панель, а на стройке
    /// до отделки она ещё бутовая.
    pub fn plastered(self) -> bool {
        matches!(self, Mat::Plaster | Mat::Limewash | Mat::PlasterOchre | Mat::PlasterRose)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub aabb: Aabb,
    pub mat: Mat,
    pub solid: bool,
    /// Вариант текстуры (см. [`Builder::variant`]).
    pub variant: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct Torch {
    /// Положение пламени.
    pub pos: Vec3,
    /// Направление от стены (куда смотрит факел). Ноль — факел на столбе.
    pub out: Vec3,
    /// Костёр, а не факел: радиус огня (м), 0 — факел. Костёр горит без держателя,
    /// несколькими языками разной высоты (см. [`crate::graphics::spawn_fire`]).
    pub fire: f32,
}

/// Дополнительный источник света (люстры, горн).
#[derive(Clone, Copy, Debug)]
pub struct Lamp {
    pub pos: Vec3,
    pub color: Color,
    pub intensity: f32,
    pub range: f32,
}

/// Растение или камень-модель (src/vegetation.rs): деревья, кусты, фотосканы камней.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PlantKind {
    /// Сосна крымская.
    Pine,
    /// Дуб пушистый.
    Oak,
    /// Можжевельник высокий.
    Juniper,
    /// Кипарис.
    Cypress,
    /// Смоковница (инжир).
    Fig,
    /// Куст шибляка (шиповник, боярышник, держидерево).
    Shrub,
    /// Стройная коническая сосна в бору (ярусы ветвей, хвоя до земли).
    Fir,
    /// Глыба известняка (фотоскан).
    Rock,
    /// Лекарственная трава из `models/vegetation/herbs.glb` (tools/vegetation/blender_herbs.py):
    /// вид — `variant / 2` по таблице [`HERBS`], вариант модели — `variant % 2`.
    Herb,
    /// Виноградная лоза на колу. `variant`: биты 0–1 — модель, бит 2 — сорт (0 — чёрный,
    /// 1 — белый), биты 8–15 — ряд в очереди сбора (255 — не на клере), 16–23 — лоза в ряду,
    /// 24–31 — лоз в ряду (см. `vineyard_client`).
    Vine,
}

/// Виды трав в `herbs.glb` (порядок — как SPECIES в blender_herbs.py) и высота модели, м.
pub const HERBS: &[(&str, f32)] = &[
    ("salvia", 0.55),
    ("thymus", 0.14),
    ("hypericum", 0.65),
    ("hyoscyamus", 0.6),
    ("artemisia", 0.8),
    ("achillea", 0.5),
    ("plantago", 0.3),
    ("rosa", 1.5),
    ("malva", 0.8),
    ("papaver", 0.5),
    ("mentha", 0.45),
    ("rubia", 0.5),
    ("isatis", 0.95),
    ("symphytum", 0.8),
    ("inula", 1.6),
];

/// Номер вида травы в [`HERBS`].
pub fn herb_index(name: &str) -> Option<usize> {
    HERBS.iter().position(|(n, _)| *n == name)
}

/// Где стоит растение: основание, высота (м), поворот и номер варианта модели.
#[derive(Clone, Copy, Debug)]
pub struct Plant {
    pub kind: PlantKind,
    pub pos: Vec3,
    pub height: f32,
    pub yaw: f32,
    pub variant: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GlassKind {
    Lancet,
    Rose,
}

/// Витраж: плоский многоугольник с UV 0..1, виден с обеих сторон.
#[derive(Clone, Debug)]
pub struct GlassPane {
    pub kind: GlassKind,
    pub pts: Vec<Vec3>,
    pub uvs: Vec<Vec2>,
    pub normal: Vec3,
}

/// Дверь в проёме стены. Номер двери — её индекс в [`Layout::doors`] (одинаков у сервера и клиентов,
/// потому что уровень строится одинаково).
#[derive(Clone, Copy, Debug)]
pub struct DoorSpec {
    /// Середина порога (по толщине стены).
    pub center: Vec3,
    /// Стена идёт вдоль X (иначе — вдоль Z).
    pub along_x: bool,
    pub width: f32,
    pub height: f32,
    /// Толщина стены: створка открывается внутрь проёма и прижимается к откосу.
    pub wall_t: f32,
    /// Двустворчатая (ворота, ставни лавки).
    pub double: bool,
    /// Открыта при запуске сервера.
    pub open: bool,
    /// Крепостные ворота (тяжёлые створки с засовом, на ночь запираются; см. `gates.rs`).
    pub gate: Option<GateSpec>,
    /// Створки распахиваются в другую сторону (−«поперёк»): по ту сторону стол, лавка или
    /// стена, к которым распахнутая створка прижала бы проход. Ставит [`fit_door_swings`].
    pub flip: bool,
}

/// Крепостные ворота в арке: две тяжёлые створки под дубовой перемычкой (над ней — глухой
/// тимпан до свода), распахиваются внутрь крепости; закрытые заперты брусом-засовом.
#[derive(Clone, Copy, Debug)]
pub struct GateSpec {
    /// Поперёк стены — внутрь крепости: туда распахиваются створки и там засов.
    pub inward: Vec3,
    /// Запираются на ночь (ворота цитадели, см. `gates.rs`); иначе всегда открыты.
    pub curfew: bool,
}

/// Толщина досок створки ворот, глубина поперечин с изнанки и ширина дубовой колоды у откоса
/// (на ней петли: распахнутая створка ложится к колоде поперечинами).
pub const GATE_PLANK: f32 = 0.1;
pub const GATE_LEDGE: f32 = 0.07;
pub const GATE_POST: f32 = 0.14;
/// Засов ворот: высота над порогом и отступ середины бруса от изнанки досок.
pub const GATE_BAR_Y: f32 = 1.25;
pub const GATE_BAR_OUT: f32 = 0.16;

/// Где стоит одна створка: петля, куда смотрит закрытая (от петли к середине проёма) и
/// распахнутая, ширина.
#[derive(Clone, Copy, Debug)]
pub struct LeafPose {
    pub hinge: Vec3,
    pub closed: Vec3,
    pub open: Vec3,
    pub width: f32,
}

impl DoorSpec {
    /// Ось вдоль стены и поперёк неё.
    pub fn axes(&self) -> (Vec3, Vec3) {
        if self.along_x { (Vec3::X, Vec3::Z) } else { (Vec3::Z, Vec3::X) }
    }

    /// Куда распахиваются створки: у ворот — внутрь крепости, у дверей — по оси «поперёк»
    /// (или против неё, если там мешает мебель, см. [`fit_door_swings`]).
    pub fn swing(&self) -> Vec3 {
        self.gate.map_or(if self.flip { -self.axes().1 } else { self.axes().1 }, |g| g.inward)
    }

    /// Створки проёма (одна или две).
    pub fn leaves(&self) -> impl Iterator<Item = LeafPose> + '_ {
        let (along, _) = self.axes();
        let sides: &[f32] = if self.double { &[-1.0, 1.0] } else { &[-1.0] };
        sides.iter().map(move |&side| {
            let (inset, width) = match self.gate {
                // Петли — на дубовой колоде у откоса, створка — от колоды до середины.
                // Створки сходятся встык: в щель посередине не светит солнце.
                Some(_) => (GATE_POST, self.width / 2.0 - GATE_POST - 0.002),
                None => (0.0, self.width * if self.double { 0.5 } else { 1.0 } - 0.02),
            };
            LeafPose { hinge: self.center + along * side * (self.width / 2.0 - inset), closed: -along * side, open: self.swing(), width }
        })
    }

    /// Коробка закрытой створки (по середине толщины стены). У ворот — вместе с поперечинами
    /// и засовом с изнанки.
    pub fn closed_box(&self) -> Aabb {
        let (along, _) = self.axes();
        let half = along * self.width / 2.0;
        let (a, b) = match self.gate {
            Some(g) => (self.center - g.inward * (GATE_PLANK / 2.0 + 0.03), self.center + g.inward * (GATE_PLANK / 2.0 + GATE_BAR_OUT + 0.1)),
            None => {
                let (_, across) = self.axes();
                (self.center - across * 0.07, self.center + across * 0.07)
            }
        };
        let lo = (a - half).min(b + half).min(a + half).min(b - half);
        let hi = (a - half).max(b + half).max(a + half).max(b - half);
        Aabb::new(lo, hi + Vec3::Y * self.height)
    }

    /// Коробки распахнутых створок (створка встаёт поперёк стены у петли).
    pub fn open_boxes(&self) -> Vec<Aabb> {
        self.leaves()
            .map(|l| {
                // У ворот поперечины смотрят к откосу (створка распахнута внутрь).
                let (back, front) = match self.gate {
                    Some(_) => (GATE_PLANK / 2.0 + GATE_LEDGE, GATE_PLANK / 2.0 + 0.02),
                    None => (0.07, 0.07),
                };
                let side = -l.closed; // от середины проёма к откосу
                let a = l.hinge + side * back - l.open * 0.04;
                let b = l.hinge - side * front + l.open * l.width;
                Aabb::new(a.min(b).with_y(self.center.y), a.max(b).with_y(self.center.y + self.height))
            })
            .collect()
    }
}

/// Сундук, шкаф или корзина, которые можно обыскать (содержимое бросает сервер).
#[derive(Clone, Copy, Debug)]
pub struct ContainerSpec {
    pub pos: Vec3,
    pub name: &'static str,
    pub table: crate::items::LootTableId,
    /// Стоит в жилом доме (номер в [`Layout::houses`]). Саму кражу из сундука ведёт
    /// `loot_server::ContainerTaken`, номер дома читают проверки.
    #[cfg_attr(not(test), allow(dead_code))]
    pub house: Option<u32>,
}

/// Жилой дом горожан: границы участка (с двором) и кто в нём живёт.
#[derive(Clone, Debug)]
#[allow(dead_code)] // имя и жильцов читают кражи и подсказки
pub struct HouseSpec {
    /// «Дом гончара · Термы».
    pub name: String,
    pub min: Vec3,
    pub max: Vec3,
    /// Жители дома: номера в [`Layout::residents`].
    pub residents: std::ops::Range<u32>,
}

impl HouseSpec {
    pub fn contains(&self, p: Vec3) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.z >= self.min.z && p.z <= self.max.z && p.y > self.min.y - 1.0 && p.y < self.max.y
    }
}

/// Лавка в первом этаже дома (комната с широким проёмом на улицу): где каменный прилавок,
/// где встаёт продавец и какие ставни запирают её на ночь. Продавцов ставит торговля
/// (`shops.rs`, `trade_server.rs`), ставни закрывает `shop_hours.rs`.
#[derive(Clone, Copy, Debug)]
pub struct ShopSpec {
    /// Пол комнаты лавки (без стен).
    pub room_min: Vec3,
    pub room_max: Vec3,
    /// Каменный прилавок: низ и верх коробки (верх — столешница).
    pub counter_min: Vec3,
    pub counter_max: Vec3,
    /// Куда смотрит прилавок — к двери на улицу (единичный, по оси X или Z).
    pub facing: Vec3,
    /// Где стоит продавец: на полу за прилавком.
    pub seller: Vec3,
    /// Свободные под товар части столешницы (низ — по верху прилавка): безмен и вмазанные
    /// в стойку корчмы долии остаются в стороне.
    pub goods: [Option<(Vec3, Vec3)>; 2],
    /// Номер двустворчатой двери-ставней в [`Layout::doors`].
    pub door: Option<u32>,
    /// Особая лавка (аптека, книжная, корчма) или обычная.
    pub kind: ShopKind,
}

impl ShopSpec {
    /// Внутри ли точка комнаты лавки (по полу, с запасом `pad`).
    pub fn contains(&self, p: Vec3, pad: f32) -> bool {
        p.x >= self.room_min.x - pad && p.x <= self.room_max.x + pad && p.z >= self.room_min.z - pad && p.z <= self.room_max.z + pad && p.y > self.room_min.y - 1.0 && p.y < self.room_min.y + 3.0
    }
}

/// Что за лавка (см. `level::city::houses::Shop`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShopKind {
    Common,
    Apothecary,
    Bookseller,
    Tavern,
}

/// Вещь хозяев дома: лежит на столе, полке, сундуке или на полу. Сервер выкладывает её
/// настоящим предметом (`GroundItem` с хозяином), её можно взять, переставить и украсть.
#[derive(Clone, Copy, Debug)]
pub struct HouseItemSpec {
    /// Точка опоры: середина низа предмета.
    pub pos: Vec3,
    pub yaw: f32,
    /// Имя вида предмета (как в `ITEM_BASES`).
    pub item: &'static str,
    pub count: u16,
    /// Номер дома в [`Layout::houses`].
    pub house: u32,
}

/// Кто живёт или работает в помещении (рисуется клиентом, стоит на месте).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Householder,
    Housewife,
    Servant,
    Child,
    Weaver,
    Cook,
    Craftsman,
    Shopkeeper,
    Priest,
    Monk,
    Physician,
    Patient,
    Scholar,
    Student,
    Soldier,
    Officer,
    Bather,
    Sailor,
    Noble,
    Farmer,
    /// Комит — начальник Херсона: гарнизон, суд, сборы (живёт в претории, судит в зале приёмов).
    Komes,
    /// Щитоносец из личной стражи комита (ходит за ним, стоит у зала приёмов).
    Guardsman,
    /// Секретарь комита: пишет прошения и приговоры на приёме.
    Secretary,
}

#[derive(Clone, Copy, Debug)]
pub struct Resident {
    pub pos: Vec3,
    pub yaw: f32,
    pub role: Role,
}

impl Resident {
    /// Тело — невидимая коробка, чтобы сквозь жителя не ходили (номер тела = номер жителя).
    pub fn body(&self) -> Aabb {
        Aabb::new(self.pos - Vec3::new(0.25, 0.0, 0.25), self.pos + Vec3::new(0.25, 1.75, 0.25))
    }
}

/// Ложе: середина постели (на высоте покрывала) и ось вдоль ложа (от ног к изголовью).
#[derive(Clone, Copy, Debug)]
pub struct Bed {
    pub pos: Vec3,
    pub along: Vec3,
}

/// Модель обстановки из `assets/models/props/<model>.glb` (сделана в Blender,
/// `tools/models/build_props.py`): низ модели в `pos`, её ось +X смотрит по `along`,
/// размеры модели умножаются на `scale` (x — вдоль, z — поперёк). Коллизии — отдельно.
#[derive(Clone, Copy, Debug)]
pub struct PropSpec {
    pub model: &'static str,
    pub pos: Vec3,
    pub along: Vec3,
    pub scale: Vec3,
}

#[derive(Clone)]
pub struct Layout {
    /// Постели (на них жители спят ночью, больные лежат в ксеноне).
    pub beds: Vec<Bed>,
    /// Модели обстановки (рисует клиент, см. [`spawn_level_props`]).
    pub props: Vec<PropSpec>,
    pub doors: Vec<DoorSpec>,
    pub containers: Vec<ContainerSpec>,
    pub residents: Vec<Resident>,
    pub blocks: Vec<Block>,
    pub torches: Vec<Torch>,
    pub lamps: Vec<Lamp>,
    pub glass: Vec<GlassPane>,
    /// Окна с деревянной решёткой (проём по середине толщины стены): ночью некоторые светятся.
    pub windows: Vec<Aabb>,
    /// Декоративная геометрия по материалам и участкам карты (без коллизий).
    pub decor: HashMap<(Mat, Chunk), MeshBuilder>,
    /// Невидимые преграды (стёкла окон и т. п.).
    pub invisible: Vec<Aabb>,
    /// Плиты-коллизии по скатам крыш, куполов и навесов (см. [`Builder::roof`]) и материал кровли
    /// (для звука шагов): по крыше можно ходить, сквозь неё не пройти. Не рисуются.
    pub roofs: Vec<Block>,
    /// Карта высот земли (если есть) и уровень воды.
    pub ground: Option<HeightField>,
    pub water_y: Option<f32>,
    /// Очаги (для варки отваров).
    #[allow(dead_code)] // читает `places::hearths` для алхимии
    pub hearths: Vec<Vec3>,
    /// Кузнечные и сыродутные горны (для кузнечного дела).
    pub forges: Vec<ForgeSpec>,
    /// Деревья, кусты и камни-модели (рисует клиент, коллизии — в `invisible`).
    pub plants: Vec<Plant>,
    /// Усадьбы, которые можно купить или снять (пустующие и построенные на стройках).
    pub estates: Vec<EstateSpec>,
    /// Переключаемая геометрия: стадии строек и обстановка комнат купленных домов.
    pub switches: Vec<SwitchGroup>,
    /// Жилые дома горожан и вещи в них.
    pub houses: Vec<HouseSpec>,
    pub house_items: Vec<HouseItemSpec>,
    /// Лавки в первых этажах домов (по порядку постройки).
    pub shops: Vec<ShopSpec>,
}

/// Чем обставить комнату купленного дома.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum FurnishKind {
    Living,
    Bedroom,
    Kitchen,
    Storeroom,
    Weaving,
    Workshop,
    /// Горница наверху: ложа и сундуки.
    Loft,
}

impl FurnishKind {
    pub fn name(self) -> &'static str {
        match self {
            FurnishKind::Living => "Горница-триклиний",
            FurnishKind::Bedroom => "Спальня",
            FurnishKind::Kitchen => "Кухня с очагом",
            FurnishKind::Storeroom => "Кладовая",
            FurnishKind::Weaving => "Ткацкая",
            FurnishKind::Workshop => "Мастерская",
            FurnishKind::Loft => "Верхняя спальня",
        }
    }
    /// Что делают мастера: стол, ложа, очаг, полки…
    pub fn what(self) -> &'static str {
        match self {
            FurnishKind::Living => "стол, скамьи, кресло хозяина, шкаф, ковёр",
            FurnishKind::Bedroom => "ложа с тюфяками, сундук, светильник",
            FurnishKind::Kitchen => "очаг с котлом, полки с посудой, ручная мельница",
            FurnishKind::Storeroom => "пифосы, амфоры, мешки, полки",
            FurnishKind::Weaving => "вертикальный ткацкий стан, корзины с пряжей",
            FurnishKind::Workshop => "верстак с инструментом",
            FurnishKind::Loft => "ложа, сундуки, светильник",
        }
    }
    /// Плотник, гончар, ткач — работа и материалы, доли (поденщик получал ~240 долей в день).
    pub fn price(self) -> u32 {
        match self {
            FurnishKind::Living => 2400,
            FurnishKind::Bedroom => 1800,
            FurnishKind::Kitchen => 2000,
            FurnishKind::Storeroom => 1200,
            FurnishKind::Weaving => 2600,
            FurnishKind::Workshop => 2200,
            FurnishKind::Loft => 2000,
        }
    }
    /// Сколько игровых недель делают.
    pub fn weeks(self) -> u32 {
        match self {
            FurnishKind::Storeroom => 1,
            _ => 2,
        }
    }
}

/// Комната усадьбы, которую можно обставить.
#[derive(Clone, Debug)]
pub struct EstateRoom {
    pub min: Vec3,
    pub max: Vec3,
    /// Чем можно её обставить (горница наверху — только как спальню или кладовую).
    pub kinds: Vec<FurnishKind>,
}

/// Усадьба, которую можно купить или снять.
#[derive(Clone, Debug)]
pub struct EstateSpec {
    pub name: String,
    pub town: crate::towns::TownId,
    /// Границы участка (с двором) и высота крыши.
    pub min: Vec3,
    pub max: Vec3,
    /// Где стоять перед входом (на улице).
    pub entrance: Vec3,
    /// Двери усадьбы (номера в `Layout::doors`).
    pub doors: Vec<u32>,
    /// Сундуки (номера в `Layout::containers`).
    pub containers: Vec<u32>,
    pub rooms: Vec<EstateRoom>,
    pub two_storey: bool,
    /// Поставлена на месте пепелища (номер стройплощадки): до конца стройки её нет.
    pub site: Option<u16>,
}

impl EstateSpec {
    pub fn contains(&self, p: Vec3) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.z >= self.min.z && p.z <= self.max.z && p.y > self.min.y - 1.0 && p.y < self.max.y
    }
}

/// Что включает переключаемая группа.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SwitchKey {
    /// Стадия стройки на площадке (0 — пепелище … 4 — готовый дом).
    Site { site: u16, stage: u8 },
    /// Обстановка комнаты усадьбы.
    Furnish { estate: u16, room: u8, kind: FurnishKind },
}

/// Геометрия, которую можно включить и выключить во время игры.
#[derive(Clone)]
pub struct SwitchGroup {
    pub key: SwitchKey,
    /// Твёрдые коробки (коллизии) и коробки, которые надо нарисовать.
    pub blocks: Vec<Block>,
    pub invisible: Vec<Aabb>,
    pub decor: Vec<(Mat, MeshBuilder)>,
    pub lamps: Vec<Lamp>,
}

/// Клиент: меш или свет переключаемой группы (виден, когда группа включена).
#[derive(Component)]
pub struct SwitchVisual(pub u32);

/// Клиент: показывает и прячет переключаемую геометрию по флагам коллизий.
pub fn sync_switch_visuals(level: Res<LevelColliders>, mut q: Query<(&SwitchVisual, &mut Visibility)>) {
    for (s, mut vis) in &mut q {
        let want = if level.switch_on(s.0 as usize) { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
    }
}

/// Номера групп и усадеб уровня (считается один раз; уровень строится одинаково везде).
pub struct EstateCatalog {
    pub estates: Vec<EstateSpec>,
    pub keys: Vec<SwitchKey>,
    pub sites: usize,
    /// Двери стройплощадки: пока не достроено, створок нет.
    pub site_doors: Vec<Vec<u32>>,
}

impl EstateCatalog {
    fn from_layout(layout: &Layout) -> Self {
        let keys: Vec<SwitchKey> = layout.switches.iter().map(|g| g.key).collect();
        let sites = keys.iter().filter_map(|k| if let SwitchKey::Site { site, .. } = k { Some(*site as usize + 1) } else { None }).max().unwrap_or(0);
        let mut site_doors = vec![Vec::new(); sites];
        for e in &layout.estates {
            if let Some(s) = e.site {
                site_doors[s as usize] = e.doors.clone();
            }
        }
        EstateCatalog { estates: layout.estates.clone(), keys, sites, site_doors }
    }

}

/// Усадьбы и переключаемые группы активного уровня.
pub fn estates() -> &'static EstateCatalog {
    static CAT: std::sync::OnceLock<EstateCatalog> = std::sync::OnceLock::new();
    CAT.get_or_init(|| EstateCatalog::from_layout(shared()))
}

/// Рабочее место кузнеца: где огонь и где стоять у наковальни.
#[derive(Clone, Copy, Debug)]
pub struct ForgeSpec {
    pub name: &'static str,
    pub kind: crate::smithing_net::StationKind,
    /// Середина углей (свет и жар).
    pub fire: Vec3,
    /// Наковальня (у сыродутного горна — место у мехов), отсюда работают.
    pub anvil: Vec3,
    /// Поверхность воды в корыте для закалки.
    pub trough: Vec3,
    /// Ось точильного круга.
    pub grind: Vec3,
}

/// Участок карты 64×64 м: меши режутся по участкам, чтобы невидимое не рисовалось.
pub type Chunk = (i16, i16);
pub const CHUNK: f32 = 64.0;

pub fn chunk_of(p: Vec3) -> Chunk {
    ((p.x / CHUNK).floor() as i16, (p.z / CHUNK).floor() as i16)
}

/// Поворот вокруг вертикали на `turn` четвертей оборота: 1 — то, что смотрело на север (−Z),
/// смотрит на восток (+X), 2 — на юг, 3 — на запад.
pub fn quarter(p: Vec3, turn: u8) -> Vec3 {
    match turn % 4 {
        0 => p,
        1 => Vec3::new(-p.z, p.y, p.x),
        2 => Vec3::new(-p.x, p.y, -p.z),
        _ => Vec3::new(p.z, p.y, -p.x),
    }
}

/// Проём в стене: дверь (sill = низ стены) или окно (sill выше, со стеклом).
#[derive(Clone, Copy, Debug)]
struct Opening {
    s: f32,
    width: f32,
    sill: f32,
    spring: f32,
    rise: f32,
    glass: bool,
}

impl Opening {
    fn door(s: f32, width: f32, spring: f32, rise: f32) -> Self {
        Self { s, width, sill: f32::NEG_INFINITY, spring, rise, glass: false }
    }
    fn window(s: f32, width: f32, sill: f32, spring: f32, rise: f32) -> Self {
        Self { s, width, sill, spring, rise, glass: true }
    }
    fn apex(&self) -> f32 {
        self.spring + arch_height(0.0, self.width, self.rise)
    }
}

struct Builder {
    beds: Vec<Bed>,
    props: Vec<PropSpec>,
    doors: Vec<DoorSpec>,
    containers: Vec<ContainerSpec>,
    residents: Vec<Resident>,
    /// Какую добычу кладут в сундуки, которые сейчас ставятся (см. [`Builder::loot`]).
    loot: (crate::items::LootTableId, &'static str),
    /// Точки, где стоят торговцы, учителя и стража: обстановка их не занимает.
    keep_clear: Vec<Vec3>,
    blocks: Vec<Block>,
    torches: Vec<Torch>,
    lamps: Vec<Lamp>,
    glass: Vec<GlassPane>,
    windows: Vec<Aabb>,
    decor: HashMap<(Mat, Chunk), MeshBuilder>,
    invisible: Vec<Aabb>,
    /// Плиты по скатам крыш (см. [`Builder::roof`]).
    roofs: Vec<Block>,
    ground: Option<HeightField>,
    water_y: Option<f32>,
    hearths: Vec<Vec3>,
    forges: Vec<ForgeSpec>,
    plants: Vec<Plant>,
    /// Где земля карты высот вырезана (свои полы из коробок).
    holes: Vec<(Vec2, Vec2)>,
    /// Участок, куда сейчас складываются декоративные меши (см. [`Builder::at`]).
    chunk: Chunk,
    estates: Vec<EstateSpec>,
    switches: Vec<SwitchGroup>,
    /// Сколько стройплощадок уже заложено.
    sites: u16,
    houses: Vec<HouseSpec>,
    house_items: Vec<HouseItemSpec>,
    shops: Vec<ShopSpec>,
    /// Дом, который сейчас обставляется (вещи и сундуки получают хозяев).
    house: Option<u32>,
    /// Достаток дома: 0 — бедный, 1 — средний, 2 — зажиточный (больше серебра и стекла).
    wealth: u8,
    /// Вариант текстур того, что сейчас строится (0..[`VARIANTS`]): у каждого дома, башни и
    /// прясла стены свой, поэтому у соседей черепица потёрта в разных местах, а камни в
    /// кладке выпирают по-разному. Какой слой фото за ним стоит — `graphics::variant_layers`.
    variant: u8,
    /// Строится ли сейчас в своих координатах ([`Builder::placed`], пол на y = 0), а не в мировых.
    local: bool,
}

/// Сколько вариантов текстур различает шейдер: три для кровли × три для стен и дерева.
pub const VARIANTS: u8 = 9;

impl Builder {
    fn new() -> Self {
        Self {
            beds: Vec::new(),
            props: Vec::new(),
            doors: Vec::new(),
            containers: Vec::new(),
            residents: Vec::new(),
            loot: (crate::items::LootTableId::Household, "Сундук"),
            keep_clear: Vec::new(),
            blocks: Vec::new(),
            torches: Vec::new(),
            lamps: Vec::new(),
            glass: Vec::new(),
            windows: Vec::new(),
            decor: HashMap::new(),
            invisible: Vec::new(),
            roofs: Vec::new(),
            ground: None,
            water_y: None,
            hearths: Vec::new(),
            forges: Vec::new(),
            plants: Vec::new(),
            holes: Vec::new(),
            chunk: (0, 0),
            estates: Vec::new(),
            switches: Vec::new(),
            sites: 0,
            houses: Vec::new(),
            house_items: Vec::new(),
            shops: Vec::new(),
            house: None,
            wealth: 1,
            variant: 0,
            local: false,
        }
    }

    fn finish(self) -> Layout {
        let mut layout = Layout {
            beds: self.beds,
            props: self.props,
            doors: self.doors,
            containers: self.containers,
            residents: self.residents,
            blocks: self.blocks,
            torches: self.torches,
            lamps: self.lamps,
            glass: self.glass,
            windows: self.windows,
            decor: self.decor,
            invisible: self.invisible,
            roofs: self.roofs,
            ground: self.ground,
            water_y: self.water_y,
            hearths: self.hearths,
            forges: self.forges,
            plants: self.plants,
            estates: self.estates,
            switches: self.switches,
            houses: self.houses,
            house_items: self.house_items,
            shops: self.shops,
        };
        fit_door_swings(&mut layout);
        layout
    }

    /// Строит `f` в локальных координатах (пол на y = 0) и переносит всё построенное на `offset`:
    /// так постройки за стенами ставятся на террасу на склоне.
    fn placed(&mut self, offset: Vec3, f: impl FnOnce(&mut Builder)) {
        self.placed_in(offset, chunk_of(offset), f);
    }

    /// Как [`Builder::placed`], но декор идёт в участок `chunk` (для подъёма на этаж выше).
    fn placed_in(&mut self, offset: Vec3, chunk: Chunk, f: impl FnOnce(&mut Builder)) {
        self.placed_with(offset, Some(chunk), f);
    }

    /// Как [`Builder::placed`], но для больших построек (порт): декор остаётся разложен по
    /// участкам, как его раскладывала `f` через [`Builder::at`], — каждый участок сдвигается
    /// вместе со своим содержимым.
    fn moved(&mut self, offset: Vec3, f: impl FnOnce(&mut Builder)) {
        self.placed_with(offset, None, f);
    }

    /// Как [`Builder::placed`], но построенное ещё и повёрнуто вокруг вертикали на `turn`
    /// четвертей оборота (см. [`quarter`]): так дом, который умеет строиться фасадом на север,
    /// ставится фасадом на любую из четырёх улиц. Точки, которые нельзя занимать
    /// ([`Builder::keep_clear`]), видны `f` в её собственных координатах.
    fn turned(&mut self, offset: Vec3, turn: u8, f: impl FnOnce(&mut Builder)) {
        let back = (4 - turn % 4) % 4;
        let keep: Vec<Vec3> = self.keep_clear.iter().map(|p| quarter(*p - offset, back)).collect();
        self.placed_xf(offset, turn % 4, Some(chunk_of(offset)), keep, f);
    }

    fn placed_with(&mut self, offset: Vec3, chunk: Option<Chunk>, f: impl FnOnce(&mut Builder)) {
        self.placed_xf(offset, 0, chunk, Vec::new(), f);
    }

    fn placed_xf(&mut self, offset: Vec3, turn: u8, chunk: Option<Chunk>, keep_clear: Vec<Vec3>, f: impl FnOnce(&mut Builder)) {
        let mut t = Builder::new();
        t.loot = self.loot;
        t.house = self.house;
        t.wealth = self.wealth;
        t.variant = self.variant;
        t.local = true;
        t.keep_clear = keep_clear;
        f(&mut t);
        let pt = |p: Vec3| quarter(p, turn) + offset;
        let dir = |d: Vec3| quarter(d, turn);
        let shift = |a: Aabb| {
            let (p, q) = (pt(a.min), pt(a.max));
            Aabb::new(p.min(q), p.max(q))
        };
        // Поворот в плане как у игрока: 0 — взгляд на −Z.
        let yaw = |y: f32| {
            let d = dir(Vec3::new(-y.sin(), 0.0, -y.cos()));
            (-d.x).atan2(-d.z)
        };
        let odd = turn % 2 == 1;
        self.blocks.extend(t.blocks.into_iter().map(|b| Block { aabb: shift(b.aabb), ..b }));
        self.invisible.extend(t.invisible.into_iter().map(shift));
        self.roofs.extend(t.roofs.into_iter().map(|b| Block { aabb: shift(b.aabb), ..b }));
        self.windows.extend(t.windows.into_iter().map(shift));
        self.torches.extend(t.torches.into_iter().map(|x| Torch { pos: pt(x.pos), out: dir(x.out), ..x }));
        self.lamps.extend(t.lamps.into_iter().map(|x| Lamp { pos: pt(x.pos), ..x }));
        self.hearths.extend(t.hearths.into_iter().map(pt));
        self.forges.extend(t.forges.into_iter().map(|f| ForgeSpec { fire: pt(f.fire), anvil: pt(f.anvil), trough: pt(f.trough), grind: pt(f.grind), ..f }));
        let (d0, c0) = (self.doors.len() as u32, self.containers.len() as u32);
        self.doors.extend(t.doors.into_iter().map(|d| DoorSpec { center: pt(d.center), along_x: d.along_x != odd, gate: d.gate.map(|g| GateSpec { inward: dir(g.inward), ..g }), ..d }));
        self.beds.extend(t.beds.into_iter().map(|d| Bed { pos: pt(d.pos), along: dir(d.along) }));
        self.props.extend(t.props.into_iter().map(|p| PropSpec { pos: pt(p.pos), along: dir(p.along), ..p }));
        self.containers.extend(t.containers.into_iter().map(|c| ContainerSpec { pos: pt(c.pos), ..c }));
        let e0 = self.estates.len() as u16;
        for mut e in t.estates {
            let a = shift(Aabb::new(e.min, e.max));
            (e.min, e.max) = (a.min, a.max);
            e.entrance = pt(e.entrance);
            e.doors.iter_mut().for_each(|d| *d += d0);
            e.containers.iter_mut().for_each(|c| *c += c0);
            for r in &mut e.rooms {
                let a = shift(Aabb::new(r.min, r.max));
                (r.min, r.max) = (a.min, a.max);
            }
            self.estates.push(e);
        }
        for mut g in t.switches {
            for b in &mut g.blocks {
                b.aabb = shift(b.aabb);
            }
            g.invisible.iter_mut().for_each(|a| *a = shift(*a));
            g.decor.iter_mut().for_each(|(_, mb)| {
                mb.turn(turn);
                mb.translate(offset)
            });
            g.lamps.iter_mut().for_each(|l| l.pos = pt(l.pos));
            if let SwitchKey::Furnish { estate, room, kind } = g.key {
                g.key = SwitchKey::Furnish { estate: estate + e0, room, kind };
            }
            self.switches.push(g);
        }
        self.residents.extend(t.residents.into_iter().map(|r| Resident { pos: pt(r.pos), yaw: yaw(r.yaw), ..r }));
        self.house_items.extend(t.house_items.into_iter().map(|h| HouseItemSpec { pos: pt(h.pos), yaw: yaw(h.yaw), ..h }));
        self.shops.extend(t.shops.into_iter().map(|s| {
            let pair = |(a, c): (Vec3, Vec3)| {
                let b = shift(Aabb::new(a, c));
                (b.min, b.max)
            };
            let (room, counter) = (pair((s.room_min, s.room_max)), pair((s.counter_min, s.counter_max)));
            ShopSpec { room_min: room.0, room_max: room.1, counter_min: counter.0, counter_max: counter.1, facing: dir(s.facing), seller: pt(s.seller), goods: s.goods.map(|g| g.map(pair)), door: s.door.map(|d| d + d0), ..s }
        }));
        self.plants.extend(t.plants.into_iter().map(|p| Plant { pos: pt(p.pos), yaw: yaw(p.yaw), ..p }));
        for mut g in t.glass {
            g.pts.iter_mut().for_each(|p| *p = pt(*p));
            g.normal = dir(g.normal);
            self.glass.push(g);
        }
        for ((mat, c), mut mb) in t.decor {
            mb.turn(turn);
            mb.translate(offset);
            let chunk = chunk.unwrap_or_else(|| chunk_of(pt(Vec3::new((c.0 as f32 + 0.5) * CHUNK, 0.0, (c.1 as f32 + 0.5) * CHUNK))));
            let m = self.decor.entry((mat, chunk)).or_default();
            m.mark(self.variant);
            m.append(mb);
        }
    }

    /// Что лежит в сундуках, которые ставятся дальше: таблица добычи и подпись по умолчанию.
    fn loot(&mut self, table: crate::items::LootTableId) {
        self.loot.0 = table;
    }

    fn door(&mut self, d: DoorSpec) {
        self.doors.push(d);
    }

    /// Обыскиваемое место (сундук, шкаф, корзина) по текущей таблице добычи.
    fn container(&mut self, pos: Vec3, name: &'static str) {
        self.containers.push(ContainerSpec { pos, name, table: self.loot.0, house: self.house });
    }

    /// Лавка в первом этаже дома (см. [`ShopSpec`]).
    fn shop(&mut self, s: ShopSpec) {
        self.shops.push(s);
    }

    /// Вещь хозяев дома, который сейчас обставляется (вне жилого дома — ничего).
    fn house_item(&mut self, pos: Vec3, yaw: f32, item: &'static str, count: u16) {
        if let Some(house) = self.house {
            debug_assert!(crate::items::ItemBaseId::find(item).is_some(), "нет предмета {item}");
            self.house_items.push(HouseItemSpec { pos, yaw, item, count, house });
        }
    }

    /// Житель стоит в точке `pos` лицом по `yaw` (тело — невидимая коробка, чтобы сквозь него не ходили).
    fn resident(&mut self, pos: Vec3, yaw: f32, role: Role) {
        self.residents.push(Resident { pos, yaw, role });
    }

    /// Постель: середина и ось вдоль ложа.
    fn bed(&mut self, pos: Vec3, along: Vec3) {
        self.beds.push(Bed { pos, along });
    }

    /// Модель обстановки (см. [`PropSpec`]).
    fn prop(&mut self, model: &'static str, pos: Vec3, along: Vec3, scale: Vec3) {
        self.props.push(PropSpec { model, pos, along, scale });
    }

    /// Дальнейшие декоративные меши относятся к участку карты вокруг точки (x, z).
    fn at(&mut self, x: f32, z: f32) {
        self.chunk = chunk_of(Vec3::new(x, 0.0, z));
    }

    fn solid(&mut self, min: [f32; 3], max: [f32; 3], mat: Mat) {
        self.blocks.push(Block { aabb: Aabb::new(Vec3::from(min), Vec3::from(max)), mat, solid: true, variant: self.variant });
    }
    fn solid_v(&mut self, (min, max): (Vec3, Vec3), mat: Mat) {
        if (max - min).min_element() > 0.001 {
            self.blocks.push(Block { aabb: Aabb::new(min, max), mat, solid: true, variant: self.variant });
        }
    }
    fn decor(&mut self, min: [f32; 3], max: [f32; 3], mat: Mat) {
        self.blocks.push(Block { aabb: Aabb::new(Vec3::from(min), Vec3::from(max)), mat, solid: false, variant: self.variant });
    }
    fn mesh(&mut self, mat: Mat) -> &mut MeshBuilder {
        let variant = self.variant;
        let m = self.decor.entry((mat, self.chunk)).or_default();
        m.mark(variant);
        m
    }

    /// Вариант текстур для `i`-й по счёту постройки в ряду (см. [`Builder::variant`]): у двух
    /// соседних по счёту разные и кровля (остаток от деления на 3), и стены (частное).
    fn vary(&mut self, i: usize) {
        self.variant = ((i % 3) + 3 * ((i + i / 3) % 3)) as u8;
        debug_assert!(self.variant < VARIANTS);
    }
    /// Дерево, куст или камень-модель с основанием в `pos`.
    /// Посадить растение. За городом на почти отвесной круче деревья и кусты не растут (на гладкой
    /// стене обрыва они казались приклеенными, а в тени — чёрными пятнами): тогда `false`, и
    /// коллизию ствола тоже не ставят.
    fn plant(&mut self, kind: PlantKind, pos: Vec3, height: f32, yaw: f32, variant: u32) -> bool {
        if too_steep_for(kind, pos) {
            return false;
        }
        self.plants.push(Plant { kind, pos, height, yaw, variant });
        true
    }
    fn invisible(&mut self, (min, max): (Vec3, Vec3)) {
        self.invisible.push(Aabb::new(min, max));
    }

    /// Крыша (скат, купол, шпиль, навес): `f` строит её верх в меш материала `mat`, а по всему, что
    /// не стоит отвесно, ложатся невидимые плиты-коллизии (см. [`Builder::roof_cover`]).
    fn roof(&mut self, mat: Mat, f: impl FnOnce(&mut MeshBuilder)) {
        let mut m = MeshBuilder::default();
        f(&mut m);
        self.roof_cover(m.triangles(), mat);
        self.mesh(mat).append(m);
    }

    /// Плиты-коллизии по треугольникам крыши. План крыши делится на клетки около [`ROOF_CELL`];
    /// над клеткой, середину которой накрывает не отвесный треугольник, лежит плита толщиной
    /// [`ROOF_SLAB`] с верхом на высоте самой низкой точки ската в клетке (берётся самый высокий скат).
    /// Шаг между соседними плитами пологого ската меньше ступеньки — по крыше можно ходить; на
    /// крутом шпиле ступени выше [`crate::collision::STEP_HEIGHT`] — туда не взойти. Под изнанку
    /// кровли плита заходит не глубже одного шага, так что под крышей места не убавилось.
    /// Соседние клетки с одной высотой сливаются в одну коробку (вдоль конька — полоса на всю крышу).
    fn roof_cover(&mut self, tris: impl Iterator<Item = [Vec3; 3]>, mat: Mat) {
        let tris: Vec<[Vec3; 3]> = tris
            .filter(|t| {
                let n = (t[1] - t[0]).cross(t[2] - t[0]);
                n.length_squared() > 1e-10 && n.normalize().y.abs() > 0.05
            })
            .collect();
        let Some(first) = tris.first() else { return };
        let (mut lo, mut hi) = (first[0].xz(), first[0].xz());
        for p in tris.iter().flatten() {
            lo = lo.min(p.xz());
            hi = hi.max(p.xz());
        }
        let size = hi - lo;
        let nx = ((size.x / ROOF_CELL).ceil() as usize).max(1);
        let nz = ((size.y / ROOF_CELL).ceil() as usize).max(1);
        let cs = Vec2::new(size.x / nx as f32, size.y / nz as f32);
        let mut h = vec![f32::NEG_INFINITY; nx * nz];
        // Номер клетки, в которой лежит координата (по одной оси).
        let at = |v: f32, o: f32, c: f32, n: usize| if c > 0.0 { (((v - o) / c).floor().max(0.0) as usize).min(n - 1) } else { 0 };
        for t in &tris {
            let (tl, th) = (t[0].xz().min(t[1].xz()).min(t[2].xz()), t[0].xz().max(t[1].xz()).max(t[2].xz()));
            for iz in at(tl.y, lo.y, cs.y, nz)..=at(th.y, lo.y, cs.y, nz) {
                for ix in at(tl.x, lo.x, cs.x, nx)..=at(th.x, lo.x, cs.x, nx) {
                    let c = lo + Vec2::new((ix as f32 + 0.5) * cs.x, (iz as f32 + 0.5) * cs.y);
                    if let Some(y) = tri_height_at(t, c) {
                        // Самая низкая точка ската в клетке: тело-коробка стоит на верхнем по склону
                        // краю своего следа, и с низа клетки оно меньше висит над черепицей.
                        let k = iz * nx + ix;
                        h[k] = h[k].max(y - tri_drop(t, cs));
                    }
                }
            }
        }
        // Высота — в целых долях `ROOF_Q`: равные соседи сливаются.
        let key = |v: f32| v.is_finite().then(|| (v / ROOF_Q).round() as i32);
        let mut emit = |x0: usize, x1: usize, z0: usize, z1: usize, k: i32| {
            let top = k as f32 * ROOF_Q;
            let min = Vec3::new(lo.x + x0 as f32 * cs.x, top - ROOF_SLAB, lo.y + z0 as f32 * cs.y);
            let max = Vec3::new(lo.x + (x1 + 1) as f32 * cs.x, top, lo.y + (z1 + 1) as f32 * cs.y);
            self.roofs.push(Block { aabb: Aabb::new(min, max), mat, solid: true, variant: self.variant });
        };
        // Ряды по X; одинаковые отрезки соседних рядов продлеваем по Z. `open`: (x0, x1, высота) → первый ряд.
        let mut open: std::collections::BTreeMap<(usize, usize, i32), usize> = Default::default();
        for iz in 0..nz {
            let mut next = std::collections::BTreeMap::new();
            let mut ix = 0;
            while ix < nx {
                let Some(k) = key(h[iz * nx + ix]) else {
                    ix += 1;
                    continue;
                };
                let s = ix;
                while ix + 1 < nx && key(h[iz * nx + ix + 1]) == Some(k) {
                    ix += 1;
                }
                let run = (s, ix, k);
                next.insert(run, open.remove(&run).unwrap_or(iz));
                ix += 1;
            }
            for ((x0, x1, k), z0) in std::mem::replace(&mut open, next) {
                emit(x0, x1, z0, iz - 1, k);
            }
        }
        for ((x0, x1, k), z0) in open {
            emit(x0, x1, z0, nz - 1, k);
        }
    }
    fn torch(&mut self, x: f32, y: f32, z: f32, out: Vec3) {
        self.torches.push(Torch { pos: Vec3::new(x, y, z), out, fire: 0.0 });
    }
    /// Открытый огонь костра (`p` — середина углей на земле, `r` — радиус огня).
    fn fire(&mut self, p: Vec3, r: f32) {
        self.torches.push(Torch { pos: p, out: Vec3::ZERO, fire: r });
    }
    fn lamp(&mut self, pos: Vec3, color: Color, intensity: f32, range: f32) {
        self.lamps.push(Lamp { pos, color, intensity, range });
    }

    /// Зубцы вдоль X на высоте y.
    fn merlons_x(&mut self, x0: f32, x1: f32, y: f32, z0: f32, z1: f32) {
        let mut x = x0;
        while x + 1.0 <= x1 + 0.01 {
            self.solid([x, y, z0], [x + 1.0, y + 1.5, z1], Mat::Stone);
            x += 2.0;
        }
    }
    fn merlons_z(&mut self, z0: f32, z1: f32, y: f32, x0: f32, x1: f32) {
        let mut z = z0;
        while z + 1.0 <= z1 + 0.01 {
            self.solid([x0, y, z], [x1, y + 1.5, z + 1.0], Mat::Stone);
            z += 2.0;
        }
    }

    /// Лестница из ступенек 0.4 м вдоль X (от x_start в сторону dir).
    fn stairs_x(&mut self, x_start: f32, dir: f32, z0: f32, z1: f32, count: usize) {
        for i in 0..count {
            let top = 0.4 * (i as f32 + 1.0);
            let a = x_start + dir * 0.6 * i as f32;
            let b = x_start + dir * 0.6 * (i as f32 + 1.0);
            self.solid([a.min(b), 0.0, z0], [a.max(b), top, z1], Mat::Stone);
        }
    }

    fn crate_at(&mut self, x: f32, z: f32, size: f32) {
        self.solid([x - size / 2.0, 0.0, z - size / 2.0], [x + size / 2.0, size, z + size / 2.0], Mat::Wood);
        // Окованные рёбра.
        let m = self.mesh(Mat::Iron);
        let h = size / 2.0 + 0.01;
        m.cuboid(Vec3::new(x - h, size * 0.15, z - h), Vec3::new(x + h, size * 0.22, z + h));
        m.cuboid(Vec3::new(x - h, size * 0.78, z - h), Vec3::new(x + h, size * 0.85, z + h));
    }

    fn barrel_at(&mut self, x: f32, z: f32) {
        self.solid([x - 0.4, 0.0, z - 0.4], [x + 0.4, 1.1, z + 0.4], Mat::Wood);
        let m = self.mesh(Mat::Iron);
        for y in [0.15, 0.85] {
            m.prism(Vec3::new(x, y, z), 0.47, 0.08, 8);
        }
    }

    /// Стена с проёмами. `f` задаёт ориентацию; s — вдоль стены, d — толщина.
    fn wall(&mut self, f: WallFrame, s0: f32, s1: f32, y0: f32, y1: f32, d0: f32, d1: f32, openings: &[Opening], mat: Mat) {
        let mut ops: Vec<Opening> = openings.iter().copied().filter(|o| o.s > s0 && o.s < s1).collect();
        ops.sort_by(|a, b| a.s.total_cmp(&b.s));
        let mut cursor = s0;
        let dm = (d0 + d1) / 2.0;
        for o in ops {
            let (l, r) = (o.s - o.width / 2.0, o.s + o.width / 2.0);
            self.solid_v(f.bounds((cursor, l), (y0, y1), (d0, d1)), mat);
            let apex = o.apex();
            let sill = o.sill.max(y0);
            if sill > y0 {
                self.solid_v(f.bounds((l, r), (y0, sill), (d0, d1)), mat);
                // Подоконник.
                let (a, b) = f.bounds((l - 0.15, r + 0.15), (sill - 0.12, sill), (d0 - 0.12, d1 + 0.12));
                self.mesh(Mat::Trim).cuboid(a, b);
            }
            if apex < y1 {
                self.solid_v(f.bounds((l, r), (apex, y1), (d0, d1)), mat);
            }
            // Коллизия в зоне арки: по краям проёма.
            let q = o.width / 4.0;
            let band_bottom = o.spring + arch_height(q, o.width, o.rise);
            self.solid_v(f.bounds((l, l + q * 0.6), (band_bottom, apex.min(y1)), (d0, d1)), mat);
            self.solid_v(f.bounds((r - q * 0.6, r), (band_bottom, apex.min(y1)), (d0, d1)), mat);
            {
                let mut infill = std::mem::take(self.mesh(mat));
                let mut trim = std::mem::take(self.mesh(Mat::Trim));
                geom::arch_infill(&mut infill, &mut trim, f, o.s, o.width, o.spring, o.rise, apex.min(y1), d0, d1);
                // Откосы проёма ниже пяты арки — обрамление.
                for s in [l, r] {
                    let (a, b) = f.bounds((s - 0.12, s + 0.12), (sill, o.spring), (d0 - 0.06, d1 + 0.06));
                    trim.cuboid(a, b);
                }
                *self.mesh(mat) = infill;
                *self.mesh(Mat::Trim) = trim;
            }
            // Дверь в проёме (широкие порталы и арки нефа остаются открытыми проходами).
            if !o.glass && o.width <= 3.0 && o.sill < y0 + 0.01 {
                self.door(DoorSpec { center: f.p(o.s, y0, dm), along_x: f.along_x, width: o.width, height: o.spring - y0, wall_t: d1 - d0, double: o.width > 2.0, open: false, gate: None, flip: false });
            }
            if o.glass {
                let (pts, uvs) = geom::lancet_outline(f, o.s, dm, o.width, sill, o.spring, o.rise);
                self.glass.push(GlassPane { kind: GlassKind::Lancet, pts, uvs, normal: f.d_axis() });
                self.invisible(f.bounds((l, r), (sill, apex), (dm - 0.1, dm + 0.1)));
                // Средник для широких окон.
                if o.width > 1.9 {
                    let (a, b) = f.bounds((o.s - 0.07, o.s + 0.07), (sill, apex - 0.2), (dm - 0.12, dm + 0.12));
                    self.mesh(Mat::Trim).cuboid(a, b);
                }
            }
            cursor = r;
        }
        self.solid_v(f.bounds((cursor, s1), (y0, y1), (d0, d1)), mat);
    }

    /// Ступенчатый контрфорс у стены с пинаклем наверху.
    /// `face` — координата грани стены по d, `dir` — куда выступает (+1/−1).
    fn buttress(&mut self, f: WallFrame, s: f32, face: f32, dir: f32, depth: f32, height: f32, width: f32) {
        let tiers = [(1.0, 0.55), (0.75, 0.8), (0.5, 1.0)];
        let mut y = 0.0;
        for (dk, hk) in tiers {
            let top = height * hk;
            let d_out = face + dir * depth * dk;
            let (a, b) = f.bounds((s - width / 2.0, s + width / 2.0), (y, top), (face.min(d_out), face.max(d_out)));
            self.solid_v((a, b), Mat::DarkStone);
            // Слив-карниз.
            let (a2, b2) = f.bounds((s - width / 2.0 - 0.08, s + width / 2.0 + 0.08), (top - 0.15, top), (face.min(d_out + dir * 0.1), face.max(d_out + dir * 0.1)));
            self.mesh(Mat::Trim).cuboid(a2, b2);
            y = top;
        }
        let pc = f.p(s, height, face + dir * depth * 0.25);
        self.pinnacle(pc, width * 0.45, 3.2);
    }

    /// Пинакль: маленькая башенка со шпилем.
    fn pinnacle(&mut self, base: Vec3, r: f32, h: f32) {
        let m = self.mesh(Mat::Trim);
        m.prism(base, r, h * 0.35, 4);
        m.spire(base + Vec3::Y * h * 0.35, r * 1.1, h * 0.65, 4);
        m.prism(base + Vec3::Y * (h - 0.05), r * 0.25, 0.25, 4);
    }

    /// Квадратная башня со шпилем, зубцами и окнами-бойницами.
    fn tower(&mut self, cx: f32, cz: f32, half: f32, height: f32, spire_h: f32) {
        self.solid([cx - half, 0.0, cz - half], [cx + half, height, cz + half], Mat::DarkStone);
        // Пояс-карниз.
        self.mesh(Mat::Trim).cuboid(Vec3::new(cx - half - 0.2, height - 0.5, cz - half - 0.2), Vec3::new(cx + half + 0.2, height, cz + half + 0.2));
        self.mesh(Mat::Trim).cuboid(Vec3::new(cx - half - 0.15, 2.0, cz - half - 0.15), Vec3::new(cx + half + 0.15, 2.4, cz + half + 0.15));
        // Зубцы.
        self.merlons_x(cx - half, cx + half, height, cz - half, cz - half + 0.6);
        self.merlons_x(cx - half, cx + half, height, cz + half - 0.6, cz + half);
        self.merlons_z(cx - half + 1.0, cx + half - 1.0, height, cx - half, cx - half + 0.6);
        self.merlons_z(cx - half + 1.0, cx + half - 1.0, height, cx + half - 0.6, cx + half);
        // Восьмигранный шпиль с барабаном.
        let r = half * 0.72;
        self.mesh(Mat::DarkStone).prism(Vec3::new(cx, height, cz), r, 2.5, 8);
        self.roof(Mat::Roof, |m| m.spire(Vec3::new(cx, height + 2.5, cz), r * 1.08, spire_h, 8));
        self.mesh(Mat::Gold).prism(Vec3::new(cx, height + 2.5 + spire_h - 0.3, cz), 0.12, 1.6, 4);
        self.mesh(Mat::Gold).cuboid(Vec3::new(cx - 0.5, height + 2.5 + spire_h + 0.7, cz - 0.06), Vec3::new(cx + 0.5, height + 2.5 + spire_h + 0.85, cz + 0.06));
        // Пинакли по углам.
        for (sx, sz) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            self.pinnacle(Vec3::new(cx + sx * (half - 0.4), height, cz + sz * (half - 0.4)), 0.35, 3.0);
        }
        // Узкие светящиеся окна на всех гранях.
        for (n, along_x) in [(Vec3::Z, true), (Vec3::NEG_Z, true), (Vec3::X, false), (Vec3::NEG_X, false)] {
            let f = WallFrame { along_x };
            let d = if along_x { cz + n.z * (half + 0.03) } else { cx + n.x * (half + 0.03) };
            let sc = if along_x { cx } else { cz };
            for y in [height * 0.45, height * 0.72] {
                let (pts, uvs) = geom::lancet_outline(f, sc, d, 0.8, y, y + 1.6, 0.6);
                self.glass.push(GlassPane { kind: GlassKind::Lancet, pts, uvs, normal: n });
                let (a, b) = f.bounds((sc - 0.6, sc + 0.6), (y - 0.15, y), (d - 0.1, d + 0.1));
                self.mesh(Mat::Trim).cuboid(a, b);
            }
        }
    }

    /// Восьмигранная башенка-турель (коллизия — квадрат).
    fn turret(&mut self, cx: f32, cz: f32, r: f32, height: f32, spire_h: f32) {
        let h = r * 0.65;
        self.solid([cx - h, 0.0, cz - h], [cx + h, height, cz + h], Mat::DarkStone);
        let m = self.mesh(Mat::DarkStone);
        m.prism(Vec3::new(cx, 0.0, cz), r, height, 8);
        self.mesh(Mat::Trim).prism(Vec3::new(cx, height - 0.4, cz), r + 0.2, 0.4, 8);
        self.roof(Mat::Roof, |m| m.spire(Vec3::new(cx, height, cz), r + 0.25, spire_h, 8));
        self.mesh(Mat::Gold).prism(Vec3::new(cx, height + spire_h - 0.2, cz), 0.1, 1.0, 4);
    }

    /// Колонна: база, восьмигранный ствол, капитель. Коллизия — квадрат.
    fn column(&mut self, x: f32, z: f32, r: f32, height: f32) {
        self.solid([x - r * 0.8, 0.0, z - r * 0.8], [x + r * 0.8, height, z + r * 0.8], Mat::Trim);
        let m = self.mesh(Mat::Trim);
        m.prism(Vec3::new(x, 0.0, z), r * 1.3, 0.5, 8);
        m.prism(Vec3::new(x, 0.5, z), r * 1.1, 0.2, 8);
        m.prism(Vec3::new(x, 0.0, z), r, height, 8);
        m.prism(Vec3::new(x, height - 0.6, z), r * 1.25, 0.3, 8);
        m.prism(Vec3::new(x, height - 0.3, z), r * 1.45, 0.3, 4);
        // Тонкие колонки-«пучок» по сторонам ствола.
        for k in 0..4 {
            let a = k as f32 * std::f32::consts::FRAC_PI_2;
            m.prism(Vec3::new(x + a.cos() * r, 0.5, z + a.sin() * r), r * 0.28, height - 1.1, 6);
        }
    }

    /// Деревянный столб со скобой и факелом наверху.
    fn lamp_post(&mut self, x: f32, z: f32) {
        self.solid([x - 0.1, 0.0, z - 0.1], [x + 0.1, 3.0, z + 0.1], Mat::Iron);
        let m = self.mesh(Mat::Iron);
        m.prism(Vec3::new(x, 2.9, z), 0.25, 0.12, 8);
        m.prism(Vec3::new(x, 3.0, z), 0.12, 0.25, 8);
        self.torch(x, 3.35, z, Vec3::ZERO);
    }

    /// Люстра: железное кольцо со свечами на цепях.
    fn chandelier(&mut self, c: Vec3, top: f32) {
        let r = 1.3;
        let ring: Vec<Vec3> = (0..=16)
            .map(|i| {
                let a = i as f32 / 16.0 * std::f32::consts::TAU;
                c + Vec3::new(a.cos() * r, 0.0, a.sin() * r)
            })
            .collect();
        let m = self.mesh(Mat::Iron);
        m.beam_path(&ring, 0.05, 0.05, Vec3::Y);
        for k in 0..4 {
            let a = k as f32 * std::f32::consts::FRAC_PI_2;
            let p = c + Vec3::new(a.cos() * r, 0.0, a.sin() * r);
            m.beam(p, c + Vec3::Y * 1.6, 0.02, 0.02, Vec3::X);
        }
        m.beam(c + Vec3::Y * 1.6, Vec3::new(c.x, top, c.z), 0.03, 0.03, Vec3::X);
        let candles: Vec<Vec3> = (0..8)
            .map(|i| {
                let a = (i as f32 + 0.5) / 8.0 * std::f32::consts::TAU;
                c + Vec3::new(a.cos() * r, 0.0, a.sin() * r)
            })
            .collect();
        for p in candles {
            self.mesh(Mat::Trim).prism(p, 0.05, 0.3, 6);
            self.mesh(Mat::Coals).prism(p + Vec3::Y * 0.3, 0.025, 0.08, 4);
        }
        self.lamp(c + Vec3::Y * 0.4, Color::srgb(1.0, 0.72, 0.42), 120_000.0, 22.0);
    }

    /// Знамя (ткань с узором по UV) на стене.
    fn banner(&mut self, f: WallFrame, s: f32, d: f32, out: f32, y0: f32, y1: f32, width: f32) {
        let m = self.mesh(Mat::Banner);
        let n = f.d_axis() * out;
        let p = |ss: f32, y: f32| f.p(s + ss, y, d);
        m.quad_uv(
            [p(-width / 2.0, y0), p(width / 2.0, y0), p(width / 2.0, y1), p(-width / 2.0, y1)],
            [Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 0.0)],
            n,
        );
        // Перекладина.
        let (a, b) = f.bounds((s - width / 2.0 - 0.15, s + width / 2.0 + 0.15), (y1, y1 + 0.1), (d - 0.06, d + 0.06));
        self.mesh(Mat::Wood).cuboid(a, b);
    }

    /// Треугольный щипец (фронтон) над стеной.
    fn gable(&mut self, f: WallFrame, s0: f32, s1: f32, y0: f32, y1: f32, d0: f32, d1: f32, mat: Mat) {
        let sm = (s0 + s1) / 2.0;
        let m = self.mesh(mat);
        for (d, sign) in [(d0, -1.0f32), (d1, 1.0)] {
            m.tri(f.p(s0, y0, d), f.p(s1, y0, d), f.p(sm, y1, d), f.d_axis() * sign);
        }
        for (sa, sb) in [(s0, sm), (sm, s1)] {
            let (ya, yb) = if sa == s0 { (y0, y1) } else { (y1, y0) };
            let up = Vec3::Y + f.s_axis() * if sa == s0 { -1.0 } else { 1.0 };
            m.quad([f.p(sa, ya, d0), f.p(sb, yb, d0), f.p(sb, yb, d1), f.p(sa, ya, d1)], up);
        }
        // Обрамление по скатам и крест-фиал на вершине.
        let t = self.mesh(Mat::Trim);
        let dd = (d0 + d1) / 2.0;
        t.beam(f.p(s0, y0 + 0.2, dd), f.p(sm, y1 + 0.2, dd), (d1 - d0) / 2.0 + 0.15, 0.2, f.d_axis());
        t.beam(f.p(sm, y1 + 0.2, dd), f.p(s1, y0 + 0.2, dd), (d1 - d0) / 2.0 + 0.15, 0.2, f.d_axis());
        self.pinnacle(f.p(sm, y1, dd), 0.4, 3.0);
    }
}

/// Какой уровень загружен.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LevelKind {
    /// Херсонес (Херсон) около 510 г. — по умолчанию.
    Chersonesus,
    /// Готический замок — `MEDIEVAL_LEVEL=castle`.
    Castle,
}

pub fn active() -> LevelKind {
    static KIND: std::sync::OnceLock<LevelKind> = std::sync::OnceLock::new();
    *KIND.get_or_init(|| match std::env::var("MEDIEVAL_LEVEL").as_deref() {
        Ok("castle") => LevelKind::Castle,
        _ => LevelKind::Chersonesus,
    })
}

// ---------------------------------------------------------------------------------------------
// Одна раскладка на процесс
// ---------------------------------------------------------------------------------------------
//
// Раскладку берут сервер, клиент, звук, карта, жители, усадьбы, горны и очаги. Раньше каждый
// строил город заново (около десяти раз при запуске хоста, по очереди), теперь он строится
// один раз: первый, кто попросил, строит, остальные ждут готовую.
//
// Декоративные меши (сотни мегабайт вершин) нужны только клиенту при запуске: уровень,
// звук и карта читают их и отпускают ([`release_meshes`]). Остальное держим до выхода.

/// Раскладка без декоративных мешей (`decor` пуст): коробки, двери, жители, сундуки и прочее.
static CORE: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();
/// Полная раскладка с мешами — пока клиент не отпустит её после запуска.
static FULL: std::sync::Mutex<Option<std::sync::Arc<Layout>>> = std::sync::Mutex::new(None);
/// Держать ли меши после постройки (клиенту нужны, выделенному серверу — нет).
static KEEP_MESHES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(cfg!(test));

fn build_active() -> Layout {
    let started = std::time::Instant::now();
    let layout = match active() {
        LevelKind::Chersonesus => city::city_layout(),
        LevelKind::Castle => castle::castle_layout(),
    };
    info!("Уровень построен за {:.2} с", started.elapsed().as_secs_f32());
    layout
}

/// Выбирает, в какую сторону распахивать каждую дверь. Распахнутая створка твёрдая: если по
/// умолчанию она ляжет на стол, лавку или сундук либо оставит между собой и мебелью щель уже
/// человека (и угол комнаты окажется замурован), дверь открывается в другую сторону — если там
/// чисто. Ворота и ставни лавок не трогает. Раскладка одна у сервера и клиентов, поэтому выбор
/// совпадает.
pub fn fit_door_swings(layout: &mut Layout) {
    // Сетка по 4 м, чтобы не перебирать все блоки уровня для каждой двери.
    const CELL: f32 = 4.0;
    let solid: Vec<Aabb> = layout.blocks.iter().filter(|b| b.solid).map(|b| b.aabb).chain(layout.invisible.iter().copied()).collect();
    let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (i, b) in solid.iter().enumerate() {
        if b.max.x - b.min.x > 40.0 || b.max.z - b.min.z > 40.0 {
            continue; // земля и большие плиты: двери на них не влияют
        }
        for cx in (b.min.x / CELL).floor() as i32..=(b.max.x / CELL).floor() as i32 {
            for cz in (b.min.z / CELL).floor() as i32..=(b.max.z / CELL).floor() as i32 {
                grid.entry((cx, cz)).or_default().push(i as u32);
            }
        }
    }
    let hits = |a: Aabb| -> bool {
        let mut seen = std::collections::HashSet::new();
        for cx in (a.min.x / CELL).floor() as i32..=(a.max.x / CELL).floor() as i32 {
            for cz in (a.min.z / CELL).floor() as i32..=(a.max.z / CELL).floor() as i32 {
                for &i in grid.get(&(cx, cz)).into_iter().flatten() {
                    if seen.insert(i) && solid[i as usize].overlaps(&a) {
                        return true;
                    }
                }
            }
        }
        false
    };
    // Створка и полоса перед ней шириной в человека (от лица стены до края створки и чуть
    // дальше) должны быть свободны.
    let blocked = |d: &DoorSpec| -> bool {
        let s = d.swing();
        let lo = d.center.y + 0.15;
        let hi = d.center.y + (d.height - 0.1).clamp(0.3, 1.8);
        d.leaves().any(|l| {
            let side = -l.closed; // от середины проёма к откосу
            let face = l.hinge + s * (d.wall_t / 2.0 + 0.03);
            let tip = l.hinge + s * (l.width + 0.1);
            let a = face + side * 0.08;
            let b = tip - side * 0.7;
            let zone = Aabb::new(a.min(b).with_y(lo), a.max(b).with_y(hi));
            hits(zone)
        })
    };
    let shutters: std::collections::HashSet<u32> = layout.shops.iter().filter_map(|s| s.door).collect();
    let mut flipped = 0;
    for i in 0..layout.doors.len() {
        let d = layout.doors[i];
        if d.gate.is_some() || shutters.contains(&(i as u32)) || !blocked(&d) {
            continue;
        }
        let other = DoorSpec { flip: !d.flip, ..d };
        if !blocked(&other) {
            layout.doors[i] = other;
            flipped += 1;
        }
    }
    debug!("Двери: {flipped} из {} распахиваются в другую сторону (мешала мебель)", layout.doors.len());
}

/// Клиент: меши уровня понадобятся (нарисовать город, звук, карта) — не выбрасывать их сразу.
pub fn keep_meshes() {
    KEEP_MESHES.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Начать строить уровень в фоне, пока запускается остальное (окно, видеокарта, текстуры).
pub fn prebuild() {
    let _ = std::thread::Builder::new().name("level".into()).stack_size(16 * 1024 * 1024).spawn(|| {
        shared();
    });
}

/// Круча для растения: подъём земли на 1,5 м в сторону больше 2,2 м (≈56°), для можжевельника,
/// который цепляется за скалы, — больше 3 м (≈63°). Камни, растения в городе и не на земле
/// (на крыше, на террасе) не проверяются.
fn too_steep_for(kind: PlantKind, pos: Vec3) -> bool {
    if kind == PlantKind::Rock || inside_city(pos.x, pos.z) {
        return false;
    }
    let y = ground_y(pos.x, pos.z);
    if (pos.y - y).abs() > 1.5 {
        return false;
    }
    let rise = [(1.5, 0.0), (-1.5, 0.0), (0.0, 1.5), (0.0, -1.5)].iter().map(|(dx, dz)| (ground_y(pos.x + dx, pos.z + dz) - y).abs()).fold(0.0f32, f32::max);
    rise > if kind == PlantKind::Juniper { 3.0 } else { 2.2 }
}

/// Общая раскладка активного уровня без декоративных мешей (строится при первом вызове).
pub fn shared() -> &'static Layout {
    CORE.get_or_init(|| {
        let mut full = build_active();
        let decor = std::mem::take(&mut full.decor);
        let core = full.clone();
        if KEEP_MESHES.load(std::sync::atomic::Ordering::Relaxed) {
            full.decor = decor;
            *FULL.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::sync::Arc::new(full));
        }
        core
    })
}

/// Общая полная раскладка (с мешами). Если меши уже отпущены — строит заново (долго).
pub fn shared_full() -> std::sync::Arc<Layout> {
    shared();
    if let Some(full) = FULL.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return full.clone();
    }
    warn!("Меши уровня уже отпущены — строим уровень ещё раз");
    std::sync::Arc::new(build_active())
}

/// Меши уровня больше никому не нужны: отпустить их, как только последний читатель закончит.
/// Возвращает true, когда отпущены (или их и не было).
pub fn release_meshes() -> bool {
    let mut full = FULL.lock().unwrap_or_else(|e| e.into_inner());
    if full.as_ref().is_some_and(|f| std::sync::Arc::strong_count(f) > 1) {
        return false;
    }
    if full.take().is_some() {
        info!("Меши уровня отпущены");
    }
    true
}

/// Клиент: отпускает меши уровня, когда город нарисован, а звук и карта прочитали их.
pub fn release_meshes_after_start(mut done: Local<bool>) {
    if !*done {
        *done = release_meshes();
    }
}

/// Клиент: коллизии уровня (ресурс [`LevelColliders`]). Ставятся в `finish` — после того как
/// `GraphicsPlugin::finish` загрузит фотоматериалы: город тем временем строится в фоне ([`prebuild`]).
pub struct LevelCollidersPlugin;

impl Plugin for LevelCollidersPlugin {
    fn build(&self, _app: &mut App) {}

    fn finish(&self, app: &mut App) {
        app.insert_resource(level_colliders());
    }
}

/// Полная раскладка активного уровня (своя копия, с мешами).
pub fn layout() -> Layout {
    (*shared_full()).clone()
}

/// Размер клетки плит-коллизий крыши (см. [`Builder::roof_cover`]), м.
const ROOF_CELL: f32 = 0.25;
/// Толщина плиты-коллизии крыши, м (чуть толще черепицы с обрешёткой).
const ROOF_SLAB: f32 = 0.12;
/// Шаг, с которым округляется высота плиты (соседние плиты одной высоты сливаются), м.
const ROOF_Q: f32 = 0.02;

/// Насколько скат треугольника опускается от середины клетки `cs` до её самого низкого угла.
fn tri_drop(t: &[Vec3; 3], cs: Vec2) -> f32 {
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    if n.y.abs() < 1e-6 {
        return 0.0;
    }
    ((n.x / n.y).abs() * cs.x + (n.z / n.y).abs() * cs.y) / 2.0
}

/// Высота треугольника над точкой плана `p` (x, z), если точка внутри его проекции.
fn tri_height_at(t: &[Vec3; 3], p: Vec2) -> Option<f32> {
    let (a, b, c) = (t[0].xz(), t[1].xz(), t[2].xz());
    let d = (b.y - c.y) * (a.x - c.x) + (c.x - b.x) * (a.y - c.y);
    if d.abs() < 1e-9 {
        return None;
    }
    let l1 = ((b.y - c.y) * (p.x - c.x) + (c.x - b.x) * (p.y - c.y)) / d;
    let l2 = ((c.y - a.y) * (p.x - c.x) + (a.x - c.x) * (p.y - c.y)) / d;
    let l3 = 1.0 - l1 - l2;
    const E: f32 = -1e-5;
    (l1 >= E && l2 >= E && l3 >= E).then(|| l1 * t[0].y + l2 * t[1].y + l3 * t[2].y)
}

/// Коллайдеры Херсонеса (для тестов других модулей: торговцы, лотки).
#[cfg(test)]
pub fn city_colliders() -> LevelColliders {
    match active() {
        LevelKind::Chersonesus => colliders(shared()),
        LevelKind::Castle => colliders(city::city_layout()),
    }
}

/// Коллизии из раскладки. Принимает и свою раскладку, и общую (`&Layout`).
pub fn colliders(layout: impl std::borrow::Borrow<Layout>) -> LevelColliders {
    let layout = layout.borrow();
    let mut boxes: Vec<Aabb> = layout.blocks.iter().filter(|b| b.solid).map(|b| b.aabb).collect();
    boxes.extend(layout.invisible.iter().copied());
    boxes.extend(layout.roofs.iter().map(|b| b.aabb));
    let doors = layout.doors.iter().map(|d| (d.closed_box(), d.open)).collect();
    // Ставни лавок днём вынуты из проёма (см. `doors::DoorLeaf::removable`): у открытых коробок нет.
    let shutters: std::collections::HashSet<u32> = layout.shops.iter().filter_map(|s| s.door).collect();
    let leaves = layout
        .doors
        .iter()
        .enumerate()
        .filter(|(id, _)| !shutters.contains(&(*id as u32)))
        .flat_map(|(id, d)| d.open_boxes().into_iter().map(move |b| (b, id as u32)))
        .collect();
    let bodies = layout.residents.iter().map(Resident::body).collect();
    let mut switches = Vec::new();
    for (g, group) in layout.switches.iter().enumerate() {
        switches.extend(group.blocks.iter().filter(|b| b.solid).map(|b| (b.aabb, g as u32)));
        switches.extend(group.invisible.iter().map(|a| (*a, g as u32)));
    }
    let groups = layout.switches.len();
    let level = LevelColliders::with_leaves(boxes, layout.ground.clone(), doors, leaves, bodies, switches, groups);
    // Двери стройплощадок: пока дом не достроен, створок нет (их навешивают вместе с домом).
    for e in layout.estates.iter().filter(|e| e.site.is_some()) {
        for d in &e.doors {
            level.set_door_leafless(*d as usize, true);
        }
    }
    // Пока мир не загружен — пепелища на всех стройплощадках.
    for (g, group) in layout.switches.iter().enumerate() {
        if matches!(group.key, SwitchKey::Site { stage: 0, .. }) {
            level.set_switch(g, true);
        }
    }
    level
}

pub fn level_colliders() -> LevelColliders {
    colliders(shared())
}

/// Точки появления игроков.
pub fn spawn_point(index: usize) -> Vec3 {
    match active() {
        LevelKind::Chersonesus => city::spawn_point(index),
        LevelKind::Castle => castle::spawn_point(index),
    }
}

/// Где ставить враждебных NPC (открытые места, далеко от появления игроков).
/// Подробнее (с фракциями) — [`npc_posts`].
pub fn npc_spawn_hints() -> Vec<Vec3> {
    match active() {
        LevelKind::Chersonesus => places::npc_posts().into_iter().filter(|p| p.group.hostile()).map(|p| p.pos).collect(),
        LevelKind::Castle => castle::npc_spawn_hints(),
    }
}

/// Предметы меньше этого (по большей стороне рамки), м, — «мелочь»: делится по клеткам
/// [`DetailSplit::cell`]. Стены, крыши и полы — крупнее, они — по клеткам [`SHELL_CELL`].
const SHELL_MIN: f32 = 4.0;
/// Сторона клетки для крупного, м: каждый предмет целиком в клетке своей середины.
const SHELL_CELL: f32 = 32.0;

/// Как делить уровень на меши (переменные окружения — для замеров на ПК).
#[derive(Clone, Copy, Debug)]
struct DetailSplit {
    /// Сторона клетки, м (`MRPG_DETAIL_CELL`, по умолчанию 32, без кучек — 16; 0 — не делить).
    cell: Option<f32>,
    /// Крупное — тоже по клеткам, [`SHELL_CELL`] (`MRPG_SHELL_CELL=0` — целыми участками и без
    /// копий для дали, как раньше).
    shell: bool,
    /// `MRPG_NOCPUCULL=1`: клетки мелочи отсекает только видеокарта (без проверок на процессоре).
    no_cpu_culling: bool,
    /// Упрощённые копии клеток для дали (`MRPG_LOD=0` — без них, как раньше), см. `detail_lod`.
    lod: bool,
    /// Вещи клетки — ещё и по кучкам, чтобы спрятанного рисовалось меньше (`MRPG_CLUSTERS=0` —
    /// клетка одним мешем), см. `clusters`.
    cluster: bool,
}

impl DetailSplit {
    fn from_env() -> Self {
        let no_cpu_culling = std::env::var("MRPG_NOCPUCULL").is_ok_and(|v| v.trim() == "1");
        let off = |name: &str| std::env::var(name).is_ok_and(|v| v.trim() == "0");
        let cell = match std::env::var("MRPG_DETAIL_CELL").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            Some(c) if c <= 0.0 => None,
            Some(c) => Some(c.clamp(4.0, CHUNK)),
            None => Some(if off("MRPG_CLUSTERS") { 16.0 } else { 32.0 }),
        };
        let s = DetailSplit { cell, shell: !off("MRPG_SHELL_CELL"), no_cpu_culling, lod: cell.is_some() && !off("MRPG_LOD"), cluster: !off("MRPG_CLUSTERS") };
        info!("Уровень по клеткам: {s:?}");
        s
    }
}

/// Готовый к отправке в видеокарту меш декора.
struct DecorMesh {
    mat: Mat,
    /// Начало координат меша в мире (у клеток — около середины рамки, у целых участков — ноль).
    origin: Vec3,
    mesh: Mesh,
    /// Клетка (а не целый участок).
    cell: bool,
    /// Упрощённые копии клетки для дали по возрастанию допуска: (допуск, м; меш — `None`, если
    /// всё в клетке мельче допуска и дальше клетка не видна).
    lods: Vec<(f32, Option<Mesh>)>,
    /// Докуда от начала координат тянется клетка по осям, м (для выбора ступени, см. `detail_lod`).
    half: Vec3,
    /// Крупное: стены, крыши и полы (предметы от [`SHELL_MIN`]).
    shell: bool,
    /// Рамки вещей в мире, по нескольку вместе (`cover`); пусто — одна общая.
    things: Vec<(Vec3, Vec3)>,
}

/// Допуски ступеней упрощения клеток для дали, м: первая — из полной геометрии, каждая следующая —
/// из предыдущей с остатком допуска. Ступень с допуском `e` видна только там, где `e` меньше
/// полпикселя (`detail_lod`): при 1080 строках и обзоре 80° — с ~26, ~103, ~257 и ~643 м.
const LOD_ERRORS: [f32; 4] = [0.02, 0.08, 0.2, 0.5];

/// Допуски ступеней. В тестах их можно задать (`MRPG_LOD_STEPS=0.02,0.04,…`), чтобы сравнить наборы.
fn lod_errors() -> Vec<f32> {
    #[cfg(test)]
    if let Ok(v) = std::env::var("MRPG_LOD_STEPS") {
        return v.split(',').map(|e| e.trim().parse().unwrap()).collect();
    }
    LOD_ERRORS.to_vec()
}

/// Допуск нормали у упрощённой земли (длина разности единичных векторов), 0,01 ≈ 0,6°.
const GROUND_NORMAL_DEV: f32 = 0.01;
/// Клетки мельче (в треугольниках) не упрощаем: выигрыша почти нет, а мешей и памяти больше.
const LOD_MIN_TRIS: usize = 60;
/// Ступень берётся, только если в ней не больше 3/4 треугольников предыдущей.
const LOD_KEEP: f32 = 0.75;

/// Меши декора по кускам «материал × участок 64 м». С `cell` каждый кусок делится: мелочь
/// (утварь, мебель, товары, снопы — 19 из 20 млн треугольников города) раскладывается по клеткам
/// `cell` × `cell` м, крупное (стены, крыши, полы — предметы от [`SHELL_MIN`]) — по клеткам
/// [`SHELL_CELL`] (предметы одного материала из соседних участков, попавшие в одну клетку, — в
/// один меш). Тогда тень факела, каскад солнца и камера рисуют только клетки, которые задевают,
/// а не весь участок 64 × 64 м. Каждый предмет целиком в одной клетке, его вершины, нормали, UV
/// и варианты текстур те же — картинка не меняется. Работа идёт на всех ядрах.
fn build_decor_meshes(decor: Vec<((Mat, Chunk), MeshBuilder)>, how: DetailSplit) -> Vec<DecorMesh> {
    let t0 = std::time::Instant::now();
    let pieces = decor.len();
    // Неделимые куски — готовые меши; остальное — по клеткам, ещё не собранное.
    let split = par_map(decor, |((mat, chunk), mb)| split_piece(mat, chunk, mb, how));
    let mut out = Vec::new();
    let mut cells: std::collections::BTreeMap<CellKey, MeshBuilder> = std::collections::BTreeMap::new();
    for (whole, parts) in split {
        out.extend(whole);
        for (key, mb) in parts {
            match cells.entry(key) {
                std::collections::btree_map::Entry::Vacant(e) => {
                    e.insert(mb);
                }
                std::collections::btree_map::Entry::Occupied(mut e) => {
                    let m = e.get_mut();
                    m.mark(0);
                    m.append(mb);
                }
            }
        }
    }
    let shells = cells.keys().filter(|k| k.1).count();
    let details = cells.len() - shells;
    let cells = par_map(cells.into_iter().collect(), |((mat, shell, _, _), mb): (CellKey, MeshBuilder)| {
        // Земля — сплошной ковёр, делить нечего.
        if !how.cluster || mat == Mat::Terrain {
            return vec![level_cell(mat, shell, mb, how.lod)];
        }
        let mut things: Vec<Vec<(Vec3, Vec3)>> = Vec::new();
        let parts = mb.split_by(|all| {
            let of = clusters::clusters(all);
            things.resize_with(of.iter().max().map_or(0, |m| *m as usize + 1), Vec::new);
            all.iter().zip(&of).for_each(|(t, k)| things[*k as usize].push((t.0, t.1)));
            of
        });
        parts.into_iter().map(|(k, m)| DecorMesh { things: cover::heaps(std::mem::take(&mut things[k as usize])), ..level_cell(mat, shell, m, how.lod) }).collect()
    });
    out.extend(cells.into_iter().flatten());
    let steps: usize = out.iter().map(|m| m.lods.iter().filter(|(_, l)| l.is_some()).count()).sum();
    info!(
        "Меши декора: {pieces} кусков → {} мешей (клеток крупного {shells}, мелочи {details}, упрощённых копий {steps}), {:.2} с",
        out.len(),
        t0.elapsed().as_secs_f32()
    );
    out
}

/// Клетка уровня: полная геометрия и, если клетка не мала, упрощённые копии для дали
/// ([`LOD_ERRORS`]). Все ступени — вокруг середины клетки: по ней меряется расстояние, так что
/// ступени сменяют друг друга на одном и том же расстоянии, без щелей и наложений. Пустая
/// ступень (вся мелочь клетки мельче допуска) не рисуется: клетка дальше просто не видна.
/// У крупного (`shell`) края поверхностей на месте: их продолжение — в соседних клетках.
fn level_cell(mat: Mat, shell: bool, mb: MeshBuilder, lod: bool) -> DecorMesh {
    let (a, b) = mb.bounds().unwrap_or_default();
    let mut origin = cell_origin(a, b);
    if mat == Mat::Terrain {
        // Горы карты выше ста метров, а кромки соседних участков должны сойтись до последнего
        // знака, поэтому высоты остаются как есть (x и z у сетки ровные, их сдвиг не округляет).
        origin.y = 0.0;
    }
    let half = (b - origin).max(origin - a);
    let mut steps: Vec<(f32, Vec<u32>)> = Vec::new();
    if lod && mb.tri_count() >= LOD_MIN_TRIS {
        // Кустик зелени — десятки листьев вокруг одного стебля: издали это пятно, и ширина его
        // листьев порознь не сверяется. Земля — сплошной ковёр, тонкого в ней нет.
        let islands = (!matches!(mat, Mat::HerbGreen | Mat::HerbSilver | Mat::Terrain)).then(|| mb.islands());
        for e in lod_errors() {
            let (done, src) = steps.last().map_or((0.0, mb.indices()), |(d, s)| (*d, s.as_slice()));
            // Землю шейдер красит по крутизне (трава, голая земля, скала) — ей допуск нормали строже.
            let normal_dev = if matches!(mat, Mat::Earth | Mat::Terrain) { GROUND_NORMAL_DEV } else { geom::LOD_NORMAL_DEV };
            let s = mb.simplified(islands.as_ref(), src, e, e - done, normal_dev, shell);
            if s.len() as f32 <= src.len() as f32 * LOD_KEEP {
                steps.push((e, s));
            }
        }
    }
    let lods = steps.into_iter().map(|(e, s)| (e, (!s.is_empty()).then(|| finish_mesh(mat, mb.picked(&s).0, origin)))).collect();
    DecorMesh { mat, origin, mesh: finish_mesh(mat, mb, origin), cell: true, lods, half, shell, things: Vec::new() }
}

/// Начало координат меша клетки с рамкой [a, b] — в целых метрах около середины. Тогда сдвиг
/// вершин в клетку и обратно (на видеокарте) их не округляет: вершины, общие у двух клеток,
/// попадают в одну точку, и между клетками нет щелей.
fn cell_origin(a: Vec3, b: Vec3) -> Vec3 {
    ((a + b) * 0.5).round()
}

/// `f` над каждым элементом на всех ядрах; порядок результатов — как у `items`.
fn par_map<T: Send, R: Send>(items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8);
    let queue = std::sync::Mutex::new(items.into_iter().enumerate());
    let mut done: Vec<(usize, R)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let next = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                        let Some((i, item)) = next else { break };
                        done.push((i, f(item)));
                    }
                    done
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// Неделимый кусок (весь участок), готовый к отправке в видеокарту.
fn whole_piece(mat: Mat, mb: MeshBuilder) -> DecorMesh {
    DecorMesh { mat, origin: Vec3::ZERO, mesh: finish_mesh(mat, mb, Vec3::ZERO), cell: false, lods: Vec::new(), half: Vec3::ZERO, shell: false, things: Vec::new() }
}

/// Меш декора из геометрии (в мировых координатах): сдвиг против мерцания, начало координат — в
/// `origin`, и только для видеокарты.
fn finish_mesh(mat: Mat, mb: MeshBuilder, origin: Vec3) -> Mesh {
    let mut mesh = mb.build();
    // Против мерцания: грани разных материалов, лежащие в одной плоскости, чуть
    // разводим по нормали (ковёр над полом, штукатурка над камнем). Сдвиг в геометрии,
    // а не `depth_bias` материала: тот плодит варианты конвейеров и тормозит прогрев шейдеров.
    crate::graphics::push_along_normals(&mut mesh, crate::graphics::depth_rank(mat));
    if origin != Vec3::ZERO {
        mesh.translate_by(-origin);
    }
    // Геометрия уровня неизменна: после загрузки в видеокарту копию в памяти отпускаем.
    mesh.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
    mesh
}

/// Клетка уровня: материал, крупное ли в ней ([`SHELL_MIN`]), номер клетки по x и по z.
type CellKey = (Mat, bool, i32, i32);

/// Один кусок «материал × участок»: весь кусок, если его не делим, или его предметы по клеткам
/// (см. [`build_decor_meshes`]).
fn split_piece(mat: Mat, chunk: Chunk, mb: MeshBuilder, how: DetailSplit) -> (Option<DecorMesh>, Vec<(CellKey, MeshBuilder)>) {
    if mb.is_empty() {
        return (None, Vec::new());
    }
    // Огромные плиты (пол на весь мир) — целиком, как раньше.
    let Some(cell) = how.cell.filter(|_| chunk != (i16::MAX, i16::MAX)) else {
        return (Some(whole_piece(mat, mb)), Vec::new());
    };
    // Земля за городом — одним мешем на участок, но с копиями для дали: на крутых местах её сетка
    // в полтора метра, и в сотне метров от камеры её треугольники мельче точки экрана.
    if mat == Mat::Terrain {
        if !(how.shell && how.lod) {
            return (Some(whole_piece(mat, mb)), Vec::new());
        }
        return (None, vec![((mat, true, chunk.0 as i32, chunk.1 as i32), mb)]);
    }
    let mut parts = mb.split_parts(|a, b| {
        let shell = (b - a).max_element() >= SHELL_MIN;
        if shell && !how.shell {
            return None;
        }
        let side = if shell { SHELL_CELL } else { cell };
        let c = (a + b) * 0.5 / side;
        Some((mat, shell, c.x.floor() as i32, c.z.floor() as i32))
    });
    let whole = parts.iter().position(|(k, _)| k.is_none()).map(|i| whole_piece(mat, parts.swap_remove(i).1));
    (whole, parts.into_iter().filter_map(|(k, part)| Some((k?, part))).collect())
}

/// Клиент: создаёт меши, материалы и свет для уровня.
/// Модели обстановки уровня ([`Layout::props`]): одна загрузка glb на вид, экземпляры делят
/// меш и текстуры.
pub fn spawn_level_props(mut commands: Commands, server: Res<AssetServer>) {
    let mut loaded: HashMap<&'static str, Handle<bevy::world_serialization::WorldAsset>> = HashMap::new();
    for p in &shared_full().props {
        let h = loaded.entry(p.model).or_insert_with(|| server.load(GltfAssetLabel::Scene(0).from_asset(format!("models/props/{}.glb", p.model)))).clone();
        let rot = Quat::from_rotation_arc(Vec3::X, p.along.normalize_or(Vec3::X));
        commands.spawn((bevy::world_serialization::WorldAssetRoot(h), Transform { translation: p.pos, rotation: rot, scale: p.scale }, LevelProp));
    }
}

/// Корень модели обстановки.
#[derive(Component)]
pub struct LevelProp;

/// Дерево и ткань не блестят: у материалов из glb отражение по умолчанию как у пластика
/// (0.5), и в комнате рама койки серебрилась от неба. Подменяем один раз на каждый материал.
pub fn matte_level_props(
    mut cache: Local<HashMap<AssetId<StandardMaterial>, Handle<StandardMaterial>>>,
    props: Query<(), With<LevelProp>>,
    parents: Query<&ChildOf>,
    mut added: Query<(Entity, &mut MeshMaterial3d<StandardMaterial>), Added<MeshMaterial3d<StandardMaterial>>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (e, mut m) in &mut added {
        if !parents.iter_ancestors(e).any(|a| props.contains(a)) {
            continue;
        }
        if let Some(h) = cache.get(&m.0.id()) {
            m.0 = h.clone();
            continue;
        }
        let Some(mut sm) = materials.get(&m.0).cloned() else { continue };
        sm.reflectance = 0.2;
        let h = materials.add(sm);
        cache.insert(m.0.id(), h.clone());
        cache.insert(h.id(), h.clone());
        m.0 = h;
    }
}

pub fn spawn_level(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut surfaces: ResMut<Assets<crate::graphics::SurfaceMaterial>>,
    mut glass_mats: ResMut<Assets<crate::graphics::GlassMaterial>>,
    mut flame_mats: ResMut<Assets<crate::graphics::FlameMaterial>>,
    mut smoke_mats: ResMut<Assets<crate::smoke::SmokeMaterial>>,
    mut window_mats: ResMut<Assets<StandardMaterial>>,
    settings: Res<crate::settings::Settings>,
) {
    let layout = shared_full();
    commands.insert_resource(crate::vegetation::PendingPlants(layout.plants.clone()));
    // Меши общей раскладки ещё читают звук и карта: берём свою копию.
    let mut decor = layout.decor.clone();

    // Все коробки и декор одного материала на одном участке — в один меш.
    for block in &layout.blocks {
        let size = block.aabb.max - block.aabb.min;
        // Огромные плиты (пол на весь мир) — отдельно, иначе их участок будет виден всегда.
        let chunk = if size.x > CHUNK * 2.0 || size.z > CHUNK * 2.0 { (i16::MAX, i16::MAX) } else { chunk_of((block.aabb.min + block.aabb.max) / 2.0) };
        let m = decor.entry((block.mat, chunk)).or_default();
        m.mark(block.variant);
        m.cuboid(block.aabb.min, block.aabb.max);
    }
    decor.values_mut().for_each(|m| m.mark(0));
    if let Some(ground) = &layout.ground {
        terrain::terrain_meshes(ground, &mut decor);
    }
    // Море — свой материал и своя сетка вокруг камеры (см. water.rs).
    if let Some(y) = layout.water_y {
        commands.insert_resource(crate::water::SeaLevel(y));
    }
    // Дым из очагов и горнов: над крышей, если очаг под черепицей.
    let roofs: Vec<[Vec3; 3]> = decor.iter().filter(|((m, _), _)| *m == Mat::Tile).flat_map(|(_, mb)| mb.triangles()).collect();
    let forges: Vec<Vec3> = layout.forges.iter().map(|f| f.fire).collect();
    let smoke = crate::smoke::smoke_sources(&layout.hearths, &forges, &roofs);
    crate::smoke::spawn_smoke(&mut commands, &mut meshes, &mut smoke_mats, &smoke);
    let mut decor: Vec<((Mat, Chunk), MeshBuilder)> = decor.into_iter().collect();
    decor.sort_by_key(|(k, _)| *k);
    let mut materials: HashMap<Mat, Handle<crate::graphics::SurfaceMaterial>> = HashMap::new();
    let split = DetailSplit::from_env();
    let parts = build_decor_meshes(decor, split);
    let tiles = shadow_tiles::start(&parts, settings.shadows);
    let tiled = tiles.is_some();
    if let Some(tiles) = tiles {
        commands.insert_resource(tiles);
    }
    let covered = cover::enabled();
    if covered {
        commands.insert_resource(cover::SunCover::new(&parts));
    }
    for (id, part) in parts.into_iter().enumerate() {
        let mat = part.mat;
        let in_tile = tiled && shadow_tiles::covers(&part);
        let handle = materials.entry(mat).or_insert_with(|| surfaces.add(crate::graphics::surface_material(mat))).clone();
        // Рамку для отсечения считаем заранее: после загрузки в видеокарту копии меша в памяти не будет.
        let aabb = bevy::camera::primitives::MeshAabb::get_aabb(&part.mesh);
        let full = meshes.add(part.mesh);
        let mut e = commands.spawn((Mesh3d(full.clone()), MeshMaterial3d(handle), Transform::from_translation(part.origin)));
        if let Some(aabb) = aabb {
            e.insert(aabb);
        }
        if matches!(mat, Mat::Coals | Mat::Water) {
            e.insert(NotShadowCaster);
        }
        if in_tile {
            e.insert(shadow_tiles::InShadowTile);
        }
        if covered {
            e.insert(cover::InTown(id as u32));
        }
        if part.cell {
            // Клетка с одной-двумя мелочами сама мала, и `settings::detail_ranges` прятала бы её
            // вдали — а склеенная мелочь города всегда была видна на всю дальность. Так и оставляем.
            e.insert(crate::settings::NoDetailRange);
            // Ступени упрощения: `detail_lod` подменяет меш по расстоянию до камеры. Рамка —
            // всегда полной геометрии (вершины копий — её подмножество), Bevy её не пересчитывает.
            if !part.lods.is_empty() {
                let steps = part.lods.into_iter().map(|(err, m)| (err, m.map(|m| meshes.add(m)))).collect();
                e.insert((crate::detail_lod::DetailLod::new(full, steps, part.half), bevy::camera::visibility::NoAutoAabb));
            }
            if split.no_cpu_culling {
                e.insert(bevy::camera::visibility::NoCpuCulling);
            }
        }
    }

    // Переключаемая геометрия (стройки, обстановка купленных домов): скрыта, пока группа выключена.
    for (g, group) in layout.switches.iter().enumerate() {
        let mut by_mat: HashMap<Mat, MeshBuilder> = HashMap::new();
        for block in &group.blocks {
            let m = by_mat.entry(block.mat).or_default();
            m.mark(block.variant);
            m.cuboid(block.aabb.min, block.aabb.max);
        }
        for (mat, mb) in &group.decor {
            let m = by_mat.entry(*mat).or_default();
            m.mark(0);
            m.append(mb.clone());
        }
        for (mat, mb) in by_mat {
            if mb.is_empty() {
                continue;
            }
            let handle = materials.entry(mat).or_insert_with(|| surfaces.add(crate::graphics::surface_material(mat))).clone();
            commands.spawn((Mesh3d(meshes.add(mb.build())), MeshMaterial3d(handle), Transform::IDENTITY, Visibility::Hidden, SwitchVisual(g as u32)));
        }
        for lamp in &group.lamps {
            commands.spawn((
                PointLight { color: lamp.color, intensity: lamp.intensity, range: lamp.range, shadow_maps_enabled: false, ..default() },
                Transform::from_translation(lamp.pos),
                Visibility::Hidden,
                SwitchVisual(g as u32),
            ));
        }
    }

    // Двери и жители.
    let wood = materials.entry(Mat::Wood).or_insert_with(|| surfaces.add(crate::graphics::surface_material(Mat::Wood))).clone();
    let iron = materials.entry(Mat::Iron).or_insert_with(|| surfaces.add(crate::graphics::surface_material(Mat::Iron))).clone();
    let oak = materials.entry(Mat::GateOak).or_insert_with(|| surfaces.add(crate::graphics::surface_material(Mat::GateOak))).clone();
    crate::doors::spawn_door_leaves(&mut commands, &mut meshes, wood, iron, oak, &layout.doors);
    crate::residents::spawn_residents(&mut commands, &layout.residents);

    // Витражи (двусторонние, не отбрасывают тень — свет проходит в окна).
    for kind in [GlassKind::Lancet, GlassKind::Rose] {
        let mut mb = MeshBuilder::default();
        for pane in layout.glass.iter().filter(|p| p.kind == kind) {
            mb.polygon(&pane.pts, &pane.uvs, pane.normal);
            mb.polygon(&pane.pts, &pane.uvs, -pane.normal);
        }
        if mb.is_empty() {
            continue;
        }
        commands.spawn((
            Mesh3d(meshes.add(mb.build())),
            MeshMaterial3d(glass_mats.add(crate::graphics::glass_material(kind == GlassKind::Rose))),
            Transform::IDENTITY,
            NotShadowCaster,
        ));
    }

    // Факелы: железный держатель, пламя-билборд и мерцающий свет.
    let mut holders = MeshBuilder::default();
    for t in layout.torches.iter().filter(|t| t.fire == 0.0) {
        let base = t.pos - Vec3::Y * 0.35;
        if t.out != Vec3::ZERO {
            let wall = base - t.out * 0.35;
            holders.beam(wall + Vec3::Y * -0.25, base, 0.03, 0.03, Vec3::Y);
            holders.cuboid(wall - Vec3::splat(0.08) - Vec3::Y * 0.3, wall + Vec3::splat(0.08) - Vec3::Y * 0.1);
        }
        holders.prism(base - Vec3::Y * 0.25, 0.05, 0.3, 6);
        holders.prism(base + Vec3::Y * 0.02, 0.1, 0.12, 6);
    }
    if !holders.is_empty() {
        commands.spawn((Mesh3d(meshes.add(holders.build())), MeshMaterial3d(surfaces.add(crate::graphics::surface_material(Mat::Iron)))));
    }
    let flame_mesh = meshes.add(Rectangle::new(0.42, 0.75));
    let flame = flame_mats.add(crate::graphics::FlameMaterial::default());
    for (i, t) in layout.torches.iter().enumerate() {
        // Костры и очаги (realism-пресеты): языки пламени над углями, не факел.
        if t.fire > 0.0 {
            crate::graphics::spawn_fire(&mut commands, flame_mesh.clone(), flame.clone(), t.pos, t.fire, i as f32 * 1.7);
            continue;
        }
        // Чаша скобы — верх держателя (см. выше: основание на 0.35 ниже, чаша 0.02..0.14).
        crate::graphics::spawn_flame(&mut commands, t.pos - Vec3::Y * 0.27, t.out, i as f32 * 1.7);
    }
    // Ночью в части окон горит свет: тёплое свечение за деревянной решёткой (не у всех — кто-то спит).
    let mut glow = MeshBuilder::default();
    for (i, w) in layout.windows.iter().enumerate() {
        if crate::world_clock::unit(i as u64, 0x3D0) < 0.45 {
            glow.cuboid(w.min, w.max);
        }
    }
    if !glow.is_empty() {
        let mat = window_mats.add(StandardMaterial {
            base_color: Color::BLACK,
            emissive: LinearRgba::BLACK,
            perceptual_roughness: 1.0,
            double_sided: true,
            cull_mode: None,
            ..default()
        });
        commands.insert_resource(crate::daylight::WindowGlow(mat.clone()));
        commands.spawn((Mesh3d(meshes.add(glow.build())), MeshMaterial3d(mat), Transform::IDENTITY, Visibility::Hidden, NotShadowCaster, crate::daylight::WindowGlowMesh));
    }
    for lamp in &layout.lamps {
        commands.spawn((
            PointLight { color: lamp.color, intensity: lamp.intensity, range: lamp.range, shadow_maps_enabled: false, ..default() },
            Transform::from_translation(lamp.pos),
            crate::graphics::Flicker { base: lamp.intensity, phase: lamp.pos.x + lamp.pos.z },
        ));
    }
}



#[cfg(test)]
mod roof_tests {
    use super::*;
    use crate::collision::Body;
    use city::kit::{self, Rect};

    /// Материалы кровли (те же, что считает крышей звук: черепица, сланец, солома, войлок).
    fn roof_mat(m: Mat) -> bool {
        matches!(m, Mat::Tile | Mat::Roof | Mat::Thatch | Mat::Felt)
    }

    /// Ноги тела, упавшего сверху в точку (x, z) с высоты `from`.
    fn drop_at(level: &LevelColliders, x: f32, z: f32, from: f32) -> (Vec3, bool) {
        let mut feet = Vec3::new(x, from, z);
        let mut grounded = false;
        for _ in 0..400 {
            grounded = level.move_body(&Body::STANDING, &mut feet, Vec3::new(0.0, -0.1, 0.0), grounded).grounded;
        }
        (feet, grounded)
    }

    /// Дом 6 × 8 м под двускатной крышей: пол, крыша (скаты, свес 0,4 м), стен нет.
    fn test_house(ridge_x: bool) -> (LevelColliders, Rect) {
        let mut b = Builder::new();
        b.solid([-30.0, -1.0, -30.0], [30.0, 0.0, 30.0], Mat::Stone);
        let r = Rect::new(-3.0, -4.0, 3.0, 4.0);
        kit::gable_roof(&mut b, r, 3.0, 1.6, ridge_x, 0.4, Mat::Rubble);
        (colliders(b.finish()), r)
    }

    #[test]
    fn stands_on_gable_roof_and_walks_to_ridge() {
        for ridge_x in [true, false] {
            let (level, r) = test_house(ridge_x);
            // Высота ската над точкой (по наружным граням стен — `r`, свес — дальше).
            let half = if ridge_x { r.d() / 2.0 } else { r.w() / 2.0 };
            let surface = |x: f32, z: f32| {
                let off = if ridge_x { (z - r.cz()).abs() } else { (x - r.cx()).abs() };
                3.0 + 1.6 * (1.0 - off / half)
            };
            for (x, z) in [(0.0, 0.0), (1.0, -3.2), (-2.4, 2.5), (2.9, 0.7), (-1.5, -1.5)] {
                let (feet, grounded) = drop_at(&level, x, z, 12.0);
                assert!(grounded, "не стоит на крыше в ({x}, {z})");
                // Тело-коробка (полширины 0,3 м) опирается на скат в самой высокой точке своего следа;
                // плита клетки лежит по её низу — ниже не больше чем на подъём ската по клетке (0,4 × 0,25 м).
                // На коньке — ряд калиптеров, он на 0,1 м выше скатов.
                let up = (0..=6).flat_map(|i| (0..=6).map(move |k| (x - 0.3 + i as f32 * 0.1, z - 0.3 + k as f32 * 0.1))).map(|(a, c)| surface(a, c)).fold(f32::MIN, f32::max).min(4.6);
                assert!(feet.y > up - 0.4 * ROOF_CELL - ROOF_Q - 0.01 && feet.y < up + if up > 4.5 { 0.12 } else { 0.02 }, "в ({x}, {z}) стоит на {}, скат под телом до {up}", feet.y);
            }
            // От карниза вверх по скату — до конька (шаг между плитами меньше ступеньки).
            let (start, dir) = if ridge_x { (Vec3::new(0.0, 0.0, r.z0 + 0.1), Vec3::Z) } else { (Vec3::new(r.x0 + 0.1, 0.0, 0.0), Vec3::X) };
            let (mut feet, mut grounded) = drop_at(&level, start.x, start.z, 6.0);
            for _ in 0..200 {
                grounded = level.move_body(&Body::STANDING, &mut feet, dir * 0.05 + Vec3::Y * -0.1, grounded).grounded;
                if feet.dot(dir) >= 0.0 {
                    break;
                }
            }
            assert!(feet.dot(dir) >= -0.05 && feet.y > 4.4, "не дошёл до конька: {feet}");
        }
    }

    #[test]
    fn steps_on_roof_sound_like_tiles() {
        let mut b = Builder::new();
        b.solid([-30.0, -1.0, -30.0], [30.0, 0.0, 30.0], Mat::Stone);
        kit::gable_roof(&mut b, Rect::new(-3.0, -4.0, 3.0, 4.0), 3.0, 1.6, true, 0.4, Mat::Rubble);
        let layout = b.finish();
        let (feet, _) = drop_at(&colliders(&layout), 0.5, -2.0, 10.0);
        let map = crate::audio::surface::SurfaceMap::build(&layout);
        assert_eq!(map.surface_at(feet), crate::audio::surface::Surface::Tile, "на крыше {feet}");
    }

    #[test]
    fn roof_does_not_shrink_the_room_below() {
        let (level, r) = test_house(true);
        // Под крышей (у самых стен — где скат ниже всего) человек ходит и прыгает, не задевая плит.
        for z in [r.z0 + 0.6, r.cz(), r.z1 - 0.6] {
            let mut feet = Vec3::new(r.x0 + 0.5, 0.0, z);
            for _ in 0..200 {
                level.move_body(&Body::STANDING, &mut feet, Vec3::new(0.05, -0.01, 0.0), true);
            }
            assert!(feet.x > r.x1 + 3.0, "упёрся под крышей: {feet}");
        }
        assert!(level.body_is_free(&Body::STANDING, Vec3::new(0.0, 1.0, r.z0 + 0.6)), "прыжок у стены упирается в крышу");
        // Плиты одной высоты слиты: по полосе на ряд клеток, а не по коробке на клетку.
        assert!(level.0.len() < 2 + 2 * (8.8f32 / ROOF_CELL).ceil() as usize + 2, "плит {}", level.0.len());
    }

    /// В городе в ходу все варианты текстур: у черепицы (остаток от деления номера на 3) и у
    /// стен домов (частное) каждого из трёх — заметная доля, а не один на весь город.
    #[test]
    fn city_uses_every_texture_variant() {
        let layout = city::city_layout();
        let mut roofs = [0usize; 3];
        for ((mat, _), mb) in &layout.decor {
            if *mat == Mat::Tile {
                for (v, n) in mb.variant_counts().iter().enumerate() {
                    assert!(*n == 0 || v < VARIANTS as usize, "вариант {v} вне диапазона");
                    roofs[v % 3] += n;
                }
            }
        }
        let mut walls = [0usize; 3];
        for b in &layout.blocks {
            assert!(b.variant < VARIANTS);
            if b.mat == Mat::Rubble || b.mat.plastered() {
                walls[(b.variant / 3) as usize] += 1;
            }
        }
        for (what, n) in [("черепица", roofs), ("стены", walls)] {
            let total: usize = n.iter().sum();
            assert!(n.iter().all(|k| *k * 5 > total), "{what}: варианты распределены неровно: {n:?}");
        }
    }

    /// Каждая крыша уровня (черепица, сланец, солома, войлок — всё, что не отвесно и не мелочь)
    /// держит человека: прямо под её поверхностью твердь. Готовые дома на стройках — тоже.
    #[test]
    fn every_roof_has_collision() {
        for (layout, enough) in [(city::city_layout(), 10_000), (castle::castle_layout(), 300)] {
            let level = colliders(&layout);
            let mut decor: Vec<(Mat, &MeshBuilder)> = layout.decor.iter().map(|((m, _), mb)| (*m, mb)).collect();
            for (g, group) in layout.switches.iter().enumerate() {
                if let SwitchKey::Site { stage, .. } = group.key {
                    level.set_switch(g, stage == crate::towns::SITE_DONE);
                    if stage == crate::towns::SITE_DONE {
                        decor.extend(group.decor.iter().map(|(m, mb)| (*m, mb)));
                    }
                }
            }
            let (mut checked, mut missing) = (0, Vec::new());
            for (mat, mb) in decor {
                if !roof_mat(mat) {
                    continue;
                }
                for t in mb.triangles() {
                    let n = (t[1] - t[0]).cross(t[2] - t[0]);
                    let area = n.length() / 2.0;
                    // Мелочь (корзины, горшки, кошмы на полу) — не крыша.
                    if area < 0.15 || n.normalize().y < 0.05 {
                        continue;
                    }
                    let ny = n.normalize().y;
                    let tan = (1.0 - ny * ny).sqrt() / ny;
                    for p in [(t[0] + t[1] + t[2]) / 3.0, t[0].lerp(t[1], 0.5).lerp(t[2], 0.2), t[1].lerp(t[2], 0.5).lerp(t[0], 0.2), t[2].lerp(t[0], 0.5).lerp(t[1], 0.2)] {
                        // Верх плиты — самая низкая точка ската в её клетке: ниже точки не больше чем на клетку по склону.
                        let (hi, lo) = (p + Vec3::Y * 0.03, p - Vec3::Y * (ROOF_SLAB + 0.05 + 2.0 * ROOF_CELL * tan));
                        checked += 1;
                        // Коробка под точкой — в пределах полклетки в плане: у края купола или конуса середина
                        // крайней клетки может выйти за обрез, и щель там уже́ любого тела.
                        let r = ROOF_CELL / 2.0 + 0.01;
                        let probe = crate::collision::Aabb::new(Vec3::new(p.x - r, lo.y, p.z - r), Vec3::new(p.x + r, hi.y, p.z + r));
                        // Кошмы и подстилки на земле (до полуметра над ней) — не крыша.
                        if level.boxes_touching(probe).next().is_none() && level.ground_height(p.x, p.z) < p.y - 0.5 {
                            missing.push((mat, p));
                        }
                    }
                }
            }
            assert!(checked > enough, "проверено {checked}");
            let mut clusters: std::collections::BTreeMap<(String, i32, i32), (usize, Vec3)> = Default::default();
            for (m, p) in &missing {
                let e = clusters.entry((format!("{m:?}"), (p.x / 4.0).floor() as i32, (p.z / 4.0).floor() as i32)).or_insert((0, *p));
                e.0 += 1;
            }
            let show: Vec<String> = clusters.iter().map(|((m, _, _), (n, p))| format!("{m} ×{n} около {p:.1}")).collect();
            assert!(missing.is_empty(), "без коллизий {} точек крыш из {checked}:\n{}", missing.len(), show.join("\n"));
        }
    }

    /// Плит немного: столкновения по-прежнему дешёвые (держим 60 FPS). Сейчас их около 22 тыс.
    /// при 33 тыс. прочих коробок; шаг тела и луч видимости дорожают в пределах шума замера.
    #[test]
    fn roof_slabs_are_few() {
        let layout = city::city_layout();
        let n = layout.roofs.len();
        assert!(n > 5_000, "крыш почти нет: {n}");
        assert!(n < 40_000, "слишком много плит: {n}");
    }
}

/// Проверки постройки «на глаз», которые раньше ловил только игрок: жерди, улетающие в небо,
/// двери ниже человеческого роста.
#[cfg(test)]
mod look_tests {
    use super::*;

    /// Где лежит декор материала (для снимков): `MRPG_PROBE_MAT=Icon cargo test … print_mat -- --ignored`.
    #[test]
    #[ignore]
    fn print_mat() {
        keep_meshes();
        let want = std::env::var("MRPG_PROBE_MAT").unwrap_or_else(|_| "Sacking".into());
        let layout = shared_full();
        let mut seen: Vec<Vec3> = Vec::new();
        for ((mat, _), mb) in &layout.decor {
            if format!("{mat:?}") != want {
                continue;
            }
            for tri in mb.triangles() {
                let p = tri[0];
                if !seen.iter().any(|q| q.distance(p) < 15.0) {
                    seen.push(p);
                }
            }
        }
        for p in seen.iter().filter(|p| std::env::var("MRPG_PROBE_LOW").is_err() || p.y < -10.0).take(16) {
            println!("{want} {p:?}");
        }
    }

    /// Небольшие отдельные скопления материала (печи, сосуды) — для снимков:
    /// `MRPG_PROBE_MAT=PlasterOchre cargo test --bin medieval_rpg print_lumps -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_lumps() {
        keep_meshes();
        let want = std::env::var("MRPG_PROBE_MAT").unwrap_or_else(|_| "PlasterOchre".into());
        let layout = shared_full();
        let mut lumps: Vec<(Vec3, Vec3)> = Vec::new();
        for ((mat, _), mb) in &layout.decor {
            if format!("{mat:?}") != want {
                continue;
            }
            for tri in mb.triangles() {
                let m = (tri[0] + tri[1] + tri[2]) / 3.0;
                if let Some(l) = lumps.iter_mut().find(|l| (l.0.min(m).distance(l.1.max(m))) < 3.0) {
                    l.0 = l.0.min(m);
                    l.1 = l.1.max(m);
                } else {
                    lumps.push((m, m));
                }
            }
        }
        for (lo, hi) in lumps.iter().filter(|(lo, hi)| (hi.y - lo.y) > 0.4 && (hi.x - lo.x) < 2.6 && (hi.z - lo.z) < 2.6).take(12) {
            println!("{want} {lo:.2} .. {hi:.2}");
        }
    }

    /// Что стоит у точек: `MRPG_PROBE_AT="x,y,z,r;…" cargo test … print_near -- --ignored` —
    /// по каждому материалу декора и по блокам: габарит частей, попавших в шар.
    #[test]
    #[ignore]
    fn print_near() {
        keep_meshes();
        let spec = std::env::var("MRPG_PROBE_AT").unwrap_or_else(|_| "0,0,0,5".into());
        let layout = shared_full();
        for pt in spec.split(';') {
            let v: Vec<f32> = pt.split(',').map(|x| x.trim().parse().unwrap()).collect();
            let (c, r) = (Vec3::new(v[0], v[1], v[2]), v[3]);
            println!("== {c:?} r {r}");
            for ((mat, var), mb) in &layout.decor {
                let mut lo = Vec3::splat(f32::MAX);
                let mut hi = Vec3::splat(f32::MIN);
                let mut n = 0;
                for tri in mb.triangles() {
                    let m = (tri[0] + tri[1] + tri[2]) / 3.0;
                    if m.distance(c) < r {
                        lo = lo.min(m);
                        hi = hi.max(m);
                        n += 1;
                    }
                }
                if n > 0 {
                    println!("decor {mat:?}/{var:?} tris {n} {lo:.2} .. {hi:.2}");
                }
            }
            for bl in layout.blocks.iter().chain(layout.roofs.iter()) {
                let m = (bl.aabb.min + bl.aabb.max) * 0.5;
                if m.distance(c) < r {
                    println!("block {:?} {:.2} .. {:.2}", bl.mat, bl.aabb.min, bl.aabb.max);
                }
            }
        }
    }

    /// Ни один кусок декора за стенами не висит высоко над землёй без опоры: такое бывало,
    /// когда жерди навеса ставились от нулевой высоты мира, а земля у моря ниже нуля.
    /// Высокие постройки (башни, маяк, горы, деревья — не декор) сюда не попадают: за стенами
    /// нет ничего выше 14 м над землёй под ним.
    #[test]
    fn nothing_flies_above_the_ground_outside_the_walls() {
        keep_meshes();
        let layout = shared_full();
        let mut bad: Vec<(Mat, Vec3, f32)> = Vec::new();
        for ((mat, _), mb) in &layout.decor {
            if matches!(mat, Mat::Terrain | Mat::Water) {
                continue;
            }
            for tri in mb.triangles() {
                for p in tri {
                    if city_wall_distance(p.x, p.z) < 40.0 || p.x.abs() > WORLD_HALF || p.z.abs() > WORLD_HALF {
                        continue;
                    }
                    // Над водой — корабли с мачтами и мостки на сваях: там земля — дно.
                    let ground = ground_y(p.x, p.z);
                    if ground < WATER_Y + 0.5 {
                        continue;
                    }
                    let up = p.y - ground;
                    if up > 14.0 && !bad.iter().any(|b| b.1.distance(p) < 5.0) {
                        bad.push((*mat, p, up));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "висит над землёй: {:?}", &bad[..bad.len().min(20)]);
    }

    /// Клетки уровня: каждый треугольник — в одной клетке и на прежнем месте до бита (вдали от
    /// начала мира, где у чисел меньше всего знаков), так что стыки соседних клеток без щелей.
    #[test]
    fn level_cells_keep_every_vertex_in_place() {
        let mut mb = MeshBuilder::default();
        for i in 0..40 {
            let at = Vec3::new(311.37 + i as f32 * 5.013, -17.219, -402.71 + i as f32 * 3.307);
            mb.cuboid(at, at + Vec3::new(5.013, 3.1, 0.43));
            mb.cuboid(at + Vec3::Y * 4.0, at + Vec3::new(0.21, 4.3, 0.37));
        }
        let key = |t: [Vec3; 3]| t.map(|p| p.to_array().map(f32::to_bits));
        let mut before: Vec<_> = mb.triangles().map(key).collect();
        let how = DetailSplit { cell: Some(16.0), shell: true, no_cpu_culling: false, lod: true, cluster: true };
        let parts = build_decor_meshes(vec![((Mat::Earth, (4, -7)), mb)], how);
        assert!(parts.len() > 10 && parts.iter().all(|p| p.cell), "клеток {}", parts.len());
        let mut after = Vec::new();
        for p in &parts {
            let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) = p.mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("нет вершин") };
            let world: Vec<Vec3> = pos.iter().map(|v| Vec3::from(*v) + p.origin).collect();
            for v in pos {
                assert!((Vec3::from(*v).abs() - p.half).max_element() < 1e-3, "вершина {v:?} вне рамки {}", p.half);
            }
            let idx: Vec<usize> = p.mesh.indices().unwrap().iter().collect();
            after.extend(idx.chunks_exact(3).map(|t| key([world[t[0]], world[t[1]], world[t[2]]])));
        }
        before.sort();
        after.sort();
        assert_eq!(crate::graphics::depth_rank(Mat::Earth), 0.0, "для проверки нужен материал без сдвига");
        assert_eq!(before, after);
    }

    /// Координаты мест для обхода со снимками: `cargo test print_spots -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_spots() {
        for p in places() {
            println!("SPOT {} {:.1} {:.1} {:.1}", p.id, p.pos.x, p.pos.y, p.pos.z);
        }
        for m in crate::trade::MERCHANTS {
            println!("MERCHANT {} {}", m.name, m.place);
        }
    }

    /// Двери в рост человека: не ниже 1,9 м (кроме лазов и погребов уже 1,0 м).
    #[test]
    fn doors_are_human_height() {
        let layout = shared();
        let low: Vec<_> = layout.doors.iter().filter(|d| d.width >= 0.8 && d.height < 1.9).map(|d| (d.center, d.height)).collect();
        assert!(low.is_empty(), "низкие двери: {low:?}");
    }
}
