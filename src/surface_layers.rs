//! Сгенерировано tools/textures/build_surface_textures.py — не править руками.
//! Фотоматериалы ambientCG и Poly Haven (CC0), своя черепица и солома из Blender: assets/textures/surface/<слой>_albedo.jpg и _nrm.jpg.

/// Слой фотоматериала: имя файла, id на ambientCG или Poly Haven, метров на тайл, средний линейный цвет.
pub struct Layer {
    pub name: &'static str,
    pub source: &'static str,
    pub meters: f32,
    pub mean: [f32; 3],
}

pub const LAYERS: &[Layer] = &[
    // 0 — крупные тёсаные блоки известняка, выветренные, с лишайником (фотоскан Poly Haven)
    Layer { name: "ashlar", source: "large_sandstone_blocks_01", meters: 3.00, mean: [0.1961, 0.1603, 0.0979] },
    // 1 — бутовая кладка из рваного известняка на растворе (фотоскан Poly Haven)
    Layer { name: "rubble", source: "medieval_blocks_05", meters: 2.00, mean: [0.3086, 0.2018, 0.1148] },
    // 2 — старая известковая штукатурка в потёках (фотоскан Poly Haven)
    Layer { name: "plaster", source: "worn_mossy_plasterwall", meters: 1.80, mean: [0.2407, 0.2198, 0.1820] },
    // 3 — черепица VI века: тегулы и калиптеры (своя, Blender: tools/textures/blender_byz_roof.py, глина — из фотоскана)
    Layer { name: "roof", source: "MrpgByzRoof", meters: 1.50, mean: [0.1760, 0.0766, 0.0430] },
    // 4 — строганые доски с ясными волокнами: мебель, двери, ящики (фотоскан Poly Haven; прежний Planks039 в пятнах читался мрамором)
    Layer { name: "wood", source: "weathered_brown_planks", meters: 2.60, mean: [0.1183, 0.0732, 0.0441] },
    // 5 — обветренное окорённое дерево с трещинами усушки: брёвна срубов, стойки, жерди (фотоскан Poly Haven, повёрнут волокнами вдоль u; прежний wood_trunk_wall — стена из брёвен — на круглом бревне читался досками)
    Layer { name: "beam", source: "rough_wood", meters: 1.60, mean: [0.1330, 0.1120, 0.0878] },
    // 6 — утоптанная сухая земля
    Layer { name: "earth", source: "Ground109", meters: 3.00, mean: [0.1935, 0.1470, 0.0847] },
    // 7 — трава
    Layer { name: "grass", source: "Grass004", meters: 2.50, mean: [0.1149, 0.1448, 0.0314] },
    // 8 — сухая степная почва
    Layer { name: "soil", source: "Ground102", meters: 3.50, mean: [0.2678, 0.1848, 0.0696] },
    // 9 — слоистая скала
    Layer { name: "rock", source: "Rock026", meters: 4.00, mean: [0.3815, 0.3821, 0.3707] },
    // 10 — булыжная мостовая
    Layer { name: "cobble", source: "PavingStones138", meters: 2.40, mean: [0.3230, 0.2909, 0.1818] },
    // 11 — известняковые плиты пола
    Layer { name: "flagstone", source: "Tiles143", meters: 3.40, mean: [0.7042, 0.4637, 0.2721] },
    // 12 — мрамор
    Layer { name: "marble", source: "Marble014", meters: 2.00, mean: [0.6421, 0.5528, 0.4454] },
    // 13 — старый кирпич (для плинфы)
    Layer { name: "brick", source: "Bricks097", meters: 1.60, mean: [0.2378, 0.1573, 0.0987] },
    // 14 — грубая шерстяная ткань
    Layer { name: "wool", source: "Fabric045", meters: 0.60, mean: [0.5425, 0.5372, 0.5260] },
    // 15 — кованое железо в ржавчине и окалине: котлы, оковки, инструмент (фотоскан Poly Haven)
    Layer { name: "iron", source: "rust_coarse_01", meters: 1.20, mean: [0.1242, 0.0421, 0.0148] },
    // 16 — бронза/медь с патиной
    Layer { name: "bronze", source: "Metal047B", meters: 1.20, mean: [0.1584, 0.0857, 0.0561] },
    // 17 — золото
    Layer { name: "gold", source: "Metal048C", meters: 1.00, mean: [0.9672, 0.7462, 0.3161] },
    // 18 — береговая галька
    Layer { name: "gravel", source: "Gravel041", meters: 2.00, mean: [0.2698, 0.2603, 0.1848] },
    // 19 — солома и камыш: ряды пучков стеблей внахлёст (своя, Blender: tools/textures/blender_thatch.py)
    Layer { name: "thatch", source: "MrpgThatch", meters: 1.50, mean: [0.2183, 0.1520, 0.0634] },
    // 20 — обожжённая глина: амфоры, пифосы, горшки, миски
    Layer { name: "ceramic", source: "Clay002", meters: 0.90, mean: [0.2956, 0.1213, 0.0642] },
    // 21 — дублёная кожа: мехи, ремни, сёдла, переплёты
    Layer { name: "leather", source: "Leather014", meters: 0.70, mean: [0.0812, 0.0384, 0.0335] },
    // 22 — небелёный лён грубого тканья: навесы, паруса, мешки, тюфяки (фотоскан Poly Haven)
    Layer { name: "linen", source: "rough_linen", meters: 0.60, mean: [0.2504, 0.3566, 0.5318] },
    // 23 — валяная шерсть: войлок юрт, кошмы, подстилки
    Layer { name: "felt", source: "Fabric034", meters: 0.70, mean: [0.3611, 0.3507, 0.3811] },
    // 24 — тканый шерстяной ковёр
    Layer { name: "rug", source: "Carpet015", meters: 1.10, mean: [0.3212, 0.1052, 0.0598] },
    // 25 — плетёнка из лозы: корзины, плетни, верши
    Layer { name: "wicker", source: "Wicker010B", meters: 0.45, mean: [0.1465, 0.1066, 0.0750] },
    // 26 — свежая известковая побелка: фасады жилых домов
    Layer { name: "limewash", source: "Plaster003", meters: 2.20, mean: [0.6905, 0.6663, 0.6438] },
    // 27 — черепица, вариант 2: другой обжиг, сколы, потёки и лишайник (blender_byz_roof.py, MRPG_SEED=1)
    Layer { name: "roof_b", source: "MrpgByzRoof1", meters: 1.50, mean: [0.1760, 0.0766, 0.0431] },
    // 28 — черепица, вариант 3 (blender_byz_roof.py, MRPG_SEED=2)
    Layer { name: "roof_c", source: "MrpgByzRoof2", meters: 1.50, mean: [0.1760, 0.0765, 0.0430] },
    // 29 — бутовая кладка, вариант 2: ряды помельче, камень ровнее (фотоскан Poly Haven)
    Layer { name: "rubble_b", source: "yellow_stone_wall", meters: 2.20, mean: [0.3086, 0.2018, 0.1148] },
    // 30 — бутовая кладка, вариант 3: плитняк на известковом растворе (фотоскан Poly Haven)
    Layer { name: "rubble_c", source: "castle_wall_varriation", meters: 2.40, mean: [0.3086, 0.2019, 0.1149] },
    // 31 — тёсаные блоки, вариант 2: рваная лицевая сторона, ровные ряды (фотоскан Poly Haven)
    Layer { name: "ashlar_b", source: "sandstone_blocks_05", meters: 3.40, mean: [0.1960, 0.1603, 0.0979] },
    // 32 — тёсаные блоки, вариант 3: гладкие, выветренные морем (фотоскан Poly Haven)
    Layer { name: "ashlar_c", source: "seaworn_sandstone_brick", meters: 3.40, mean: [0.1961, 0.1614, 0.0973] },
    // 33 — старая штукатурка, вариант 2: белёсая, в разводах
    Layer { name: "plaster_b", source: "Plaster007", meters: 2.20, mean: [0.2416, 0.2218, 0.1816] },
    // 34 — старая штукатурка, вариант 3: облупилась до камня (фотоскан Poly Haven)
    Layer { name: "plaster_c", source: "white_rough_plaster", meters: 1.60, mean: [0.2407, 0.2198, 0.1820] },
    // 35 — побелка, вариант 2: гладкая, в волосяных трещинах
    Layer { name: "limewash_b", source: "PaintedPlaster017", meters: 2.20, mean: [0.7135, 0.6852, 0.6464] },
    // 36 — побелка, вариант 3: с разводами от дождя
    Layer { name: "limewash_c", source: "Plaster007", meters: 2.80, mean: [0.6968, 0.6731, 0.6461] },
    // 37 — доски, вариант 2: узкие, обветренные (фотоскан Poly Haven)
    Layer { name: "wood_b", source: "weathered_planks", meters: 4.00, mean: [0.1183, 0.0731, 0.0440] },
    // 38 — доски, вариант 3: старые, с сучками (фотоскан Poly Haven)
    Layer { name: "wood_c", source: "old_planks_02", meters: 4.00, mean: [0.1183, 0.0731, 0.0441] },
    // 39 — снег: слежавшийся, с мелкими застругами (горы выше снеговой линии)
    Layer { name: "snow", source: "Snow006", meters: 3.00, mean: [0.5618, 0.5679, 0.5708] },
    // 40 — серый сланец и известняк высокогорья: скалы Главной гряды
    Layer { name: "alprock", source: "Rock030", meters: 5.00, mean: [0.0801, 0.0749, 0.0630] },
    // 41 — створки крепостных ворот: дубовые доски с коваными гвоздями и ржавыми потёками (своя, Blender: tools/textures/blender_gate_oak.py, волокно — Wood060)
    Layer { name: "gate", source: "MrpgGateOak", meters: 1.20, mean: [0.1600, 0.1130, 0.0887] },
    // 42 — пол зала комита: плиты проконнесского мрамора вперевязку со швами (blender_hall_floor.py)
    Layer { name: "hallfloor", source: "MrpgHallFloor", meters: 3.60, mean: [0.3746, 0.3710, 0.3611] },
    // 43 — завеса апсиды: шерсть, крашенная мареной, медальоны в жемчужной кайме (blender_velum.py)
    Layer { name: "velum", source: "MrpgVelum", meters: 0.60, mean: [0.1588, 0.0412, 0.0258] },
    // 44 — мешковина из пеньки грубого тканья: мешки с зерном, тюки (фотоскан Poly Haven)
    Layer { name: "hessian", source: "hessian_230", meters: 0.50, mean: [0.2664, 0.1881, 0.1012] },
    // 45 — икона VI века: Христос Пантократор, Синай (общественное достояние)
    Layer { name: "icon", source: "sinai_icon", meters: 1.00, mean: [0.2555, 0.1642, 0.1144] },
];

pub const L_ASHLAR: u32 = 0;
pub const L_RUBBLE: u32 = 1;
pub const L_PLASTER: u32 = 2;
pub const L_ROOF: u32 = 3;
pub const L_WOOD: u32 = 4;
pub const L_BEAM: u32 = 5;
pub const L_EARTH: u32 = 6;
pub const L_GRASS: u32 = 7;
pub const L_SOIL: u32 = 8;
pub const L_ROCK: u32 = 9;
pub const L_COBBLE: u32 = 10;
pub const L_FLAGSTONE: u32 = 11;
pub const L_MARBLE: u32 = 12;
pub const L_BRICK: u32 = 13;
pub const L_WOOL: u32 = 14;
pub const L_IRON: u32 = 15;
pub const L_BRONZE: u32 = 16;
pub const L_GOLD: u32 = 17;
pub const L_GRAVEL: u32 = 18;
pub const L_THATCH: u32 = 19;
pub const L_CERAMIC: u32 = 20;
pub const L_LEATHER: u32 = 21;
pub const L_LINEN: u32 = 22;
pub const L_FELT: u32 = 23;
pub const L_RUG: u32 = 24;
pub const L_WICKER: u32 = 25;
pub const L_LIMEWASH: u32 = 26;
pub const L_ROOF_B: u32 = 27;
pub const L_ROOF_C: u32 = 28;
pub const L_RUBBLE_B: u32 = 29;
pub const L_RUBBLE_C: u32 = 30;
pub const L_ASHLAR_B: u32 = 31;
pub const L_ASHLAR_C: u32 = 32;
pub const L_PLASTER_B: u32 = 33;
pub const L_PLASTER_C: u32 = 34;
pub const L_LIMEWASH_B: u32 = 35;
pub const L_LIMEWASH_C: u32 = 36;
pub const L_WOOD_B: u32 = 37;
pub const L_WOOD_C: u32 = 38;
pub const L_SNOW: u32 = 39;
pub const L_ALPROCK: u32 = 40;
pub const L_GATE: u32 = 41;
pub const L_HALLFLOOR: u32 = 42;
pub const L_VELUM: u32 = 43;
pub const L_HESSIAN: u32 = 44;
pub const L_ICON: u32 = 45;
