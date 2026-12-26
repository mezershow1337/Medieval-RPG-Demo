// Процедурные поверхности замка: тёсаная кладка, плиты пола, брусчатка, дерево,
// сланцевая черепица, ткань, металл, вода, угли, трава и листва.
// Узоры строятся по мировым координатам (трипланарно), поэтому любой меш
// без развёртки сразу выглядит как каменная кладка нужного масштаба.

import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
    pbr_types::PbrInput,
    mesh_view_bindings::{globals, view},
    mesh_functions,
};
@if(!PREPASS_PIPELINE)
import bevy_pbr::render::mesh_view_bindings::lights;
@if(SCREEN_SPACE_AMBIENT_OCCLUSION)
import bevy_pbr::{
    render::{mesh_view_bindings::screen_space_ambient_occlusion_texture, pbr_lighting::perceptualRoughnessToRoughness},
    ssao::utils::ssao_multibounce,
};

@if(!SURF_SPLIT || SURF_FARX)
import medieval_rpg::shaders::far_land::far_hidden;
// Дальняя земля по точкам экрана (`far_point`).
@if(SURF_SCREEN)
import medieval_rpg::shaders::far_land::{far_start, far_unsqueezed};
@if(SURF_SCREEN)
import bevy_pbr::render::mesh_view_bindings::depth_prepass_texture;

@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};
@else
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{apply_pbr_lighting, calculate_view, main_pass_post_lighting_processing},
    mesh_view_bindings::fog,
};
@if(!PREPASS_PIPELINE)
import medieval_rpg::shaders::far_air::{far_haze, far_sun_low};

/// Уровень моря (`terrain::WATER_Y`): город стоит на обрыве высоко над водой.
const SEA_Y: f32 = -26.0;

struct Surface {
    color_b: vec4<f32>,
    params: vec4<f32>,
    params2: vec4<f32>,
    // Фотоматериал (ambientCG, CC0): x — слой сверху (−1 — нет), y — 1/м, z — слой сбоку, w — 1/м.
    photo: vec4<f32>,
    // rgb — средний цвет верхнего слоя, w — сила перекраски.
    photo_mean: vec4<f32>,
    // rgb — средний цвет бокового слоя, w — сила нормалей фото.
    photo_mean_b: vec4<f32>,
    // Варианты той же поверхности (другая потёртость черепицы, другие камни в кладке):
    // слои для верхнего (x, y) и бокового (z, w) слоя; какой взять, говорит вершина (uv_b.x).
    variants: vec4<f32>,
    // 1/м для каждого из четырёх вариантов.
    variant_inv: vec4<f32>,
    // Основа (StandardMaterial): линейный цвет; x — шероховатость, y — металл. Общая основа
    // материала вида — белая, 1 и 1: шейдер умножает её на эти числа (surface_table.rs). z и w —
    // глубина рельефа верхнего и бокового слоя фото (`relief_depth`).
    base_color: vec4<f32>,
    pbr: vec4<f32>,
}

// Общее у всех поверхностей одного материала вида (surface_table.rs: `SurfaceDraw`): карта
// дорог и дальняя земля. Поля те же, что в вершинных шейдерах (тест `surface_table::tests`).
struct SurfaceShared {
    // Карта дорог (level/roads.rs): x, z центра текселя (0, 0), шаг (м), плиток по x;
    road_a: vec4<f32>,
    // плиток по z, плиток в ряду атласа, ширина и высота атласа в пикселях.
    road_b: vec4<f32>,
    // Дальняя земля (far_terrain.rs): x — 0 обычная поверхность, 1 — вблизи (фото), 2 — вдали
    // (без фото); y — радиус купола неба; z — сколько уровней с фото; w (у любой земли) — 1,
    // если дно на глубине закрывает вода (`drowned`).
    far: vec4<f32>,
    // Прямоугольник старой карты: xmin, xmax, zmin, zmax.
    far_rect: vec4<f32>,
}

// Параметры всех поверхностей (surface_table.rs): строка на материал, номер строки — MeshTag.
@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<storage, read> surfaces: array<Surface>;
// Строка таблицы этого фрагмента (задаёт `fragment`; при SURF_WAVE одна на всю волну).
var<private> sidx: u32;
@group(constants::MATERIAL_BIND_GROUP) @binding(107)
var<uniform> surface: SurfaceShared;
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var photo_albedo: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var photo_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var photo_nrm: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104)
var road_atlas: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105)
var road_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(106)
var road_index: texture_2d<u32>;
// Готовая картинка шума (surface_noise.rs).
@if(SURF_NOISE)
@group(constants::MATERIAL_BIND_GROUP) @binding(108)
var noise_map: texture_2d<f32>;
// Карты дальней земли (far_terrain.rs, `FarMaps`): точка — узел полной сетки участка.
@if(!SURF_SPLIT || SURF_FARX)
@group(constants::MATERIAL_BIND_GROUP) @binding(109)
var far_normal: texture_2d<f32>;
@if(!SURF_SPLIT || SURF_FARX)
@group(constants::MATERIAL_BIND_GROUP) @binding(110)
var far_data: texture_2d<f32>;
@if(!SURF_SPLIT || SURF_FARX)
@group(constants::MATERIAL_BIND_GROUP) @binding(111)
var far_sampler: sampler;
// Какой участок дальней земли показан в каждой клетке мира (far_terrain.rs, `cell_code`).
@if(SURF_SCREEN)
@group(constants::MATERIAL_BIND_GROUP) @binding(112)
var far_cells: texture_2d<f32>;

// ---------- карта дорог ----------
// Дороги нарисованы самой землёй (а не лентами поверх): карта запечена в level/roads.rs
// плитками по 64 текселя (`TILE`), в атласе у каждой плитки рамка в тексель (`SLOT` = 66).
const ROAD_TILE: f32 = 64.0;
const ROAD_SLOT: f32 = 66.0;
const ROAD_RANGE: f32 = 4.0;
// Канал «от оси» хранит метры до ROAD_AXIS; колеи — в ROAD_RUT м от оси (roads.rs: AXIS_RANGE, RUT_OFF).
const ROAD_AXIS: f32 = 4.0;
const ROAD_RUT: f32 = 0.7;

// Карта дорог в точке: x — до края дороги (м, на дороге меньше нуля), y — от оси (м), z — вид (1 — тележная, 0,6 — тропа, 0,3 — тропинка), w — подсыпка щебнем.
fn road_at(p: vec2<f32>) -> vec4<f32> {
    let g = (p - surface.road_a.xy) / surface.road_a.z;
    let tile = floor(g / ROAD_TILE);
    let tiles = vec2<f32>(surface.road_a.w, surface.road_b.x);
    var slot = 0u;
    if all(tile >= vec2<f32>(0.0)) && all(tile < tiles) {
        slot = textureLoad(road_index, vec2<i32>(tile), 0).r;
    }
    // Деление целых у видеокарт — десятки команд; полслота прибавлено, чтобы ряд не округлился в соседний.
    let cols = max(floor(surface.road_b.y + 0.5), 1.0);
    let row = floor((f32(slot) + 0.5) / cols);
    let origin = vec2<f32>(f32(slot) - row * cols, row) * ROAD_SLOT;
    let uv = (origin + (g - tile * ROAD_TILE) + 1.5) / surface.road_b.zw;
    let m = textureSampleLevel(road_atlas, road_sampler, uv, 0.0);
    return vec4<f32>((m.r - 0.5) * 2.0 * ROAD_RANGE, m.g * ROAD_AXIS, m.b, m.a);
}

// ---------- фотоматериалы ----------

// Варианты: у каждого дома свой (см. `Builder::variant`). Глубина рельефа, сетка швов и прочие
// свойства берутся по основному слою, а сама картинка — из слоя-варианта.
var<private> swap_from_a: i32;
var<private> swap_to_a: i32;
var<private> swap_from_b: i32;
var<private> swap_to_b: i32;

fn tex_layer(layer: i32) -> i32 {
@if(SURF_SPLIT && (SURF_TERRAIN || SURF_FARX)) {
    // У земли вариантов фото нет.
    return layer;
}
    return select(select(layer, swap_to_b, layer == swap_from_b), swap_to_a, layer == swap_from_a);
}

struct Photo {
    albedo: vec3<f32>, // линейный цвет
    n: vec3<f32>,      // мировая нормаль с рельефом
    rough: f32,
}

// ---------- объёмный рельеф (параллакс по карте высот) ----------
// Высота слоя лежит в альфа-канале цвета (1 — выступ, 0 — дно шва). Луч взгляда идёт внутрь
// поверхности, пока не упрётся в рельеф: выступы закрывают то, что за ними, а к солнцу
// от них ложатся мелкие тени — черепица, кладка и булыжник читаются объёмными.

// Проекции фото с нулевым весом не читаем (в цвет они не входят). `SURF_ALL_PROJ` (переменная
// окружения `MRPG_SURF_ALL=1`) — читать все, как раньше: только для замеров.
@if(SURF_ALL_PROJ)
const SKIP_ZERO: bool = false;
@else
const SKIP_ZERO: bool = true;

// Взгляд (от точки к камере), направление на солнце, сила эффекта (гаснет с расстоянием)
// и вес текущей проекции — задаются во фрагментном шейдере перед выборками.
var<private> pom_view: vec3<f32>;
var<private> pom_sun: vec3<f32>;
var<private> pom_k: f32;
var<private> pom_gate: f32;
// Близость к камере для мелкой фактуры: 1 — вплотную, 0 — дальше 14 м.
var<private> pom_near: f32;
// Производные мирового положения по экрану: берутся в начале расчёта, до ветвлений. Развёртки
// фото и шум получают из них свои, поэтому слои можно читать внутри ветвлений по маскам, где
// dpdx и fwidth уже нельзя: соседние точки квадрата там могут идти другой веткой.
var<private> wp_dx: vec3<f32>;
var<private> wp_dy: vec3<f32>;
// Они же половинной точности, тремя числами вместо шести: пока читаются фото земли, на регистрах видеокарты
// тесно, а размеру мипа такой точности хватает.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
var<private> wp_step: vec3<u32>;

// Глубина рельефа слоя, м. Номера — из surface_layers.rs.
fn layer_depth(layer: i32) -> f32 {
    switch layer {
        case 3 { return 0.1; }          // черепица: калиптеры над тегулами
        case 1 { return 0.06; }           // бутовая кладка
        case 10 { return 0.045; }         // булыжник
        case 0 { return 0.03; }           // тёсаные блоки
        case 13 { return 0.022; }         // кирпич
        case 11 { return 0.02; }          // плиты
        case 19 { return 0.035; }         // солома
        case 9 { return 0.07; }           // скала
        case 40 { return 0.06; }          // сланец гор
        case 18 { return 0.04; }          // галька
        case 6, 8 { return 0.03; }        // земля
        case 7 { return 0.02; }          // трава
        case 4 { return 0.018; }          // доски
        case 41 { return 0.012; }         // створки ворот: щели и шляпки гвоздей
        case 5 { return 0.012; }          // брус
        case 2 { return 0.008; }          // штукатурка
        case 42 { return 0.006; }         // мраморные плиты зала комита: швы
        default { return 0.0; }
    }
}

// То же для слоя этой поверхности. Вариантам с фото и развёрткой нужны только два своих слоя, и их
// глубины лежат готовыми в строке таблицы (surface_table.rs, `relief_depth`). Разбор по номеру — это
// десяток ветвлений, а слой у соседних точек волны бывает разным, и видеокарта проходила их все, по
// два раза на каждую проекцию.
fn relief_depth(layer: i32) -> f32 {
@if(SURF_SPLIT && (SURF_PHOTO || SURF_UV)) {
    return select(surfaces[sidx].pbr.w, surfaces[sidx].pbr.z, layer == swap_from_a);
} @else {
    return layer_depth(layer);
}
}

// `layer` здесь и в обходе рельефа — слой картинки (`tex_layer`).
fn photo_height(uv: vec2<f32>, layer: i32, lod: f32) -> f32 {
    return textureSampleLevel(photo_albedo, photo_sampler, uv, layer, lod).a;
}

// Где луч взгляда упирается в рельеф: доля пути `span` от верха до дна, шагами по `dl`. Высоты читаются
// по четыре сразу: по одной видеокарта ждала бы ответа текстуры на каждом шаге.
fn relief_hit(layer: i32, uv0: vec2<f32>, span: vec2<f32>, dl: f32, lod: f32) -> f32 {
    var d = 0.0;
    var prev = 0.0;
    var hit = 1.0;
    // На дне (доля 1) рельеф кончается, так что дальше четырёх четвёрок луч не уходит.
    for (var i = 0; i < n_four; i++) {
        let at = vec4<f32>(d, d + dl, d + 2.0 * dl, d + 3.0 * dl);
        let gap = 1.0 - at - vec4<f32>(
            photo_height(uv0 + span * at.x, layer, lod),
            photo_height(uv0 + span * at.y, layer, lod),
            photo_height(uv0 + span * at.z, layer, lod),
            photo_height(uv0 + span * at.w, layer, lod),
        );
        if min(min(gap.x, gap.y), min(gap.z, gap.w)) <= 0.0 {
            // Точное место — между последним шагом над рельефом и первым под ним.
            var over = vec3<f32>(gap.zw, at.w);
            if gap.z <= 0.0 {
                over = vec3<f32>(gap.yz, at.z);
            }
            if gap.y <= 0.0 {
                over = vec3<f32>(gap.xy, at.y);
            }
            if gap.x <= 0.0 {
                over = vec3<f32>(prev, gap.x, at.x);
            }
            hit = over.z - dl * (1.0 - over.x / max(over.x - over.y, 1e-4));
            break;
        }
        prev = gap.w;
        d += 4.0 * dl;
    }
    return clamp(hit, 0.0, 1.0);
}

// Тень от выступов: от точки рельефа (высота `h0`) идём к солнцу и смотрим, что выше луча. `step` —
// весь путь до верха рельефа.
fn relief_shade(layer: i32, uv: vec2<f32>, step: vec2<f32>, h0: f32, lod: f32) -> f32 {
    var occ = 0.0;
    for (var i = 1; i <= 6; i++) {
        let f = f32(i) / 6.0;
        // Луч поднимается от h0 до верха рельефа.
        let ray_h = h0 + (1.0 - h0) * f;
        let hh = photo_height(uv + step * f, layer, lod);
        occ = max(occ, (hh - ray_h) * (1.3 - f));
    }
    return clamp(occ * 8.0, 0.0, 1.0);
}

// Направление одним числом (развёртка на октаэдр, по 16 бит): ошибка — тысячные градуса.
fn dir_pack(v: vec3<f32>) -> u32 {
    let p = v.xy / (abs(v.x) + abs(v.y) + abs(v.z));
    let folded = (1.0 - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    return pack2x16snorm(select(folded, p, v.z >= 0.0));
}

fn dir_unpack(u: u32) -> vec3<f32> {
    let p = unpack2x16snorm(u);
    let z = 1.0 - abs(p.x) - abs(p.y);
    let t = max(-z, 0.0);
    return normalize(vec3<f32>(p - select(vec2<f32>(-t), vec2<f32>(t), p >= vec2<f32>(0.0)), z));
}

// Одна проекция: цвет, шероховатость и нормаль, развёрнутая в мир по осям t (u) и b (v вверх по картинке).
// `scale` — сколько единиц uv в одном метре.
fn photo_plane(layer: i32, uv0: vec2<f32>, t: vec3<f32>, b: vec3<f32>, n: vec3<f32>, relief: f32, scale: f32) -> Photo {
    return photo_plane_d(layer, uv0, dpdx(uv0), dpdy(uv0), t, b, n, relief, scale);
}

// То же с готовыми производными uv по экрану (`dx`, `dy`): так проекцию можно читать внутри
// ветвления — производные (dpdx) считаются только в однородном потоке, а выборки с явным
// мипом и градиентом можно делать где угодно.
fn photo_plane_d(layer: i32, uv0: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, t: vec3<f32>, b: vec3<f32>, n: vec3<f32>, relief: f32, scale: f32) -> Photo {
    var o: Photo;
    var uv = uv0;
    var shade = 1.0;
    // Оси картинки — в двух числах вместо шести, пока читаются высоты и фото: в мир её нормаль
    // разворачивается в самом конце.
    let axes = vec2<u32>(dir_pack(t), dir_pack(b));
    let deep = relief_depth(layer);
    let depth = deep * pom_k * pom_gate;
    // Крупный рисунок скалы (`relief` 0, плитка в десятки метров) — без объёма: сантиметры на ней
    // меньше текселя.
    if depth > 0.004 && relief > 0.0 {
        let size = f32(textureDimensions(photo_albedo).x);
        // Точек экрана на единицу развёртки; тексель читаемого мипа — примерно точка экрана, а вплотную
        // — тексель нулевого.
        let px = inverseSqrt(max(max(dot(dx, dx), dot(dy, dy)), 1e-20));
        let texels = min(px, size);
        let lod = log2(size / texels);
        let vz = max(dot(pom_view, n), 0.0);
        // Под скользящим углом сдвиг ограничен, иначе рисунок «плывёт».
        let slide = vec2<f32>(dot(pom_view, t), -dot(pom_view, b)) / max(vz, 0.3);
        let span = -slide * depth * scale;
        // Солнце за гранью — теней от выступов нет, и луч к нему нулевой.
        let sz = dot(pom_sun, n);
        let sun_k = select(0.0, depth * scale / max(sz, 0.12), sz > 0.02);
        let to_sun = vec2<f32>(dot(pom_sun, t), dot(pom_sun, b)) * sun_k;
        // Объём, который сдвигает рисунок меньше чем на полточки, не виден: идти по нему незачем.
        if max(dot(span, span), dot(to_sun, to_sun)) * px * px > 0.25 {
            // Между текселями карта высот прямая: шага в полтекселя хватает, чтобы ничего не проскочить.
            let steps = clamp(ceil(length(span) * texels * 2.0), 1.0, floor(mix(16.0, 7.0, vz)));
            let hit = relief_hit(tex_layer(layer), uv0, span, 1.0 / steps, lod);
            uv = uv0 + span * hit;
            // Тень от выступов: от найденной точки идём к солнцу и смотрим, что выше луча.
            if sun_k > 0.0 && pom_k > 0.35 && hit > 0.01 {
                let sun_uv = vec2<f32>(dot(pom_sun, dir_unpack(axes.x)), -dot(pom_sun, dir_unpack(axes.y)));
                let occ = relief_shade(tex_layer(layer), uv, sun_uv * (sun_k * hit), 1.0 - hit, lod);
                // На мягком (трава, земля) тени от «выступов» слабые: там рельеф — комки и стебли, не камень.
                // У скалы щели широкие: в полную силу тень от них ложилась чёрными кляксами.
                let soft = select(select(1.0, 0.45, layer == 9), 0.3, layer == 7 || layer == 6 || layer == 8);
                shade = 1.0 - occ * 0.55 * soft * smoothstep(0.35, 0.6, pom_k);
            }
        }
    }
    let tl = tex_layer(layer);
    let tex = textureSampleGrad(photo_albedo, photo_sampler, uv, tl, dx, dy);
    // Швы и щели темнее выступов (туда не попадает рассеянный свет): рисунок кладки
    // читается и на ярком солнце, а не только в тени.
    let cavity = mix(1.0, smoothstep(-0.25, 0.55, tex.a), clamp(deep * 22.0, 0.0, 0.75) * select(1.0, 0.4, layer == 9));
    o.albedo = tex.rgb * shade * cavity;
    if layer == 19 {
        // Камыш: убираем «лоскуты» светлых и тёмных пучков (издали они читались подушками),
        // оставляем стебли и ряды снопов.
        let low = textureSampleLevel(photo_albedo, photo_sampler, uv, tl, 5.0).rgb;
        let mean = textureSampleLevel(photo_albedo, photo_sampler, uv, tl, 10.0).rgb;
        let flat_c = tex.rgb / max(low, vec3<f32>(0.03)) * mean;
        o.albedo = mix(tex.rgb, flat_c, 0.7) * mix(1.0, shade * cavity, 0.6);
    }
    let m = textureSampleGrad(photo_nrm, photo_sampler, uv, tl, dx, dy);
    var xy = (m.xy * 2.0 - 1.0) * relief;
    // Мелкая фактура вблизи: тот же материал в 4,7 раза мельче (у кладки и плит — зерно скалы)
    // добавляет поры, зёрна и волокна, которых в текстуре 1024 при подходе вплотную не хватает.
    let metal = layer >= 14 && layer <= 17;
    if pom_near > 0.02 && !metal && layer != 19 {
        let dl = select(layer, 9, layer_has_grid(layer) || layer == 3);
        let duv = uv * 4.7 + vec2<f32>(0.37, 0.11);
        let fine = textureSampleGrad(photo_albedo, photo_sampler, duv, dl, dx * 4.7, dy * 4.7).rgb;
        let coarse = textureSampleLevel(photo_albedo, photo_sampler, duv, dl, 5.0).rgb;
        let lw = vec3<f32>(0.3, 0.5, 0.2);
        let ratio = clamp(dot(fine, lw) / max(dot(coarse, lw), 0.02), 0.55, 1.6);
        o.albedo *= mix(1.0, ratio, 0.6 * pom_near);
        let fn2 = textureSampleGrad(photo_nrm, photo_sampler, duv, dl, dx * 4.7, dy * 4.7).xy * 2.0 - 1.0;
        xy += fn2 * relief * 0.7 * pom_near;
    }
    let z = sqrt(max(1.0 - dot(xy, xy), 0.0));
    o.n = dir_unpack(axes.x) * xy.x + dir_unpack(axes.y) * xy.y + n * z;
    o.rough = m.z;
    return o;
}

// Слои с правильным рисунком (кладка, плиты, брусчатка, доски, кирпич, ткань): повёрнутая
// копия поверх них даёт косые «призрачные» швы и камни другого размера, поэтому для них
// вторую выборку не подмешиваем. Номера — из surface_layers.rs.
// Здесь они битами: 0, 1, 4, 5, 10, 11, 13, 14 и 41, 42 — вместо десяти сравнений на каждую точку.
fn layer_has_grid(layer: i32) -> bool {
    return ((select(0x6c33u, 0x600u, layer >= 32) >> (u32(layer) & 31u)) & 1u) != 0u;
}

// Трипланарная выборка фото: сверху слой `top`, на стенах и снизу — `side`. `dx`, `dy` —
// производные `wp` по экрану (`wp_dx`, `wp_dy`): считать их на месте нельзя, фото читаются внутри
// ветвлений. `f` — множитель координат: рисунок крупнее в
// 1/f раз при той же глубине рельефа в долях плитки. Умножаем внутри цикла, а не `wp`, `dx` и
// `dy` до вызова: их уменьшенные копии лежали бы в девяти регистрах весь цикл.
fn photo_triplanar(top: i32, side: i32, inv_top: f32, inv_side: f32, wp: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, n: vec3<f32>, relief: f32, f: f32) -> Photo {
    var w = pow(abs(n), vec3<f32>(4.0));
    w = w / (w.x + w.y + w.z);
    // Проекция с долей меньше 1/256 на экране не различима: её не читаем.
    w = max(w - 1.0 / 256.0, vec3<f32>(0.0));
    w = w / (w.x + w.y + w.z);
    // Сверху — две выборки: обычная и повёрнутая на ~37° крупнее, смешанные по мягкому шуму, чтобы на
    // больших площадях не было видно повтора тайла. У слоёв с правильным рисунком — только первая.
    let layer = select(side, top, n.y > 0.0);
    let inv = select(inv_side, inv_top, n.y > 0.0);
    var k = 0.0;
    if w.y > 0.0 && !layer_has_grid(layer) {
        k = smoothstep(0.35, 0.65, fbm(wp.xz * (0.11 * f), 0.11));
    }
    let r = mat2x2<f32>(0.8, 0.6, -0.6, 0.8);
    let tb = r * vec2<f32>(1.0, 0.0);
    let bb = r * vec2<f32>(0.0, 1.0);
    // Четыре выборки одним циклом (одна копия `photo_plane` вместо четырёх, см. `n_oct`):
    // 0 — стена по x, 1 — стена по z, 2 и 3 — сверху. Картинка «вверх» — мировой +Y на стенах;
    // v в текстуре растёт вниз, отсюда минус. Рельеф считаем только для проекций, которые
    // здесь действительно видны (вес проекции — в `pom_gate`). Проекции с нулевым весом не
    // читаем вовсе (на стенах и полах по осям видна одна из четырёх): в цвет они не входят.
    //
    // Сначала доля проекции, и только у нужной — всё остальное. Развёртка у каждой своя: u и v
    // зависят от одной-двух координат, и общий для всех расчёт (uv = матрица · wp) был вдвое длиннее.
    var o: Photo;
    for (var i = 0; i < n_four; i++) {
        // Доля грани (по x, по z, сверху) и доля выборки на ней (сверху их две).
        let face = select(select(w.x, w.z, i == 1), w.y, i > 1);
        let part = select(1.0, select(1.0 - k, k, i == 3), i > 1);
        let wt = face * part;
        if wt > 0.0 || !SKIP_ZERO {
            pom_gate = smoothstep(0.1, 0.4, face) * part;
            var lay = side;
            var sc = inv_side;
            var uv: vec2<f32>;
            var uv_dx: vec2<f32>;
            var uv_dy: vec2<f32>;
            var t: vec3<f32>;
            var b: vec3<f32>;
            if i < 2 {
                // Стена: u — вдоль неё, v — вниз.
                b = vec3<f32>(0.0, 1.0, 0.0);
                let v = -inv_side;
                if i == 0 {
                    let sx = select(1.0, -1.0, n.x >= 0.0);
                    t = vec3<f32>(0.0, 0.0, sx);
                    let u = sx * inv_side;
                    uv = vec2<f32>(u * wp.z, v * wp.y) * f;
                    uv_dx = vec2<f32>(u * dx.z, v * dx.y) * f;
                    uv_dy = vec2<f32>(u * dy.z, v * dy.y) * f;
                } else {
                    let sz = select(-1.0, 1.0, n.z >= 0.0);
                    t = vec3<f32>(sz, 0.0, 0.0);
                    let u = sz * inv_side;
                    uv = vec2<f32>(u * wp.x, v * wp.y) * f;
                    uv_dx = vec2<f32>(u * dx.x, v * dx.y) * f;
                    uv_dy = vec2<f32>(u * dy.x, v * dy.y) * f;
                }
            } else {
                lay = layer;
                let sy = select(-1.0, 1.0, n.y >= 0.0);
                if i == 2 {
                    sc = inv;
                    t = vec3<f32>(1.0, 0.0, 0.0);
                    b = vec3<f32>(0.0, 0.0, sy);
                    let v = -sy * inv;
                    uv = vec2<f32>(inv * wp.x, v * wp.z) * f;
                    uv_dx = vec2<f32>(inv * dx.x, v * dx.z) * f;
                    uv_dy = vec2<f32>(inv * dy.x, v * dy.z) * f;
                } else {
                    // r · (x, −z · sy) · inv · 0,61: строки повёрнутой развёртки.
                    sc = inv * 0.61;
                    // Оси картинки в мире: куда по нему растут u и «вверх» (строки той же развёртки).
                    t = vec3<f32>(tb.x, 0.0, tb.y * sy);
                    b = vec3<f32>(bb.x, 0.0, bb.y * sy);
                    let mu = vec2<f32>(r[0].x, -r[1].x * sy) * inv * 0.61;
                    let mv = vec2<f32>(r[0].y, -r[1].y * sy) * inv * 0.61;
                    uv = vec2<f32>(dot(mu, wp.xz), dot(mv, wp.xz)) * f + vec2<f32>(0.37, 0.71);
                    uv_dx = vec2<f32>(dot(mu, dx.xz), dot(mv, dx.xz)) * f;
                    uv_dy = vec2<f32>(dot(mu, dy.xz), dot(mv, dy.xz)) * f;
                }
            }
            let p = photo_plane_d(lay, uv, uv_dx, uv_dy, t, b, n, relief, sc);
            o.albedo += p.albedo * wt;
            o.n += p.n * wt;
            o.rough += p.rough * wt;
        }
    }
    pom_gate = 1.0;
    o.n = normalize(o.n);
    return o;
}

// ---------- стены и полы ----------

// Вектор мира на картинке проекции `i` (стена по x, стена по z, сверху, сверху повёрнутая): u — вправо,
// v — вниз; `sg` — в какую сторону смотрит грань (`wall_sg`).
@if(!SURF_SPLIT || SURF_PHOTO)
fn wall_uv(p: vec3<f32>, i: i32, sg: f32) -> vec2<f32> {
    let u = select(select(p.x, p.x * sg, i == 1), p.z * sg, i == 0);
    let v = -select(p.z * sg, p.y, i < 2);
    return select(vec2<f32>(u, v), vec2<f32>(0.8 * u - 0.6 * v, 0.6 * u + 0.8 * v), i == 3);
}

// И обратно: наклон `xy` карты нормалей (y — вверх по картинке) — в мир.
@if(!SURF_SPLIT || SURF_PHOTO)
fn wall_dir(xy: vec2<f32>, i: i32, sg: f32) -> vec3<f32> {
    let q = select(xy, vec2<f32>(0.8 * xy.x - 0.6 * xy.y, 0.6 * xy.x + 0.8 * xy.y), i == 3);
    let up = q.y * sg;
    let along = q.x * sg;
    return vec3<f32>(select(select(q.x, along, i == 1), 0.0, i == 0), select(0.0, q.y, i < 2), select(select(up, 0.0, i == 1), along, i == 0));
}

@if(!SURF_SPLIT || SURF_PHOTO)
fn wall_sg(n: vec3<f32>, i: i32) -> f32 {
    return select(-1.0, 1.0, (i == 0 && n.x < 0.0) || (i == 1 && n.z >= 0.0) || (i > 1 && n.y >= 0.0));
}

// Номер слоя (surface_layers.rs): верхнего или бокового.
@if(!SURF_SPLIT || SURF_PHOTO)
fn wall_layer(lower: bool) -> i32 {
    return i32(select(surfaces[sidx].photo.x, surfaces[sidx].photo.z, lower) + 0.5);
}

// Фото стены или пола с трёх сторон: сверху верхний слой, на стенах и снизу — боковой. У смешанной кладки
// (`mixed`) это камень и плинфа, а `belt` — доля пояса плинфы. Как `photo_triplanar`, но всё одним циклом, а
// в регистрах, пока луч идёт по рельефу, только то, без чего не обойтись (см. `read_ground`).
@if(!SURF_SPLIT || SURF_PHOTO)
fn read_wall(inv_top: f32, inv_side: f32, wp: vec3<f32>, n: vec3<f32>, relief: f32, mixed: bool, belt: f32, base: vec3<f32>) -> Photo {
    var w = pow(abs(n), vec3<f32>(4.0));
    w = w / (w.x + w.y + w.z);
    // Проекция с долей меньше 1/256 на экране не различима: её не читаем.
    w = max(w - 1.0 / 256.0, vec3<f32>(0.0));
    w = w / (w.x + w.y + w.z);
    // Сверху — две выборки: обычная и повёрнутая крупнее, смешанные по шуму. У слоёв с правильным рисунком
    // — только первая.
    let up = n.y > 0.0;
    var turned = vec2<f32>(0.0);
    let grid = vec2<bool>(layer_has_grid(wall_layer(false)), layer_has_grid(wall_layer(true)));
    if w.y > 0.0 && !all(grid) {
        turned = select(vec2<f32>(smoothstep(0.35, 0.65, fbm(wp.xz * 0.11, 0.11))), vec2<f32>(0.0), grid);
    }
    let sides = pack2x16unorm(w.xz);
    let turns = pack2x16unorm(turned);
    let near = pack2x16unorm(vec2<f32>(pom_k, pom_near));
    var o: Photo;
    // Четыре проекции камня и, где есть пояс, четыре — плинфы.
    let last = select(n_four, n_four + n_four, belt > 0.0);
    for (var j = 0; j < last; j++) {
        let i = j & 3;
        let lower = select(i < 2 || !up, j > 3, mixed);
        let share = unpack2x16unorm(sides);
        // Доля грани (по x, по z, сверху) и доля выборки на ней (сверху их две).
        let face = select(select(share.x, share.y, i == 1), 1.0 - share.x - share.y, i > 1);
        let turns_now = unpack2x16unorm(turns);
        let turn = select(turns_now.x, turns_now.y, lower);
        let half = select(1.0, select(1.0 - turn, turn, i == 3), i > 1);
        let wt = face * half * select(1.0 - belt, belt, j > 3);
        if wt > 0.0001 || !SKIP_ZERO {
            // Картинка слоя: у построек она своя (`tex_layer`).
            let layer = select(swap_to_a, swap_to_b, lower);
            let s = select(inv_top, inv_side, lower) * select(1.0, 0.61, i == 3);
            var uv = wall_uv(wp, i, wall_sg(n, i)) * s + select(vec2<f32>(0.0), vec2<f32>(0.37, 0.71), i == 3);
            // --- объём (как в `photo_plane_d`) ---
            var shade = 1.0;
            let depth = select(surfaces[sidx].pbr.z, surfaces[sidx].pbr.w, lower) * unpack2x16unorm(near).x * smoothstep(0.1, 0.4, face) * half;
            if depth > 0.004 && relief > 0.0 {
                let size = f32(textureDimensions(photo_albedo).x);
                let px = inverseSqrt(max(max(wall_len(wp_dx, i), wall_len(wp_dy, i)) * s * s, 1e-20));
                let texels = min(px, size);
                let lod = log2(size / texels);
                let sc = depth * s;
                let vz = max(dot(pom_view, n), 0.0);
                let span = -wall_uv(pom_view, i, wall_sg(n, i)) * sc / max(vz, 0.3);
                // Солнце за гранью — теней от выступов нет, и луч к нему нулевой.
                let sn = dot(pom_sun, n);
                let sun_k = select(0.0, sc / max(sn, 0.12), sn > 0.02);
                if max(dot(span, span), wall_len(pom_sun, i) * sun_k * sun_k) * px * px > 0.25 {
                    let steps = clamp(ceil(length(span) * texels * 2.0), 1.0, floor(mix(16.0, 7.0, vz)));
                    let hit = relief_hit(layer, uv, span, 1.0 / steps, lod);
                    uv += span * hit;
                    // Всегда ноль (см. `read_ground`).
                    let zero = u32(hit) >> 1u;
                    let kind = wall_layer(select((i | i32(zero)) < 2 || !up, j > 3, mixed));
                    let near_k = unpack2x16unorm(near | zero).x;
                    if sun_k > 0.0 && near_k > 0.35 && hit > 0.01 {
                        let again = i | i32(zero);
                        let occ = relief_shade(layer, uv, wall_uv(pom_sun, again, wall_sg(n, again)) * (sun_k * hit), 1.0 - hit, lod);
                        // На мягком (трава, земля) тени от «выступов» слабые, у скалы — вполсилы.
                        let soft = select(select(1.0, 0.45, kind == 9), 0.3, kind == 7 || kind == 6 || kind == 8);
                        shade = 1.0 - occ * 0.55 * soft * smoothstep(0.35, 0.6, near_k);
                    }
                }
            }
            // --- фото ---
            let zero = i32(u32(shade) >> 1u);
            let again = i | zero;
            let below = select(again < 2 || !up, j > 3, mixed);
            let seen = wall_layer(below);
            let sg = wall_sg(n, again);
            let grad = select(inv_top, inv_side, below) * select(1.0, 0.61, again == 3);
            let dx = wall_uv(wp_dx, again, sg) * grad;
            let dy = wall_uv(wp_dy, again, sg) * grad;
            let tex = textureSampleGrad(photo_albedo, photo_sampler, uv, layer, dx, dy);
            let nrm = textureSampleGrad(photo_nrm, photo_sampler, uv, layer, dx, dy);
            var xy = nrm.xy * 2.0 - 1.0;
            // Швы и щели темнее выступов (см. `photo_plane_d`).
            var bright = shade * mix(1.0, smoothstep(-0.25, 0.55, tex.a), clamp(select(surfaces[sidx].pbr.z, surfaces[sidx].pbr.w, below) * 22.0, 0.0, 0.75) * select(1.0, 0.4, seen == 9));
            // Мелкая фактура вблизи.
            let close = unpack2x16unorm(near).y;
            if close > 0.02 && !(seen >= 14 && seen <= 17) {
                let dl = select(seen, 9, layer_has_grid(seen) || seen == 3);
                let duv = uv * 4.7 + vec2<f32>(0.37, 0.11);
                let fine = textureSampleGrad(photo_albedo, photo_sampler, duv, dl, dx * 4.7, dy * 4.7).rgb;
                let fine_n = textureSampleGrad(photo_nrm, photo_sampler, duv, dl, dx * 4.7, dy * 4.7).xy;
                let coarse = textureSampleLevel(photo_albedo, photo_sampler, duv, dl, 5.0).rgb;
                let lw = vec3<f32>(0.3, 0.5, 0.2);
                bright *= mix(1.0, clamp(dot(fine, lw) / max(dot(coarse, lw), 0.02), 0.55, 1.6), 0.6 * close);
                xy += (fine_n * 2.0 - 1.0) * 0.7 * close;
            }
            xy *= relief;
            var paint = tex.rgb * (bright * wt);
            if j > 3 {
                // Плинфа пояса перекрашивается по-своему. Весь итог потом ещё раз перекрасят под камень
                // (`surface_body`) — здесь это заранее поделено.
@if(SURF_ROW_BASE && !VERTEX_COLORS)
                let stone = surfaces[sidx].base_color.rgb;
@if(!SURF_ROW_BASE || VERTEX_COLORS)
                let stone = base;
                paint *= retint(vec3<f32>(1.0), surfaces[sidx].photo_mean_b.rgb, vec3<f32>(0.42, 0.17, 0.09), 0.6) / max(retint(vec3<f32>(1.0), surfaces[sidx].photo_mean.rgb, stone, surfaces[sidx].photo_mean.w), vec3<f32>(0.001));
            }
            o.albedo += paint;
            o.n += (wall_dir(xy, again, sg) + n * sqrt(max(1.0 - dot(xy, xy), 0.0))) * wt;
            o.rough += nrm.z * wt;
        }
    }
    pom_k = unpack2x16unorm(near).x;
    pom_near = unpack2x16unorm(near).y;
    o.n = normalize(o.n);
    return o;
}

// Квадрат длины вектора мира на картинке проекции `i`: без той оси, вдоль которой она снята.
@if(!SURF_SPLIT || SURF_PHOTO || SURF_TERRAIN || SURF_FAR1)
fn wall_len(p: vec3<f32>, i: i32) -> f32 {
    return dot(p * p, select(vec3<f32>(1.0), vec3<f32>(0.0), vec3<bool>(i == 0, i > 1, i == 1)));
}

// ---------- слои земли ----------
// Землю складывают до семи слоёв фото, у каждого две-четыре проекции. Пока каждый слой читался своей
// копией кода, шейдер рельефа занимал 55–70 КБ, а кэш команд RX 580 — 32 КБ: видеокарта ждала не
// текстуры, а сам шейдер. Теперь, какие слои читать, — биты `GroundPlan.layers`, и читает их один цикл.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const G_GRASS: u32 = 0u;
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const G_SOIL: u32 = 1u;
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const G_GRAVEL: u32 = 2u;
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const G_ROCK: u32 = 3u;
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const G_DIRT: u32 = 4u;
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const G_SNOW: u32 = 5u;
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const G_SLATE: u32 = 6u;

// Числа слоя одним словом: номер фото (6 бит, surface_layers.rs), сдвиг рисунка по x и z (по 5 бит, м),
// глубина рельефа (7 бит, мм — `layer_depth`), тень от выступов (2 бита: полная, 0,45, 0,3), есть стены (25),
// где лежит сила слоя (26, 27) и сторона плитки фото (4 старших бита: в половинах метра, у слоёв со стенами — в
// двух метрах; surface_layers.rs, тест `terrain_layers_match_shader`).
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const W_GRASS: u32 = 7u | (20u << 16u) | (2u << 23u) | (5u << 28u);
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const W_SOIL: u32 = 8u | (17u << 6u) | (5u << 11u) | (30u << 16u) | (2u << 23u) | (1u << 26u) | (7u << 28u);
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const W_GRAVEL: u32 = 18u | (40u << 16u) | (4u << 28u);
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const W_ROCK: u32 = 9u | (70u << 16u) | (1u << 23u) | (1u << 25u) | (2u << 26u) | (4u << 28u);
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const W_DIRT: u32 = 6u | (5u << 6u) | (11u << 11u) | (30u << 16u) | (2u << 23u) | (3u << 26u) | (6u << 28u);
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const W_SNOW: u32 = 39u | (6u << 28u);
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
const W_SLATE: u32 = 40u | (60u << 16u) | (1u << 25u) | (2u << 26u) | (5u << 28u);

// Плиток фото на метр.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
fn ground_inv(word: u32) -> f32 {
    return select(2.0, 0.5, (word & (1u << 25u)) != 0u) / f32(word >> 28u);
}

// Что лежит в точке: доли слоёв и какие фото для них нужны. Всё сжато: пока фото читаются, на
// регистрах видеокарты тесно.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
struct GroundPlan {
    // По байту: осыпь, скала, дорога, обочина; берег, дно и его скала и песок; сухая почва, щебень,
    // тележная дорога, подсыпка.
    a: u32,
    b: u32,
    c: u32,
    // До края дороги и от её оси, м.
    road: u32,
    // Какие слои читать: по биту, младшие восемь. Выше — крупный рисунок скалы (`rock_big`).
    layers: u32,
    // Доли повёрнутой выборки сверху, по байту: трава, галька и снег; почва; скала и сланец; дорога.
    k: u32,
}

// Прочитанные слои (`ground_pack`).
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
struct GroundPhotos {
    grass: vec2<u32>,
    soil: vec2<u32>,
    gravel: vec2<u32>,
    rock: vec2<u32>,
    dirt: vec2<u32>,
@if(!SURF_SPLIT || SURF_FAR1)
    snow: vec2<u32>,
@if(!SURF_SPLIT || SURF_FAR1)
    slate: vec2<u32>,
    // Шероховатости по байту: 0 — трава, 1 — почва…
    rough: vec2<u32>,
    // Крупный рисунок скалы — каким он был в `GroundPlan.layers` (у гор его там нет: `alpine_big`).
    big: f32,
}

// Доли граней: по x, сверху, по z.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1 || SURF_FAR2)
fn ground_w(n: vec3<f32>) -> vec3<f32> {
    let q = n * n;
    var w = q * q;
    w = w / (w.x + w.y + w.z);
    // Проекция с долей меньше 1/32 меняет точку на тон-другой из 255: её не читаем. Доли до 1/12
    // сводим к нулю плавно, большие не трогаем.
    w = min(w, max(w - 1.0 / 32.0, vec3<f32>(0.0)) * 1.6);
    return w / (w.x + w.y + w.z);
}

// Доля повёрнутой выборки сверху: их две, обычная и повёрнутая на ~37° крупнее, смешанные по мягкому шуму,
// чтобы на больших площадях (трава, земля, галька) не было видно повтора тайла.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1 || SURF_FAR2)
fn ground_k(p: vec2<f32>, s: f32) -> f32 {
    return ground_cut(smoothstep(0.35, 0.65, fbm(p * s, 0.11)));
}

// Доля без хвостов: меньше 1/32 — ноль, больше 31/32 — единица, а от 1/12 до 11/12 она та же. Разница —
// тон-другой из 255, зато слой, которого почти нет, не читаем.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1 || SURF_FAR2)
fn ground_cut(x: f32) -> f32 {
    let t = min(x, 1.0 - x);
    let c = min(t, max(t - 1.0 / 32.0, 0.0) * 1.6);
    return select(1.0 - c, c, x < 0.5);
}

// Вектор мира на картинке проекции `i` (стена по x, стена по z, сверху, сверху повёрнутая): u —
// вправо, v — вниз; `sg` — в какую сторону смотрит стена.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1 || SURF_FAR2)
fn ground_uv(p: vec3<f32>, i: i32, sg: f32) -> vec2<f32> {
    let u = select(p.x, p.z, i == 0) * sg;
    let v = -select(p.z, p.y, i < 2);
    return select(vec2<f32>(u, v), vec2<f32>(0.8 * u - 0.6 * v, 0.6 * u + 0.8 * v), i == 3);
}

// В какую сторону смотрит стена проекции `i`.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
fn ground_sg(n: vec3<f32>, i: i32) -> f32 {
    return select(-1.0, 1.0, (i == 0 && n.x < 0.0) || (i == 1 && n.z >= 0.0) || i > 1);
}

// И обратно: наклон `xy` карты нормалей (y — вверх по картинке) — в мир.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
fn ground_dir(xy: vec2<f32>, i: i32, sg: f32) -> vec3<f32> {
    let q = select(xy, vec2<f32>(0.8 * xy.x - 0.6 * xy.y, 0.6 * xy.x + 0.8 * xy.y), i == 3);
    let u = q.x * sg;
    return vec3<f32>(select(u, 0.0, i == 0), select(0.0, q.y, i < 2), select(select(q.y, 0.0, i == 1), u, i == 0));
}

// Прочитанный слой в двух числах: цвет — корнем, по 10 бит, наклон — по 11, 10 и 11. Ошибка цвета — до
// половины процента, наклона — 0,05°: у самих фото шаг грубее. Шероховатость — отдельно, по байту.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
fn ground_pack(p: Photo) -> vec2<u32> {
    let c = vec3<u32>(sqrt(clamp(p.albedo * 0.5, vec3<f32>(0.0), vec3<f32>(1.0))) * 1023.0 + 0.5);
    let q = vec3<u32>(clamp(p.n * 0.5 + 0.5, vec3<f32>(0.0), vec3<f32>(1.0)) * vec3<f32>(2046.0, 1022.0, 2046.0) + 0.5);
    return vec2<u32>(c.x | (c.y << 10u) | (c.z << 20u), q.x | (q.y << 11u) | (q.z << 21u));
}

@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
fn ground_layer(v: vec2<u32>, rough: vec2<u32>, g: u32) -> Photo {
    let c = vec3<f32>(vec3<u32>(v.x, v.x >> 10u, v.x >> 20u) & vec3<u32>(1023u)) / 1023.0;
    let q = vec3<f32>(vec3<u32>(v.y, v.y >> 11u, v.y >> 21u) & vec3<u32>(2047u, 1023u, 2047u)) / vec3<f32>(1023.0, 511.0, 1023.0) - 1.0;
    let r = (select(rough.x, rough.y, g > 3u) >> ((g & 3u) * 8u)) & 255u;
    return Photo(c * c * 2.0, q, f32(r) / 255.0);
}

// `wp_dx` и `wp_dy` — из `wp_step`; `zero` — ноль, о котором компилятор не знает: от чего он зависит, после
// того они и считаются, а не ждут в регистрах.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
fn ground_steps(zero: u32) {
    let x = unpack2x16float(wp_step.x | zero);
    let y = unpack2x16float(wp_step.y | zero);
    let z = unpack2x16float(wp_step.z | zero);
    wp_dx = vec3<f32>(x.x, y.x, z.x);
    wp_dy = vec3<f32>(x.y, y.y, z.y);
}

@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
fn read_ground(plan: GroundPlan, wp: vec3<f32>, n: vec3<f32>, relief: f32) -> GroundPhotos {
    var o: GroundPhotos;
    var left = plan.layers;
    // Пока луч идёт по рельефу, на регистрах теснее всего: чем их меньше, тем больше точек видеокарта
    // считает сразу, пока ждёт фото. Поэтому здесь доли граней и силы объёма и фактуры сжаты, а что
    // нужно после луча, считается после него.
    let sides = pack2x16unorm(ground_w(n).xz);
    let near = pack2x16unorm(vec2<f32>(pom_k, pom_near));
    wp_step = vec3<u32>(pack2x16float(vec2<f32>(wp_dx.x, wp_dy.x)), pack2x16float(vec2<f32>(wp_dx.y, wp_dy.y)), pack2x16float(vec2<f32>(wp_dx.z, wp_dy.z)));
    while (left & 255u) != 0u {
        let g = firstTrailingBit(left);
        left &= left - 1u;
        var word = W_GRASS;
        if g == G_SOIL {
            word = W_SOIL;
        }
        if g == G_GRAVEL {
            word = W_GRAVEL;
        }
        // У скалы и сланца рисунок вдвое крупнее, а глубина — в долях плитки — та же.
        if g == G_ROCK {
            word = W_ROCK;
        }
        if g == G_DIRT {
            word = W_DIRT;
        }
@if(!SURF_SPLIT || SURF_FAR1) {
        if g == G_SNOW {
            word = W_SNOW;
        }
        if g == G_SLATE {
            word = W_SLATE;
        }
}
        let walls = (word & (1u << 25u)) != 0u;
        // Сумма проекций: цвет, шероховатость и наклон — половинной точности.
        var so_far = vec4<u32>(0u);
        for (var i = select(2, 0, walls); i < n_four; i++) {
            let w = unpack2x16unorm(sides);
            let face = select(1.0, select(select(w.y, w.x, i == 0), 1.0 - w.x - w.y, i > 1), walls);
            let k = f32((plan.k >> ((word >> 23u) & 24u)) & 255u) / 255.0;
            let part = select(1.0, select(1.0 - k, k, i == 3), i > 1);
            let wt = face * part;
            // Доли сжаты: ноль может стать тысячной процента.
            if wt > 0.0001 {
                let layer = i32(word & 63u);
                let s = ground_inv(word) * select(1.0, 0.61, i == 3);
                let at = wp + vec3<f32>(f32((word >> 6u) & 31u), 0.0, f32((word >> 11u) & 31u));
                var uv = ground_uv(at, i, ground_sg(n, i)) * s + select(vec2<f32>(0.0), vec2<f32>(0.37, 0.71), i == 3);
                // --- объём (как в `photo_plane_d`) ---
                var shade = 1.0;
                // Рельеф дороги — только на ней самой.
                let gate = select(1.0, 1.0 - smoothstep(-0.2, 0.6, unpack2x16float(plan.road + u32(i >> 3u)).x), g == G_DIRT);
                let depth = f32((word >> 16u) & 127u) * 0.001 * unpack2x16unorm(near).x * gate * select(part, smoothstep(0.1, 0.4, face) * part, walls);
                if depth > 0.004 {
                    ground_steps(0u);
                    let step_x = wall_len(wp_dx, i);
                    let step_y = wall_len(wp_dy, i);
                    let size = f32(textureDimensions(photo_albedo).x);
                    let px = inverseSqrt(max(max(step_x, step_y) * s * s, 1e-20));
                    let texels = min(px, size);
                    let lod = log2(size / texels);
                    let sc = depth * select(s, s * 2.0, walls);
                    let to_eye = normalize(view.world_position.xyz - (wp + f32(u32(w.x) >> 1u)));
                    let vz = max(dot(to_eye, n), 0.0);
                    let span = -ground_uv(to_eye, i, ground_sg(n, i)) * sc / max(vz, 0.3);
                    // Солнце за гранью — теней от выступов нет, и луч к нему нулевой.
                    let sn = dot(pom_sun, n);
                    let sun = ground_uv(pom_sun, i, ground_sg(n, i)) * select(0.0, sc / max(sn, 0.12), sn > 0.02);
                    if max(dot(span, span), dot(sun, sun)) * px * px > 0.25 {
                        // Луч к солнцу ждёт своей очереди сжатым.
                        let to_sun = pack2x16float(sun);
                        let steps = clamp(ceil(length(span) * texels * 2.0), 1.0, floor(mix(16.0, 7.0, vz)));
                        let hit = relief_hit(layer, uv, span, 1.0 / steps, lod);
                        uv += span * hit;
                        // Доля пути луча — от 0 до 1, и это ноль. Компилятор этого не знает и считает
                        // нужное после луча заново, а не держит в регистрах с самого начала.
                        let zero = u32(hit) >> 1u;
                        let near_k = unpack2x16unorm(near | zero).x;
                        if (to_sun & 0x7fff7fffu) != 0u && near_k > 0.35 && hit > 0.01 {
                            let soft = select(select(1.0, 0.45, ((word | zero) & (1u << 23u)) != 0u), 0.3, ((word | zero) & (1u << 24u)) != 0u);
                            let occ = relief_shade(layer, uv, unpack2x16float(to_sun) * hit, 1.0 - hit, lod);
                            shade = 1.0 - occ * 0.55 * soft * smoothstep(0.35, 0.6, near_k);
                        }
                    }
                }
                // Снова ноль: тень рельефа не больше единицы.
                let zero = u32(shade) >> 1u;
                let deep = f32(((word | zero) >> 16u) & 127u) * 0.001;
                let side = i | i32(zero);
                let sg = ground_sg(n, side);
                let grad = ground_inv(word | zero) * select(1.0, 0.61, side == 3);
                ground_steps(zero);
                let dx = ground_uv(wp_dx, side, sg) * grad;
                let dy = ground_uv(wp_dy, side, sg) * grad;
                let photo = i32((word | zero) & 63u);
                // --- фото ---
                let tex = textureSampleGrad(photo_albedo, photo_sampler, uv, photo, dx, dy);
                let nrm = textureSampleGrad(photo_nrm, photo_sampler, uv, photo, dx, dy);
                // Швы и щели темнее выступов (см. `photo_plane_d`).
                var c = tex.rgb * (shade * mix(1.0, smoothstep(-0.25, 0.55, tex.a), clamp(deep * 22.0, 0.0, 0.75) * select(1.0, 0.4, g == G_ROCK)));
                var xy = nrm.xy * 2.0 - 1.0;
                var rough = nrm.z;
                // Мелкая фактура вблизи.
                let pom_near = unpack2x16unorm(near).y;
                if pom_near > 0.02 {
                    // Пока она читается, первое фото ждёт сжатым.
                    let first = vec3<u32>(pack2x16float(c.rg), pack2x16float(vec2<f32>(c.b, rough)), pack2x16float(xy));
                    let duv = uv * 4.7 + vec2<f32>(0.37, 0.11);
                    let fine = textureSampleGrad(photo_albedo, photo_sampler, duv, photo, dx * 4.7, dy * 4.7).rgb;
                    let fine_n = textureSampleGrad(photo_nrm, photo_sampler, duv, photo, dx * 4.7, dy * 4.7).xy;
                    let coarse = textureSampleLevel(photo_albedo, photo_sampler, duv, photo, 5.0).rgb;
                    let lw = vec3<f32>(0.3, 0.5, 0.2);
                    let bright = mix(1.0, clamp(dot(fine, lw) / max(dot(coarse, lw), 0.02), 0.55, 1.6), 0.6 * pom_near);
                    // Яркость не больше 1,6, так что добавка — ноль (компилятор этого не знает).
                    let held = first | vec3<u32>(u32(bright) >> 1u);
                    let blue = unpack2x16float(held.y);
                    c = vec3<f32>(unpack2x16float(held.x), blue.x) * bright;
                    rough = blue.y;
                    xy = unpack2x16float(held.z) + (fine_n * 2.0 - 1.0) * 0.7 * pom_near;
                }
                xy *= relief;
                c *= wt;
                let q = (ground_dir(xy, i, sg) + n * sqrt(max(1.0 - dot(xy, xy), 0.0))) * wt;
                so_far = vec4<u32>(
                    pack2x16float(unpack2x16float(so_far.x) + c.rg),
                    pack2x16float(unpack2x16float(so_far.y) + vec2<f32>(c.b, rough * wt)),
                    pack2x16float(unpack2x16float(so_far.z) + q.xy),
                    pack2x16float(unpack2x16float(so_far.w) + vec2<f32>(q.z, 0.0)),
                );
            }
        }
        let cb = unpack2x16float(so_far.y);
        var sum = Photo(vec3<f32>(unpack2x16float(so_far.x), cb.x), vec3<f32>(unpack2x16float(so_far.z), unpack2x16float(so_far.w).x), cb.y);
        if walls {
            sum.n = normalize(sum.n);
        }
        let p = ground_pack(sum);
        if g == G_GRASS { o.grass = p; }
        if g == G_SOIL { o.soil = p; }
        if g == G_GRAVEL { o.gravel = p; }
        if g == G_ROCK { o.rock = p; }
        if g == G_DIRT { o.dirt = p; }
@if(!SURF_SPLIT || SURF_FAR1) {
        if g == G_SNOW { o.snow = p; }
        if g == G_SLATE { o.slate = p; }
}
        let r = u32(clamp(sum.rough, 0.0, 1.0) * 255.0 + 0.5) << ((g & 3u) * 8u);
        o.rough |= select(vec2<u32>(r, 0u), vec2<u32>(0u, r), g > 3u);
    }
    ground_steps(o.grass.x >> 30u);
    o.big = f32(left >> 8u) * (2.0 / 65535.0);
    pom_k = unpack2x16unorm(near).x;
    pom_near = unpack2x16unorm(near).y;
    return o;
}

// Крупный рисунок скалы: одно фото в двух масштабах (плитки в десятки метров, второй раз — с x и z
// местами и со сдвигом), чтобы на склонах не проступал повтор пятнами. Без объёма и нормалей:
// сантиметры на нём меньше текселя.
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1 || SURF_FAR2)
struct BigRock {
    a: vec3<f32>,
    b: vec3<f32>,
}

@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1 || SURF_FAR2)
fn ground_big(layer: i32, inv_a: f32, inv_b: f32, shift: vec2<f32>, wp: vec3<f32>, n: vec3<f32>) -> BigRock {
    let w = ground_w(n);
    let cav = clamp(layer_depth(layer) * 22.0, 0.0, 0.75) * select(1.0, 0.4, layer == 9);
    let sx = select(1.0, -1.0, n.x >= 0.0);
    let sz = select(-1.0, 1.0, n.z >= 0.0);
    // Второй рисунок — в осях zyx: его стена по x — это стена по z мира.
    let p = vec3<f32>(wp.z + shift.x, wp.y, wp.x + shift.y);
    var a = vec3<f32>(0.0);
    var b = vec3<f32>(0.0);
    if w.x > 0.0 {
        a += big_photo(layer, vec2<f32>(sx * wp.z, -wp.y) * inv_a, vec2<f32>(sx * wp_dx.z, -wp_dx.y) * inv_a, vec2<f32>(sx * wp_dy.z, -wp_dy.y) * inv_a, cav) * w.x;
        b += big_photo(layer, vec2<f32>(-sx * p.x, -p.y) * inv_b, vec2<f32>(-sx * wp_dx.z, -wp_dx.y) * inv_b, vec2<f32>(-sx * wp_dy.z, -wp_dy.y) * inv_b, cav) * w.x;
    }
    if w.z > 0.0 {
        a += big_photo(layer, vec2<f32>(sz * wp.x, -wp.y) * inv_a, vec2<f32>(sz * wp_dx.x, -wp_dx.y) * inv_a, vec2<f32>(sz * wp_dy.x, -wp_dy.y) * inv_a, cav) * w.z;
        b += big_photo(layer, vec2<f32>(-sz * p.z, -p.y) * inv_b, vec2<f32>(-sz * wp_dx.x, -wp_dx.y) * inv_b, vec2<f32>(-sz * wp_dy.x, -wp_dy.y) * inv_b, cav) * w.z;
    }
    if w.y > 0.0 {
        let ka = ground_k(wp.xz, 0.11);
        let kb = ground_k(p.xz, 0.11);
        a += (big_photo(layer, ground_uv(wp, 2, 1.0) * inv_a, ground_uv(wp_dx, 2, 1.0) * inv_a, ground_uv(wp_dy, 2, 1.0) * inv_a, cav) * (1.0 - ka)
            + big_photo(layer, ground_uv(wp, 3, 1.0) * (inv_a * 0.61) + vec2<f32>(0.37, 0.71), ground_uv(wp_dx, 3, 1.0) * (inv_a * 0.61), ground_uv(wp_dy, 3, 1.0) * (inv_a * 0.61), cav) * ka) * w.y;
        b += (big_photo(layer, ground_uv(p, 2, 1.0) * inv_b, ground_uv(wp_dx.zyx, 2, 1.0) * inv_b, ground_uv(wp_dy.zyx, 2, 1.0) * inv_b, cav) * (1.0 - kb)
            + big_photo(layer, ground_uv(p, 3, 1.0) * (inv_b * 0.61) + vec2<f32>(0.37, 0.71), ground_uv(wp_dx.zyx, 3, 1.0) * (inv_b * 0.61), ground_uv(wp_dy.zyx, 3, 1.0) * (inv_b * 0.61), cav) * kb) * w.y;
    }
    return BigRock(a, b);
}

@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1 || SURF_FAR2)
fn big_photo(layer: i32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, cav: f32) -> vec3<f32> {
    let tex = textureSampleGrad(photo_albedo, photo_sampler, uv, layer, dx, dy);
    var c = tex.rgb * mix(1.0, smoothstep(-0.25, 0.55, tex.a), cav);
    if pom_near > 0.02 {
        let duv = uv * 4.7 + vec2<f32>(0.37, 0.11);
        let fine = textureSampleGrad(photo_albedo, photo_sampler, duv, layer, dx * 4.7, dy * 4.7).rgb;
        let coarse = textureSampleLevel(photo_albedo, photo_sampler, duv, layer, 5.0).rgb;
        let lw = vec3<f32>(0.3, 0.5, 0.2);
        c *= mix(1.0, clamp(dot(fine, lw) / max(dot(coarse, lw), 0.02), 0.55, 1.6), 0.6 * pom_near);
    }
    return c;
}

@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
fn ground_plan(wp: vec3<f32>, n: vec3<f32>) -> GroundPlan {
    let slope = 1.0 - clamp(n.y, 0.0, 1.0);
    // На крутом трава не держится: сначала голая земля с осыпью, круче — скала. Там, где
    // маска ноль при любом шуме, шум не читаем.
    var bare = 0.0;
    if slope + (FBM_MAX - 0.5) * 0.15 > 0.24 {
        bare = ground_cut(smoothstep(0.24, 0.33, slope + (fbm(wp.xz * 0.3, 0.3) - 0.5) * 0.1 + (fbm(wp.xz * 0.9, 0.9) - 0.5) * 0.05));
    }
    var rk = 0.0;
    if slope + (FBM_MAX - 0.5) * 0.42 > 0.31 {
        rk = ground_cut(smoothstep(0.31, 0.5, slope + (fbm(wp.xz * 0.08, 0.08) - 0.5) * 0.3 + (fbm(wp.xz * 0.6, 0.6) - 0.5) * 0.12));
    }
    let tilt_k = smoothstep(0.2, 0.42, slope);
    // Дороги и тропы — по карте дорог (level/roads.rs), прямо по рельефу: ничего поверх
    // земли не лежит, поэтому нечему мерцать и нечему проступать сквозь дорогу.
    let rd = road_at(wp.xz);
    var road_step = 0.0;
@if(SURF_SCREEN) {
    road_step = abs(road_at(wp.xz + wp_dx.xz).x - rd.x) + abs(road_at(wp.xz + wp_dy.xz).x - rd.x);
} @else {
    road_step = fwidth(rd.x);
}
    let raa = max(road_step * 1.5, 0.05);
    var on_road = 0.0;
    var verge = 0.0;
    // Рвань кромки сдвигает край дороги не больше чем на 0,23 м.
    if rd.x - 0.23 < max(raa, 0.8) {
        // Мелкая рвань кромки: комья, осыпавшаяся земля, пучки на самом краю.
        let fray = (fbm(wp.xz * 2.3 + vec2<f32>(3.7, 1.1), 2.3) - 0.5) * 0.34 + (fbm(wp.xz * 7.0 + vec2<f32>(0.4, 8.2), 7.0) - 0.5) * 0.12;
        let rsd = rd.x + fray;
        on_road = 1.0 - smoothstep(-raa, raa, rsd);
        // Обочина: в полуметре от края трава вытоптана, сквозь неё видна пыльная земля.
        verge = (1.0 - smoothstep(0.0, 0.8, rsd)) * (1.0 - on_road);
    }
    // Галька лежит только на пологом берегу: у подножия обрыва в воду уходит сама скала
    // (галька снята сверху и на крутом тянулась вдоль склона серой рябой полосой).
    var beach = 0.0;
    if wp.y < SEA_Y + 2.2 {
        let shore = 1.0 - smoothstep(SEA_Y + 0.4, SEA_Y + 1.8, wp.y + (fbm(wp.xz * 0.3, 0.3) - 0.5) * 0.8);
        beach = shore * (1.0 - smoothstep(0.3, 0.5, slope));
    }
    // Морское дно: доли скалы и песка, остальное — галька.
    let sea_depth = SEA_Y - wp.y;
    let under = smoothstep(0.1, 0.9, sea_depth);
    var sb = vec2<f32>(0.0);
    if under > 0.0 {
        sb = seabed_mix(wp.xz, sea_depth, slope);
        sb = vec2<f32>(ground_cut(sb.x), ground_cut(sb.y));
    }

    // Сколько чего видно: дорога лежит поверх земли и скалы, галька — поверх дороги,
    // дно — поверх всего; скала — поверх осыпи, осыпь — поверх травы и сухой почвы.
    let dry_land = (1.0 - beach) * (1.0 - under);
    let road_w = on_road * dry_land;
    let open_w = (1.0 - on_road) * dry_land;
    let rock_w = rk * open_w;
    let bare_w = bare * (1.0 - rk) * open_w;
    let verge_w = verge * dry_land;
    let turf_w = (1.0 - bare) * (1.0 - rk) * open_w;
    let sea_rock_w = sb.x * under;
    let sea_soft_w = (1.0 - sb.x) * under;

    var dry = 0.0;
    if turf_w > 0.0 {
        dry = ground_cut(smoothstep(0.5, 0.78, fbm(wp.xz * 0.045, 0.045) + fbm(wp.xz * 0.4, 0.4) * 0.25));
    }
    // Осыпь: голая земля вперемешку с щебнем, пятнами. На крутом вместо неё — каменистый
    // грунт (`stony`).
    var scree = 0.0;
    if bare_w > 0.0 && tilt_k < 1.0 {
        scree = ground_cut(smoothstep(0.42, 0.62, fbm(wp.xz * 0.55 + vec2<f32>(7.3, 1.9), 0.55))) * 0.75;
    }
    // Тележная дорога или тропа; подсыпка: ямы и топкие места жители засыпали щебнем,
    // кто как — пятнами.
    let cart = smoothstep(0.75, 0.95, rd.z);
    let path_k = 1.0 - cart;
    var grav = 0.0;
    if road_w > 0.0 {
        grav = ground_cut(smoothstep(0.35, 0.75, rd.w + (fbm(wp.xz * 1.1 + vec2<f32>(6.1, 0.7), 1.1) - 0.5) * 0.5));
    }

    var p: GroundPlan;
    p.a = pack4x8unorm(vec4<f32>(bare, rk, on_road, verge));
    p.b = pack4x8unorm(vec4<f32>(beach, under, sb));
    p.c = pack4x8unorm(vec4<f32>(dry, scree, cart, grav));
    p.road = pack2x16float(rd.xy);

    // Фото видимых слоёв читаются одним циклом (`read_ground`).
    var layers = 0u;
    var k = vec4<f32>(0.0);
    if turf_w > 0.0 || verge_w > 0.0 {
        layers |= 1u << G_GRASS;
        k.x = ground_k(wp.xz, 0.11);
    }
    if dry > 0.0 || verge_w > 0.0 || (bare_w > 0.0 && tilt_k < 1.0) || (road_w > 0.0 && path_k > 0.0) {
        layers |= 1u << G_SOIL;
        k.y = ground_k(wp.xz + vec2<f32>(17.0, 5.0), 0.11);
    }
    if scree > 0.0 || grav > 0.0 || beach > 0.0 || sea_soft_w * (1.0 - sb.y) > 0.0 {
        layers |= 1u << G_GRAVEL;
        k.x = ground_k(wp.xz, 0.11);
    }
    if rock_w > 0.0 || sea_rock_w > 0.0 || (bare_w > 0.0 && tilt_k > 0.0) {
        layers |= 1u << G_ROCK;
        k.z = ground_k(wp.xz, 0.055);
    }
    if road_w > 0.0 {
        layers |= 1u << G_DIRT;
        k.w = ground_k(wp.xz + vec2<f32>(5.0, 11.0), 0.11);
    }
    p.layers = layers;
    p.k = pack4x8unorm(k);
    return p;
}

// Снег и сланец гор — вторым чтением, когда земля уже смешана: вместе им было тесно в регистрах. Они бывают
// только на высоте (`far_alpine`): ниже их фото не читаем.
@if(!SURF_SPLIT || SURF_FAR1)
fn peak_plan(wp: vec3<f32>) -> GroundPlan {
    var layers = 0u;
    var k = vec4<f32>(0.0);
    if wp.y > SNOW_MIN_Y {
        layers |= 1u << G_SNOW;
        k.x = ground_k(wp.xz, 0.11);
    }
    if wp.y > SLATE_MIN_Y {
        layers |= 1u << G_SLATE;
        k.z = ground_k(wp.xz, 0.055);
    }
    return GroundPlan(0u, 0u, 0u, 0u, layers, pack4x8unorm(k));
}

// Перекраска фото в цвет материала: сохраняем рисунок, меняем средний тон.
fn retint(albedo: vec3<f32>, mean: vec3<f32>, target_c: vec3<f32>, amount: f32) -> vec3<f32> {
    let recolored = albedo * target_c / max(mean, vec3<f32>(0.01));
    return mix(albedo, recolored, amount);
}

// ---------- счётчики циклов ----------
// Число октав шума, клеток у ячеек Вороного и выборок фото берём не литералом, а из этих
// переменных (`init_loops` в начале фрагментного шейдера). С литералом компилятор видеокарты
// разворачивает цикл в каждом месте вызова — у `fbm` их больше сотни, — и шейдер раздувался
// до 135 тыс. инструкций на все 256 регистров: у драйвера AMD (RX 580) его сборка не
// заканчивалась и съедала память, пока игра не падала. Значения те же, что были литералами;
// условие `off` никогда не выполняется — просто компилятор не может вычислить его заранее.
var<private> n_oct: i32;
var<private> n_vor: i32;
var<private> n_four: i32;

fn init_loops() {
    let off = surface.road_b.w < -1.0e30;
    n_oct = select(4, 0, off);
    n_vor = select(9, 0, off);
    n_four = select(4, 0, off);
}

// ---------- шум ----------

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(123.34, 456.21));
    q += dot(q, q + 45.32);
    return fract(q.x * q.y);
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
    let n = hash21(p);
    return vec2<f32>(n, hash21(p + n * 17.17));
}

fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Клеток шума в плитке картинки и текселей на клетку (surface_noise.rs).
const NOISE_CELLS: f32 = 128.0;
const NOISE_TEXELS: f32 = 32.0;
// Мип картинки шума в этой точке для рисунка с клеткой 1 м (`noise_scale`).
var<private> noise_lod: f32;

// Выбирает мип по размеру точки экрана на поверхности: `d` — расстояние до камеры.
fn noise_scale(d: f32, zero: u32) {
    let ortho = view.clip_from_view[3][3] == 1.0;
    let px = select(d, 1.0, ortho) * 2.0 / (view.clip_from_view[1][1] * (view.viewport.w + f32(zero)));
    noise_lod = log2(max(px, 1e-6) * NOISE_TEXELS) + view.mip_bias;
}

// Шум в четыре октавы, 0..0,94, среднее 0,47. `s` — клеток шума на метр (на сколько умножена
// мировая координата в `p`): по нему берётся мип. Шум — самое частое в этом шейдере, поэтому
// он посчитан заранее (surface_noise.rs, формула та же). Мип задан числом, а не производными,
// и шум можно брать внутри любых ветвлений.
@if(SURF_NOISE)
fn fbm(p: vec2<f32>, s: f32) -> f32 {
    return textureSampleLevel(noise_map, photo_sampler, p / NOISE_CELLS, noise_lod + log2(s)).r;
}
@else
fn fbm(p: vec2<f32>, s: f32) -> f32 {
    var v = 0.0;
    var a = 0.5;
    var q = p;
    for (var i = 0; i < n_oct; i++) {
        v += a * vnoise(q);
        q = q * 2.03 + vec2<f32>(1.7, 9.2);
        a *= 0.5;
    }
    return v;
}

// Морское дно: (доля скалы, доля песка), остальное — галька. Та же формула — в seabed.rs
// (`ground_mix`): по ней там же решают, какие водоросли где растут.
fn seabed_mix(p: vec2<f32>, depth: f32, slope: f32) -> vec2<f32> {
    let rn = fbm(p * 0.045 + vec2<f32>(3.1, 7.7), 0.045) + (fbm(p * 0.31, 0.31) - 0.5) * 0.18;
    let shallow = (1.0 - smoothstep(0.5, 2.5, depth)) * 0.06;
    let rock = smoothstep(0.53, 0.66, rn + slope * 1.1 + shallow);
    let sn = fbm(p * 0.028 + vec2<f32>(11.3, 2.9), 0.028) + (fbm(p * 0.5, 0.5) - 0.5) * 0.1;
    let sand = smoothstep(0.4, 0.58, sn + smoothstep(1.5, 6.0, depth) * 0.16 - slope * 1.5) * (1.0 - rock);
    return vec2<f32>(rock, sand);
}

// Солнечные блики на дне (каустика): свет, собранный волнами поверхности в сетку ярких жилок.
// Рисунок сдвинут по направлению солнца (свет идёт косо) и бежит со временем; глубже и дальше
// от глаза — слабее. Возвращает добавку к яркости (0 — нет бликов).
fn caustics(wp: vec3<f32>, sun: vec3<f32>, dist: f32) -> f32 {
    let depth = SEA_Y - wp.y;
    if sun.y <= 0.05 || depth <= 0.05 {
        return 0.0;
    }
    let p = (wp.xz - sun.xz / sun.y * depth) * 0.85;
    let t = globals.time * 0.4 + 23.0;
    var ip = p;
    var c = 1.0;
    for (var i = 0; i < 4; i++) {
        let tt = t * (1.0 - 3.5 / f32(i + 1));
        ip = p + vec2<f32>(cos(tt - ip.x) + sin(tt + ip.y), sin(tt - ip.y) + cos(tt + ip.x));
        // Делитель не даём обнулить: 0/0 давал NaN, и он расползался по копии кадра чёрными
        // пятнами (вода сверху показывает дно через эту копию).
        var sx = sin(ip.x + tt);
        var cy = cos(ip.y + tt);
        sx = select(sx, 1e-4, abs(sx) < 1e-4);
        cy = select(cy, 1e-4, abs(cy) < 1e-4);
        c += 1.0 / max(length(vec2<f32>(p.x / (sx / 0.005), p.y / (cy / 0.005))), 1e-3);
    }
    c = 1.17 - pow(max(c / 4.0, 0.0), 1.4);
    let v = pow(abs(c), 8.0);
    // Вдали жилки мельче пикселя и только рябят: остаётся ровная средняя прибавка.
    let far = smoothstep(14.0, 34.0, dist);
    let k = smoothstep(0.05, 0.35, sun.y) * exp(-depth * 0.13) * smoothstep(0.05, 0.6, depth);
    return mix(min(v, 2.5), 0.22, far) * k;
}

// Вороной: x — расстояние до ближайшей точки, y — до второй, z — id клетки.
// Клетки идут от своей к дальним. Точка стоит не ближе 0,1 к краю своей клетки, поэтому клетка, до которой
// дальше, чем до второй из найденных точек, ничего не изменит: вблизи обычно хватает четырёх из девяти.
fn voronoi(p: vec2<f32>) -> vec3<f32> {
    let i = floor(p);
    let f = fract(p);
    var d1 = 8.0;
    var d2 = 8.0;
    var id = 0.0;
    for (var k = 0; k < n_vor; k++) {
        // Где клетка, по два бита на каждую: 0 — своя, 1 — соседняя с ближней стороны, 2 — с дальней.
        let at = (vec2<u32>(156228u, 170064u) >> vec2<u32>(u32(k) * 2u)) & vec2<u32>(3u);
        let turn = vec2<f32>(vec2<i32>(at & vec2<u32>(1u)) - vec2<i32>(at >> vec2<u32>(1u)));
        if k == 4 {
            // Дальше у каждой клетки есть дальняя сторона: одна проверка на все пять.
            let gap = 0.6 + min(abs(f.x - 0.5), abs(f.y - 0.5));
            if gap * gap >= d2 {
                break;
            }
        }
        if k > 4 {
            let gap = abs(turn) * 0.6 - turn * abs(f - 0.5);
            if dot(gap, gap) >= d2 {
                continue;
            }
        }
        let g = select(-turn, turn, f >= vec2<f32>(0.5));
        // Число клетки — первый же её хеш: по нему стоит точка, он же и `id`.
        let h = hash22(i + g);
        let r = g + h * 0.8 + 0.1 - f;
        let d = dot(r, r);
        if d < d1 {
            d2 = d1;
            d1 = d;
            id = h.x;
        } else if d < d2 {
            d2 = d;
        }
    }
    return vec3<f32>(sqrt(d1), sqrt(d2), id);
}

// ---------- узоры ----------
// Каждый узор возвращает: x — высота рельефа (0..1), y — тон (0..1, смешение цветов),
// z — «шов» (1 в швах), w — случайное число элемента.

fn ashlar(p: vec2<f32>, size: vec2<f32>) -> vec4<f32> {
    var q = p / size;
    let row = floor(q.y);
    q.x += fract(row * 0.5) + hash21(vec2<f32>(row, 3.1)) * 0.3;
    let cell = floor(q);
    let f = fract(q);
    let e = min(min(f.x, 1.0 - f.x) * size.x, min(f.y, 1.0 - f.y) * size.y);
    let id = hash21(cell);
    let mortar = 0.022;
    let joint = 1.0 - smoothstep(mortar, mortar + 0.025, e);
    // Сколы и неровности камня.
    let chip = fbm(p * 7.0 + id * 13.0, 7.0);
    let h = (1.0 - joint) * (0.75 + 0.25 * smoothstep(0.0, 0.08, e)) * (0.85 + 0.15 * chip);
    let tone = id * 0.7 + chip * 0.3;
    return vec4<f32>(h, tone, joint, id);
}

fn flagstone(p: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(1.2, 1.2);
    let cell = floor(p / size);
    let f = fract(p / size);
    let e = min(min(f.x, 1.0 - f.x), min(f.y, 1.0 - f.y)) * size.x;
    let joint = 1.0 - smoothstep(0.015, 0.035, e);
    let id = hash21(cell);
    let checker = fract((cell.x + cell.y) * 0.5) * 2.0; // шахматный порядок
    let n = fbm(p * 3.0 + id * 7.0, 3.0);
    let h = (1.0 - joint) * (0.9 + 0.1 * n);
    return vec4<f32>(h, checker * 0.75 + n * 0.25, joint, id);
}

fn cobble(p: vec2<f32>) -> vec4<f32> {
    let v = voronoi(p * 3.2);
    let edge = v.y - v.x;
    let joint = 1.0 - smoothstep(0.04, 0.16, edge);
    let h = smoothstep(0.0, 0.35, edge) * (1.0 - v.x * 0.6);
    return vec4<f32>(h, v.z * 0.7 + fbm(p * 6.0, 6.0) * 0.3, joint, v.z);
}

fn planks(p: vec2<f32>) -> vec4<f32> {
    // Доски вдоль u.
    let w = 0.24;
    let row = floor(p.y / w);
    let off = hash21(vec2<f32>(row, 1.0)) * 7.0;
    let len = 2.4;
    let seg = floor((p.x + off) / len);
    let fu = fract((p.x + off) / len) * len;
    let fv = fract(p.y / w) * w;
    let e = min(min(fu, len - fu), min(fv, w - fv));
    let joint = 1.0 - smoothstep(0.006, 0.018, e);
    let id = hash21(vec2<f32>(row, seg));
    let grain = fbm(vec2<f32>(p.x * 1.5 + id * 10.0, p.y * 30.0), 6.7);
    let rings = sin((p.y * 60.0 + grain * 8.0)) * 0.5 + 0.5;
    let h = (1.0 - joint) * (0.85 + 0.15 * grain);
    return vec4<f32>(h, mix(grain, rings, 0.35), joint, id);
}

fn slate(uv: vec2<f32>) -> vec4<f32> {
    // Ряды скруглённых чешуек; v идёт вниз по скату.
    let tile = vec2<f32>(0.32, 0.22);
    let row = floor(uv.y / tile.y);
    let u = uv.x / tile.x + fract(row * 0.5);
    let cell = vec2<f32>(floor(u), row);
    let fu = fract(u) - 0.5;
    let fv = fract(uv.y / tile.y);
    // Нижний край чешуйки скруглён.
    let edge = fv + (fu * fu) * 0.9;
    let joint = smoothstep(0.86, 0.98, edge) + (1.0 - smoothstep(0.0, 0.05, 0.5 - abs(fu))) * 0.6;
    let id = hash21(cell);
    let h = clamp(fv * 0.8 + 0.2 - joint * 0.6, 0.0, 1.0);
    return vec4<f32>(h, id, clamp(joint, 0.0, 1.0), id);
}

// Бутовая кладка: неровные камни разного размера в толстых швах раствора.
fn rubble(p: vec2<f32>) -> vec4<f32> {
    let q = p * vec2<f32>(2.4, 3.4) + vec2<f32>(fbm(p * 1.3, 1.3), fbm(p * 1.3 + 4.0, 1.3)) * 0.5;
    let v = voronoi(q);
    let edge = v.y - v.x;
    let joint = 1.0 - smoothstep(0.06, 0.2, edge);
    let n = fbm(p * 9.0 + v.z * 11.0, 9.0);
    let h = smoothstep(0.02, 0.4, edge) * (0.8 + 0.2 * n);
    return vec4<f32>(h, v.z * 0.65 + n * 0.35, joint, v.z);
}

// Плинфа: тонкий кирпич в толстом слое раствора (византийская кладка).
fn bricks(p: vec2<f32>) -> vec4<f32> {
    let course = 0.085;
    let row = floor(p.y / course);
    let len = 0.37;
    let u = p.x / len + fract(row * 0.5) * 1.0;
    let cell = vec2<f32>(floor(u), row);
    let fu = fract(u) * len;
    let fv = fract(p.y / course) * course;
    let e = min(min(fu, len - fu) * 0.6, min(fv, course - fv - 0.032));
    let joint = 1.0 - smoothstep(0.0, 0.006, e);
    let id = hash21(cell);
    let n = fbm(p * 14.0 + id * 9.0, 14.0);
    return vec4<f32>((1.0 - joint) * (0.85 + 0.15 * n), id * 0.7 + n * 0.3, joint, id);
}

// Смешанная кладка (opus mixtum): ряды тёсаного камня, через каждые 1,6 м — пояс из пяти рядов плинфы.
// Кирпич помечен id > 1.
fn opus_mixtum(p: vec2<f32>) -> vec4<f32> {
    let band = fract(p.y / 1.6);
    if band < 0.27 {
        let b = bricks(p);
        return vec4<f32>(b.x, b.y, b.z, 2.0 + b.w);
    }
    return ashlar(p, vec2<f32>(0.5, 0.29));
}

fn marble(p: vec2<f32>, top: bool) -> vec4<f32> {
    let warp = fbm(p * 1.7, 1.7) * 5.0 + fbm(p * 6.0, 6.0) * 0.8;
    let vein = pow(1.0 - abs(sin(p.x * 2.3 + p.y * 1.1 + warp)), 18.0);
    var joint = 0.0;
    var id = 0.0;
    if top {
        let f = flagstone(p * 0.8);
        joint = f.z;
        id = f.w;
    }
    return vec4<f32>(1.0 - joint * 0.6, clamp(vein + fbm(p * 3.0, 3.0) * 0.15, 0.0, 1.0), joint, id);
}

// Мозаичный пол: тессеры по 2,5 см, круги-«плетёнка» в квадратах 1,2 м и кайма.
fn mosaic(p: vec2<f32>) -> vec4<f32> {
    // Ранневизантийский напольный ковёр (как в базиликах Херсонеса): панели 2,4 м в кайме
    // с плетёнкой-гильошем, поле — пересекающиеся круги: вокруг каждого узла четыре лепестка
    // (красные и охристые в чёрном контуре), в середине ячейки — серо-синий крестик.
    // Смальта 2,5 см, цвет берётся по середине камешка.
    let t = 0.025;
    let cell = floor(p / t);
    let f = fract(p / t);
    let e = min(min(f.x, 1.0 - f.x), min(f.y, 1.0 - f.y));
    let joint = 1.0 - smoothstep(0.04, 0.14, e);
    let c = (cell + 0.5) * t;
    let P = 2.4;
    let pp = c - floor(c / P) * P;
    let bd = min(min(pp.x, P - pp.x), min(pp.y, P - pp.y));
    // tone: 0 — белый, 0.25 — охра, 0.5 — красный, 0.75 — серо-синий, 1 — чёрный.
    var tone = 0.0;
    if bd < 0.05 {
        tone = 1.0;
    } else if bd < 0.23 {
        // Гильош: две переплетённые ленты на тёмно-синем поле.
        let along = select(pp.y, pp.x, min(pp.y, P - pp.y) < min(pp.x, P - pp.x));
        let v = (bd - 0.05) / 0.18 - 0.5;
        let w = 0.3 * sin(along * 6.2832 / 0.3);
        let s1 = abs(v - w);
        let s2 = abs(v + w);
        tone = 0.75;
        if s1 < 0.13 || s2 < 0.13 {
            tone = select(0.25, 0.5, s1 < s2);
            if abs(min(s1, s2) - 0.13) < 0.045 {
                tone = 1.0;
            }
        }
    } else if bd < 0.27 {
        tone = 1.0;
    } else {
        let L = 0.48;
        let q = pp - vec2<f32>(0.27);
        let g = floor(q / L);
        let fq = q - g * L;
        let R = 0.62 * L;
        var inside = 0;
        var edge = 9.0;
        var near_node = 9.0;
        for (var k = 0; k < 4; k++) {
            let o = vec2<f32>(f32(k % 2), f32(k / 2)) * L;
            let d = length(fq - o);
            if d < R {
                inside++;
            }
            edge = min(edge, abs(d - R));
            near_node = min(near_node, d);
        }
        let mid = length(fq - vec2<f32>(0.5 * L));
        if inside >= 2 {
            // Лепесток: вдоль X — красный, вдоль Y — охристый.
            tone = select(0.25, 0.5, abs(fq.y - 0.5 * L) > abs(fq.x - 0.5 * L));
        }
        if edge < 0.016 && inside >= 1 {
            tone = 1.0;
        }
        if near_node < 0.045 {
            tone = 0.5;
        }
        let cr = abs(fq - vec2<f32>(0.5 * L));
        if mid < 0.085 && (cr.x < 0.02 || cr.y < 0.02) {
            tone = 0.75;
        }
    }
    let id = hash21(cell);
    return vec4<f32>(1.0 - joint, tone, joint, id);
}

// Утоптанная земля с мелким щебнем.
fn earth(p: vec2<f32>) -> vec4<f32> {
    let v = voronoi(p * 9.0);
    let pebble = 1.0 - smoothstep(0.18, 0.32, v.x);
    let big = fbm(p * 0.6, 0.6);
    let n = fbm(p * 4.0, 4.0);
    let peb = pebble * step(0.55, v.z);
    return vec4<f32>(peb * 0.8 + n * 0.2, big * 0.6 + n * 0.4, peb * 0.4, v.z + peb);
}

fn tile(uv: vec2<f32>) -> vec4<f32> {
    let w = 0.44;
    let course = 0.58;
    let col = floor(uv.x / w);
    let row = floor(uv.y / course);
    let fu = fract(uv.x / w) * w;
    let fv = fract(uv.y / course);
    // Калиптер — полуцилиндр шириной 0.16 м над стыком тегул.
    let d = min(fu, w - fu);
    let cover = 1.0 - smoothstep(0.07, 0.085, d);
    let cyl = sqrt(max(0.0, 1.0 - pow(d / 0.08, 2.0)));
    // Тегула: плоская, нижний край чуть ниже следующего ряда (нахлёст).
    let flat_h = 0.25 + fv * 0.25;
    let step_edge = smoothstep(0.93, 1.0, fv);
    let h = mix(flat_h, 0.7 + cyl * 0.3, cover);
    let id = hash21(vec2<f32>(col, row));
    let joint = clamp(step_edge * (1.0 - cover) + (1.0 - smoothstep(0.0, 0.012, abs(d - 0.08))) * 0.5, 0.0, 1.0);
    return vec4<f32>(h, id, joint, id);
}

// Солома и камыш по развёртке (u — вдоль карниза, v — вниз по скату): стебли вдоль ската,
// уложенные рядами внахлёст по ~0.3 м. Под нижним краем каждого ряда — тень, сам край
// неровный (пучки разной длины). `fine` — доля мелких стеблей: вдали её гасим, иначе рябит.
// x — высота, y — тон стебля, z — тень под краем ряда, w — плавные пятна (гуще/реже, темнее).
fn thatch(uv: vec2<f32>, fine: f32) -> vec4<f32> {
    let course = 0.3;
    let ragged = (vnoise(vec2<f32>(uv.x * 5.0, floor(uv.y / course) * 3.1)) - 0.5) * 0.12
        + (vnoise(vec2<f32>(uv.x * 23.0, uv.y * 2.0)) - 0.5) * 0.05;
    let q = uv.y + ragged;
    let row = floor(q / course);
    let fv = fract(q / course);
    let su = uv.x + hash21(vec2<f32>(row, 2.7)) * 3.0;
    let thin = vnoise(vec2<f32>(su * 110.0, q * 4.0));
    let mid = vnoise(vec2<f32>(su * 26.0, q * 1.6));
    // Пятна — плавные и вдоль, и поперёк ската: без них кровля ровная, как ткань,
    // а пятна «по ряду и пучку» превращают солому в дранку.
    let blotch = vnoise(vec2<f32>(uv.x * 1.7, uv.y * 1.1)) * 0.6 + vnoise(vec2<f32>(uv.x * 5.3, uv.y * 3.7)) * 0.4;
    let strands = mix(0.5, thin, fine) * 0.5 + mid * 0.5;
    let shade = 1.0 - smoothstep(0.0, 0.22, fv);
    // Ряд толще книзу, а у самого края скруглён (без ступеньки в пиксель — она бы рябила).
    let h = clamp(0.25 + fv * (1.0 - smoothstep(0.88, 1.0, fv)) * 0.45 + strands * 0.3, 0.0, 1.0);
    return vec4<f32>(h, strands, shade, blotch);
}

// Касательные по развёртке (u, v): t — вдоль u, b — против v (вверх по картинке).
// Без развёртки (вырожденные производные) — горизонталь по грани и «вверх» по ней.
struct UvFrame {
    t: vec3<f32>,
    b: vec3<f32>,
}

fn uv_frame(n: vec3<f32>, dp_x: vec3<f32>, dp_y: vec3<f32>, duv_x: vec2<f32>, duv_y: vec2<f32>) -> UvFrame {
    var f: UvFrame;
    f.t = normalize(cross(n, vec3<f32>(0.0, 1.0, 0.0)) + vec3<f32>(1e-4, 0.0, 0.0));
    f.b = cross(f.t, n);
    let det = duv_x.x * duv_y.y - duv_x.y * duv_y.x;
    if abs(det) > 1e-12 {
        let tu = (dp_x * duv_y.y - dp_y * duv_x.y) / det;
        let tv = (dp_y * duv_x.x - dp_x * duv_y.x) / det;
        let t2 = tu - n * dot(n, tu);
        let b2 = tv - n * dot(n, tv);
        if dot(t2, t2) > 1e-10 && dot(b2, b2) > 1e-10 {
            f.t = normalize(t2);
            f.b = -normalize(b2);
        }
    }
    return f;
}

// Узор в 2D-проекции.
fn pattern2d(kind: i32, p: vec2<f32>, top: bool) -> vec4<f32> {
    let s = surfaces[sidx].params.y;
    switch kind {
        case 0: {
            if top {
                return ashlar(p * s, vec2<f32>(0.9, 0.6));
            }
            return ashlar(p * s, vec2<f32>(0.95, 0.42));
        }
        case 1: {
            if top {
                return flagstone(p * s);
            }
            return ashlar(p * s, vec2<f32>(0.9, 0.42));
        }
        case 2: {
            return planks(p * s);
        }
        case 3: {
            if top {
                return cobble(p * s);
            }
            return ashlar(p * s, vec2<f32>(0.5, 0.25));
        }
        case 4: {
            let n = fbm(p * 0.35, 0.35);
            let blades = fbm(p * 12.0, 12.0);
            return vec4<f32>(blades, smoothstep(0.35, 0.75, n), 0.0, n);
        }
        case 11: {
            return rubble(p * s);
        }
        case 13: {
            let n = fbm(p * 1.1 * s, 1.1 * s);
            let fine = fbm(p * 9.0 * s, 9.0 * s);
            return vec4<f32>(fine * 0.4, n * 0.7 + fine * 0.3, 0.0, n);
        }
        case 14: {
            return bricks(p * s);
        }
        case 15: {
            if top {
                return ashlar(p * s, vec2<f32>(0.6, 0.45));
            }
            return opus_mixtum(p * s);
        }
        case 16: {
            return marble(p * s, top);
        }
        case 17: {
            if top {
                return mosaic(p);
            }
            return vec4<f32>(fbm(p * 3.0, 3.0), fbm(p * 1.5, 1.5), 0.0, 0.0);
        }
        case 18: {
            return earth(p * s);
        }
        case 19: {
            if top {
                let n = fbm(p * 0.05, 0.05);
                let blades = fbm(p * 9.0, 9.0);
                let e = earth(p * 0.7);
                return vec4<f32>(blades * 0.6 + e.x * 0.4, n, 0.0, fbm(p * 0.6, 0.6));
            }
            // Скальные выходы известняка: слоистость.
            let layers = fract(p.y * 0.9 + fbm(p * 0.3, 0.3) * 1.5);
            let r = rubble(p * 0.35);
            return vec4<f32>(r.x * 0.7 + layers * 0.3, r.y, r.z * 0.5 + step(0.92, layers) * 0.5, 3.0);
        }
        case 10: {
            let v = voronoi(p * 5.0);
            return vec4<f32>(1.0 - v.x, v.z * 0.6 + fbm(p * 4.0, 4.0) * 0.4, smoothstep(0.5, 0.9, v.x), v.z);
        }
        default: {
            let n = fbm(p * 2.0, 2.0);
            return vec4<f32>(n, n, 0.0, n);
        }
    }
}

struct Sample {
    tone: f32,
    joint: f32,
    id: f32,
    grad: vec3<f32>,
}

// Трипланарная выборка: узор по доминирующим осям нормали + градиент высоты для рельефа.
fn triplanar(kind: i32, wp: vec3<f32>, n: vec3<f32>) -> Sample {
    var w = pow(abs(n), vec3<f32>(6.0));
    w = w / (w.x + w.y + w.z);
    var out: Sample;
    out.tone = 0.0;
    out.joint = 0.0;
    out.id = 0.0;
    out.grad = vec3<f32>(0.0);
    let e = 0.012;
    if w.x > 0.02 {
        let p = wp.zy;
        let c = pattern2d(kind, p, false);
        let hu = pattern2d(kind, p + vec2<f32>(e, 0.0), false).x;
        let hv = pattern2d(kind, p + vec2<f32>(0.0, e), false).x;
        out.tone += c.y * w.x;
        out.joint += c.z * w.x;
        out.id += c.w * w.x;
        out.grad += vec3<f32>(0.0, hv - c.x, hu - c.x) / e * w.x;
    }
    if w.y > 0.02 {
        let p = wp.xz;
        let c = pattern2d(kind, p, true);
        let hu = pattern2d(kind, p + vec2<f32>(e, 0.0), true).x;
        let hv = pattern2d(kind, p + vec2<f32>(0.0, e), true).x;
        out.tone += c.y * w.y;
        out.joint += c.z * w.y;
        out.id += c.w * w.y;
        out.grad += vec3<f32>(hu - c.x, 0.0, hv - c.x) / e * w.y;
    }
    if w.z > 0.02 {
        let p = wp.xy;
        let c = pattern2d(kind, p, false);
        let hu = pattern2d(kind, p + vec2<f32>(e, 0.0), false).x;
        let hv = pattern2d(kind, p + vec2<f32>(0.0, e), false).x;
        out.tone += c.y * w.z;
        out.joint += c.z * w.z;
        out.id += c.w * w.z;
        out.grad += vec3<f32>(hu - c.x, hv - c.x, 0.0) / e * w.z;
    }
    return out;
}

fn perturb(n: vec3<f32>, grad: vec3<f32>, strength: f32) -> vec3<f32> {
    let g = grad - n * dot(grad, n);
    return normalize(n - g * strength * 0.02);
}

// ---------- дальняя земля (far_terrain.rs) ----------

// Доля скалы, найденная в `far_plain` (для подсветки теней скалы, как у рельефа с фото).
var<private> far_rock_k: f32;
// Шум по p = wp.xz · s + сдвиг: как точка шума зависит от мирового положения (для `fbm_aa`).
fn xz(s: f32) -> mat3x2<f32> {
    return mat3x2<f32>(s, 0.0, 0.0, 0.0, 0.0, s);
}

// Наибольшее значение `fbm` (октавы 0,5 + 0,25 + 0,125 + 0,0625 = 0,9375, с запасом): по нему
// маски дальней земли заранее видят, где они нули при любом шуме, и шум там не считают.
const FBM_MAX: f32 = 0.94;

// Шум без ряби вдали: там, где его рисунок мельче точки экрана, — его среднее. `m` — как точка
// шума зависит от мирового положения (p = m · wp + сдвиг): ширина точки экрана в единицах шума —
// m · wp_dx и m · wp_dy, то же, что fwidth(p), но без производных в самом месте вызова.
fn fbm_aa(p: vec2<f32>, m: mat3x2<f32>) -> f32 {
    let w = length(abs(m * wp_dx) + abs(m * wp_dy));
    // Вдали шум мельче пиксела — сразу его среднее, без самого шума (дальней земли на экране
    // много, и это заметно по кадру).
    if w >= 1.2 {
        return 0.47;
    }
    // Клеток шума на метр: среднее (геометрическое) по двум осям рисунка.
    let row = transpose(m);
    return mix(fbm(p, sqrt(length(row[0]) * length(row[1]))), 0.47, smoothstep(0.35, 1.2, w));
}

// Рельеф вдали по средним цветам слоёв: трава, сухая почва, осыпь, скала — те же маски и
// числа, что у рельефа с фото (вид 19), только без самих фото.
fn far_plain(wp: vec3<f32>, n: vec3<f32>, base_a: vec3<f32>, base_b: vec3<f32>, mean: vec3<f32>) -> Photo {
    var o: Photo;
    let slope = 1.0 - clamp(n.y, 0.0, 1.0);
    let grass = retint(mean, mean, base_a, surfaces[sidx].photo_mean.w);
    let g_col = grass * mix(vec3<f32>(1.0), vec3<f32>(1.05, 1.02, 0.9), smoothstep(0.4, 0.85, fbm_aa(wp.xz * 0.02, xz(0.02)))) * vec3<f32>(0.42, 0.42, 0.68);
    // Средний цвет слоя сухой почвы (L_SOIL в surface_layers.rs).
    let soil_c = mix(vec3<f32>(0.2668, 0.1841, 0.0693) * vec3<f32>(0.5, 0.54, 0.46), g_col, 0.5);
    let dry = smoothstep(0.5, 0.78, fbm_aa(wp.xz * 0.045, xz(0.045)) + 0.12);
    var a = mix(g_col, soil_c, dry);
    // Осыпь и скала — только на крутом: положе их маски нули при любом шуме, и шум для них
    // (и для их цвета) не считаем — с нулевым весом он в цвет всё равно не входит.
    var bare = 0.0;
    var stony = vec3<f32>(0.0);
    if slope + (FBM_MAX - 0.47) * 0.1 > 0.24 {
        bare = smoothstep(0.24, 0.33, slope + (fbm_aa(wp.xz * 0.3, xz(0.3)) - 0.47) * 0.1);
        if bare > 0.0 {
            stony = vec3<f32>(0.17, 0.155, 0.132) * mix(0.85, 1.12, fbm_aa(wp.xz * 0.37 + vec2<f32>(wp.y, 2.7), mat3x2<f32>(0.37, 0.0, 1.0, 0.0, 0.0, 0.37)));
        }
    }
    a = mix(a, stony, bare);
    var rk = 0.0;
    var strata = 0.0;
    if slope + (FBM_MAX - 0.47) * 0.3 > 0.31 {
        rk = smoothstep(0.31, 0.5, slope + (fbm_aa(wp.xz * 0.08, xz(0.08)) - 0.47) * 0.3);
        if rk > 0.0 {
            strata = fbm_aa(vec2<f32>((wp.x + wp.z) * 0.05, wp.y * 0.9), mat3x2<f32>(0.05, 0.0, 0.0, 0.9, 0.05, 0.0));
        }
    }
    let rock_flat = 0.5 * (surfaces[sidx].photo_mean_b.rgb + base_b);
    let rock_c = rock_flat * vec3<f32>(0.47, 0.455, 0.42) * mix(0.72, 1.12, strata) * 0.85;
    a = mix(a, rock_c, rk);
    far_rock_k = rk;
    o.albedo = a;
    o.n = n;
    o.rough = 0.95;
    return o;
}

// Ниже этих высот в `far_alpine` нет ни снега, ни камней в дёрне и сланца — при любом шуме:
// граница леса не ниже 1950 − 0,47 · 520 м, снеговая линия — 2500 − 0,47 · (700 + 360) м.
const SLATE_MIN_Y: f32 = 1400.0;
const SNOW_MIN_Y: f32 = 2000.0;

// Крупный рисунок скалы — в двух масштабах (60 и 170 м, со сдвигом), чтобы на склонах не проступал повтор
// одного фото пятнами: светлота, 1 — средняя.
@if(!SURF_SPLIT || SURF_FAR1 || SURF_FAR2)
fn alpine_big(wp: vec3<f32>, n: vec3<f32>) -> f32 {
    let big = ground_big(40, 1.0 / 60.0, 1.0 / 170.0, vec2<f32>(37.0, 91.0), wp, n);
    return dot(sqrt(big.a * big.b), vec3<f32>(0.3, 0.59, 0.11)) / 0.074;
}

// Снег или сланец из прочитанных фото; ниже своей высоты и вдали, где фото не читаются, — средний цвет.
fn alpine_photo(v: vec2<u32>, rough: vec2<u32>, snow: bool, y: f32, n: vec3<f32>) -> Photo {
    var p = Photo(select(vec3<f32>(0.078, 0.073, 0.062), vec3<f32>(0.566, 0.573, 0.576), snow), n, select(0.9, 0.7, snow));
@if(!SURF_SPLIT || SURF_FAR1) {
    if surface.far.x < 1.5 && y > select(SLATE_MIN_Y, SNOW_MIN_Y, snow) {
        p = ground_layer(v, rough, select(G_SLATE, G_SNOW, snow));
    }
}
    return p;
}

// Горы: выше границы леса трава ниже и рыжее (альпийский луг), ещё выше — щебень; скала на
// высоте серее; на пологом выше снеговой линии — снег пятнами, выше — сплошной; ниже границы
// леса вдали (где деревьев уже не рисуют) — тёмный полог бора, вблизи под деревьями — хвоя.
// `forest` — густота леса из меша (та же, по которой растут деревья вокруг игрока).
//
// `snow_s` и `slate_s` — фото снега и сланца, как их сложил `ground_pack`, `rough` — их шероховатость.
// Распаковываются там, где нужны (`alpine_photo`): в полном виде они занимали бы четырнадцать регистров
// весь этот расчёт. `mlum` — светлота крупного рисунка скалы (1 — средняя).
fn far_alpine(ph: ptr<function, Photo>, wp: vec3<f32>, n: vec3<f32>, forest: f32, snow_s: vec2<u32>, slate_s: vec2<u32>, rough: vec2<u32>, mlum: f32) {
    // Старшие биты упакованного цвета — всегда ноль, но компилятор этого не знает: расстояние и подробность
    // шума он считает здесь, а не держит в регистрах, пока читаются фото.
    let zero = snow_s.x >> 30u;
    let d = length(view.world_position.xyz - (wp + f32(zero)));
@if(!SURF_SPLIT || SURF_FAR1)
    noise_scale(d, zero);
    let slope = 1.0 - clamp(n.y, 0.0, 1.0);
    let p = wp.xz;
    let y = wp.y;
    let fold = fbm_aa(p / 700.0, xz(1.0 / 700.0));
    let line = 1950.0 + (fold - 0.47) * 520.0;
    let veg = 1.0 - smoothstep(0.31, 0.5, slope);
    // Маски ниже — нули там, где они нули при любом шуме (ниже своей высоты, дальше своего
    // расстояния, без своей доли): там их шум не считаем, цвет от этого тот же.
    var alp = 0.0;
    if y + (FBM_MAX - 0.47) * 220.0 > line - 150.0 {
        alp = smoothstep(line - 150.0, line + 250.0, y + (fbm_aa(p * 0.01, xz(0.01)) - 0.47) * 220.0);
    }
    var high = 0.0;
    if y + (FBM_MAX - 0.47) * 400.0 > line + 450.0 {
        high = smoothstep(line + 450.0, line + 1100.0, y + (fbm_aa(p * 0.006 + vec2<f32>(3.1, 0.4), xz(0.006)) - 0.47) * 400.0);
    }
    var a = (*ph).albedo;
    a = mix(a, a * vec3<f32>(1.3, 1.12, 0.78), alp * veg);
    // Вблизи на альпийском лугу пучков травы мало (vegetation.rs редеет их выше границы
    // леса): земля — сам дёрн, светлее тёмной подложки под пучками, кочками, с камнями.
    var near_k = (1.0 - smoothstep(35.0, 75.0, d)) * alp * veg;
@if(SURF_SCREEN) {
    near_k = 0.0;
}
    var tussock = 1.0;
    if near_k > 0.0 {
        tussock = mix(0.8, 1.16, fbm_aa(p * 1.7 + vec2<f32>(2.2, 0.3), xz(1.7))) * mix(0.9, 1.08, fbm_aa(p * 0.35, xz(0.35)));
    }
    a = mix(a, a * vec3<f32>(1.75, 1.85, 1.6) * tussock, near_k * 0.85);
    // Камни в дёрне — вблизи; вдали они мельче пиксела и рябили бы белыми точками.
    var stones = 0.0;
    if alp * veg > 0.0 && d < 160.0 {
        stones = smoothstep(0.63, 0.7, fbm_aa(p * 0.7 + vec2<f32>(y * 0.02, 3.3), mat3x2<f32>(0.7, 0.0, 0.02, 0.0, 0.0, 0.7))) * alp * veg * (1.0 - smoothstep(60.0, 160.0, d));
    }
    if stones > 0.0 {
        let rock_s = alpine_photo(slate_s, rough, false, wp.y, n);
        a = mix(a, retint(rock_s.albedo, vec3<f32>(0.078, 0.073, 0.062), vec3<f32>(0.12, 0.117, 0.11), 1.0), stones * 0.8);
        (*ph).n = normalize(mix((*ph).n, rock_s.n, stones * 0.7));
    }
    var scree = vec3<f32>(0.0);
    if high * veg > 0.0 {
        scree = vec3<f32>(0.15, 0.145, 0.135) * mix(0.75, 1.2, fbm_aa(p * 0.17 + vec2<f32>(y * 0.05, 1.7), mat3x2<f32>(0.17, 0.0, 0.05, 0.0, 0.0, 0.17)));
    }
    a = mix(a, scree, high * veg * 0.85);
    // Скала гор — серый известняк и сланец, без рыжины предгорий.
    // Выше границы леса известняк предгорий сменяется серым сланцем (фото Rock030, слой
    // alprock), перекрашенным под тон скалы рельефа.
    let rockish = 1.0 - veg;
    let up_k = rockish * smoothstep(line - 300.0, line + 700.0, y);
    if up_k > 0.0 {
        let rock_s = alpine_photo(slate_s, rough, false, wp.y, n);
        let slate = retint(rock_s.albedo, vec3<f32>(0.078, 0.073, 0.062), vec3<f32>(0.15, 0.148, 0.142), 1.0) * mix(0.8, 1.15, fbm_aa(vec2<f32>((wp.x + wp.z) * 0.03, wp.y * 0.4), mat3x2<f32>(0.03, 0.0, 0.0, 0.4, 0.03, 0.0)));
        a = mix(a, mix(vec3<f32>(dot(a, vec3<f32>(0.3, 0.59, 0.11))) * vec3<f32>(0.97, 1.0, 1.04), slate, 0.7), up_k * 0.85);
        (*ph).n = normalize(mix((*ph).n, rock_s.n, up_k * 0.6));
    }
    // Крупный рисунок скалы (то же фото сланца в масштабе 60 м): вдали на крутом видны
    // трещины, кулуары и уступы, а не ровная серая заливка; на лугах — лёгкая пестрота.
    a *= mix(1.0, clamp(mlum, 0.5, 1.6), rockish * 0.8);
    a *= mix(1.0, clamp(mlum, 0.75, 1.3), veg * 0.35);
    (*ph).n = normalize(mix((*ph).n, n, rockish * 0.7));
    // Снег.
    // Снеговая линия — выше границы леса и альпийских лугов (около 2,5 км, где по складкам
    // ниже, где выше): склоны под вершинами — луг, щебень и скала, снег — на верхах.
    // Ниже снеговой линии снега нет и пятнами: `blot` без высоты даёт не больше
    // (0,94 − 0,47) · 0,5 < 0,25 — порога снега. А сама линия не ниже sn_base − 0,47 · 360 при
    // любом шуме, так что ниже этого шум снега (семь выборок) не считаем.
    let sn_base = 2500.0 + (fold - 0.47) * 700.0;
    var snow = 0.0;
    var blot = 0.0;
    var sn_n = (*ph).n;
    if y > sn_base - 0.47 * 360.0 {
        let sn_line = sn_base + (fbm_aa(p * 0.004 + vec2<f32>(7.7, 2.2), xz(0.004)) - 0.47) * 360.0;
        let alt = smoothstep(sn_line, sn_line + 650.0, y);
        if alt > 0.0 {
            blot = fbm_aa(p * 0.03 + vec2<f32>(1.3, 5.1), xz(0.03)) * 0.6 + fbm_aa(p * 0.13, xz(0.13)) * 0.4;
            let hold = 1.0 - smoothstep(0.4, 0.7, slope + (blot - 0.47) * 0.3 - alt * 0.12);
            snow = smoothstep(0.25, 0.6, alt * hold + (blot - 0.47) * 0.5 * (1.0 - alt));
            // Снег — ровный, с мягкими застругами; в тени чуть синее (это даёт уже свет неба).
            // Фото снега (Snow006) с застругами; крупные волны надувов — шумом.
            if snow > 0.0 {
                let gx = fbm_aa(p * 0.09 + vec2<f32>(0.037, 0.0), xz(0.09)) - fbm_aa(p * 0.09 - vec2<f32>(0.037, 0.0), xz(0.09));
                let gz = fbm_aa(p * 0.09 + vec2<f32>(0.0, 0.037), xz(0.09)) - fbm_aa(p * 0.09 - vec2<f32>(0.0, 0.037), xz(0.09));
                sn_n = normalize(alpine_photo(snow_s, rough, true, wp.y, n).n + vec3<f32>(gx, 0.0, gz) * 1.2);
            }
        }
    }
    if snow > 0.0 {
        let snow_c = alpine_photo(snow_s, rough, true, wp.y, n).albedo / vec3<f32>(0.566, 0.573, 0.576) * vec3<f32>(0.7, 0.72, 0.76) * mix(0.88, 1.0, blot);
        a = mix(a, snow_c, snow);
        (*ph).rough = mix((*ph).rough, 0.7, snow);
        (*ph).n = normalize(mix((*ph).n, sn_n, snow));
    }
    // Бор: вдали — полог крон (деревья там уже не рисуются), вблизи — хвоя под ними.
    // Деревья дальше купола неба не видны (дальняя земля там сжата по глубине и закрывает
    // их), поэтому полог проступает к куполу, а не позже.
    let c0 = min(620.0, surface.far.y * 0.78);
    let c1 = min(820.0, surface.far.y * 0.96);
    let canopy = forest * smoothstep(c0, c1, d) * (1.0 - snow);
    var crowns = 0.47;
    if canopy > 0.0 {
        crowns = fbm_aa(p * 0.11 + vec2<f32>(4.4, 9.9), xz(0.11));
    }
    let can_c = vec3<f32>(0.026, 0.04, 0.024) * mix(0.55, 1.35, crowns);
    a = mix(a, can_c, canopy);
    (*ph).n = normalize(mix((*ph).n, normalize(n + vec3<f32>(crowns - 0.47, 0.0, fold - 0.47) * 0.6), canopy * 0.5));
    let litter = forest * (1.0 - smoothstep(c0, c1, d)) * veg * (1.0 - snow);
    a = mix(a, a * vec3<f32>(0.72, 0.66, 0.6) + vec3<f32>(0.012, 0.008, 0.004), litter * 0.55);
    (*ph).albedo = a;
}

@if(!PREPASS_PIPELINE)
// Тень гор на дальней земле: с участком запечён угол горизонта к утреннему и вечернему
// солнцу (far_terrain.rs, `far_unpack`), и если солнце ниже его — прямого света нет, остаётся небо.
// Так на закате подножия и восточные склоны уходят в тень раньше вершин.
fn far_light(c: vec4<f32>, N: vec3<f32>, hzv: vec2<f32>, wp: vec3<f32>) -> vec4<f32> {
    if lights.n_directional_lights == 0u {
        return c;
    }
    let L = lights.directional_lights[0].direction_to_light;
    let lxz = max(length(L.xz), 1e-3);
    // 1 — солнце на западе (вечер), 0 — на востоке.
    let t = clamp(0.5 - 0.5 * L.x / lxz, 0.0, 1.0);
    let h = mix(hzv.y, hzv.x, t) * 4.0;
    let e = asin(clamp(L.y, -1.0, 1.0));
    // Горизонт запечён к низкому солнцу; высокое (днём) горы не закрывают — там тень дают
    // сами склоны и карта теней.
    let lit = mix(1.0, smoothstep(h - 0.03, h + 0.03, e), 1.0 - smoothstep(0.3, 0.5, L.y));
    let nl = max(dot(N, L), 0.0);
    // Доля прямого света в цвете (небо даёт остальное).
    let fd = nl / (nl + 0.3);
    var rgb = c.rgb * (1.0 - fd * (1.0 - lit));
    // Вдали свет и тень на склонах — как видит глаз, а не плоский PBR: на закате освещённые
    // склоны тёплые, розово-оранжевые (и снег розовеет), теневые — глубокие сине-сизые;
    // днём — просто плотнее светотень, чтобы хребет не был серой заливкой.
    let kd = smoothstep(300.0, 2500.0, length(view.world_position.xyz - wp));
    let low = far_sun_low();
    let sl = smoothstep(0.03, 0.45, nl) * lit;
    let dusk = mix(vec3<f32>(0.46, 0.52, 0.8), vec3<f32>(1.5, 1.0, 0.8), sl);
    let day = vec3<f32>(mix(0.8, 1.07, smoothstep(0.05, 0.6, nl) * lit));
    rgb *= mix(vec3<f32>(1.0), mix(day, dusk, low), kd * mix(0.75, 0.9, low));
    return vec4<f32>(rgb, c.a);
}

// Итог расчёта поверхности — то, что зависит от строки таблицы.
struct SurfaceOut {
    color: vec3<f32>,
    rough: f32,
    metallic: f32,
    N: vec3<f32>,
    emissive: vec3<f32>,
    water: bool,
    // Земля и трава матовые (отражательная способность 0,12).
    matte: bool,
    rock_fill: f32,
    ground_fill: f32,
}

// Цвет, нормаль и шероховатость поверхности строки `sidx` таблицы; `pbr` — основа материала
// вида, общая для всей таблицы.
fn surface_body(in: VertexOutput, pbr: PbrInput) -> SurfaceOut {
    // Цвет, шероховатость и металл основы — из таблицы (в общей основе белый, 1 и 1).
    var base_color = surfaces[sidx].base_color;
    var metallic = surfaces[sidx].pbr.y;
    var rough = surfaces[sidx].pbr.x;
@if(SURF_ROW_BASE) {
    // Текстур у такой основы нет, и посчитанное Bevy — тот же белый (на цвет вершин), 1 и 1.
    // Берём без него: иначе пять чисел занимали бы регистры, пока читаются фото.
    // У дальней земли в цвете вершин — сдвиг узлов, а цвет белый (surface_vertex.wesl).
@if(VERTEX_COLORS && !(SURF_SPLIT && SURF_FARX)) {
    base_color *= in.color;
}
} @else {
    base_color *= pbr.material.base_color;
    metallic *= pbr.material.metallic;
    rough *= pbr.material.perceptual_roughness;
}
@if(SURF_SPLIT && SURF_ROW_BASE && (SURF_PHOTO || SURF_TERRAIN || SURF_FARX || (SURF_UV_PHOTO && !SURF_METAL))) {
    // Камень, дерево, земля, кровля — не металл (surface_table.rs, `base_in_row`). Когда это известно
    // заранее, расчёту света нужно на девять чисел меньше.
    metallic = 0.0;
}
    var matte = false;
    let kind = i32(surfaces[sidx].params.x + 0.5);
    let variation = surfaces[sidx].params.z;
    let bump = surfaces[sidx].params.w;
    let moss_amount = surfaces[sidx].params2.x;
    let grime_amount = surfaces[sidx].params2.y;
    let glow = surfaces[sidx].params2.z;
    let wp = in.world_position.xyz;
    let n = normalize(pbr.world_normal);
    let base_a = base_color.rgb;
    let base_b = surfaces[sidx].color_b.rgb;

    var color = base_a;
    var N = pbr.N;
    // Добавка рассеянного света на скале обрывов (см. рельеф, вид 19).
    var rock_fill = 0.0;
    // Добавка рассеянного света на земле под травой вблизи (вид 19), см. ниже.
    var ground_fill = 0.0;
    var emissive = vec3<f32>(0.0);
    var water = false;
    // Объёмный рельеф: в полную силу вблизи, к 45 м сходит на нет (дальше его не разглядеть).
    let to_cam = view.world_position.xyz - wp;
@if(SURF_SCREEN) {
    // Соседние точки экрана тут могут быть домом или другим склоном: шаг по земле — из луча взгляда.
    far_steps(n, to_cam);
} @else {
    wp_dx = dpdx(wp);
    wp_dy = dpdy(wp);
}
    noise_scale(length(to_cam), 0u);
    // Тот же вектор, что Bevy уже посчитал для света: своя копия — лишние три регистра.
    pom_view = pbr.V;
@if(SURF_SCREEN) {
    // За куполом неба (170 м и дальше) ни объёма, ни мелкой фактуры не видно: видеокарта выбрасывает
    // их расчёт целиком.
    pom_k = 0.0;
    pom_near = 0.0;
} @else {
    pom_k = 1.0 - smoothstep(18.0, 45.0, length(to_cam));
    pom_near = 1.0 - smoothstep(3.5, 14.0, length(to_cam));
}
    pom_gate = 1.0;
    pom_sun = vec3<f32>(0.0, -1.0, 0.0);
    // Вариант текстуры постройки: 0..8, у кровли считается остаток от деления на 3, у стен и
    // дерева — частное, так что черепица и кладка меняются независимо.
    var vsel = 0;
    @if(VERTEX_UVS_B && !(SURF_SPLIT && SURF_FARX)) {
        vsel = select(i32(in.uv_b.x + 0.5), 0, surface.far.x > 0.5);
    }
    let vk = select(vsel / 3, vsel % 3, kind == 12 || kind == 20);
    swap_from_a = i32(surfaces[sidx].photo.x + 0.5);
    swap_from_b = i32(surfaces[sidx].photo.z + 0.5);
    swap_to_a = swap_from_a;
    swap_to_b = swap_from_b;
    var inv_top = surfaces[sidx].photo.y;
    var inv_side = surfaces[sidx].photo.w;
    if vk == 1 {
        swap_to_a = i32(surfaces[sidx].variants.x + 0.5);
        swap_to_b = i32(surfaces[sidx].variants.z + 0.5);
        inv_top = surfaces[sidx].variant_inv.x;
        inv_side = surfaces[sidx].variant_inv.z;
    } else if vk == 2 {
        swap_to_a = i32(surfaces[sidx].variants.y + 0.5);
        swap_to_b = i32(surfaces[sidx].variants.w + 0.5);
        inv_top = surfaces[sidx].variant_inv.y;
        inv_side = surfaces[sidx].variant_inv.w;
    }
@if(!PREPASS_PIPELINE) {
    pom_sun = select(pom_sun, lights.directional_lights[0].direction_to_light, lights.n_directional_lights > 0u);
}

    // В варианте с одной веткой (SURF_SPLIT) она уже выбрана по тем же условиям: проверять нечего.
@if(!SURF_SPLIT)
    let uv_kind = kind == 5 || kind == 6 || kind == 7 || kind == 8 || kind == 9 || kind == 12 || kind == 20 || kind == 21 || kind == 22 || kind == 33;
@if(!SURF_SPLIT)
    let photo_kind = !uv_kind && surfaces[sidx].photo.x >= 0.0 && kind != 17;
@if(SURF_SPLIT && SURF_UV)
    const uv_kind = true;
@if(SURF_SPLIT && !SURF_UV)
    const uv_kind = false;
@if(SURF_SPLIT && (SURF_UV || SURF_PROC))
    const photo_kind = false;
@if(SURF_SPLIT && !(SURF_UV || SURF_PROC))
    const photo_kind = true;
    // Есть ли фото у узора по развёртке.
@if(!SURF_SPLIT)
    let uv_photo = surfaces[sidx].photo.x >= 0.0;
@if(SURF_SPLIT && SURF_UV && SURF_UV_PHOTO)
    const uv_photo = true;
@if(SURF_SPLIT && SURF_UV && !SURF_UV_PHOTO)
    const uv_photo = false;
    // Виды поверхностей собираются отдельными вариантами шейдера (SURF_*, см. `SurfaceKey` в
    // graphics.rs): в вариант попадает только своя ветка — узоры по UV, фото, рельеф, дальняя
    // земля или процедурный узор. Без SURF_SPLIT в шейдере все ветки, как раньше.
@if(!SURF_SPLIT || SURF_UV) {
    if uv_kind {
        // Узоры, завязанные на UV или особые. С фото и без — разные варианты шейдера, металл — третий:
        // чего в варианте не бывает, то в нём не собирается и регистров не занимает.
        var uv = vec2<f32>(0.0);
        @if(VERTEX_UVS_A) {
            uv = in.uv;
        }
        // Производные развёртки — для касательных по UV (черепица: зеркальные скаты, коньки).
        let dp_x = wp_dx;
        let dp_y = wp_dy;
        let duv_x = dpdx(uv);
        let duv_y = dpdy(uv);
        switch kind {
            case 33: {
@if(!SURF_SPLIT || !SURF_METAL) {
                // Икона: живопись целиком по UV (0..1 по доске), фото без перекраски. Нормали —
                // мазки воска и трещинки левкаса, золото нимба глаже.
                let lay = i32(surfaces[sidx].photo.x + 0.5);
                let c = textureSample(photo_albedo, photo_sampler, uv, lay);
                let nr = textureSample(photo_nrm, photo_sampler, uv, lay);
                color = c.rgb;
                rough = clamp(nr.b, 0.3, 0.9);
                let fr = uv_frame(n, dp_x, dp_y, duv_x, duv_y);
                let tn = vec2<f32>(nr.r, nr.g) * 2.0 - 1.0;
                N = normalize(n + (fr.t * tn.x + fr.b * tn.y) * 0.5);
}
            }
            case 5: {
@if(!SURF_SPLIT || !SURF_UV_PHOTO) {
                // Знамя: ткань, золотая кайма, геральдический крест.
                let weave = sin(uv.x * 900.0) * sin(uv.y * 900.0) * 0.05;
                let folds = sin(uv.x * 18.0 + fbm(uv * 3.0, 3.0) * 3.0) * 0.5 + 0.5;
                let border = step(min(min(uv.x, 1.0 - uv.x), uv.y), 0.07);
                let c = uv - vec2<f32>(0.5, 0.42);
                let emblem = step(abs(c.x), 0.07) * step(abs(c.y), 0.25) + step(abs(c.y), 0.06) * step(abs(c.x), 0.22);
                let gold = clamp(border + emblem, 0.0, 1.0);
                // Ласточкин хвост внизу.
                let tail = step(0.92 - abs(uv.x - 0.5) * 0.25, uv.y);
                if tail > 0.5 && abs(uv.x - 0.5) < 0.18 {
                    discard;
                }
                color = mix(base_a * (0.7 + 0.3 * folds), base_b, gold) * (1.0 + weave);
                rough = mix(0.9, 0.45, gold);
                metallic = gold * 0.8;
                N = perturb(N, vec3<f32>(cos(uv.x * 18.0) * 2.0, 0.0, 0.0), 0.5);
}
            }
            case 6: {
@if(!SURF_SPLIT || !SURF_UV_PHOTO) {
                let s = slate(uv);
                color = mix(base_a, base_a * 1.35, s.y * variation * 3.0);
                color = mix(color, base_b, s.z * 0.8);
                // Лишайник на черепице.
                let lichen = smoothstep(0.62, 0.8, fbm(uv * 1.3 + s.w, 1.3));
                color = mix(color, vec3<f32>(0.32, 0.33, 0.18), lichen * moss_amount);
                rough = mix(0.45, 0.85, s.z + lichen);
                let e = 0.01;
                let hu = slate(uv + vec2<f32>(e, 0.0)).x - s.x;
                let hv = slate(uv + vec2<f32>(0.0, e)).x - s.x;
                // Направления u и v на скате приблизительно: u — горизонтально, v — вниз по скату.
                let t = normalize(cross(n, vec3<f32>(0.0, 1.0, 0.0)) + vec3<f32>(1e-4, 0.0, 0.0));
                let b = cross(t, n);
                N = perturb(N, (t * hu + b * hv) / e, bump);
}
            }
            case 12: {
@if(!SURF_SPLIT || !SURF_METAL) {
                if uv_photo {
                    // Фото черепицы по развёртке ската: u — вдоль карниза, v — вниз по скату.
                    // Касательные — по самой развёртке (t вдоль u, b к коньку, против v): на двух
                    // скатах одной крыши u идёт в одну сторону, а нормаль — в разные, и по одному
                    // лишь `cross(n, Y)` свет на калиптерах падал бы на половине крыш не с той стороны.
                    let fr = uv_frame(n, dp_x, dp_y, duv_x, duv_y);
                    let tt = fr.t;
                    let bb = fr.b;
                    // Каждая черепица своя (шаг колонн и рядов в текстуре — 0.5 м): тегулы и
                    // калиптеры из разных обжигов, часть заменена новыми, часть старая и тёмная.
                    // Ряды кладут руками — каждый чуть сдвинут поперёк ската.
                    let row = floor(uv.y / 0.5);
                    let uvr = uv + vec2<f32>((hash21(vec2<f32>(row, 5.3)) - 0.5) * 0.035, 0.0);
                    let dk = abs(fract(uvr.x / 0.5 + 0.5) - 0.5) * 0.5;
                    let on_k = 1.0 - smoothstep(0.085, 0.105, dk);
                    let teg = floor(vec2<f32>(uvr.x / 0.5, (uvr.y - 0.03) / 0.5));
                    let kal = floor(vec2<f32>(uvr.x / 0.5 + 0.5, uvr.y / 0.5));
                    let cell = select(teg, kal + vec2<f32>(311.0, 97.0), on_k > 0.5);
                    // Одним числом, пока читается фото.
                    let fired = pack2x16unorm(vec2<f32>(hash21(cell), hash21(cell * 1.37 + vec2<f32>(3.1, 7.7))));
                    let ph = photo_plane(i32(surfaces[sidx].photo.x + 0.5), uvr * inv_top, tt, bb, n, surfaces[sidx].photo_mean_b.w * 0.85, inv_top);
                    color = retint(ph.albedo, surfaces[sidx].photo_mean.rgb, base_a, surfaces[sidx].photo_mean.w);
                    let id = unpack2x16unorm(fired).x;
                    let kiln = unpack2x16unorm(fired).y;
                    color *= (0.88 + id * 0.22) * vec3<f32>(1.0 + (kiln - 0.5) * 0.1, 1.0, 1.0 - (kiln - 0.5) * 0.14);
                    // Новые (краснее и светлее) и старые (бурые, серые) черепицы вперемешку.
                    color *= mix(vec3<f32>(1.0), vec3<f32>(1.16, 0.95, 0.86), step(0.94, kiln));
                    color *= mix(vec3<f32>(1.0), vec3<f32>(0.72, 0.7, 0.69), step(kiln, 0.06));
                    color *= 1.0 + (fbm(wp.xz * 0.2, 0.2) - 0.5) * variation * 1.5;
                    // Пятна перекладки: участки в несколько метров светлее или темнее соседних.
                    color *= 1.0 + (fbm(wp.xz * 0.09 + vec2<f32>(wp.y * 0.1, 4.2), 0.09) - 0.5) * 0.35;
                    // Издалека: у одних домов черепица новее и краснее, у других — старая,
                    // бурая и серая от копоти очагов и лишайника; пятнами, а не ровной заливкой.
                    // Вариант кровли дома сдвигает возраст: у одного дома черепицу недавно
                    // перекрыли, у соседа она лежит со времён деда.
                    let age = clamp(smoothstep(0.38, 0.62, fbm(wp.xz * 0.035 + vec2<f32>(3.7, 9.1), 0.035)) + select(select(0.0, 0.3, vk == 1), -0.3, vk == 2), 0.0, 1.0);
                    color *= mix(vec3<f32>(1.1, 1.03, 0.96), vec3<f32>(0.7, 0.66, 0.64), age);
                    // И общий тон кровли дома: старая темнее и бурее, свежая светлее и краснее.
                    color *= select(select(vec3<f32>(1.0), vec3<f32>(0.84, 0.82, 0.8), vk == 1), vec3<f32>(1.09, 1.03, 0.96), vk == 2);
                    let soot = smoothstep(0.52, 0.68, fbm(wp.xz * 0.32 + vec2<f32>(wp.y * 0.2, 1.3), 0.32));
                    color = mix(color, vec3<f32>(0.075, 0.068, 0.058), soot * (0.2 + 0.35 * age));
                    let lichen = smoothstep(0.62, 0.78, fbm(uv * 0.7 + wp.xz * 0.05, 0.7)) * (0.5 + age);
                    color = mix(color, vec3<f32>(0.36, 0.36, 0.22), lichen * moss_amount * 0.7);
                    rough = clamp(ph.rough + lichen * 0.2, 0.3, 1.0);
                    N = normalize(ph.n);
                    break;
                }
                // Керамическая черепица: плоские тегулы с бортиками и полукруглые калиптеры
                // над стыками. u — вдоль карниза, v — вниз по скату.
                let t = tile(uv);
                color = mix(base_a, base_a * vec3<f32>(1.25, 1.1, 1.0), t.y * variation * 2.5);
                color = mix(color, base_b, t.z * 0.85);
                let lichen = smoothstep(0.66, 0.82, fbm(uv * 0.9 + t.w * 3.0, 0.9));
                color = mix(color, vec3<f32>(0.36, 0.36, 0.22), lichen * moss_amount);
                rough = mix(0.55, 0.9, t.z + lichen);
                let e = 0.01;
                let hu = tile(uv + vec2<f32>(e, 0.0)).x - t.x;
                let hv = tile(uv + vec2<f32>(0.0, e)).x - t.x;
                let tt = normalize(cross(n, vec3<f32>(0.0, 1.0, 0.0)) + vec3<f32>(1e-4, 0.0, 0.0));
                let bb = cross(tt, n);
                N = perturb(N, (tt * hu + bb * hv) / e, bump);
}
            }
            case 22: {
@if(!SURF_SPLIT || !SURF_METAL) {
                // Завеса (velum): тканое фото по развёртке — u вдоль полотна, v вниз (м).
                // Складки — в самой геометрии, тут только ткань и неровный прокрас.
                let fr = uv_frame(n, dp_x, dp_y, duv_x, duv_y);
                if uv_photo {
                    let ph = photo_plane(i32(surfaces[sidx].photo.x + 0.5), uv * inv_top, fr.t, fr.b, n, surfaces[sidx].photo_mean_b.w, inv_top);
                    color = retint(ph.albedo, surfaces[sidx].photo_mean.rgb, base_a, surfaces[sidx].photo_mean.w);
                    // Полотнища сшиты из кусков разных крашений, у пола ткань темнее от пыли.
                    color *= 0.9 + 0.2 * fbm(vec2<f32>(uv.x * 0.35, uv.y * 0.2) + wp.xz * 0.03, 0.27);
                    color *= 1.0 - 0.25 * (1.0 - smoothstep(0.0, 0.9, wp.y));
                    rough = clamp(ph.rough, 0.6, 1.0);
                    N = normalize(ph.n);
                    break;
                }
                color = base_a * (0.85 + 0.3 * fbm(uv * 4.0, 4.0));
                rough = 0.95;
}
            }
            case 21: {
@if(!SURF_SPLIT || !SURF_METAL) {
                // Круглый лес: u — вдоль бревна (м), v — по окружности (м). Волокна фото идут
                // вдоль u, поэтому у стоек, верхняков и жердей они всегда вдоль ствола, а не
                // по мировым осям, как у досок. Торцы помечены u > 500: годичные кольца.
                if uv.x > 500.0 {
                    // Торец: u = 1000 + доля радиуса (0 — сердцевина, 1 — край), v — радиус бревна (м).
                    let rn = uv.x - 1000.0;
                    let r = rn * uv.y;
                    let wob = (fbm(vec2<f32>(wp.x + wp.z, wp.y) * 9.0, 9.0) - 0.5) * 0.7;
                    let ring = fract(r * 30.0 + wob);
                    let late = smoothstep(0.55, 0.9, ring);
                    // Трещины усушки и тёмная заболонь с остатками коры у края.
                    let crack = smoothstep(0.9, 0.97, fbm(vec2<f32>(wp.x - wp.z, wp.y) * 5.0, 5.0));
                    let rim = smoothstep(0.82, 0.97, rn);
                    color = mix(base_b, base_b * vec3<f32>(0.7, 0.6, 0.48), late * 0.55);
                    color = mix(color, base_a * 0.5, crack * 0.7);
                    color = mix(color, base_a * 0.65, rim);
                    // Старый срез сереет и темнеет пятнами: свежий светлый срез на улице
                    // за лето уходит в серо-бурый (яркий диск читался пластиком).
                    let weather = 0.45 + 0.3 * fbm(vec2<f32>(wp.x - wp.z, wp.y) * 1.3, 1.3);
                    color = mix(color, vec3<f32>(0.085, 0.075, 0.062), weather);
                    color *= 0.62 + 0.2 * fbm(vec2<f32>(wp.x + wp.z, wp.y) * 2.5, 2.5);
                    rough = 0.92;
                    break;
                }
                if uv_photo {
                    let fr = uv_frame(n, dp_x, dp_y, duv_x, duv_y);
                    let ph = photo_plane(i32(surfaces[sidx].photo.x + 0.5), uv * inv_top, fr.t, fr.b, n, surfaces[sidx].photo_mean_b.w, inv_top);
                    color = retint(ph.albedo, surfaces[sidx].photo_mean.rgb, base_a, surfaces[sidx].photo_mean.w);
                    // Каждое бревно своего тона, вдоль ствола — потёки и серые обветренные полосы.
                    let streak = fbm(vec2<f32>(uv.x * 0.35, uv.y * 2.2) + wp.xz * 0.07, 0.9);
                    color *= 0.8 + 0.4 * streak;
                    let grey = smoothstep(0.45, 0.8, fbm(vec2<f32>(uv.x * 0.8, uv.y * 0.6) + wp.zx * 0.11, 0.7));
                    color = mix(color, vec3<f32>(0.2, 0.19, 0.17), grey * 0.35 * variation * 2.0);
                    rough = clamp(ph.rough * 0.6 + 0.4, 0.5, 1.0);
                    N = normalize(ph.n);
                    break;
                }
                // Без фото — волокна вдоль u.
                let fr = uv_frame(n, dp_x, dp_y, duv_x, duv_y);
                let g = fbm(vec2<f32>(uv.x * 0.8, uv.y * 30.0), 4.9);
                color = base_a * (0.75 + 0.5 * g);
                rough = 0.85;
                let e = 0.01;
                let hv = fbm(vec2<f32>(uv.x * 0.8, (uv.y + e) * 30.0), 4.9) - g;
                N = perturb(N, -fr.b * hv / e, bump);
}
            }
            case 20: {
@if(!SURF_SPLIT || !SURF_METAL) {
                let fr = uv_frame(n, dp_x, dp_y, duv_x, duv_y);
                if uv_photo {
                    // Своя солома из Blender (tools/textures/blender_thatch.py): ряды по 0.3 м,
                    // пучки стеблей с рваными комлями, верх картинки — конёк. Развёртка та же,
                    // что у черепицы: u — вдоль карниза, v — вниз по скату.
                    let ph = photo_plane(i32(surfaces[sidx].photo.x + 0.5), uv * inv_top, fr.t, fr.b, n, surfaces[sidx].photo_mean_b.w, inv_top);
                    color = retint(ph.albedo, surfaces[sidx].photo_mean.rgb, base_a, surfaces[sidx].photo_mean.w);
                    // Тайл 1.5 м повторяется вдоль карниза — полосы по скату своей ширины и
                    // оттенка (не кратные тайлу) прячут повтор.
                    let streak = fbm(vec2<f32>(uv.x * 2.3, uv.y * 0.45) + wp.xz * 0.05, 1.0);
                    color *= 0.84 + 0.32 * streak;
                    // Старая солома сереет и темнеет пятнами, свежие заплаты светлее и желтее.
                    let age = smoothstep(0.35, 0.7, fbm(wp.xz * 0.18 + vec2<f32>(wp.y * 0.1, 2.3), 0.18) * 0.55 + fbm(vec2<f32>(uv.x * 0.9, uv.y * 0.5) + wp.xz * 0.11, 0.7) * 0.5);
                    color = mix(color * vec3<f32>(0.54, 0.5, 0.42), color * vec3<f32>(0.33, 0.33, 0.35), age);
                    // Ряды снопов видны и издали: под рваным срезом верхнего ряда лежит тень, у
                    // каждого ряда свой тон. Без этого скат издали — ровный жёлтый лист.
                    let rj = uv.y / 0.3 + (fbm(vec2<f32>(uv.x * 4.0, uv.y * 0.8), 1.8) - 0.5) * 0.45;
                    let row_fade = 1.0 - smoothstep(0.1, 0.35, fwidth(rj));
                    let lip = (1.0 - smoothstep(0.0, 0.3, fract(rj))) * row_fade;
                    color *= (1.0 - 0.5 * lip) * mix(1.0, 0.84 + 0.3 * hash21(vec2<f32>(floor(rj), 3.1)), row_fade);
                    // Потёки от дождей вниз по скату — тёмные серые дорожки.
                    let run = smoothstep(0.5, 0.8, fbm(vec2<f32>(uv.x * 1.4, uv.y * 0.12) + wp.xz * 0.03 + vec2<f32>(7.0, 1.0), 0.4));
                    color = mix(color, color * vec3<f32>(0.66, 0.67, 0.7), run * 0.8);
                    let moss = smoothstep(0.62, 0.8, fbm(uv * 0.9 + wp.xz * 0.04, 0.9)) * moss_amount * (0.4 + age);
                    color = mix(color, vec3<f32>(0.17, 0.19, 0.08), moss * 0.7);
                    rough = clamp(ph.rough + moss * 0.1, 0.6, 1.0);
                    N = normalize(ph.n);
                    break;
                }
                // Без фото — процедурная солома: стебли вниз по скату, ряды внахлёст.
                // Мелкие стебли гасим, когда на пиксель их приходится больше пары, — иначе рябь.
                let fw = max(length(duv_x), length(duv_y));
                let fine = 1.0 - smoothstep(0.004, 0.012, fw);
                let th = thatch(uv, fine);
                color = mix(base_b, base_a, 0.2 + 0.8 * th.y) * (0.78 + 0.44 * th.w);
                // Старая солома сереет пятнами, свежие заплаты светлее и желтее.
                let age = smoothstep(0.35, 0.75, fbm(wp.xz * 0.18 + vec2<f32>(wp.y * 0.1, 2.3), 0.18));
                color = mix(color * vec3<f32>(1.08, 1.04, 0.9), color * vec3<f32>(0.7, 0.7, 0.72), age);
                color *= 1.0 - th.z * 0.38;
                let moss = smoothstep(0.62, 0.8, fbm(uv * 0.9 + wp.xz * 0.04, 0.9)) * moss_amount * (0.4 + age);
                color = mix(color, vec3<f32>(0.17, 0.19, 0.08), moss * 0.7);
                rough = 0.96;
                let e = 0.004;
                let hu = thatch(uv + vec2<f32>(e, 0.0), fine).x - th.x;
                let hv = thatch(uv + vec2<f32>(0.0, e), fine).x - th.x;
                // v растёт вниз, `fr.b` смотрит вверх — отсюда минус у второй производной.
                N = perturb(N, (fr.t * hu - fr.b * hv) / e, bump * (0.35 + 0.65 * fine));
}
            }
            case 7: {
@if(!SURF_SPLIT || SURF_METAL || !SURF_UV_PHOTO) {
                if uv_photo {
                    let ph = photo_triplanar(i32(surfaces[sidx].photo.x + 0.5), i32(surfaces[sidx].photo.z + 0.5), inv_top, inv_side, wp, wp_dx, wp_dy, n, surfaces[sidx].photo_mean_b.w, 1.0);
                    let rust = smoothstep(0.6, 0.85, fbm(wp.xy * 3.0 + wp.zz * 2.0, 3.0));
                    color = mix(retint(ph.albedo, surfaces[sidx].photo_mean.rgb, base_a, surfaces[sidx].photo_mean.w), base_b, rust * variation * 1.5);
                    rough = clamp(ph.rough * 0.8 + rust * 0.4, 0.15, 1.0);
                    metallic = metallic * (1.0 - rust * 0.7);
                    N = ph.n;
                    break;
                }
                // Металл: кованые пятна и потёртости.
                let nn = fbm(wp.xz * 6.0 + wp.y * 4.0, 6.0);
                let rust = smoothstep(0.55, 0.8, fbm(wp.xy * 3.0 + wp.zz * 2.0, 3.0));
                color = mix(base_a * (0.8 + 0.4 * nn), base_b, rust * variation * 2.0);
                rough = clamp(rough + (nn - 0.5) * 0.3 + rust * 0.4, 0.1, 1.0);
                metallic = metallic * (1.0 - rust * 0.7);
}
            }
            case 8: {
@if(!SURF_SPLIT || !SURF_UV_PHOTO) {
                // Вода: тёмная, с бегущей рябью.
                let t = globals.time;
                let p = wp.xz;
                let g = vec3<f32>(
                    sin(p.x * 7.0 + t * 1.7) + sin(p.x * 3.1 - p.y * 4.3 + t * 1.1),
                    0.0,
                    cos(p.y * 6.3 - t * 1.3) + sin(p.y * 2.7 + p.x * 5.1 + t * 0.9),
                );
                // Крупная зыбь + мелкая рябь.
                let g2 = vec3<f32>(
                    sin(p.x * 0.9 + p.y * 0.4 + t * 0.6) + 0.5 * sin(p.x * 1.7 - p.y * 1.1 + t * 0.8),
                    0.0,
                    cos(p.y * 0.8 - p.x * 0.3 + t * 0.5) + 0.5 * cos(p.y * 2.1 + p.x * 0.7 - t * 0.7),
                );
                N = normalize(N + g * 0.03 + g2 * 0.045);
                color = mix(base_a, base_b, fbm(p * 2.0 + t * 0.1, 2.0));
                rough = 0.04;
                // Отражение неба по Френелю и солнечная дорожка (небо — не карта окружения,
                // поэтому считаем его здесь тем же градиентом, что и купол неба).
                let v = normalize(view.world_position - wp);
                let r = reflect(-v, N);
                let sun = normalize(surfaces[sidx].photo_mean.xyz);
                let fres = 0.02 + 0.98 * pow(1.0 - max(dot(N, v), 0.0), 5.0);
                let h = clamp(r.y, 0.0, 1.0);
                let toward = pow(max(dot(normalize(r.xz + vec2<f32>(1e-5)), normalize(sun.xz + vec2<f32>(1e-5))), 0.0), 3.0);
                var skyc: vec3<f32>;
                if surfaces[sidx].photo_mean_b.x > 0.5 {
                    skyc = mix(vec3<f32>(0.62, 0.74, 0.9), vec3<f32>(0.2, 0.4, 0.8), smoothstep(0.0, 0.5, h));
                } else {
                    let hor = mix(vec3<f32>(0.62, 0.48, 0.55), vec3<f32>(1.25, 0.55, 0.28), toward);
                    skyc = mix(hor, vec3<f32>(0.12, 0.13, 0.3), smoothstep(0.0, 0.6, h));
                }
                let glint = pow(max(dot(r, sun), 0.0), 900.0) * 40.0 + pow(max(dot(r, sun), 0.0), 60.0) * 1.2;
                emissive = (skyc * fres + vec3<f32>(1.0, 0.78, 0.5) * glint) * 0.9;
                water = true;
}
            }
            default: {
@if(!SURF_SPLIT || !SURF_UV_PHOTO) {
                // Угли: тёмная корка и пульсирующий жар в трещинах.
                let t = globals.time;
                let v = voronoi(wp.xz * 9.0);
                let crack = 1.0 - smoothstep(0.02, 0.12, v.y - v.x);
                let pulse = 0.6 + 0.4 * sin(t * 2.3 + v.z * 20.0) * fbm(wp.xz * 4.0 + t * 0.4, 4.0);
                color = base_a * (0.6 + 0.4 * v.z);
                emissive = base_b * glow * (crack * 0.8 + 0.25) * pulse;
}
            }
        }
    }
}
@if(!SURF_SPLIT || SURF_PHOTO || SURF_TERRAIN || SURF_FAR1 || SURF_FAR2) {
    if photo_kind {
        // Фотоматериал: настоящая текстура камня, дерева, земли с картами нормалей и шероховатости.
@if(!SURF_SPLIT || SURF_FAR1 || SURF_FAR2)
        let top = i32(surfaces[sidx].photo.x + 0.5);
@if(!SURF_SPLIT || SURF_FAR1 || SURF_FAR2)
        let side = i32(surfaces[sidx].photo.z + 0.5);
        let relief = surfaces[sidx].photo_mean_b.w;
        let tint = surfaces[sidx].photo_mean.w;
        var ph: Photo;
        var mean = surfaces[sidx].photo_mean.rgb;
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1 || SURF_FAR2) {
        if kind == 19 {
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1)
            var got: GroundPhotos;
@if(!SURF_SPLIT || SURF_TERRAIN || SURF_FAR1) {
            if surface.far.x < 1.5 {
                // Рельеф: трава и сухая почва на пологих местах, скала на крутых, галька у воды.
                //
                // Сначала маски: что лежит в этой точке. Фото и шум слоя читаем, только если он
                // здесь виден: слой с нулевым весом в цвет не входит, а раньше каждая точка луга
                // читала и скалу, и щебень, и дорогу, и берег — это была самая дорогая земля в кадре.
                let slope = 1.0 - clamp(n.y, 0.0, 1.0);
                var plan = ground_plan(wp, n);
                // Крупный рисунок скалы — до фото слоёв: пока считается скала, регистры заняты.
@if(!SURF_SPLIT || SURF_TERRAIN) {
                var rock_big = 1.0;
                if surface.far.x < 0.5 && (plan.layers & (1u << G_ROCK)) != 0u && ((plan.a >> 8u) & 255u) > 2u {
                    // Дальше сотни метров мелкий рисунок фото сливается, и обрыв становился
                    // бледной размазанной заливкой: поверх — крупный рисунок того же камня
                    // (40 и 130 м), а на горных склонах камень темнее, чем у моря.
                    let mk = smoothstep(40.0, 160.0, length(to_cam));
                    if mk > 0.01 {
                        let big = ground_big(9, 1.0 / 40.0, 1.0 / 130.0, vec2<f32>(51.0, 17.0), wp, n);
                        let lw = vec3<f32>(0.3, 0.59, 0.11);
                        let ml = sqrt(dot(big.a, lw) * dot(big.b, lw)) / max(dot(surfaces[sidx].photo_mean_b.rgb, lw), 0.02);
                        rock_big = mix(1.0, clamp(ml, 0.5, 1.6), mk * 0.85);
                    }
                    rock_big *= mix(1.0, 0.8, smoothstep(110.0, 260.0, wp.y));
                }
                plan.layers |= u32(rock_big * (65535.0 / 2.0) + 0.5) << 8u;
}
                got = read_ground(plan, wp, n, relief);
                // Старшие биты упакованного цвета — всегда ноль (`ground_pack`), но компилятор этого не знает: от
                // чего зависит этот ноль, то он считает здесь, а не держит в регистрах всё чтение фото.
                let after = got.grass.x >> 30u;
                let dist = length(view.world_position.xyz - (wp + f32(after)));
                noise_scale(dist, after);
                // Скала ломается на блоки по пластам и трещинам: у каждого блока свой наклон грани
                // и тон, между блоками — тёмные щели. Без этого обрыв читался гладкой «подушкой».
                var crag = 1.0;
                var crag_tilt = vec3<f32>(0.0);
                var crag_ledge = 0.0;
                let c_a = unpack4x8unorm(plan.a | after);
                let c_b = unpack4x8unorm(plan.b | after);
                if c_a.y > 0.01 && ((1.0 - c_a.z) * (1.0 - c_b.x) * (1.0 - c_b.y) > 0.0 || c_b.z * c_b.y > 0.0) {
                    // Пласты лежат почти горизонтально и длинные; трещины идут не сплошной сеткой, а
                    // местами (сплошная сетка читалась каменной кладкой).
                    let warp = fbm(wp.xz * 0.21 + vec2<f32>(wp.y * 0.3, 4.1), 0.21) - 0.5;
                    let ly = wp.y * 0.5 + fbm(wp.xz * 0.06, 0.06) * 2.2 + warp * 0.9;
                    let side = n.z / select(n.x, 1e-3, abs(n.x) < 1e-3);
                    let wx = smoothstep(0.3, 0.7, 1.0 / (1.0 + side * side));
                    // Дальше полукилометра блоков не видно; из двух развёрток стены (по x и по z)
                    // на большей части обрыва нужна одна.
                    let far = 1.0 - smoothstep(250.0, 500.0, dist);
                    var va = vec3<f32>(0.0);
                    if wx > 0.0 {
                        va = voronoi(vec2<f32>(wp.z * 0.17 + ly * 0.2 + warp, ly));
                    }
                    var vb = vec3<f32>(0.0);
                    if wx < 1.0 {
                        vb = voronoi(vec2<f32>(wp.x * 0.17 - ly * 0.2 + warp, ly + 3.7));
                    }
                    let open = smoothstep(0.38, 0.62, fbm(vec2<f32>(wp.x + wp.z, wp.y * 2.0) * 0.23 + vec2<f32>(9.2, 3.3), 0.38));
                    let gap = mix(1.0 - smoothstep(0.02, 0.13, vb.y - vb.x), 1.0 - smoothstep(0.02, 0.13, va.y - va.x), wx) * far * mix(0.25, 1.0, open);
                    let id = mix(vb.z, va.z, step(0.5, wx));
                    crag = mix(0.82, 1.12, id) * (1.0 - 0.5 * gap);
                    let tilt = vec3<f32>(fract(id * 17.3) - 0.5, (fract(id * 5.1) - 0.5) * 0.5, fract(id * 29.7) - 0.5);
                    crag_tilt = tilt * 0.7 * far * (1.0 - gap);
                    // Уступы пластов: низ каждого пласта выступает полочкой и ловит свет, верх уходит под
                    // карниз следующего и лежит в тени — на отвесной стене это главный рисунок (без него
                    // обрыв через бухту был ровной светлой лентой). Сила у каждого пласта своя.
                    let lp = ly * 1.3 + fbm(vec2<f32>(wp.x - wp.z, wp.y) * 0.13, 0.15) * 0.8;
                    let lf = fract(lp);
                    var ledge_step = 0.0;
@if(SURF_SCREEN) {
                    // Пласты почти горизонтальны: шаг точки по ним — её шаг по высоте.
                    ledge_step = (abs(wp_dx.y) + abs(wp_dy.y)) * 0.65;
} @else {
                    ledge_step = fwidth(lp);
}
                    let ledge_k = far * (1.0 - smoothstep(0.2, 0.5, ledge_step)) * mix(0.3, 1.0, smoothstep(0.35, 0.65, fbm(vec2<f32>((wp.x + wp.z) * 0.07, floor(lp) * 1.7), 0.1)));
                    let ledge = smoothstep(0.5, 0.97, lf) * ledge_k;
                    crag = crag * (1.0 - 0.42 * ledge);
                    crag_ledge = (0.42 - lf) * 0.9 * ledge_k;
                }
                // Дальше — доли всех слоёв: пока считались блоки скалы, они лежали сжатыми. (`crag` меньше двух, и
                // добавка — ноль, но компилятор этого не знает и не держит их распакованными.)
                let mid = u32(crag) >> 1u;
                // Вблизи это земля под пучками травы (тёмная, пучки растут поверх — vegetation.rs);
                // дальше, чем растёт трава, — сам травяной ковёр, светлее и зеленее: иначе вокруг
                // игрока было бы видно кольцо, где трава кончается.
                var carpet = smoothstep(35.0, 75.0, dist);
@if(SURF_SCREEN) {
                carpet = 1.0;
}
                // Как в `ground_plan`, но через нормаль: иначе компилятор держал бы то число всё чтение фото.
                let tilt_k = 1.0 - smoothstep(0.58, 0.8, n.y);
                // Доли слоёв — из сжатых масок.
                let m_a = unpack4x8unorm(plan.a | mid);
                let m_b = unpack4x8unorm(plan.b | mid);
                let m_c = unpack4x8unorm(plan.c | mid);
                let bare = m_a.x;
                var rk = m_a.y;
                var on_road = m_a.z;
                var verge = m_a.w;
                var beach = m_b.x;
                var under = m_b.y;
                var sb = m_b.zw;
                let dry = m_c.x;
                let scree = m_c.y;
                var cart = m_c.z;
                var grav = m_c.w;
                let rd = unpack2x16float(plan.road);
                var path_k = 1.0 - cart;
                let sea_depth = SEA_Y - wp.y;
                let dry_land = (1.0 - beach) * (1.0 - under);
                var road_w = on_road * dry_land;
                let open_w = (1.0 - on_road) * dry_land;
                var rock_w = rk * open_w;
                let bare_w = bare * (1.0 - rk) * open_w;
                var verge_w = verge * dry_land;
                let turf_w = (1.0 - bare) * (1.0 - rk) * open_w;
                var sea_rock_w = sb.x * under;
                var sea_soft_w = (1.0 - sb.x) * under;
                // Мелкие камни разного тона с тёмными щелями между ними: щебень на каменистом грунте и
                // камни, вросшие в дорогу (вблизи; дальше 45 м они мельче пиксела и только рябят).
                // Считаются до цвета земли и сжаты по байту (тон, щель, сила на грунте и на дороге): вместе с
                // цветом им тесно в регистрах.
                var pebbles = 0u;
@if(!SURF_SCREEN) {
                var bare_peb = 0.0;
                if bare_w > 0.0 && tilt_k > 0.0 && pom_k > 0.0 {
                    bare_peb = pom_k * smoothstep(0.3, 0.6, fbm(wp.xz * 0.8 + vec2<f32>(wp.y, 5.5), 0.8));
                }
                var road_peb = 0.0;
                if road_w > 0.0 && pom_k > 0.0 {
                    road_peb = pom_k * smoothstep(0.52, 0.72, fbm(wp.xz * 0.9 + vec2<f32>(2.1, 4.4), 0.9)) * mix(0.5, 1.0, max(path_k, grav));
                }
                if bare_peb > 0.0 || road_peb > 0.0 {
                    let peb = voronoi(vec2<f32>(wp.x + wp.y * 0.7, wp.z + wp.y * 0.6) * 3.3);
                    pebbles = pack4x8unorm(vec4<f32>(peb.z, 1.0 - smoothstep(0.02, 0.14, peb.y - peb.x), bare_peb, road_peb));
                }
}
                // Слои распаковываем там, где они смешиваются, в каждом ветвлении заново: в полном
                // виде они не лежат в регистрах, пока считаются скала и дорога.
                var soil_c = vec3<f32>(0.0);
                ph.n = n;
                if turf_w > 0.0 || verge_w > 0.0 {
                    let grass = ground_layer(got.grass, got.rough, G_GRASS);
                    let soil = ground_layer(got.soil, got.rough, G_SOIL);
                    let g_col = retint(grass.albedo, mean, base_a, tint) * mix(vec3<f32>(1.0), vec3<f32>(1.05, 1.02, 0.9), smoothstep(0.4, 0.85, fbm(wp.xz * 0.02, 0.02))) * mix(vec3<f32>(0.215, 0.185, 0.36), vec3<f32>(0.42, 0.42, 0.68), carpet);
                    // Сухая почва под травой — тёмная, с прозеленью: светлая соломенная земля спорила
                    // с зелёной травой и пересвечивала кадр.
                    soil_c = mix(soil.albedo * mix(vec3<f32>(0.4, 0.45, 0.36), vec3<f32>(0.5, 0.54, 0.46), carpet), g_col, 0.5);
                    ph.albedo = mix(g_col, soil_c, dry);
                    if turf_w > 0.0 {
                        ph.n = normalize(mix(grass.n, soil.n, dry));
                    }
                    ph.rough = mix(grass.rough, soil.rough, dry);
                }

                if bare_w > 0.0 {
                    let rock = ground_layer(got.rock, got.rough, G_ROCK);
                    let soil = ground_layer(got.soil, got.rough, G_SOIL);
                    let gravel = ground_layer(got.gravel, got.rough, G_GRAVEL);
                    let bare_c = mix(mix(vec3<f32>(dot(soil.albedo, vec3<f32>(0.3, 0.6, 0.1))), soil.albedo, 0.45) * vec3<f32>(0.33, 0.32, 0.3), gravel.albedo * vec3<f32>(0.5, 0.5, 0.49), scree);
                    // На крутом проекция сверху растягивает рисунок земли полосами вдоль склона. Там
                    // рисунок берём со скалы (она снята с трёх сторон и не тянется): выходит плотный
                    // каменистый грунт, как на осыпающемся берегу.
                    var stony = vec3<f32>(0.0);
                    if tilt_k > 0.0 {
                        stony = clamp(rock.albedo / max(surfaces[sidx].photo_mean_b.rgb, vec3<f32>(0.02)), vec3<f32>(0.45), vec3<f32>(1.9)) * vec3<f32>(0.17, 0.155, 0.132) * mix(0.85, 1.12, fbm(wp.xz * 0.37 + vec2<f32>(wp.y, 2.7), 0.6));
                        let peb = unpack4x8unorm(pebbles);
                        stony *= mix(1.0, mix(0.78, 1.22, peb.x) * (1.0 - 0.45 * peb.y), peb.z);
                    }
                    ph.albedo = mix(ph.albedo, mix(bare_c, stony, tilt_k), bare);
                    ph.n = normalize(mix(ph.n, mix(mix(soil.n, gravel.n, scree), normalize(mix(n, rock.n, 0.6)), tilt_k), bare));
                    ph.rough = mix(ph.rough, mix(mix(soil.rough, gravel.rough, scree), rock.rough, tilt_k), bare);
                }

                // Скала обрывов (и дна: там она же, в плёнке водорослей).
                // Доля скалы — из масок заново (шероховатость не больше единицы, и добавка — ноль, но компилятор
                // этого не знает): прежняя лежала бы в регистрах, пока смешиваются слои.
                var rock_cc = vec3<f32>(0.0);
                let mark = u32(ph.rough) >> 1u;
                let r_a = unpack4x8unorm(plan.a | mark);
                let r_b = unpack4x8unorm(plan.b | mark);
                if r_a.y * (1.0 - r_a.z) * (1.0 - r_b.x) * (1.0 - r_b.y) > 0.0 || r_b.z * r_b.y > 0.0 {
                    let rk = r_a.y;
                    let late = mark;
                    // Серый обветренный известняк пластами (светлый на солнце выгорал в белое
                    // пятно), сверху по уступам — тёмные потёки.
                    let strata = fbm(vec2<f32>((wp.x + wp.z) * 0.05, wp.y * 0.9), 0.25);
                    let drip = smoothstep(0.45, 0.8, fbm(vec2<f32>((wp.x - wp.z) * 0.7, wp.y * 0.12), 0.35));
                    // Живой камень: серо-оливковый лишайник пятнами и тёмный мох на гранях, глядящих вверх.
                    let lichen = smoothstep(0.52, 0.74, fbm(vec2<f32>(wp.x + wp.y * 0.6, wp.z - wp.y * 0.5) * 0.9, 0.9)) * smoothstep(0.3, 0.62, fbm(wp.xz * 3.1 + vec2<f32>(wp.y * 2.0, 1.3), 3.1));
                    let mossy = smoothstep(0.35, 0.75, fbm(wp.xz * 1.3 + vec2<f32>(3.1, wp.y), 1.3));
                    // По байту: фото скалы распаковываем, только когда весь шум посчитан и сжат, — иначе всё
                    // это лежало бы в регистрах сразу.
                    let marks = unpack4x8unorm(pack4x8unorm(vec4<f32>(strata, drip, lichen, mossy)));
                    let rock = ground_layer(got.rock | vec2<u32>(late), got.rough, G_ROCK);
                    // Чёрные щели скана на солнце выглядят кляксами — контраст картинки убавлен.
                    let rock_flat = 0.5 * (surfaces[sidx].photo_mean_b.rgb + base_b);
                    // Самые чёрные щели скана подняты к среднему тону: на солнце они лежали кляксами.
                    let rock_a = rock.albedo * 0.5 + max(rock.albedo * 0.5, surfaces[sidx].photo_mean_b.rgb * 0.3);
                    let rock_c = mix(rock_flat, retint(rock_a, surfaces[sidx].photo_mean_b.rgb, base_b, 0.5), mix(0.6, 0.9, pom_k)) * vec3<f32>(0.47, 0.455, 0.42) * mix(0.72, 1.12, marks.x) * (1.0 - 0.3 * marks.y);
                    // Скала ломается на блоки по пластам и трещинам: у каждого блока свой наклон грани
                    // и тон, между блоками — тёмные щели. Без этого обрыв читался гладкой «подушкой».
                    // Вблизи рельеф скалы в полную силу (резкие грани и трещинки), вдали мягче — там он рябит.
                    var crag_n = normalize(mix(n, rock.n, mix(0.4, 0.7, pom_k)));
                    crag_n = normalize(crag_n + crag_tilt);
                    crag_n = normalize(crag_n + vec3<f32>(0.0, crag_ledge, 0.0));
                    // Мох — по наклону самой скалы (не по полочкам пластов: с ними он лез на всю стену) и
                    // мягкими пятнами; цвет тёмно-оливковый: почти чёрный мох в тени читался синими кляксами.
                    let moss = smoothstep(0.66, 0.86, normalize(mix(n, rock.n, 0.5)).y) * marks.w;
                    rock_cc = rock_c * crag;
@if(!SURF_SPLIT || SURF_TERRAIN)
                    rock_cc *= got.big;
                    rock_cc = mix(rock_cc, (rock_cc * 0.55 + vec3<f32>(0.035, 0.04, 0.022)) * vec3<f32>(0.9, 1.0, 0.72), marks.z * 0.6);
                    rock_cc = mix(rock_cc, vec3<f32>(0.06, 0.075, 0.03) * (0.6 + rock_a.g / max(surfaces[sidx].photo_mean_b.g, 0.02) * 0.5), moss * 0.6);
                    ph.albedo = mix(ph.albedo, rock_cc, rk);
                    // Свет вскользь: грани рельефа, отвернувшиеся от солнца, гасли целиком и на светлой
                    // стене лежали сине-чёрными кляксами (а на теневой стене загорались белыми). Грань
                    // рельефа получает не меньше половины и не больше двух долей света самой стены.
                    let wall_l = max(dot(n, pom_sun), 0.0);
                    let crag_l = dot(crag_n, pom_sun);
                    crag_n = normalize(crag_n + pom_sun * (max(wall_l * 0.5 - crag_l, 0.0) - max(crag_l - wall_l * 1.9 - 0.2 * smoothstep(0.0, 0.2, wall_l), 0.0)));
                    ph.n = normalize(mix(ph.n, crag_n, rk));
                    ph.rough = mix(ph.rough, rock.rough, rk);
                }
                // Дальше и остальные доли слоёв — из масок заново: иначе десять чисел лежали бы в регистрах,
                // пока считаются трещины скалы и осыпь.
                let late = u32(ph.rough) >> 1u;
                let l_a = unpack4x8unorm(plan.a | late);
                let l_b = unpack4x8unorm(plan.b | late);
                let l_c = unpack4x8unorm(plan.c | late);
                rk = l_a.y;
                on_road = l_a.z;
                verge = l_a.w;
                beach = l_b.x;
                under = l_b.y;
                sb = l_b.zw;
                cart = l_c.z;
                grav = l_c.w;
                path_k = 1.0 - cart;
                rock_w = rk * (1.0 - on_road) * (1.0 - beach) * (1.0 - under);
                road_w = on_road * (1.0 - beach) * (1.0 - under);
                verge_w = verge * (1.0 - beach) * (1.0 - under);
                sea_rock_w = sb.x * under;
                sea_soft_w = (1.0 - sb.x) * under;

                // Светлая скала сама подсвечивает свои тени отражённым светом: без добавки тени елей
                // лежали на обрыве иссиня-чёрными кляксами (на референсе тень на камне серая).
                rock_fill = rk * (1.0 - on_road);
                // Земля под пучками травы вблизи нарочно тёмная (пучки растут поверх), и в тени
                // стены, башни, дерева она уходила в сплошную черноту: под крепостной стеной во рву
                // казалось, что стена висит над пустотой. Свет неба доходит и в тень — земле его
                // добавляем; на солнце эта добавка почти не видна.
                let far_off = length(view.world_position.xyz - (wp + f32(late)));
                var bald = 1.0 - smoothstep(35.0, 75.0, far_off);
@if(SURF_SCREEN) {
                bald = 0.0;
}
                ground_fill = (1.0 - rk) * bald;

                if verge_w > 0.0 {
                    ph.albedo = mix(ph.albedo, mix(ph.albedo, soil_c * 1.15, 0.55), verge * 0.65);
                }
                if road_w > 0.0 {
                    let dirt = ground_layer(got.dirt, got.rough, G_DIRT);
                    let soil = ground_layer(got.soil, got.rough, G_SOIL);
                    let gravel = ground_layer(got.gravel, got.rough, G_GRAVEL);
                    // Колеи: две полосы, укатанные колёсами, — светлее и глаже; ось и края — с сором
                    // и сухой травой, темнее. Колея местами сходит на нет (там чаще ходят пешком).
                    var rut = 0.0;
                    if cart > 0.0 {
                        let rut_c = ROAD_RUT + (fbm(wp.xz * 0.15 + vec2<f32>(9.1, 2.3), 0.15) - 0.5) * 0.12;
                        rut = exp(-pow((rd.y - rut_c) / 0.15, 2.0)) * cart * smoothstep(0.25, 0.5, fbm(wp.xz * 0.11 + vec2<f32>(1.3, 7.7), 0.11));
                    }
                    let lum = dot(dirt.albedo, vec3<f32>(0.3, 0.55, 0.15));
                    var road_c = mix(dirt.albedo, vec3<f32>(lum) * vec3<f32>(1.14, 1.0, 0.84), rut * 0.4) * (1.0 + rut * 0.12);
                    let hump = (1.0 - smoothstep(0.12, 0.45, rd.y)) * cart;
                    let rim = 1.0 - smoothstep(-0.7, -0.12, rd.x);
                    road_c = road_c * mix(vec3<f32>(1.0), vec3<f32>(0.86, 0.87, 0.8), max(hump, rim) * 0.7);
                    // Тропы натоптаны ногами и копытами: земля темнее, камни под ногами.
                    road_c = mix(road_c, mix(road_c, soil.albedo, 0.45) * vec3<f32>(0.82, 0.8, 0.76), path_k);
                    // Щебень подсыпки местный, известняк с землёй: не белый, а серо-бурый, и вбит в грунт.
                    let grav_c = mix(gravel.albedo * vec3<f32>(0.84, 0.8, 0.72), dirt.albedo, 0.35);
                    road_c = mix(road_c, grav_c, grav * mix(0.75, 0.55, path_k));
                    // Земля дороги не одного тона: где-то пыль светлее, где-то сырее и темнее
                    // (низины, тень, конский навоз, вытоптанная глина), большими пятнами.
                    let tone = fbm(wp.xz * 0.045 + vec2<f32>(4.2, 1.9), 0.045);
                    let damp = smoothstep(0.55, 0.78, fbm(wp.xz * 0.19 + vec2<f32>(8.8, 3.1), 0.19));
                    road_c = road_c * vec3<f32>(0.86, 0.82, 0.75) * mix(0.84, 1.1, tone) * mix(1.0, 0.72, damp * (1.0 - rut * 0.6));
                    // Отдельные камни, вросшие в дорогу.
                    let peb = unpack4x8unorm(pebbles);
                    road_c *= mix(1.0, mix(0.82, 1.16, peb.x) * (1.0 - 0.4 * peb.y), peb.w * 0.7);
                    let road_n = normalize(mix(mix(dirt.n, gravel.n, grav), n, rut * 0.45));
                    ph.albedo = mix(ph.albedo, road_c, on_road);
                    ph.n = normalize(mix(ph.n, road_n, on_road));
                    ph.rough = mix(ph.rough, mix(mix(dirt.rough, gravel.rough, grav), 0.86, rut * 0.5), on_road);
                }
                if beach > 0.0 {
                    let gravel = ground_layer(got.gravel, got.rough, G_GRAVEL);
                    ph.albedo = mix(ph.albedo, gravel.albedo, beach);
                    ph.n = normalize(mix(ph.n, gravel.n, beach));
                    ph.rough = mix(ph.rough, gravel.rough * 0.7, beach);
                }
                if wp.y < SEA_Y + 1.05 {
                    // У самой воды берег мокрый: тёмная полоса с прозеленью (уровень воды — SEA_Y).
                    let wet_edge = 1.0 - smoothstep(SEA_Y + 0.1, SEA_Y + 0.8, wp.y + (fbm(wp.xz * 0.7, 0.7) - 0.5) * 0.5);
                    ph.albedo = ph.albedo * mix(vec3<f32>(1.0), vec3<f32>(0.5, 0.54, 0.46), wet_edge);
                    ph.rough = mix(ph.rough, 0.4, wet_edge * 0.7);
                }
                // Морское дно: известняковые плиты в бурой плёнке водорослей и щётках мидий, галька
                // в зелёном налёте, поляны песка с рябью и ракушей, глубже — серый ил.
                if under > 0.0 {
                    // Песок: рябь от зыби (гребни поперёк волны, местами изгибаются), зерно, ракуша.
                    let rdir = normalize(vec2<f32>(0.78, 0.62));
                    let rwarp = (fbm(wp.xz * 0.3 + vec2<f32>(2.2, 0.7), 0.3) - 0.5) * 7.0;
                    let rp = dot(wp.xz, rdir) * 8.5 + rwarp + (fbm(wp.xz * 1.6, 1.6) - 0.5) * 1.8;
                    var ripple = 0.0;
@if(!SURF_SCREEN) {
                    ripple = 1.0 - smoothstep(0.35, 1.4, fwidth(rp));
}
                    // Битая ракуша и мелкие камешки — гуще ближе к скале и гальке; вдали, где рябь песка мельче
                    // пиксела, не видно и их. Считаются до фото гальки: вместе им тесно в регистрах.
                    var shell = 0.0;
                    var grit = 0.0;
                    if ripple > 0.0 && sb.y * sea_soft_w > 0.0 {
                        let near_rock = 1.0 - smoothstep(0.55, 0.95, sb.y);
                        let sv = voronoi(wp.xz * 6.5 + vec2<f32>(1.3, 8.8));
                        shell = (1.0 - smoothstep(0.03, 0.1, sv.x)) * step(0.7, sv.z) * ripple * (0.45 + 0.4 * near_rock);
                        if near_rock > 0.0 {
                            grit = (1.0 - smoothstep(0.05, 0.16, voronoi(wp.xz * 14.0 + vec2<f32>(5.1, 0.3)).x)) * near_rock * ripple * 0.6;
                        }
                    }
                    let grain = fbm(wp.xz * 11.0 + vec2<f32>(wp.y, 3.0), 11.0);
                    // Галька в зеленоватом налёте. (Доля ракуши меньше единицы, и добавка — ноль.)
                    let gravel = ground_layer(got.gravel | vec2<u32>(u32(shell) >> 1u), got.rough, G_GRAVEL);
                    var sea_c = gravel.albedo * vec3<f32>(0.74, 0.78, 0.64);
                    var sea_n = gravel.n;
                    var sea_r = gravel.rough * 0.8;
                    if sb.y * sea_soft_w > 0.0 {
                        // Без pow: при отрицательном основании (sin чуть меньше −1) pow даёт NaN.
                        let crest0 = clamp(0.5 + 0.5 * sin(rp), 0.0, 1.0);
                        let crest = crest0 * crest0;
                        let slope_r = cos(rp) * (0.5 + 0.5 * sin(rp));
                        let sand_n = normalize(vec3<f32>(-rdir.x * slope_r * 0.35 * ripple, 1.0, -rdir.y * slope_r * 0.35 * ripple));
                        // Песок не белый: серо-охристый, пятнами светлее и темнее (крупный тон), с
                        // тёмными наносами органики и битой ракушей.
                        let tone = 0.78 + 0.34 * fbm(wp.xz * 0.16 + vec2<f32>(7.7, 2.1), 0.16);
                        var sand_c = vec3<f32>(0.3, 0.275, 0.21) * tone * (0.84 + 0.3 * grain) * (0.9 + 0.16 * crest * ripple);
                        // Ложбинки ряби темнее: в них оседает органика.
                        sand_c = sand_c * mix(1.0, 0.8, (1.0 - crest) * ripple * 0.6);
                        let detritus = smoothstep(0.58, 0.74, fbm(wp.xz * 0.7 + vec2<f32>(1.9, 5.5), 0.7) + (grain - 0.5) * 0.2);
                        sand_c = mix(sand_c, vec3<f32>(0.17, 0.16, 0.11), detritus * 0.55);
                        sand_c = mix(sand_c, vec3<f32>(0.62, 0.58, 0.5), shell);
                        sand_c = mix(sand_c, gravel.albedo * vec3<f32>(0.7, 0.72, 0.62), grit);
                        sea_c = mix(sea_c, sand_c, sb.y);
                        sea_n = mix(sea_n, sand_n, sb.y);
                        sea_r = mix(sea_r, 0.92, sb.y);
                    }
                    // Скала дна: светлый известняк под бурой плёнкой, в трещинах — щётки мидий.
                    let shell_aa = 1.0 - smoothstep(0.4, 1.2, (abs(wp_dx.x) + abs(wp_dy.x)) * 36.0);
                    if sb.x > 0.0 {
                        let film = smoothstep(0.35, 0.7, fbm(wp.xz * 0.8 + vec2<f32>(wp.y * 0.5, 9.1), 0.8));
                        var rock_b = mix(rock_cc * vec3<f32>(0.82, 0.8, 0.66), rock_cc * vec3<f32>(0.5, 0.45, 0.26) + vec3<f32>(0.02, 0.018, 0.004), 0.45 + 0.4 * film);
                        // Мидии — сплошными щётками рваной формы в трещинах и ложбинах (не россыпью
                        // точек): внутри щётки раковины плотно, между ними — тёмные щели. Дальше 34 м
                        // их не видно.
                        var mussel = 0.0;
                        var mussel_near = dist < 34.0;
@if(SURF_SCREEN) {
                        mussel_near = false;
}
                        if mussel_near {
                            let crack = 1.0 - smoothstep(0.35, 0.7, fbm(wp.xz * 0.55 + vec2<f32>(6.1, wp.y), 0.55));
                            let mat_n = fbm(wp.xz * 1.4 + vec2<f32>(wp.y * 0.7, 2.6), 1.4) + (fbm(wp.xz * 5.0, 5.0) - 0.5) * 0.25;
                            mussel = smoothstep(0.62, 0.7, mat_n + crack * 0.12) * crack * (1.0 - smoothstep(16.0, 34.0, dist));
                        }
                        if mussel > 0.0 {
                            // Каждая раковина выпуклая: к середине светлее, с сизым отливом; щели между ними чёрные.
                            let mv = voronoi(vec2<f32>(wp.x * 36.0 + wp.z * 12.0, wp.z * 19.0 - wp.x * 6.0) + vec2<f32>(4.4, 1.7));
                            let shell_edge = mix(0.6, smoothstep(0.05, 0.35, mv.y - mv.x), shell_aa);
                            let bulge = mix(0.8, 0.55 + 0.9 * (1.0 - smoothstep(0.0, 0.45, mv.x)), shell_aa);
                            let shell_c = vec3<f32>(0.022, 0.023, 0.03) * (0.75 + 0.5 * fract(mv.z * 13.7) * shell_aa) * (0.25 + 0.75 * shell_edge) * bulge;
                            rock_b = mix(rock_b, shell_c, mussel * 0.92);
                        }
                        let rock_bn = normalize(mix(n, ground_layer(got.rock, got.rough, G_ROCK).n, 0.75));
                        sea_c = mix(sea_c, rock_b, sb.x);
                        sea_n = mix(sea_n, rock_bn, sb.x);
                        sea_r = mix(sea_r, mix(0.75, 0.35, mussel), sb.x);
                    }
                    // Глубже — серый ил поверх всего, кроме крутой скалы.
                    let silt = smoothstep(5.0, 13.0, sea_depth + (fbm(wp.xz * 0.2, 0.2) - 0.5) * 3.0) * (1.0 - sb.x * 0.7);
                    let silt_c = vec3<f32>(0.25, 0.25, 0.21) * (0.85 + 0.3 * grain);
                    ph.albedo = mix(ph.albedo, mix(sea_c, silt_c, silt * 0.7), under);
                    sea_n = normalize(mix(normalize(sea_n), n, silt * 0.6));
                    ph.n = normalize(mix(ph.n, sea_n, under));
                    ph.rough = mix(ph.rough, sea_r, under);
                }
            }
}
@if(!SURF_SPLIT || SURF_FAR2) {
            if !(surface.far.x < 1.5) {
                // Дальняя земля вдали: тот же рисунок, что у рельефа с фото, но по средним
                // цветам слоёв — фото на таком расстоянии всё равно сливается в один тон.
                ph = far_plain(wp, n, base_a, base_b, mean);
                rock_fill = far_rock_k;
            }
}
@if(!SURF_SPLIT || SURF_FAR1 || SURF_FAR2) {
            if surface.far.x > 0.5 {
                // Горы: альпийские луга выше леса, серая скала, снег, бор вдали. Вблизи — фото снега и
                // сланца (слои snow, alprock в surface_layers.rs), вдали — их средний цвет.
@if(!SURF_SPLIT || SURF_FAR1) {
                if surface.far.x < 1.5 {
@if(SURF_SCREEN) {
                    // Шаг точки по земле — из сжатого: до гор он не нужен, а занимал бы шесть регистров, пока
                    // смешиваются скала и дорога. Шероховатость не больше единицы, так что добавка — ноль, но
                    // компилятор этого не знает и держать прежний шаг не станет.
                    ground_steps(u32(ph.rough) >> 1u);
}
                    let big = alpine_big(wp, n);
                    var snow_s = vec2<u32>(0u);
                    var slate_s = vec2<u32>(0u);
                    var rough_s = vec2<u32>(0u);
                    if wp.y > min(SNOW_MIN_Y, SLATE_MIN_Y) {
                        let photos = read_ground(peak_plan(wp), wp, n, relief);
                        snow_s = photos.snow;
                        slate_s = photos.slate;
                        rough_s = photos.rough;
                    }
                    far_alpine(&ph, wp, n, far_cover().x, snow_s, slate_s, rough_s, big);
                }
}
@if(!SURF_SPLIT || SURF_FAR2) {
                if !(surface.far.x < 1.5) {
                    let none = vec2<u32>(0u);
                    far_alpine(&ph, wp, n, far_cover().x, none, none, none, alpine_big(wp, n));
                }
}
            }
}
            color = ph.albedo;
        }
}
@if(!SURF_SPLIT || SURF_PHOTO) {
        if kind != 19 {
            // Смешанная кладка (opus mixtum): камень, а через каждые 1,6 м — пояс плинфы.
            // Край пояса сглажен на ширину пикселя: жёсткий step вдали «дёргался» лесенкой.
            let mixed = kind == 15;
            var belt = 0.0;
            if mixed {
                let yb = wp.y / 1.6;
                let edge = abs(fract(yb - 0.135 + 0.5) - 0.5);
                let aa = max((abs(wp_dx.y) + abs(wp_dy.y)) / 1.6, 0.001);
                belt = (1.0 - smoothstep(0.135 - aa, 0.135 + aa, edge)) * (1.0 - smoothstep(0.65, 0.75, n.y));
            }
            ph = read_wall(inv_top, inv_side, wp, n, relief, mixed, belt, base_a);
            // Средний цвет того слоя, что виден: сверху — верхнего, на стенах — бокового.
            let m = select(mix(surfaces[sidx].photo_mean_b.rgb, mean, smoothstep(0.3, 0.9, n.y)), mean, mixed);
            color = retint(ph.albedo, m, base_a, tint);
            if !mixed {
                if abs(surfaces[sidx].photo.x - 11.0) < 0.5 && n.y > 0.7 {
                    // Плиты мостовой: на фото швы в волосок и все плиты одного тона — издали
                    // площадь читалась ровным песком. Сетка та же, что на фото (6×6 плит,
                    // нечётные ряды сдвинуты на полплиты): в швах земля, у каждой плиты свой
                    // тон, края затёрты темнее середины.
                    // Края плит чуть гуляют: по линейке сетка читалась кафелем.
                    let fuv = vec2<f32>(wp.x, -wp.z) * inv_top * 6.0 + (vec2<f32>(fbm(wp.xz * 0.9, 0.9), fbm(wp.zx * 0.9 + vec2<f32>(4.7, 1.3), 0.9)) - 0.5) * 0.05;
                    let row = floor(fuv.y);
                    let fx = fuv.x + 0.5 * (row - 2.0 * floor(row * 0.5));
                    let fc = vec2<f32>(fract(fx), fract(fuv.y));
                    let e = min(min(fc.x, 1.0 - fc.x), min(fc.y, 1.0 - fc.y));
                    let aa = fwidth(fuv.x) + fwidth(fuv.y);
                    let keep = 1.0 - smoothstep(0.25, 0.7, aa);
                    let id = hash21(vec2<f32>(floor(fx), row));
                    let joint = (1.0 - smoothstep(0.01, 0.035 + aa, e)) * keep;
                    let worn = fbm(wp.xz * 1.7, 1.7);
                    color *= mix(1.0, mix(0.8, 1.12, id), 1.0 - smoothstep(0.6, 1.5, aa)) * mix(vec3<f32>(1.03, 1.0, 0.95), vec3<f32>(0.95, 0.99, 1.05), fract(id * 7.31));
                    color *= 1.0 - 0.13 * (1.0 - smoothstep(0.0, 0.22, e + (worn - 0.5) * 0.2)) * keep;
                    let dirt = vec3<f32>(0.1, 0.085, 0.06) * (0.7 + 0.6 * worn);
                    let weed = smoothstep(0.62, 0.8, fbm(wp.xz * 0.35 + vec2<f32>(3.3, 8.1), 0.35)) * moss_amount;
                    color = mix(color, mix(dirt, vec3<f32>(0.1, 0.13, 0.05), weed), joint * mix(0.45, 0.85, smoothstep(0.3, 0.7, fbm(wp.xz * 0.6 + vec2<f32>(1.9, 6.4), 0.6))));
                    ph.rough = mix(ph.rough, 0.95, joint);
                }
            }
        }
        if kind == 31 {
            // Полотно навеса: сшито из полос с узкого стана (~0,55 м), у каждой полосы свой тон,
            // по шву — рубец потемнее; сверху выгорело, пятна и потёки от дождей, снизу по
            // краю — копоть и пыль. Ровная светлая простыня читалась пластиком.
            let along = select(wp.x, wp.z, abs(n.x) > 0.7);
            let bolt = along / 0.55 + (fbm(vec2<f32>(along * 0.3, wp.y), 0.55) - 0.5) * 0.08;
            let bid = hash21(vec2<f32>(floor(bolt), 7.3));
            let fb = fract(bolt);
            let seam = (1.0 - smoothstep(0.0, 0.018, min(fb, 1.0 - fb))) * (1.0 - smoothstep(0.3, 0.8, fwidth(bolt) * 20.0));
            color *= mix(vec3<f32>(0.95, 0.95, 0.96), vec3<f32>(1.04, 1.02, 0.97), bid) * (1.0 - 0.3 * seam);
            let stain = smoothstep(0.5, 0.78, fbm(wp.xz * 1.6 + vec2<f32>(wp.y * 0.7, 3.1), 1.6));
            let tide = smoothstep(0.02, 0.0, abs(fbm(wp.xz * 1.6 + vec2<f32>(wp.y * 0.7, 3.1), 1.6) - 0.52));
            color = mix(color, color * vec3<f32>(0.72, 0.66, 0.56), stain * 0.6);
            color *= 1.0 - tide * 0.18;
            color = mix(color, color * vec3<f32>(1.08, 1.06, 1.02), clamp(n.y, 0.0, 1.0) * fbm(wp.xz * 0.8, 0.8) * 0.5);
            let grime_c = smoothstep(0.55, 0.85, fbm(vec2<f32>(along * 2.0, wp.y * 6.0), 3.5));
            color *= 1.0 - grime_c * 0.25 * (1.0 - clamp(n.y, 0.0, 1.0));
            // Изнанка навеса освещена только небом (голубой окружающий свет) — а настоящий лён
            // снизу светится тёплым, просвечивая на солнце. Тёплая поправка на нижних гранях.
            color *= mix(vec3<f32>(1.0), vec3<f32>(1.25, 1.08, 0.82), smoothstep(0.2, 0.8, -n.y));
        }
@if(!SURF_SPLIT || SURF_POT)
        if kind == 32 {
            // Гончарная посуда (амфоры, пифосы, кувшины): гладкая оранжевая «пластмасса» была
            // пустышкой. У настоящей — следы гончарного круга (частые кольца вдоль профиля, по v
            // развёртки тела вращения), облака обжига — серые и бурые пятна, у каждого сосуда
            // свой тон глины (светлая палевая или красная), вкрапления шамота и извести.
            var cuv = vec2<f32>(0.0);
            @if(VERTEX_UVS_A) {
                cuv = in.uv;
            }
            let rv = cuv.y / 0.012 + (fbm(vec2<f32>(cuv.x * 2.0, cuv.y * 14.0), 5.3) - 0.5) * 0.9;
            let rfade = 1.0 - smoothstep(0.25, 0.7, fwidth(rv));
            let ring = sin(rv * 6.2832) * 0.6 + sin(rv * 2.1 + 1.3) * 0.4;
            let gv = wp_dx * dpdx(cuv.y) + wp_dy * dpdy(cuv.y);
            if dot(gv, gv) > 1e-14 {
                ph.n = normalize(ph.n + normalize(gv) * ring * 0.09 * rfade);
            }
            color *= 1.0 + ring * 0.03 * rfade;
            // Тон глины плавно меняется по сосуду: ячейки Вороного давали угловатые грани-пятна,
            // и пифос казался гранёным.
            let tone = smoothstep(0.3, 0.7, fbm(vec2<f32>(wp.x + wp.y * 0.3, wp.z - wp.y * 0.2) * 0.9 + vec2<f32>(3.1, 0.4), 0.9));
            color *= mix(vec3<f32>(1.12, 1.06, 0.95), vec3<f32>(0.88, 0.78, 0.74), tone);
            let cloud = smoothstep(0.5, 0.78, fbm(vec2<f32>(wp.x + wp.y * 0.7, wp.z - wp.y * 0.6) * 3.0 + vec2<f32>(tone * 7.0, 1.7), 3.0));
            color = mix(color, color * vec3<f32>(0.6, 0.57, 0.56), cloud * 0.55);
            let sp = voronoi(vec2<f32>(wp.x + wp.y * 0.8, wp.z + wp.y * 0.5) * 70.0);
            let near = 1.0 - smoothstep(2.0, 6.0, length(to_cam));
            let dot_k = (1.0 - smoothstep(0.03, 0.09, sp.x)) * near;
            color = mix(color, vec3<f32>(0.62, 0.56, 0.46), dot_k * step(0.88, sp.z) * 0.7);
            color = mix(color, color * 0.45, dot_k * step(sp.z, 0.08) * 0.6);
            ph.rough = max(ph.rough, 0.82);
        }
        if kind == 34 {
            // Тканый шерстяной ковёр (килим): фото переплетения давало ровную рыжую «кирпичную»
            // клетку. Здесь по фото переплетения тканый узор VI века: каймы из тёмной, кремовой
            // и синей полос с охристым зигзагом, в красном поле — ряды ромбов с синим контуром
            // и охристой серединой. Края узора ступенчатые (по нитям утка, 12 мм). Поле у
            // каждого ковра своё: красное, синее или бурое.
            let vert = abs(n.y) < 0.7;
            let along_k = select(wp.x, wp.z, abs(n.x) > 0.7);
            let kp = select(vec2<f32>(wp.x, wp.z), vec2<f32>(along_k, wp.y), vert);
            let kq = (floor(kp / 0.012) + 0.5) * 0.012;
            let kid = hash21(floor(wp.xz / 2.3) + vec2<f32>(5.1, 2.7));
            let indigo = vec3<f32>(0.022, 0.032, 0.07);
            let ochre = vec3<f32>(0.36, 0.2, 0.045);
            let cream = vec3<f32>(0.5, 0.44, 0.33);
            let brown = vec3<f32>(0.028, 0.019, 0.013);
            var field = base_a;
            var line_c = indigo;
            if kid > 0.72 {
                field = vec3<f32>(0.03, 0.045, 0.09);
                line_c = vec3<f32>(0.2, 0.025, 0.015);
            } else if kid > 0.5 {
                field = vec3<f32>(0.13, 0.06, 0.025);
            }
            let period = 1.2;
            let vp = fract(kq.y / period) * period;
            let bd = min(vp, period - vp);
            var pat = field;
            if bd < 0.04 {
                pat = brown;
            } else if bd < 0.065 {
                pat = cream;
            } else if bd < 0.165 {
                pat = line_c;
                let zig = abs(fract(kq.x / 0.11) - 0.5) * 0.11;
                if abs((bd - 0.115) - (zig - 0.0275) * 1.3) < 0.011 {
                    pat = ochre;
                }
            } else if bd < 0.19 {
                pat = cream;
            } else {
                let fy = (vp - 0.19) / 0.41;
                let dq = abs(fract(kq.x / 0.41) - 0.5) + abs(fract(fy) - 0.5);
                if dq < 0.11 {
                    pat = ochre;
                } else if dq < 0.17 {
                    pat = field;
                } else if dq < 0.25 {
                    pat = line_c;
                } else if dq < 0.29 {
                    pat = cream;
                }
            }
            // Вдали узор сливается в средний тон (без ряби).
            let kaa = fwidth(kp.x) + fwidth(kp.y);
            let avg = field * 0.62 + line_c * 0.18 + cream * 0.1 + ochre * 0.1;
            pat = mix(pat, avg, smoothstep(0.006, 0.03, kaa));
            let weave = clamp(dot(ph.albedo, vec3<f32>(0.333)) / max(dot(mean, vec3<f32>(0.333)), 0.01), 0.55, 1.45);
            // Шерсть пушится и выгорает пятнами, по краям темнее от пыли.
            color = pat * weave * (0.88 + 0.24 * fbm(wp.xz * 3.1 + wp.y * 1.7, 3.1));
            ph.rough = max(ph.rough, 0.9);
        }
}
        // Крупные пятна выцветания и потемнения — ломают повтор тайла.
        let macro_v = fbm(wp.xz * 0.07 + wp.y * 0.05, 0.07) - 0.5;
        color *= 1.0 + macro_v * variation * 1.2;
        rough = clamp(mix(rough, ph.rough, 0.85), 0.05, 1.0);
        N = ph.n;
        if kind == 19 {
            // Земля и трава матовые: против солнца блик на мелких нормалях давал белёсую рябь
            // с чёрными точками.
            rough = max(rough, 0.93);
            matte = true;
            N = normalize(mix(n, N, 0.6));
        }

        // Мох у земли и на верхних гранях, грязь и подтёки снизу.
        let up = clamp(n.y, 0.0, 1.0);
        if moss_amount > 0.0 {
            let large = fbm(wp.xz * 0.15 + wp.y * 0.05, 0.15);
            let moss = smoothstep(0.62, 0.82, large + up * 0.3 - clamp(wp.y - 1.0, 0.0, 6.0) * 0.08) * moss_amount;
            if moss > 0.0 {
                color = mix(color, vec3<f32>(0.10, 0.14, 0.05) * (0.8 + 0.4 * fbm(wp.xz * 3.0, 3.0)), moss);
            }
        }
        if grime_amount > 0.0 {
            // Земля — на уровне города (0) или, в порту под обрывом, на уровне берега.
            let floor_y = select(0.0, SEA_Y + 1.4, wp.y < -12.0);
            var ground = 0.0;
            if wp.y - floor_y < 1.4 {
                ground = 1.0 - smoothstep(0.0, 1.4, wp.y - floor_y + fbm(wp.xz * 0.8 + wp.zx, 0.8) * 0.6);
            }
            var streaks = 0.0;
            if up < 1.0 {
                streaks = smoothstep(0.45, 0.85, fbm(vec2<f32>(wp.x + wp.z, wp.y * 0.08) * 1.7, 0.55)) * (1.0 - up);
            }
            color *= 1.0 - (ground * 0.35 + streaks * 0.2) * grime_amount;
        }
    }
}
@if(!SURF_SPLIT || SURF_PROC) {
    if !uv_kind && !photo_kind {
        let s = triplanar(kind, wp, n);
        var tone = s.tone;
        color = base_a * (1.0 + (tone - 0.5) * variation * 2.0);
        // Лёгкий тёплый/холодный оттенок у разных камней.
        color *= mix(vec3<f32>(1.04, 1.0, 0.95), vec3<f32>(0.95, 0.98, 1.05), fract(s.id * 7.31));
        if kind == 1 {
            color = mix(base_a * (0.9 + 0.2 * s.id), base_b * 1.6, step(0.62, tone));
        }
        if kind == 4 {
            color = mix(base_a, base_b, tone);
            color *= 0.8 + 0.4 * s.id;
        }
        if kind == 10 {
            color = mix(base_a, base_b, tone) * (0.7 + 0.5 * (1.0 - s.joint));
            // Листья огородных растений из Blender (tools/models/blender_crops.py) несут в UV
            // метку: u = 20 + поперёк листа (жилка на 0,5), v = от черешка к кончику; у перьев
            // лука u = 24 + …. По ней — средняя жилка, боковые жилки ёлочкой, светлый черешок,
            // край темнее; у лука — белый ложный стебель внизу и продольные жилки.
            var luv = vec2<f32>(0.0);
            @if(VERTEX_UVS_A) {
                luv = in.uv;
            }
            if luv.x >= 19.99 && luv.x < 25.01 {
                let leek = luv.x >= 23.99;
                let lu = fract(luv.x);
                let lv = clamp(luv.y, 0.0, 1.0);
                let d = abs(lu - 0.5);
                var c = mix(base_a, base_b, 0.35 + 0.3 * fbm(wp.xz * 9.0 + wp.y * 5.0, 9.0));
                let laa = fwidth(lu) + fwidth(lv);
                let lk = 1.0 - smoothstep(0.08, 0.3, laa);
                if leek {
                    let streak = 0.5 + 0.5 * sin(lu * 90.0);
                    c *= 0.9 + 0.12 * streak * lk;
                    // Белый стебель и светлая зелень у основания пера.
                    c = mix(c, vec3<f32>(0.42, 0.45, 0.33), (1.0 - smoothstep(0.0, 0.28, lv)) * 0.75);
                } else {
                    let rib = 1.0 - smoothstep(0.012, 0.04 + laa, d);
                    let lat = abs(fract(lv * 7.0 - d * 4.5) - 0.5);
                    let vein = (1.0 - smoothstep(0.02, 0.07 + laa * 2.0, lat)) * smoothstep(0.03, 0.08, d) * (1.0 - smoothstep(0.38, 0.5, d));
                    c = mix(c, c * vec3<f32>(1.35, 1.38, 1.05) + vec3<f32>(0.02, 0.025, 0.01), (rib * 0.85 + vein * 0.35) * lk);
                    // Черешок и основание светлее и желтее, край листа темнее, между жилками — бугорки.
                    c = mix(c, c * vec3<f32>(1.3, 1.3, 0.85), (1.0 - smoothstep(0.05, 0.35, lv)) * 0.6);
                    c *= 1.0 - 0.25 * smoothstep(0.3, 0.5, d);
                    c *= 0.92 + 0.16 * fbm(vec2<f32>(lu * 18.0, lv * 22.0), 20.0);
                }
                color = c;
                rough = select(0.55, 0.45, leek);
            }
        }
        if kind == 15 && s.id > 1.5 {
            // Пояс плинфы.
            color = vec3<f32>(0.42, 0.17, 0.09) * (0.8 + 0.5 * fract(s.id * 3.7));
        }
        if kind == 16 {
            color = mix(base_a * (0.95 + 0.1 * fbm(wp.xz * 2.0, 2.0)), base_b, s.tone);
        }
        if kind == 17 {
            // Смальта и камешки: у каждого свой оттенок.
            let jit = 0.85 + 0.3 * fract(s.id * 5.1);
            if s.tone > 0.875 {
                color = vec3<f32>(0.05, 0.045, 0.045) * jit;
            } else if s.tone > 0.625 {
                color = vec3<f32>(0.11, 0.14, 0.17) * jit;
            } else if s.tone > 0.375 {
                color = base_b * jit;
            } else if s.tone > 0.125 {
                color = vec3<f32>(0.5, 0.3, 0.1) * jit;
            } else {
                color = base_a * (0.9 + 0.15 * fract(s.id * 3.3));
            }
        }
        if kind == 18 {
            color = mix(base_a, base_a * 0.75, s.tone) * (1.0 + (fract(s.id) - 0.5) * 0.15);
            color = mix(color, base_b, clamp(s.id - 1.0, 0.0, 1.0) * 0.8);
        }
        if kind == 19 {
            // Трава на пологом, камень на крутом.
            let slope = 1.0 - clamp(n.y, 0.0, 1.0);
            let dry = vec3<f32>(0.45, 0.40, 0.22);
            let green = base_a;
            let soil = vec3<f32>(0.33, 0.27, 0.19);
            var c = mix(green, dry, smoothstep(0.3, 0.7, s.tone));
            c = mix(c, soil, smoothstep(0.55, 0.85, fract(s.id * 1.0)) * 0.6);
            c *= 0.85 + 0.3 * fbm(wp.xz * 0.9, 0.9);
            let rock = base_b * (0.8 + 0.4 * fbm(wp.xz * 0.5 + wp.y, 0.5));
            color = mix(c, rock, smoothstep(0.35, 0.6, slope + (fbm(wp.xz * 0.08, 0.08) - 0.5) * 0.3));
            // Галька у воды.
            color = mix(color, vec3<f32>(0.55, 0.52, 0.46), (1.0 - smoothstep(SEA_Y + 0.4, SEA_Y + 1.7, wp.y)) * 0.7);
        }
        if kind == 17 {
            color *= 1.0 - s.joint * 0.45;
        } else {
            color = mix(color, base_b, s.joint * 0.9);
        }
        rough = clamp(rough + s.joint * 0.15 + (tone - 0.5) * 0.15, 0.05, 1.0);
        N = perturb(N, s.grad, bump);

        // Мох в швах и на верхних гранях, грязь и сырость у земли.
        let up = clamp(n.y, 0.0, 1.0);
        let large = fbm(wp.xz * 0.15 + wp.y * 0.05, 0.15);
        let moss = smoothstep(0.55, 0.75, large + up * 0.35 + s.joint * 0.25 - clamp(wp.y - 1.5, 0.0, 6.0) * 0.06) * moss_amount;
        color = mix(color, vec3<f32>(0.14, 0.19, 0.07) * (0.8 + 0.4 * fbm(wp.xz * 3.0, 3.0)), moss);
        let ground = 1.0 - smoothstep(0.0, 1.6, wp.y + fbm(wp.xz * 0.8 + wp.zx, 0.8) * 0.6);
        let streaks = smoothstep(0.4, 0.8, fbm(vec2<f32>(wp.x + wp.z, wp.y * 0.08) * 1.7, 0.55)) * (1.0 - up);
        color *= 1.0 - (ground * 0.45 + streaks * 0.25) * grime_amount;
        rough = mix(rough, 0.35, ground * grime_amount * 0.5);
    }
}

    // Дождь: камень и земля темнеют и блестят, на ровном — лужи (params2.w — мокрость города,
    // color_b.w — насколько этот материал вообще мокнет; под крышей полы не мокнут).
    let wet = clamp(surfaces[sidx].params2.w, 0.0, 1.0) * surfaces[sidx].color_b.w;
    if wet > 0.002 && !water {
        let up = clamp(n.y, 0.0, 1.0);
        let flat_ground = smoothstep(0.93, 0.99, up);
        var puddle = flat_ground * smoothstep(0.35, 0.8, wet);
        if puddle > 0.0 {
            let pn = fbm(wp.xz * 0.23 + 1.7, 0.23) * 0.7 + fbm(wp.xz * 1.3, 1.3) * 0.3;
            puddle *= smoothstep(0.6, 0.67, pn + (wet - 1.0) * 0.35);
        }
        // Потёки по стенам: мокрее у швов и книзу.
        var runs = 0.0;
        if up < 1.0 {
            runs = smoothstep(0.35, 0.75, fbm(vec2<f32>(wp.x + wp.z, wp.y * 0.15) * 2.3, 1.0)) * (1.0 - up);
        }
        color *= 1.0 - wet * (0.22 + 0.18 * up + 0.12 * runs);
        color = mix(color, color * 0.6 + vec3<f32>(0.004, 0.005, 0.007), puddle);
        // Мокрый камень блестит, но не зеркалит целиком: против солнца склон и стена
        // превращались в белый лист. Земля под травой (рельеф) почти не блестит, лужи на ней редки.
        let ground19 = select(0.0, 1.0, kind == 19);
        rough = mix(rough, rough * mix(mix(0.8, 0.5, up), 0.9, ground19), wet);
        rough = mix(rough, 0.04, puddle * (1.0 - 0.8 * ground19));
        // В луже рельеф камня тонет: поверхность ровная, как зеркало.
        N = normalize(mix(N, n, puddle * 0.92 + wet * up * 0.25));
    }

    // Под водой на всё ложатся солнечные блики (дно, сваи, подводные стены).
    if !water && wp.y < SEA_Y - 0.05 {
        color *= 1.0 + caustics(wp, pom_sun, length(view.world_position.xyz - (wp + select(0.0, 1.0, rough < -1.0)))) * 1.3;
    }
    return SurfaceOut(color, rough, metallic, N, emissive, water, matte, rock_fill, ground_fill);
}

// Точка поверхности строки `sidx` целиком: основа, узор, свет.
fn shade(in: VertexOutput, is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    var res: SurfaceOut;
@if(SURF_PROBE) {
    // Замер (`MRPG_SURF_PROBE=1`): без узора поверхности, только свет.
    res = SurfaceOut(vec3<f32>(0.5), 0.8, 0.0, normalize(in.world_normal), vec3<f32>(0.0), false, false, 0.0, 0.0);
} @else {
    res = surface_body(in, pbr_input);
    // Взгляд и расстояние — заново: ноль тут всегда, но компилятор этого не знает и не держит их в регистрах,
    // пока считается узор.
    pbr_input.world_position += vec4<f32>(vec3<f32>(select(0.0, 1.0, res.rough < -1.0)), 0.0);
@if(!PREPASS_PIPELINE)
    pbr_input.V = calculate_view(pbr_input.world_position, pbr_input.is_orthographic);
}
    let wp = pbr_input.world_position.xyz;
    let water = res.water;
    let rock_fill = res.rock_fill;
    let ground_fill = res.ground_fill;
    // Контактная тень от вершин (MeshBuilder::occlude_from): пол под троном, у ножек скамей, у
    // стен. У дальней земли во втором UV — свои данные (горизонт солнца, far_terrain.rs).
    var contact = 0.0;
@if(VERTEX_UVS_B && !(SURF_SPLIT && SURF_FARX)) {
    contact = select(clamp(in.uv_b.y, 0.0, 1.0), 0.0, surface.far.x > 0.5);
}
    // Контактная тень гасит и цвет (прямой свет у ножки мебели тоже не доходит), и рассеянный.
    pbr_input.material.base_color = vec4<f32>(max(res.color * (1.0 - 0.72 * contact), vec3<f32>(0.0)), 1.0);
    pbr_input.material.perceptual_roughness = res.rough;
    pbr_input.material.metallic = res.metallic;
    if res.matte {
        pbr_input.material.reflectance = vec3<f32>(0.12);
    }
    pbr_input.N = res.N;
    // Сдвиг теней идёт по этой нормали. Единичная — та же, что в расчёте поверхности (`n`), и
    // её не нужно держать в регистрах отдельно от неединичной.
    pbr_input.world_normal = normalize(pbr_input.world_normal);
    // Отражение неба у воды — в тех же единицах, что и купол неба (без экспозиции камеры).
    pbr_input.material.emissive = vec4<f32>(res.emissive, select(1.0, 0.0, water));

    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );

    var out: FragmentOutput;
@if(PREPASS_PIPELINE) {
    out = deferred_output(in, pbr_input);
} @else {
    // Под водой свет рассеян толщей: тени на дне мягче и светлее, чем на суше (иначе тень
    // тучи лежит на мелководье чёрным пятном, особенно если смотреть сверху сквозь воду).
    let sea_fill = select(0.0, smoothstep(0.2, 1.5, SEA_Y - wp.y), !water);
@if(SCREEN_SPACE_AMBIENT_OCCLUSION && SURF_ROW_BASE) {
    // Затенение углов (SSAO) Bevy считает по цвету и шероховатости основы, а у материалов с
    // цветом в строке таблицы основа общая — белая, 1: светлое меньше темнело бы в углах.
    // Пересчёт по числам строки теми же формулами, что в `pbr_input_from_standard_material`
    // (текстур основы и затенения у таких материалов нет, surface_table.rs `base_in_row`).
    // Здесь, а не в начале: расчёт Bevy становится ненужным и выбрасывается, и четыре числа
    // затенения не занимают регистры, пока считается узор поверхности.
    var albedo = surfaces[sidx].base_color.rgb;
@if(VERTEX_COLORS && !(SURF_SPLIT && SURF_FARX)) {
    albedo *= in.color.rgb;
}
    let ssao = textureLoad(screen_space_ambient_occlusion_texture, vec2<i32>(in.position.xy - view.viewport.xy), 0i).r;
    pbr_input.diffuse_occlusion = min(vec3<f32>(1.0), ssao_multibounce(ssao, albedo));
    let NdotV = max(dot(normalize(pbr_input.world_normal), pbr_input.V), 0.0001);
    let roughness = perceptualRoughnessToRoughness(surfaces[sidx].pbr.x);
    pbr_input.specular_occlusion = saturate(pow(NdotV + ssao, exp2(-16.0 * roughness - 1.0)) - 1.0 + ssao);
}
    pbr_input.diffuse_occlusion = pbr_input.diffuse_occlusion * (1.0 + 0.8 * rock_fill + 3.0 * ground_fill + 1.3 * sea_fill) * (1.0 - 0.8 * contact);
@if(!SURF_SPLIT || SURF_FARX) {
    if surface.far.x > 0.5 {
        // На низком солнце свет неба на дальних горах слабее: теневые склоны глубже, а не
        // белёсые (на закате и днём освещённое и теневое должны различаться).
        pbr_input.diffuse_occlusion *= mix(0.85, 0.5, far_sun_low());
@if(VERTEX_UVS_A) {
        // Складки рельефа (запечены в участок, far_terrain.rs `cavity`): в кулуарах и лощинах
        // неба видно меньше, гребни открыты — так хребет читается и в тени, и вдали.
        let cav = far_cover().y * 1.25;
        pbr_input.diffuse_occlusion *= cav;
        pbr_input.material.base_color = vec4<f32>(pbr_input.material.base_color.rgb * mix(1.0, cav, 0.45), 1.0);
}
    }
}
    out.color = apply_pbr_lighting(pbr_input);
@if(!SURF_SPLIT || SURF_FARX) {
    if surface.far.x > 0.5 {
@if(VERTEX_UVS_B) {
        out.color = far_light(out.color, pbr_input.N, unpack2x16snorm(far_marks.y), wp);
}
        out.color = far_haze(out.color, wp, in.position.xy, fog, surface.far.y);
    }
}
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
}
    // Дальняя земля под землёй старой карты (ближе купола) не нужна; у листа по экрану её уже нет.
@if(!SURF_SCREEN && (!SURF_SPLIT || SURF_FARX)) {
    if surface.far.x > 0.5 && far_hidden(wp, length(view.world_position.xyz - wp), 3.0, surface.far, surface.far_rect) {
        discard;
    }
}
    return out;
}

// Числа дальней земли из карт участка (`far_unpack`): густота леса и складки рельефа; горизонт к низкому
// солнцу по обе стороны.
var<private> far_marks: vec2<u32>;

fn far_cover() -> vec2<f32> {
    return unpack2x16unorm(far_marks.x);
}

@if(VERTEX_UVS_A && VERTEX_UVS_B && (!SURF_SPLIT || SURF_FARX))
// Дальняя земля: всё, что зависит от места на участке, кроме формы, — из карт (far_terrain.rs):
// нормаль, густота леса, складки рельефа и горизонт к низкому солнцу. Второй UV — место в картах.
fn far_unpack(p: VertexOutput) -> VertexOutput {
    var o = p;
    let nxz = textureSampleLevel(far_normal, far_sampler, p.uv_b, 0.0).xy;
    let data = textureSampleLevel(far_data, far_sampler, p.uv_b, 0.0);
    o.world_normal = vec3<f32>(nxz.x, sqrt(max(1.0 - dot(nxz, nxz), 0.0)), nxz.y);
    // Доли от нуля до единицы и четверть угла — по 16 бит: в картах шаг грубее, а в регистрах, пока
    // считается земля, два числа вместо четырёх.
    far_marks = vec2<u32>(pack2x16unorm(data.xy), pack2x16snorm((data.zw * 1.1 - 0.1) * 0.25));
    return o;
}

// ---------- дальняя земля по точкам экрана (far_terrain.rs, `FarDraw`) ----------
//
// Вдали треугольник земли — одна-две точки экрана, а видеокарта считает цвет четвёрками точек на
// каждый треугольник: точка красилась по два-четыре раза. Здесь цвет считает лист во весь экран,
// раз на точку: место на земле — из глубины предпрохода, всё остальное — из карт участка.

// Где лежат участки (far_terrain.rs: `ORIGIN`, `LEAF`, `CELLS`, `TILE`, `TILES_SIDE`, `ATLAS`).
const FAR_ORIGIN: vec2<f32> = vec2<f32>(-65536.0, -57344.0);
const FAR_LEAF: f32 = 128.0;
const FAR_CELLS: f32 = 64.0;
const FAR_TILE: u32 = 65u;
const FAR_TILES_SIDE: u32 = 40u;
const FAR_ATLAS: f32 = 2600.0;
// Число клетки мира (far_terrain.rs, `cell_code`): место участка в картах, его уровень и красит ли
// он себя сам. Пустая клетка — участка тут нет.
const FAR_TILE_BITS: u32 = 11u;
const FAR_LEVEL_BITS: u32 = 4u;
const FAR_BY_MESH: u32 = 0x8000u;
const FAR_EMPTY: u32 = 0x7fffu;
// На какую долю расстояния место на земле, найденное по глубине, расходится с настоящим, — не больше.
const FAR_BLUR: f32 = 0.001;

// Луч взгляда точки на метр глубины и его сдвиг на точку экрана вправо и вниз (мир).
var<private> far_ray: vec3<f32>;
var<private> far_ray_dx: vec3<f32>;
var<private> far_ray_dy: vec3<f32>;

// Точка дальней земли в точке экрана `frag`: место в мире (w = 1) и место в картах участка. w = 0 —
// здесь не она (дом, небо, своя земля карты), или её красит другой лист (с фото или без), или сам
// участок.
@if(SURF_SCREEN)
struct FarPoint {
    world: vec4<f32>,
    uv_b: vec2<f32>,
}

@if(SURF_SCREEN)
fn far_point(frag: vec2<f32>) -> FarPoint {
    let none = FarPoint(vec4<f32>(0.0), vec2<f32>(0.0));
    let depth = textureLoad(depth_prepass_texture, vec2<i32>(frag), 0);
    if depth <= 0.0 {
        return none;
    }
    let size = view.viewport.zw;
    let ndc = (frag - view.viewport.xy) / size * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let p = view.clip_from_view;
    let ray = vec3<f32>((ndc.x + p[2][0]) / p[0][0], (ndc.y + p[2][1]) / p[1][1], -1.0);
    let ray_len = length(ray);
    // Расстояние, на котором точка нарисована, а по нему — настоящее.
    let drawn = p[3][2] / depth * ray_len;
    let start = far_start(surface.far);
    if drawn < start * 0.99999 || drawn > surface.far.y * 1.005 {
        return none;
    }
    let d = far_unsqueezed(max(drawn, start), surface.far);
    let axes = mat3x3<f32>(view.world_from_view[0].xyz, view.world_from_view[1].xyz, view.world_from_view[2].xyz);
    far_ray = axes * ray;
    far_ray_dx = axes[0] * (2.0 / (size.x * p[0][0]));
    far_ray_dy = axes[1] * (-2.0 / (size.y * p[1][1]));
    let world = view.world_position.xyz + far_ray * (d / ray_len);

    let at = world.xz - FAR_ORIGIN;
    let cell = vec2<i32>(floor(at / FAR_LEAF));
    let bytes = textureLoad(far_cells, clamp(cell, vec2<i32>(0), vec2<i32>(textureDimensions(far_cells)) - 1), 0).xy;
    let code = u32(bytes.x * 255.0 + 0.5) | (u32(bytes.y * 255.0 + 0.5) << 8u);
    let level = (code >> FAR_TILE_BITS) & ((1u << FAR_LEVEL_BITS) - 1u);
    // Ближние участки — с фото, дальние — по средним цветам (`far.z` — сколько уровней с фото).
    if code == FAR_EMPTY || (f32(level) < surface.far.z) != (surface.far.x < 1.5) {
        return none;
    }
    let side = FAR_LEAF * f32(1u << level);
    let node = fract(at / side) * FAR_CELLS;
    if (code & FAR_BY_MESH) != 0u {
        // Участок красит себя сам. У самого его края сюда могла округлиться точка соседа: её
        // красим, а если это всё же он сам — цвет тот же.
        let edge = min(node, FAR_CELLS - node) * (side / FAR_CELLS);
        if min(edge.x, edge.y) > d * FAR_BLUR {
            return none;
        }
    }
    let tile = code & ((1u << FAR_TILE_BITS) - 1u);
    let corner = vec2<f32>(vec2<u32>(tile % FAR_TILES_SIDE, tile / FAR_TILES_SIDE) * FAR_TILE);
    return FarPoint(vec4<f32>(world, 1.0), (corner + node + 0.5) / FAR_ATLAS);
}

// На сколько сдвигается место на земле, если шагнуть на точку экрана вправо и вниз (`wp_dx`,
// `wp_dy`): луч взгляда упирается в плоскость с нормалью `n` через ту же точку.
@if(SURF_SCREEN)
fn far_steps(n: vec3<f32>, to_cam: vec3<f32>) {
    // Глубина точки: лучи `far_ray_dx` и `far_ray_dy` — на метр глубины.
    let depth = dot(to_cam, view.world_from_view[2].xyz);
    // Гребень может глядеть нормалью и от камеры: наклон к лучу не меньше градуса.
    let facing = min(-dot(n, to_cam), -0.02 * length(to_cam));
    wp_dx = (far_ray_dx + to_cam * (dot(n, far_ray_dx) / facing)) * depth;
    wp_dy = (far_ray_dy + to_cam * (dot(n, far_ray_dy) / facing)) * depth;
}

// Дно, которого сквозь воду не видно: её толща по лучу взгляда гасит и самый живучий цвет (зелёный —
// на 0,15 за метр на пути от дна к глазу и сверху до дна) в три тысячи раз. Море его закроет, и
// считать его цвет незачем. Толща — не больше той, по которой гасит дно сама вода (water.wesl).
@if(!PREPASS_PIPELINE && (!SURF_SPLIT || SURF_TERRAIN || SURF_FARX))
fn drowned(wp: vec3<f32>) -> bool {
    if surface.far.w < 0.5 || wp.y > SEA_Y - 1.0 || view.world_position.y < SEA_Y + 1.0 {
        return false;
    }
    // Открытое море за картой глубин непрозрачно всё.
    if max(abs(wp.x), abs(wp.z)) > 3600.0 {
        return true;
    }
    let to_cam = view.world_position.xyz - wp;
    let v = to_cam / length(to_cam);
    // Глубже 16 м карта глубин не различает; толщу вода меряет вдоль взгляда камеры.
    let along = min(SEA_Y - wp.y, 16.0) / v.y * dot(v, view.world_from_view[2].xyz);
    return 0.15 * along * (1.0 + v.y) > 8.0;
}

// То же для всей четвёрки точек экрана сразу: шаг фактуры (`fwidth`) остальным точкам нужен и от
// соседей. Две разности: первая находит соседа рядом, вторая — по диагонали.
@if(!PREPASS_PIPELINE && !SURF_SCREEN && (!SURF_SPLIT || SURF_TERRAIN || SURF_FARX))
fn drowned_quad(wp: vec3<f32>) -> bool {
    var k = select(0.0, 1.0, drowned(wp));
    k -= abs(dpdxFine(k)) + abs(dpdyFine(k));
    k -= abs(dpdxFine(k)) + abs(dpdyFine(k));
    return k > 0.5;
}

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var vin = in;
@if(SURF_SCREEN) {
    let point = far_point(in.position.xy);
    if point.world.w == 0.0 {
        discard;
    }
    vin.world_position = point.world;
@if(VERTEX_UVS_B)
    vin.uv_b = point.uv_b;
}
@if(!PREPASS_PIPELINE && (!SURF_SPLIT || SURF_TERRAIN || SURF_FARX)) {
    var skip = false;
@if(SURF_SCREEN) {
    skip = drowned(vin.world_position.xyz);
} @else {
    skip = drowned_quad(vin.world_position.xyz);
}
    if skip {
        // Тёмное, под стать толще: соседние точки мелководья читают его чуть в стороне от себя.
        var dark: FragmentOutput;
        dark.color = vec4<f32>(fog.base_color.rgb * 0.05, 1.0);
        return dark;
    }
}
@if(VERTEX_UVS_A && !SURF_SCREEN && (!SURF_SPLIT || SURF_FARX)) {
    // Дальняя земля, ушедшая под землю старой карты (surface_vertex.wesl): её закрывает ближняя
    // земля, и считать её незачем — а с `discard` в шейдере видеокарта сначала красит, потом
    // проверяет глубину.
    if surface.far.x > 0.5 && in.uv.y < -50.0 {
        discard;
    }
}
@if(VERTEX_UVS_A && VERTEX_UVS_B && (!SURF_SPLIT || SURF_FARX)) {
    if surface.far.x > 0.5 {
        vin = far_unpack(vin);
    }
}
    init_loops();
    let tag = mesh_functions::get_tag(in.instance_index);
    var out: FragmentOutput;
@if(SURF_WAVE) {
    // Строку таблицы читаем «по волне»: берём строку первой точки волны и считаем точки с той
    // же строкой, остальные — следующим кругом. Номер строки тогда общий для всей волны, и
    // видеокарта читает параметры, как прежде из постоянного буфера материала, в скалярные
    // регистры. Волна почти всегда целиком из одного меша, то есть одной строки, и круг один;
    // все четыре точки квадрата — одного треугольника, так что производные и мипы верны.
    // Внутри круга — вся точка, со светом: тогда между кругами переносится только готовый цвет.
    loop {
        let first = subgroupBroadcastFirst(tag);
        // Вход точки «меняется» на каждом круге (строки 0xffffffff не бывает, значения те же):
        // иначе компилятор выносит из круга всё, что от строки не зависит, и держит это в
        // регистрах весь круг — у RX 580 вариант стен без второй развёртки терял третью волну.
        let never = first == 0xffffffffu;
        vin.position = select(vin.position, vec4<f32>(0.0), never);
        // w у мирового положения — ровно 1 (аффинная матрица меша, surface_vertex.wesl): так
        // компилятору не нужно держать её в регистре весь круг ради умножений в расчёте света.
        vin.world_position = vec4<f32>(select(vin.world_position.xyz, vec3<f32>(0.0), never), 1.0);
        vin.world_normal = select(vin.world_normal, vec3<f32>(0.0), never);
        far_marks = select(far_marks, vec2<u32>(0u), never);
@if(VERTEX_UVS_A) {
        vin.uv = select(vin.uv, vec2<f32>(0.0), never);
}
@if(VERTEX_UVS_B) {
        vin.uv_b = select(vin.uv_b, vec2<f32>(0.0), never);
}
@if(VERTEX_TANGENTS) {
        vin.world_tangent = select(vin.world_tangent, vec4<f32>(0.0), never);
}
@if(VERTEX_COLORS) {
        vin.color = select(vin.color, vec4<f32>(0.0), never);
}
        if first == tag {
            sidx = first;
            out = shade(vin, is_front);
            break;
        }
        // Второй выход из круга — его тоже не бывает. Без него расчёт точки лежал бы на
        // единственном пути из круга, и компилятор выносил бы в начало всё, что от круга не
        // зависит (матрицы вида, данные света, привязки текстур): они занимали бы скалярные
        // регистры весь круг, и у RX 580 на высоких самые длинные варианты стен теряли
        // четвёртую волну.
        if never {
            break;
        }
    }
} @else {
    sidx = tag;
    out = shade(vin, is_front);
}
    return out;
}
