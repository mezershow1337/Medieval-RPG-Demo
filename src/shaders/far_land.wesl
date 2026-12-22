// Дальняя земля (far_terrain.rs) в вершинных шейдерах поверхностей: где стоит узел участка и
// какая у него глубина. Код один для предпрохода и основного прохода: закрытое другими горами
// видеокарта отбрасывает до расчёта цвета, только если глубина в обоих одна и та же.

import bevy_pbr::render::{mesh_view_bindings::view, view_transformations::position_world_to_clip};

// Самая длинная сторона треугольника участка, клеток (far_terrain.rs, `MAX_LEG`): катет 4 клетки.
const FAR_EDGE: f32 = 5.66;

// Узел участка на своём месте.
struct FarNode {
    world: vec3<f32>,
    // Расстояние от глаза.
    d: f32,
    // Ушёл под землю старой карты.
    sunk: bool,
}

// Дальняя земля внутри старой карты (`rect`) ближе купола (`far.y`): её закрывает своя земля карты.
fn far_hidden(w: vec3<f32>, d: f32, margin: f32, far: vec4<f32>, rect: vec4<f32>) -> bool {
    return w.x > rect.x + margin && w.x < rect.y - margin && w.z > rect.z + margin && w.z < rect.w - margin && d < far.y - margin;
}

// Куда встаёт узел `p` участка с шагом сетки `cell`. `morph`: x — насколько ниже или выше сетка
// участка на уровень грубее, y — во сколько сторон участка камера делит участки.
fn far_node(p: vec3<f32>, cell: f32, morph: vec2<f32>, far: vec4<f32>, rect: vec4<f32>) -> FarNode {
    var w = p;
    let d = length(p - view.world_position.xyz);
    // Морф к сетке участка на уровень грубее (far_terrain.rs, CDLOD): к дальнему краю дальности
    // своего уровня узел встаёт на его высоту — на стыке нет щели.
    let rng = morph.y * cell * 128.0;
    w.y += morph.x * smoothstep(0.6 * rng, 0.85 * rng, d);
    // Узлы глубоко внутри карты уходят под землю, остаток у края купола режет фрагментный шейдер.
    // Запас — больше стороны треугольника: иначе склон к ушедшему узлу вышел бы за край карты.
    let sunk = far_hidden(w, d, (FAR_EDGE + 2.0) * cell + 4.0, far, rect);
    if sunk {
        w.y -= 400.0;
    } else if far_hidden(w, d, -3.0, far, rect) {
        // У самого края карты дальняя земля чуть ниже ближней: щели нет, мерцания тоже.
        w.y -= 0.3 + 0.15 * cell;
    }
    return FarNode(w, d, sunk);
}

// Место дальней земли на экране и её глубина: от far.z до бесконечности глубина ложится в слой
// перед куполом неба (порядок по дальности сохраняется, логарифмически — ближним склонам
// точнее). Меняется только глубина: место на экране и `w` настоящие, так что положение и карты
// участка видеокарта раскладывает по треугольнику точно.
fn far_clip(w: vec3<f32>, far: vec4<f32>) -> vec4<f32> {
    let clip = position_world_to_clip(w);
    let d = length(w - view.world_position.xyz);
    let s0 = far.z;
    if d <= s0 {
        return clip;
    }
    let band = far.y * 0.995 - s0;
    let xm = max((52800.0 - s0) / s0, 1.0);
    let squeezed = s0 + band * log(d / s0) / log(1.0 + xm);
    return vec4<f32>(clip.xy, clip.z * d / squeezed, clip.w);
}
