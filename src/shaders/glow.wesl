// Свечение ярких мест и перевод цвета в экранный (см. glow.rs).
//
// Кадр уменьшается ступенями (`first`, `down`), они складываются обратно (`up`), а первая ступень
// подмешивается к кадру там же, где его цвет переводится в экранный (`tone`). Чтения и веса те же,
// что у Bevy (`bloom.wesl`, `tonemapping_frag.wesl`).

import bevy_core_pipeline::{
    fullscreen_vertex_shader::FullscreenVertexOutput,
    tonemapping::{screen_space_dither, tone_mapping},
};
import bevy_render::{maths::powsafe, view::View};

// Ступени.
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

// Перевод цвета. Места 3 и 4 — таблица цветов Bevy.
struct Look {
    // Доля свечения в кадре.
    glow: f32,
    // Виньетка: как быстро темнеет к углам и насколько.
    to_corner: f32,
    dark: f32,
}

@group(0) @binding(2) var<uniform> view: View;
@group(0) @binding(5) var frame: texture_2d<f32>;
@group(0) @binding(6) var<uniform> look: Look;

/// Вес группы точек: чем она ярче, тем меньше, чтобы одна яркая точка не мерцала пятном.
fn calm(color: vec3<f32>) -> vec3<f32> {
    return color / (1.0 + dot(color, vec3<f32>(0.2126, 0.7152, 0.0722)) / 4.0);
}

/// Кадр → первая ступень: тринадцать чтений, пять групп по четыре.
@fragment
fn first(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let a = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(-2, 2)).rgb;
    let b = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(0, 2)).rgb;
    let c = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(2, 2)).rgb;
    let d = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(-2, 0)).rgb;
    let e = textureSampleLevel(image, smooth_sampler, in.uv, 0.0).rgb;
    let f = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(2, 0)).rgb;
    let g = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(-2, -2)).rgb;
    let h = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(0, -2)).rgb;
    let i = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(2, -2)).rgb;
    let j = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(-1, 1)).rgb;
    let k = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(1, 1)).rgb;
    let l = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(-1, -1)).rgb;
    let m = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(1, -1)).rgb;
    let color = calm((a + b + d + e) / 32.0) + calm((b + c + e + f) / 32.0) + calm((d + e + g + h) / 32.0) + calm((e + f + h + i) / 32.0) + calm((j + k + l + m) / 8.0);
    // Ноль размножился бы по ступеням чёрными квадратами, а бесконечность — белыми.
    return vec4<f32>(clamp(color, vec3<f32>(0.0001), vec3<f32>(3.40282347E+37)), 1.0);
}

/// Ступень → следующая, вдвое меньше.
@fragment
fn down(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let a = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(-2, 2)).rgb;
    let b = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(0, 2)).rgb;
    let c = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(2, 2)).rgb;
    let d = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(-2, 0)).rgb;
    let e = textureSampleLevel(image, smooth_sampler, in.uv, 0.0).rgb;
    let f = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(2, 0)).rgb;
    let g = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(-2, -2)).rgb;
    let h = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(0, -2)).rgb;
    let i = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(2, -2)).rgb;
    let j = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(-1, 1)).rgb;
    let k = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(1, 1)).rgb;
    let l = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(-1, -1)).rgb;
    let m = textureSampleLevel(image, smooth_sampler, in.uv, 0.0, vec2<i32>(1, -1)).rgb;
    return vec4<f32>((a + c + g + i) / 32.0 + (b + d + f + h) / 16.0 + (e + j + k + l + m) / 8.0, 1.0);
}

/// Увеличенная ступень. У Bevy это девять чтений с весами 1 2 1 по каждой оси, на соседних точках
/// ступени. Все вместе они берут одни и те же 4 × 4 точки, и четыре чтения между ними дают ту же сумму.
fn grown(uv: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(image));
    let at = uv * size - 0.5;
    let f = fract(at);
    let center = at - f + 0.5;
    let p = (center - 1.0 + (2.0 - f) / (3.0 - 2.0 * f)) / size;
    let q = (center + 1.0 + f / (1.0 + 2.0 * f)) / size;
    let wp = 0.75 - 0.5 * f;
    let wq = 0.25 + 0.5 * f;
    return (textureSampleLevel(image, smooth_sampler, p, 0.0).rgb * wp.x + textureSampleLevel(image, smooth_sampler, vec2<f32>(q.x, p.y), 0.0).rgb * wq.x) * wp.y
        + (textureSampleLevel(image, smooth_sampler, vec2<f32>(p.x, q.y), 0.0).rgb * wp.x + textureSampleLevel(image, smooth_sampler, q, 0.0).rgb * wq.x) * wq.y;
}

/// Ступень → прежняя, вдвое больше: сколько от неё взять, решает смешивание.
@fragment
fn up(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(grown(in.uv), 1.0);
}

/// Кадр со свечением и тёмными углами — в цветах экрана.
@fragment
fn tone(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    var color = mix(textureLoad(frame, vec2<i32>(in.position.xy), 0).rgb, grown(in.uv), look.glow);
    let from_center = in.uv - 0.5;
    let inside = saturate(1.0 - dot(from_center, from_center) * look.to_corner);
    color *= 1.0 - (1.0 - inside * inside * inside) * look.dark;
    color = tone_mapping(vec4<f32>(color, 1.0), view.color_grading).rgb;
    // Шум в полтона, чтобы на небе не было ступенек.
    color = powsafe(color, 1.0 / 2.2) + screen_space_dither(in.position.xy);
    return vec4<f32>(powsafe(color, 2.2), 1.0);
}
