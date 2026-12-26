// Море. Вершины сетки вокруг камеры сдвигают волны Герстнера (та же формула на процессоре —
// `water.rs`, по ней качаются поплавок и пловец). Во фрагменте:
// * нормаль: крупные волны (из вершин) + мелкие волны и рябь, которые вдали гаснут;
// * преломление: дно и сваи видны сквозь воду со сдвигом по нормали (копия кадра после
//   непрозрачного прохода — «пропускание» Bevy), свет в толще гаснет по Бугеру — Ламберту:
//   красный уходит первым, вода у берега бирюзовая, в глубине тёмно-зелёная;
// * отражение: город, стены и корабли — трассировкой по экрану (глубина из предпрохода),
//   где луч ушёл за кадр — небо с облаками той же формулой, что купол (картой, water_sky.wesl);
// * солнечная и лунная дорожки (GGX с шероховатостью, растущей вдаль);
// * пена у берега (по глубине) и на гребнях крутых волн, рассеяние в гребнях на просвет;
// * снизу, из-под воды: окно Снелла (небо и берег сквозь поверхность) и полное внутреннее
//   отражение за ним.
// Глубина и укрытость (бухта, мелководье) — из карты `water_map` (её строит water.rs).

import bevy_pbr::render::{
    mesh_functions,
    pbr_fragment::pbr_input_from_standard_material,
    mesh_view_bindings::{globals, view},
    forward_io::{Vertex, VertexOutput, FragmentOutput, decompress_vertex},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    view_transformations::{depth_ndc_to_view_z, position_world_to_view, position_world_to_clip},
};
import medieval_rpg::shaders::far_land::{far_clip, far_squeezed, far_start};
import medieval_rpg::shaders::far_air::far_haze;
import medieval_rpg::shaders::sky_common::{SkyParams, sky_radiance, mountain_map_uv, dome_uv, vnoise, fbm3};
@if(DISTANCE_FOG)
import bevy_pbr::render::mesh_view_bindings::fog;
@if(DISTANCE_FOG)
import bevy_pbr::render::pbr_types::STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT;
@if(DEPTH_PREPASS)
import bevy_pbr::prepass::utils::prepass_depth;
@if(DEPTH_PREPASS)
import bevy_pbr::render::mesh_view_bindings::depth_prepass_texture;
@if(VIEW_TRANSMISSION_TEXTURE)
import bevy_pbr::render::mesh_view_bindings::{view_transmission_texture, view_transmission_sampler};

struct Water {
    sky: SkyParams,
    // Цвет рассеяния в толще (линейный), w — множитель поглощения.
    deep: vec4<f32>,
    // Цвет мелководья (без пропускания), w — сила пены.
    shallow: vec4<f32>,
    // x — сила солнечного блика, y — масштаб мелких волн, z — 1, если есть глубина из
    // предпрохода, w — 1 на простом качестве воды.
    params: vec4<f32>,
    // x — высота волн (ветер), y — уровень моря, z — 1: трассировка отражений по экрану,
    // w — запас.
    waves: vec4<f32>,
    // x — 1, когда есть дальняя земля, y — радиус купола неба (см. far_squash).
    far: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> water: Water;
// r — глубина/16 м, g — сила волн (мелководье, бухта), b — близость берега.
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var water_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var water_map_sampler: sampler;
// Карта объёмных облаков (cloud_map.wesl) — та же, что читает купол неба.
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var cloud_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104)
var cloud_map_sampler: sampler;
// Как в sky.wesl: origin.xyz — откуда снята карта, w — готова ли; drift.xy — снос ветром ко
// времени wind.z, wind.xy — ветер.
struct CloudDome {
    origin: vec4<f32>,
    drift: vec4<f32>,
    wind: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(105)
var<uniform> cloud_dome: CloudDome;
// Панорама дальних гор (mountain_map.wesl); готова ли она — cloud_dome.drift.z.
@group(constants::MATERIAL_BIND_GROUP) @binding(106)
var mountain_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(107)
var mountain_map_sampler: sampler;
// Небо без объёмных облаков и гор (water_sky.wesl), круг «рыбий глаз», как у карты облаков.
@group(constants::MATERIAL_BIND_GROUP) @binding(108)
var water_sky: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(109)
var water_sky_sampler: sampler;

// Как в sky.wesl: сколько ветер унёс облака к этому кадру.
fn cloud_drift() -> vec3<f32> {
    let dt = globals.time - cloud_dome.wind.z;
    let d = cloud_dome.drift.xy + cloud_dome.wind.xy * select(dt, dt + 3600.0, dt < -1800.0);
    return vec3<f32>(d.x, 0.0, d.y);
}

// Облака из карты там, куда попал луч `r` из точки `wp`.
fn cloud_tap(wp: vec3<f32>, r: vec3<f32>) -> vec4<f32> {
    let pc = wp + r * ((1500.0 - wp.y) / max(r.y, 0.03)) + cloud_drift();
    return textureSampleLevel(cloud_map, cloud_map_sampler, dome_uv(normalize(pc - cloud_dome.origin.xyz)), 0.0);
}

// Вдали в точку экрана помещаются сотни волн, и каждая повёрнута по-своему: в точке отражается не
// одно место неба, а столб — от горизонта и высоко вверх. С одним местом облака лежали на дальнем
// море чёткими пятнами, как масло. x — на сколько луч выше отражения в гладкой воде, y — сдвиг
// вбок, z — доля.
const SPREAD = array<vec3<f32>, 5>(
    vec3<f32>(0.05, 0.03, 0.18),
    vec3<f32>(0.13, -0.05, 0.27),
    vec3<f32>(0.24, 0.08, 0.25),
    vec3<f32>(0.41, -0.12, 0.18),
    vec3<f32>(0.66, 0.16, 0.12),
);

// Небо в отражении — как на куполе: днём кучевые из карты облаков, поверх них горы. `mirror` — луч,
// отражённый гладкой водой, `rough` — насколько волны вдали разводят от него лучи (`SPREAD`),
// `far_k` — вода вдали (0..1).
fn reflected_sky(wp: vec3<f32>, r: vec3<f32>, s: SkyParams, mirror: vec3<f32>, rough: f32, far_k: f32) -> vec3<f32> {
    let vol_k = clamp(s.sun.w, 0.0, 1.0) * (1.0 - clamp(s.extra.x, 0.0, 1.0)) * cloud_dome.origin.w;
    // Переливы неба, ореол солнца, пелена и перистые облака — готовой картой. Формула здесь же, в
    // каждой точке воды, занимала почти половину её работы и столько регистров, что видеокарта
    // бралась за меньшее число точек сразу.
    var col = textureSampleLevel(water_sky, water_sky_sampler, dome_uv(r), 0.0).rgb;
    if vol_k > 0.001 && r.y > 0.004 {
        var c = vec4<f32>(0.0);
        if far_k < 0.999 {
            c = cloud_tap(wp, r) * (1.0 - far_k);
        }
        if far_k > 0.001 {
            for (var i = 0; i < 5; i++) {
                let q = SPREAD[i];
                c += cloud_tap(wp, normalize(vec3<f32>(mirror.x - mirror.z * q.y, mirror.y + q.x * rough, mirror.z + mirror.x * q.y))) * (q.z * far_k);
            }
        }
        col = col * (1.0 - c.a * vol_k) + c.rgb * 3.0 * vol_k;
    }
    if r.y >= 0.0 && cloud_dome.drift.z > 0.5 {
        let muv = mountain_map_uv(r);
        if muv.z > 0.5 {
            // К краям сектора панорамы отражение гор гаснет: обрыв сектора ложился на воду
            // ровной вертикальной границей (слева — тёмное отражение, справа — небо).
            let fade = 1.0 - smoothstep(0.7, 1.0, abs(muv.x - 0.5) * 2.0);
            let m = textureSampleLevel(mountain_map, mountain_map_sampler, muv.xy, 0.0) * fade;
            col = col * (1.0 - m.a) + m.rgb * 2.0;
        }
    }
    return col;
}

const MAP_HALF: f32 = 900.0;
const N_WAVES: u32 = 6u;
// Волны Герстнера: xy — направление, z — длина волны, м, w — высота (амплитуда), м.
// Те же числа — `WAVES` в water.rs.
const WAVES = array<vec4<f32>, 6>(
    vec4<f32>(0.28, 0.96, 31.0, 0.17),
    vec4<f32>(-0.34, 0.94, 17.5, 0.10),
    vec4<f32>(0.71, 0.70, 10.2, 0.06),
    vec4<f32>(-0.80, 0.60, 6.1, 0.035),
    vec4<f32>(0.10, -0.99, 3.7, 0.02),
    vec4<f32>(0.93, 0.37, 2.3, 0.012),
);
// Крутизна гребней (0 — синусоида, 1 — острые гребни).
const STEEP: f32 = 0.62;

// Карта глубин: сама карта — в середине (доля INNER_FRAC), море за её краем до OUTER_HALF —
// по краям, грубее (water.rs `map_unwarp` — обратное).
const OUTER_HALF: f32 = 3600.0;
const INNER_FRAC: f32 = 0.72;
fn map_warp(x: vec2<f32>) -> vec2<f32> {
    let a = abs(x);
    let w_in = a / MAP_HALF * INNER_FRAC;
    let w_out = INNER_FRAC + (1.0 - INNER_FRAC) * min((a - vec2<f32>(MAP_HALF)) / (OUTER_HALF - MAP_HALF), vec2<f32>(1.0));
    return sign(x) * select(w_out, w_in, a <= vec2<f32>(MAP_HALF));
}

fn map_at(xz: vec2<f32>) -> vec4<f32> {
    let uv = map_warp(xz) * 0.5 + vec2<f32>(0.5);
    let m = textureSampleLevel(water_map, water_map_sampler, uv, 0.0);
    // За краем карты глубин — открытое море (глубоко, полные волны, берег далеко): иначе
    // край карты растягивался бы на всё дальнее море мелководьем, сквозь которое видно дно.
    let out = max(abs(xz) - vec2<f32>(OUTER_HALF - 150.0), vec2<f32>(0.0));
    return mix(m, vec4<f32>(1.0, 1.0, 0.0, 1.0), smoothstep(0.0, 140.0, max(out.x, out.y)));
}

struct Gerstner {
    offset: vec3<f32>,
    normal: vec3<f32>,
    // Сжатие поверхности на гребне (больше — острее гребень, там пена).
    crest: f32,
}

// Сдвиг точки поверхности волнами. `fade_dist` — расстояние до камеры: волны, которые сетка
// там уже не передаёт (короче 5–9 шагов сетки), плавно гасим.
fn gerstner(p: vec2<f32>, t: f32, amp: f32, fade_dist: f32) -> Gerstner {
    var g: Gerstner;
    g.offset = vec3<f32>(0.0);
    g.normal = vec3<f32>(0.0, 1.0, 0.0);
    g.crest = 0.0;
    // Дальше сетка не передаёт и самую длинную волну.
    if fade_dist > WAVES[0].z * 9.0 {
        return g;
    }
    var nx = 0.0;
    var nz = 0.0;
    var ny = 0.0;
    var jac = 0.0;
    for (var i = 0u; i < N_WAVES; i++) {
        let w = WAVES[i];
        let d = normalize(w.xy);
        let k = 6.2831853 / w.z;
        let c = sqrt(9.81 / k);
        let fade = 1.0 - smoothstep(w.z * 5.0, w.z * 9.0, fade_dist);
        let a = w.w * amp * fade;
        let q = STEEP / (k * max(w.w, 1e-4) * f32(N_WAVES));
        let ph = k * dot(d, p) - c * k * t + f32(i) * 1.7;
        let s = sin(ph);
        let co = cos(ph);
        g.offset += vec3<f32>(d.x * q * a * co, a * s, d.y * q * a * co);
        let wa = k * a;
        nx += d.x * wa * co;
        nz += d.y * wa * co;
        ny += q * wa * s;
        jac += q * wa * s;
    }
    g.normal = normalize(vec3<f32>(-nx, 1.0 - ny, -nz));
    g.crest = jac;
    return g;
}

// Дальше купола неба дальняя земля сжимается по глубине в слой у купола (far_land.wesl) — вода
// сжимается так же, иначе дно закрывало бы море.
fn far_squash(w: vec3<f32>) -> vec4<f32> {
    if water.far.x < 0.5 {
        return position_world_to_clip(w);
    }
    return far_clip(w, water.far);
}

@vertex
fn vertex(vertex_in: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let vertex = decompress_vertex(vertex_in, vertex_in.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(vertex_in.instance_index);
    let world = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0)).xyz;
    let m = map_at(world.xz);
    let dist = length(world.xz - view.world_position.xz);
    let g = gerstner(world.xz, globals.time, water.waves.x * m.g, dist);
    let wp = world + g.offset;
    out.world_position = vec4<f32>(wp, 1.0);
    out.position = far_squash(wp);
    out.world_normal = g.normal;
@if(VERTEX_UVS_A)
    out.uv = vec2<f32>(g.crest, m.g);
@if(VERTEX_UVS_B)
    out.uv_b = world.xz;
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = vertex_in.instance_index;
    return out;
}

// Наклон поверхности от одной мелкой волны.
fn wave_grad(p: vec2<f32>, dir: vec2<f32>, len: f32, steep: f32, t: f32) -> vec2<f32> {
    let k = 6.2831853 / len;
    let c = sqrt(9.81 / k);
    let ph = k * dot(dir, p) - c * k * t;
    return dir * (steep * cos(ph));
}

fn ripples(p: vec2<f32>, t: f32) -> vec2<f32> {
    // Рябь вытянута гребнями поперёк ветра: под малым углом такие гребни растягивают отражения
    // в светлые и тёмные дорожки, а круглая «крупа» давала ровный шум.
    let w = vec2<f32>(0.6, 0.8);
    let c = vec2<f32>(0.8, -0.6);
    let q = vec2<f32>(dot(p, c), dot(p, w));
    let e = 0.15;
    let a = vec2<f32>(q.x * 0.6, q.y * 1.7) + vec2<f32>(t * 0.1, t * 0.4);
    let b = vec2<f32>(q.x * 1.5, q.y * 3.9) - vec2<f32>(t * 0.27, -t * 0.4);
    // Третья, мелкая октава: без неё вода у ног гладкая, как масло.
    let d = vec2<f32>(q.x * 3.6, q.y * 8.5) + vec2<f32>(t * 0.5, t * 0.75);
    // Октавы по одной: все девять значений шума разом занимали семьдесят регистров, и видеокарта вела вдвое
    // меньше точек воды сразу.
    let g = (ripple_slope(a, e * 0.375, e * 1.06) + ripple_slope(b, e * 0.94, e * 2.44) * 0.5 + ripple_slope(d, e * 2.25, e * 5.3) * 0.2) / e;
    return c * g.x + w * g.y;
}

// Насколько одна октава ряби выше в шаге по x и по z.
fn ripple_slope(p: vec2<f32>, x: f32, z: f32) -> vec2<f32> {
    let h = vnoise(p);
    return vec2<f32>(vnoise(p + vec2<f32>(x, 0.0)) - h, vnoise(p + vec2<f32>(0.0, z)) - h);
}

// Поглощение света в воде, 1/м (красный — сильнее всего): вода Понта зеленовато-синяя.
fn sigma() -> vec3<f32> {
    return vec3<f32>(0.34, 0.25, 0.28) * water.deep.w;
}

// Блики на дне (каустика): свет, собранный в сетку волнами наверху. 0..~1.
fn caustic(p: vec2<f32>, t: f32) -> f32 {
    let q = (p * 0.55) % vec2<f32>(6.2831853) - vec2<f32>(250.0);
    var i = q;
    var c = 1.0;
    let inten = 0.005;
    for (var n = 0; n < 4; n++) {
        let tt = t * 0.55 * (1.0 - 3.5 / f32(n + 1));
        i = q + vec2<f32>(cos(tt - i.x) + sin(tt + i.y), sin(tt - i.y) + cos(tt + i.x));
        c += 1.0 / length(vec2<f32>(q.x / (sin(i.x + tt) / inten), q.y / (cos(i.y + tt) / inten)));
    }
    c /= 4.0;
    c = 1.17 - pow(c, 1.4);
    return clamp(pow(abs(c), 8.0), 0.0, 2.0);
}

fn screen_uv(frag: vec2<f32>) -> vec2<f32> {
    return (frag - view.viewport.xy) / view.viewport.zw;
}

// Глубина сцены (вид, z < 0 перед камерой) в точке экрана.
fn scene_view_z(uv: vec2<f32>) -> f32 {
    var z = -1.0e6;
    @if(DEPTH_PREPASS) {
        let px = vec2<i32>(clamp(uv, vec2<f32>(0.0), vec2<f32>(0.9999)) * view.viewport.zw + view.viewport.xy);
        let d = textureLoad(depth_prepass_texture, px, 0);
        z = depth_ndc_to_view_z(d);
    }
    return z;
}

fn scene_color(uv: vec2<f32>) -> vec3<f32> {
    var c = vec3<f32>(0.0);
    @if(VIEW_TRANSMISSION_TEXTURE) {
        c = textureSampleLevel(view_transmission_texture, view_transmission_sampler, clamp(uv, vec2<f32>(0.001), vec2<f32>(0.999)), 0.0).rgb;
    }
    return c;
}

// Место на экране точки луча: xy — до деления, z — на что делить.
fn ray_uv(c: vec3<f32>) -> vec2<f32> {
    let ndc = c.xy / c.z;
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

// Отражение по экрану: шагаем по отражённому лучу, пока он не уйдёт за то, что нарисовано
// в кадре. Возвращает цвет и уверенность (0 — луч ушёл за кадр или в небо).
fn trace_reflection(wp: vec3<f32>, r: vec3<f32>, jitter: f32) -> vec4<f32> {
    var hit = vec4<f32>(0.0);
    @if(DEPTH_PREPASS && VIEW_TRANSMISSION_TEXTURE) {
        // Вдоль луча его место на экране (до деления) и глубина меняются по прямой: на матрицы
        // умножаем раз, а не на каждом шаге. z — расстояние вглубь экрана (w у точки в кадре).
        let c0 = position_world_to_clip(wp).xyw;
        let cr = (view.clip_from_world * vec4<f32>(r, 0.0)).xyw;
        let eye = wp - view.world_position.xyz;
        let eye2 = dot(eye, eye);
        let eye_r = 2.0 * dot(eye, r);
        var s = 0.6 + jitter * 0.6;
        var prev = 0.0;
        // Дальше 260 м отражению уже не верим (`far` ниже — ноль): туда и не шагаем.
        for (var i = 0; i < 20 && prev < 260.0; i++) {
            let clip = c0 + cr * s;
            if clip.z <= 0.0 {
                break;
            }
            let uv = ray_uv(clip);
            if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) {
                break;
            }
            let ray_z = -clip.z;
            let sz = scene_view_z(uv);
            let behind = sz - ray_z;
            // Дальняя земля сжата по глубине к куполу неба: в буфере глубины она стоит стеной
            // за морем, и луч «попадал» в неё — вдали ложилась бледная полоса. Это не отражение.
            if water.far.x > 0.5 && sqrt(eye2 + s * (eye_r + s)) * sz / min(ray_z, -0.01) > water.far.y * 0.9 {
                break;
            }
            // Луч зашёл за поверхность, но не слишком глубоко (иначе это то, что перед ним).
            if behind > 0.0 && behind < max(s - prev, 0.6) * 1.6 + 0.3 {
                // Уточняем точку пополам.
                var a = prev;
                var b = s;
                for (var j = 0; j < 4; j++) {
                    let m = (a + b) * 0.5;
                    let cm = c0 + cr * m;
                    if scene_view_z(ray_uv(cm)) + cm.z > 0.0 {
                        b = m;
                    } else {
                        a = m;
                    }
                }
                let cf = c0 + cr * b;
                let uf = ray_uv(cf);
                // Попали в дно под водой (вода в буфер глубины не пишет) — это не отражение:
                // вдали дно глубокого моря ложилось в воду бледной полосой.
                // Точка сцены — на луче из глаза через конец луча, на глубине кадра в этой точке.
                let ratio = scene_view_z(uf) / min(-cf.z, -0.01);
                if view.world_position.y + (eye.y + r.y * b) * ratio < water.waves.y - 0.5 {
                    break;
                }
                let edge = smoothstep(0.0, 0.08, min(min(uf.x, 1.0 - uf.x), min(uf.y, 1.0 - uf.y)));
                // Чем дальше ушёл луч, тем меньше доверия (и меньше разрыв с небом).
                let far = 1.0 - smoothstep(120.0, 260.0, b);
                hit = vec4<f32>(scene_color(uf), edge * far);
                break;
            }
            prev = s;
            s = s * 1.32 + 0.35;
        }
    }
    return hit;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    let wp = in.world_position.xyz;
    let t = globals.time;
    let to_cam = view.world_position - wp;
    let dist = length(to_cam);
    let v = to_cam / dist;
    let m = map_at(wp.xz);
    let depth_map = m.r * 16.0;
    let calm = m.g;
    let p = wp.xz * water.params.y;

    // Полосы порывов (вытянуты по ветру) дают тёмные и светлые дорожки на воде. Где полоса мельче
    // точки экрана, остаётся средний тон: иначе у горизонта вода рябила бы.
    let gust_at = vec2<f32>(wp.x * 0.004 + t * 0.004, wp.z * 0.022 - t * 0.002);
    let gust_px = max(fwidth(gust_at.x), fwidth(gust_at.y));
    let gust = mix(smoothstep(0.3, 0.7, fbm3(gust_at)), 0.5, smoothstep(0.4, 1.6, gust_px));

    // Камера под этой точкой поверхности: смотрим на воду снизу.
    let below = v.y < 0.0;

    // Нормаль: крупные волны — из вершин, мелкие и рябь — здесь. Вдали мелочь гаснет
    // (иначе мерцает), её заменяет шероховатость блика. Простая вода — без ряби.
    let fade_small = (1.0 - smoothstep(40.0, 220.0, dist)) * (1.0 - water.params.w);
    var g = vec2<f32>(0.0);
    // У простой воды мелочи нет вовсе (`fade_small` — ноль).
    if fade_small > 0.0 {
        // В бухте больших волн нет, зато мелкая рябь видна вся: она дробит отражение леса и неба
        // на светлые и тёмные штрихи.
        g += wave_grad(p, normalize(vec2<f32>(0.95, -0.3)), 1.45, 0.06, t) * fade_small;
        g += wave_grad(p, normalize(vec2<f32>(-0.4, 0.9)), 0.9, 0.05, t) * fade_small;
        g += wave_grad(p, normalize(vec2<f32>(0.6, -0.8)), 0.55, 0.04, t) * fade_small;
        // У самых ног рябь мельче: крупные блики вплотную выглядели масляными кольцами.
        g += ripples(p, t) * mix(0.065, 0.04, calm) * fade_small * mix(0.6, 1.0, smoothstep(2.0, 14.0, dist));
    }
    let big = normalize(in.world_normal);
    var N = normalize(vec3<f32>(big.x - g.x, big.y, big.z - g.y));

    // Пена: у берега (рваная полоса, бегущая к берегу) и на крутых гребнях.
    var crest = 0.0;
    @if(VERTEX_UVS_A) {
        crest = in.uv.x;
    }

    if below {
        // ---- Снизу, из-под воды ----
        // Снизу мелкая рябь вдвое слабее: иначе край окна Снелла рвётся на кляксы.
        let Nu = normalize(mix(big, N, 0.5));
        let n_down = -Nu;
        // Луч из воды в воздух: окно Снелла (≈ 97°), за ним — полное внутреннее отражение.
        let tr = refract(-v, n_down, 1.333);
        var col: vec3<f32>;
        // Цвет толщи снизу — как дымка под водой (swim.rs), иначе на стыке видна граница.
        let scatter = vec3<f32>(0.05, 0.22, 0.24) * (0.25 + 0.75 * smoothstep(-0.05, 0.4, water.sky.sun.y)) * (1.0 - 0.6 * clamp(water.sky.extra.x, 0.0, 1.0));
        if dot(tr, tr) < 1e-4 {
            col = scatter;
        } else {
            // Угол падения луча, идущего вверх, к нормали поверхности (вверх).
            let cos_t = max(dot(-v, Nu), 0.0);
            let fres = 0.02 + 0.98 * pow(1.0 - cos_t, 5.0);
            var s = water.sky;
            s.zenith.w = t;
            var above = sky_radiance(normalize(tr), s, t, true);
            @if(VIEW_TRANSMISSION_TEXTURE) {
                let uv = screen_uv(in.position.xy) + (tr.xz - (-v).xz) * 0.05;
                above = scene_color(uv);
            }
            col = mix(above, scatter, clamp(fres * 1.6, 0.0, 1.0));
        }
        pbr_input.material.base_color = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        pbr_input.material.reflectance = vec3<f32>(0.0);
        pbr_input.material.emissive = vec4<f32>(0.0);
        var out: FragmentOutput;
        // Освещение Bevy снизу не считаем: для изнанки (NdotV < 0) блик солнца раздувался и
        // рисовал вокруг солнца тёплый круг с резким краем. Цвет толщи и окно — всё, что видно.
        let lit = vec4<f32>(col, 1.0);
        out.color = main_pass_post_lighting_processing(pbr_input, lit);
        return out;
    }

    // ---- Сверху ----
    // Толща воды по лучу (м) до дна или сваи под этой точкой.
    var ray_len = depth_map / max(v.y, 0.08);
    var have_depth = false;
    let uv0 = screen_uv(in.position.xy);
    let water_z = position_world_to_view(wp).z;
    @if(DEPTH_PREPASS) {
        if water.params.z > 0.5 {
            let scene_z = scene_view_z(uv0);
            ray_len = max(water_z - scene_z, 0.0);
            have_depth = true;
            // За куполом неба глубина воды — по узлам сетки (`far_clip`), и посреди треугольника вода
            // выходила ближе, чем стоит: заливала низкий берег перед собой. Точно — здесь: место
            // берега в слое глубины — по тому же лучу.
            if water.far.x > 0.5 && dist > far_start(water.far) && far_squeezed(dist, water.far) > dist * scene_z / water_z + 2e-4 {
                discard;
            }
        }
    }
    // Дальше купола неба глубина дна в буфере «поджата» (far_squash, дальняя земля), и толща
    // по ней выходила почти нулевой — вода просвечивала до дна бледным песком. Там толщу
    // берём по карте глубин.
    // У самого края купола в буфере глубины ещё и обрезки дальней земли над картой, так что
    // карта глубин вступает заранее (с 0,65 радиуса) и толща — не меньше, чем по ней. Где дно
    // уже поджато, кроме карты взять толщу неоткуда, и наклон луча там настоящий, а не от 0,08.
    let to_dome = dist / max(water.far.y, 1.0);
    let sq_k = select(0.0, smoothstep(0.65, 0.8, to_dome), water.far.x > 0.5);
    let lean = mix(0.08, 0.004, smoothstep(0.9, 1.0, to_dome));
    ray_len = mix(ray_len, max(ray_len, depth_map / max(v.y, lean)), sq_k);
    // За краем карты — открытое море: дно дальней земли там ровное и поднято
    // (far_terrain.rs, `OPEN_SEA_DEPTH`), а толщу берём как в глубоком море.
    let open_o = max(abs(wp.xz) - vec2<f32>(OUTER_HALF - 150.0), vec2<f32>(0.0));
    let open_k = smoothstep(0.0, 140.0, max(open_o.x, open_o.y));
    ray_len = mix(ray_len, max(ray_len, 80.0), open_k);
    let thick = ray_len * max(v.y, 0.05);

    // Там, где пены не бывает ни при каком шуме (глубже 0,6 м, а гребень полог или дальше 400 м),
    // шум не считаем.
    var foam = 0.0;
    if thick < 0.6 || (crest > 0.145 && dist < 400.0) {
        let foam_noise = fbm3(wp.xz * 0.9 + vec2<f32>(t * 0.12, -t * 0.07));
        let foam_fine = vnoise(wp.xz * 6.0 + vec2<f32>(t * 0.3, 0.0));
        // Прибой: полосы пены бегут к берегу и рвутся на кружево.
        let shore_band = 1.0 - smoothstep(0.0, 0.45, thick + (foam_noise - 0.5) * 0.3);
        let surf = 0.5 + 0.5 * sin(thick * 10.0 - t * 1.5 + foam_noise * 5.0);
        let lace = smoothstep(0.25, 0.6, foam_fine * 0.6 + foam_noise * 0.6);
        foam = shore_band * mix(0.35, 1.0, surf) * mix(0.45, 1.0, lace);
        // Гребни: где волна сжата сильнее всего, рваными пятнами.
        let crest_foam = smoothstep(0.32, 0.62, crest + (foam_noise - 0.5) * 0.35) * smoothstep(0.35, 0.75, foam_fine + foam_noise * 0.4);
        foam = max(foam, crest_foam * 0.85 * (1.0 - smoothstep(150.0, 400.0, dist)));
        foam = clamp(foam * water.shallow.w, 0.0, 1.0);
    }
    N = normalize(mix(N, vec3<f32>(0.0, 1.0, 0.0), foam * 0.6));

    // Освещённость толщи и пены (рассеянный свет, солнце с тенями от берега и кораблей,
    // факелы): один расчёт для белой поверхности, потом домножаем на цвет.
    // Считаем сразу, как готова нормаль, — до отражений и бликов: пока Bevy считает свет, у
    // видеокарты меньше значений на руках, и шейдер укладывается в 128 регистров (на AMD это
    // две волны на блок вместо одной). Порядок расчётов на картинку не влияет.
    pbr_input.material.base_color = vec4<f32>(1.0, 1.0, 1.0, 1.0);
    pbr_input.material.perceptual_roughness = 0.9;
    pbr_input.material.reflectance = vec3<f32>(0.0);
    pbr_input.material.metallic = 0.0;
    pbr_input.material.emissive = vec4<f32>(0.0);
    pbr_input.N = normalize(mix(vec3<f32>(0.0, 1.0, 0.0), N, 0.35));
    // Толщу в тени подсвечивает рассеянный свет соседней освещённой воды, поэтому тень корабля
    // или набережной в воде мягче и светлее, чем на суше: берём свет и с тенями, и без них.
    var open_input = pbr_input;
    open_input.flags = pbr_input.flags & ~(1u << 29u);
    var light: vec3<f32>;
    var light_body: vec3<f32>;
    @if(STANDARD_MATERIAL_SPECULAR_TRANSMISSION) {
        // Полная вода пропускает свет целиком (`sky::water_base`, specular_transmission = 1).
        // Рассеянный цвет у Bevy — base × (1 − пропускание) = 0, а F0 = 0 при reflectance = 0,
        // поэтому солнце, луна и факелы дают ровно ноль и их тени ничего не меняют: свет с тенями
        // и без теней совпадает до бита. Считаем его один раз и без теней, а пропускание = 1
        // сообщаем компилятору явно: тогда он выбрасывает и расчёт этих нулей (картинка та же).
        open_input.material.specular_transmission = 1.0;
        light = apply_pbr_lighting(open_input).rgb;
        light_body = light;
    }
    @if(!STANDARD_MATERIAL_SPECULAR_TRANSMISSION) {
        light = apply_pbr_lighting(pbr_input).rgb;
        let light_open = apply_pbr_lighting(open_input).rgb;
        light_body = mix(light, light_open, 0.75);
    }

    // Френель (Шлик, n = 1.33).
    let nv = max(dot(N, v), 0.0);
    // В бухте рябь мельче точки экрана: её склоны повёрнуты к зрителю круче средней
    // поверхности, поэтому тихая вода отражает небо и лес сильнее, чем гладкое зеркало под
    // тем же углом. В открытом море (calm = 1) крупная волна уже в нормали — там по Шлику.
    var fres = mix(0.03, 0.02, calm) + 0.97 * pow(1.0 - nv, mix(3.6, 5.0, calm));
    // Вдали рябь не рисуется, но она есть: склоны мелких волн повёрнуты к зрителю, поэтому
    // настоящее море у горизонта не зеркало — оно темнее неба и отражает небо повыше.
    let far_k = smoothstep(30.0, 350.0, dist) * (1.0 - water.params.w);
    // В закрытой бухте ряби мало — вода ближе к зеркалу и отражает светлое небо у горизонта.
    // Порывы в открытом море — тёмные и светлые дорожки, но не полосы: разница в полтора раза.
    let cap = mix(mix(0.5, 0.8, gust), mix(0.23, 0.35, gust), calm);
    fres = mix(fres, min(fres, cap), far_k);

    // Отражение неба (луч не ниже горизонта — там море видит само себя).
    var r = reflect(-v, N);
    r.y = max(r.y, 0.004);
    let mirror = r;
    r.y += mix(0.2, 0.1, gust) * far_k * mix(0.35, 1.0, calm);
    r = normalize(r);
    var s = water.sky;
    s.zenith.w = t;
    var refl = reflected_sky(wp, r, s, mirror, mix(0.5, 1.0, calm), far_k);
    // Рябь смешивает в отражении синий зенит со светлым небом у горизонта: вода не синяя, а
    // серо-стальная с зеленцой.
    // Днём — сильнее: вблизи вода смотрит в синий зенит и без этого лежала синими пятнами (на
    // закате краски неба в воде не трогаем).
    // Вдали днём — к синему с зеленцой: толщи воды там не видно, и без этого море было просто серым.
    let day_k = clamp(s.sun.w, 0.0, 1.0);
    let steel = mix(vec3<f32>(0.96, 1.02, 1.0), mix(vec3<f32>(0.98, 1.03, 0.94), vec3<f32>(0.84, 1.01, 1.1), far_k), day_k);
    refl = mix(vec3<f32>(dot(refl, vec3<f32>(0.25, 0.6, 0.15))) * steel, refl, mix(0.62, 0.4, day_k));
    // Город, стены, корабли — трассировкой по кадру.
    if water.waves.z > 0.5 && water.params.w < 0.5 {
        let jitter = fract(sin(dot(in.position.xy, vec2<f32>(12.9898, 78.233))) * 43758.5453);
        let h = trace_reflection(wp, normalize(r), jitter);
        // Рябь подмешивает к отражению берега немного неба: тёмные ели не ложатся в воду
        // чёрными пятнами.
        refl = mix(refl, h.rgb, h.a * 0.85);
    }

    // Солнечная дорожка: GGX-блик, шероховатость растёт с расстоянием.
    let sun = normalize(s.sun.xyz);
    let hv = normalize(sun + v);
    let nh = max(dot(N, hv), 0.0);
    let rough = mix(0.035, 0.17, smoothstep(15.0, 500.0, dist));
    let a2 = rough * rough * rough * rough;
    let dd = nh * nh * (a2 - 1.0) + 1.0;
    let ggx = a2 / (3.14159265 * dd * dd);
    let nl = max(dot(N, sun), 0.0);
    let f_sun = 0.02 + 0.98 * pow(1.0 - max(dot(hv, v), 0.0), 5.0);
    var sun_col = mix(vec3<f32>(1.0, 0.62, 0.28), vec3<f32>(1.0, 0.95, 0.85), clamp(s.sun.w, 0.0, 1.0));
    sun_col *= smoothstep(-0.02, 0.03, sun.y) * (1.0 - 0.85 * clamp(s.extra.y, 0.0, 1.0));
    let spec = sun_col * ggx * f_sun * nl / max(4.0 * nv * nl + 0.05, 0.05) * water.params.x;
    let moon = normalize(s.moon.xyz);
    let hm = normalize(moon + v);
    let nhm = max(dot(N, hm), 0.0);
    let dm = nhm * nhm * (a2 - 1.0) + 1.0;
    let moon_k = s.moon.w * clamp(s.extra.x, 0.0, 1.0) * smoothstep(0.0, 0.08, moon.y) * (1.0 - 0.9 * clamp(s.extra.y, 0.0, 1.0));
    let spec_moon = vec3<f32>(0.55, 0.6, 0.7) * a2 / (3.14159265 * dm * dm) * f_sun * max(dot(N, moon), 0.0) / max(4.0 * nv * max(dot(N, moon), 0.0) + 0.05, 0.05) * water.params.x * 0.08 * moon_k;

    // Рассеяние на гребнях волн, просвеченных низким солнцем.
    let sss = pow(max(dot(-v, sun), 0.0), 3.0) * clamp(crest * 1.5 + 0.15, 0.0, 1.0) * smoothstep(0.0, 0.2, sun.y) * 1.6;
    let inscatter = water.deep.rgb * light_body + water.deep.rgb * sss * sun_col * 0.6;

    var col: vec3<f32>;
    var alpha = 1.0;
    var refracted = false;
    @if(VIEW_TRANSMISSION_TEXTURE) {
        refracted = true;
        // Сдвиг по нормали тем сильнее, чем толще вода (у кромки — почти без сдвига).
        let k = clamp(ray_len * 0.35, 0.0, 1.0) * 0.045 / max(1.0, dist * 0.06);
        var uv = uv0 + vec2<f32>(N.x - big.x, -(N.z - big.z)) * k * 3.0 + vec2<f32>(N.x, -N.z) * k;
        var len = ray_len;
        if have_depth {
            // Под сдвигом оказалось то, что над водой (свая, лодка) — берём без сдвига.
            let sz = scene_view_z(uv);
            if sz > water_z {
                uv = uv0;
            } else {
                len = max(water_z - sz, 0.0);
            }
            len = mix(mix(len, max(len, ray_len), sq_k), max(len, 80.0), open_k);
        }
        // Свет идёт до дна сверху и потом от дна к глазу: гаснет на обоих отрезках.
        let tr = exp(-sigma() * (len + len * max(v.y, 0.05)));
        var bottom = scene_color(uv);
        // Дно сквозь толщу размыто тем сильнее, чем толще вода: резкие края теней и швы
        // на дне не проступают квадратами. Соседей над водой (сваи, борт) не подмешиваем.
        // Где от дна доходит меньше двухтысячной света, его не видно — не размываем.
        if have_depth && max(tr.x, max(tr.y, tr.z)) > 0.0005 {
            let r = clamp(len * 0.012, 0.0, 0.03) / max(1.0, dist * 0.05);
            if r > 0.0005 {
                var sum = bottom;
                var n = 1.0;
                let offs = array<vec2<f32>, 6>(vec2(1.0, 0.0), vec2(-0.5, 0.87), vec2(-0.5, -0.87), vec2(0.5, 0.87), vec2(-1.0, 0.0), vec2(0.5, -0.87));
                for (var i = 0; i < 6; i++) {
                    let o = offs[i] * r * select(1.0, 0.5, i >= 3);
                    let q = uv + vec2<f32>(o.x, o.y * view.viewport.z / max(view.viewport.w, 1.0));
                    if scene_view_z(q) < water_z {
                        sum += scene_color(q);
                        n += 1.0;
                    }
                }
                bottom = sum / n;
            }
        }
        // Каустика на дне: точка дна по лучу, блики гаснут с глубиной и в тени туч.
        let ck_near = 1.0 - smoothstep(40.0, 120.0, dist);
        if have_depth && water.params.w < 0.5 && ck_near > 0.0 {
            let fwd = -normalize(view.world_from_view[2].xyz);
            let along = len / max(dot(-v, fwd), 0.15);
            let bp = wp - v * along;
            let d = max(water.waves.y - bp.y, 0.0);
            let sun_k = smoothstep(0.0, 0.25, water.sky.sun.y) * (1.0 - 0.8 * clamp(water.sky.extra.y, 0.0, 1.0));
            let ck = caustic(bp.xz + N.xz * 0.6, t) * exp(-d * 0.22) * smoothstep(0.05, 0.6, d) * sun_k * ck_near;
            bottom *= 1.0 + ck * 1.6;
        }
        // Мокрый камень под водой темнее сухого (иначе светлая галька светится бирюзой).
        bottom *= mix(1.0, 0.5, smoothstep(0.0, 0.25, len));
        let through = bottom * tr + inscatter * (vec3<f32>(1.0) - tr);
        col = mix(through, refl, fres) + spec + spec_moon;
    }
    if !refracted {
        // Простая вода: полупрозрачный слой поверх дна (как раньше).
        let absorb = 1.0 - exp(-thick * 0.55);
        let body = mix(water.shallow.rgb, water.deep.rgb, absorb) * light;
        col = body + refl * fres + spec + spec_moon;
        // Дно открытого моря поднято (far_terrain.rs) — его не должно быть видно.
        alpha = clamp(max(max(absorb, fres), open_k) * 0.92 + 0.08, 0.0, 1.0);
    }
    // Пена поверх всего: белая, освещённая так же, как вода.
    let foam_col = vec3<f32>(0.86, 0.88, 0.87) * light;
    col = mix(col, foam_col, foam);
    alpha = max(alpha, foam);

    var out: FragmentOutput;
    var c4 = vec4<f32>(col, alpha);
@if(DISTANCE_FOG) {
    // Воздух тот же, что у дальней земли: море тонет в нём вместе с горами, до самого горизонта.
    var f = fog;
    var dome = water.far.y;
    if water.far.x < 0.5 {
        // Дальней земли нет. Дымка над водой — по дальности видимости погоды, а не по краю
        // прорисовки: суша дальше края не рисуется и прячется в дымке, а море уходит до горизонта —
        // с общей дымкой оно за краем прорисовки было сплошной белёсой пеленой.
        dome = 1.0e9;
        if water.waves.w > fog.be.y && fog.be.y > 1.0 {
            f.be = vec3<f32>(fog.be.x * water.waves.w / fog.be.y, water.waves.w, fog.be.z);
        }
    }
    c4 = far_haze(c4, wp, in.position.xy, f, dome);
    pbr_input.material.flags = pbr_input.material.flags & ~STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT;
}
    out.color = main_pass_post_lighting_processing(pbr_input, c4);
    return out;
}
