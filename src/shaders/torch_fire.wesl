// Огонь факела (torch.rs): пламя, ореол в воздухе, дымок, искры и тлеющие угли на голове.
// Режим — params.w; у каждого факела свой номер (MeshTag): младшие 16 бит — затравка шума,
// следующие 8 — сила огня (0..255 -> 0..2; разгорается, гаснет, сникает в дождь).
//
// Пламя смолистого факела: широкое у головы, рваные языки вверх, жёлто-белое раскалённое
// ядро, оранжевое тело, тёмно-красные закопчённые кончики; шум бежит вверх быстрее у верха.

import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_functions,
    mesh_view_bindings::globals,
};

struct TorchFire {
    // x — ночь (0..1), y — дождь (0..1), z — запас, w — режим.
    params: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> fire: TorchFire;

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(123.34, 456.21));
    q += dot(q, q + 45.32);
    return fract(q.x * q.y);
}

fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash21(i), hash21(i + vec2<f32>(1.0, 0.0)), u.x), mix(hash21(i + vec2<f32>(0.0, 1.0)), hash21(i + vec2<f32>(1.0, 1.0)), u.x), u.y);
}

fn fbm(p: vec2<f32>) -> f32 {
    var a = 0.5;
    var s = 0.0;
    var q = p;
    for (var i = 0; i < 4; i++) {
        s += vnoise(q) * a;
        q = q * 2.03 + vec2<f32>(1.7, 9.2);
        a *= 0.5;
    }
    return s / 0.9375;
}

// Цвет огня по «температуре» t (0 — остывающая копоть, 1 — белое ядро).
fn blackbody(t: f32) -> vec3<f32> {
    let c0 = vec3<f32>(0.35, 0.04, 0.01);
    let c1 = vec3<f32>(1.0, 0.22, 0.03);
    let c2 = vec3<f32>(1.0, 0.55, 0.13);
    let c3 = vec3<f32>(1.0, 0.86, 0.52);
    let c4 = vec3<f32>(1.0, 0.97, 0.86);
    if t < 0.25 {
        return mix(c0, c1, t / 0.25);
    }
    if t < 0.5 {
        return mix(c1, c2, (t - 0.25) / 0.25);
    }
    if t < 0.8 {
        return mix(c2, c3, (t - 0.5) / 0.3);
    }
    return mix(c3, c4, clamp((t - 0.8) / 0.2, 0.0, 1.0));
}

fn flame(uv: vec2<f32>, seed: f32, power: f32, t: f32) -> vec4<f32> {
    let h = uv.y;
    let x = uv.x - 0.5;
    let rain = fire.params.y;
    // Чем выше, тем быстрее и сильнее вихрит.
    let warp = vec2<f32>(
        fbm(vec2<f32>(uv.x * 2.6 + seed, h * 1.8 - t * 2.4 + seed * 0.7)) - 0.5,
        fbm(vec2<f32>(uv.x * 2.1 - seed, h * 2.2 - t * 3.1)) - 0.5,
    );
    let q = vec2<f32>(x + warp.x * (0.12 + 0.34 * h), h + warp.y * 0.16 * h);
    // Тело: широкое у головы, сужается вверх; сила огня тянет языки выше.
    let reach = clamp(0.62 + 0.38 * power - 0.15 * rain, 0.2, 1.2);
    let hh = q.y / reach;
    let width = 0.4 * pow(clamp(1.0 - hh, 0.0, 1.0), 0.75) * (0.55 + 0.45 * smoothstep(0.0, 0.14, hh));
    let body = 1.0 - smoothstep(width * 0.35, width, abs(q.x));
    // Языки: гребни шума, бегущие вверх, отрываются от тела.
    let lick = fbm(vec2<f32>(q.x * 6.0 + seed * 3.0, hh * 3.4 - t * 4.6));
    let tongues = smoothstep(0.5, 0.78, lick) * smoothstep(0.25, 0.6, hh) * (1.0 - smoothstep(0.75, 1.05, hh)) * (1.0 - smoothstep(0.05, 0.22, abs(q.x)));
    let fade = smoothstep(0.0, 0.06, h) * (1.0 - smoothstep(0.42 + 0.38 * lick, 1.0, hh));
    var d = clamp(body * fade + tongues * 0.85, 0.0, 1.0);
    // Мелкая рябь края: огонь «кипит».
    d *= 0.75 + 0.5 * fbm(vec2<f32>(q.x * 14.0 + seed, hh * 9.0 - t * 7.0));
    if d < 0.004 {
        discard;
    }
    // Ядро у самой головы — горячее всего.
    let core = (1.0 - smoothstep(0.0, width * 0.7 + 0.01, abs(q.x))) * (1.0 - smoothstep(0.0, 0.5, hh));
    let temp = clamp(d * 0.55 + core * 0.55 - hh * 0.35 + 0.1, 0.0, 1.0);
    var col = blackbody(temp);
    // Синеватая кайма у самого основания, где горит газ из смолы.
    let blue = smoothstep(0.12, 0.0, h) * smoothstep(0.08, 0.2, abs(x)) * 0.6;
    col = mix(col, vec3<f32>(0.25, 0.35, 1.0), blue * 0.35);
    let intensity = (5.5 + 3.0 * core) * power * (0.9 + 0.2 * vnoise(vec2<f32>(t * 6.0, seed)));
    return vec4<f32>(col * d * intensity, d);
}

fn halo(uv: vec2<f32>, seed: f32, power: f32, t: f32) -> vec4<f32> {
    let r = length(uv - vec2<f32>(0.5)) * 2.0;
    if r > 1.0 {
        discard;
    }
    // Свет, рассеянный в воздухе: ночью и в тумане заметнее, днём почти не виден.
    let night = fire.params.x;
    let flick = 0.85 + 0.3 * fbm(vec2<f32>(t * 5.0, seed * 7.0));
    let g = exp(-r * r * 5.0) * (1.0 - r) * (0.05 + 0.2 * night) * power * flick;
    return vec4<f32>(vec3<f32>(1.0, 0.5, 0.18) * g, g);
}

fn smoke(uv: vec2<f32>, seed: f32, power: f32, t: f32) -> vec4<f32> {
    let h = uv.y;
    let x = uv.x - 0.5;
    let rain = fire.params.y;
    // Дым раздувается кверху и рвётся на клочья.
    let n = fbm(vec2<f32>(uv.x * 2.4 + seed, h * 2.0 - t * 0.55));
    let n2 = fbm(vec2<f32>(uv.x * 5.0 - seed, h * 4.5 - t * 0.9));
    let wiggle = (n - 0.5) * 0.35 * h;
    let width = 0.08 + 0.36 * h;
    let col_mask = 1.0 - smoothstep(width * 0.3, width, abs(x - wiggle));
    let fade = smoothstep(0.0, 0.12, h) * (1.0 - smoothstep(0.45, 1.0, h));
    let dens = col_mask * fade * smoothstep(0.32, 0.75, n2 * 0.6 + n * 0.5) * (0.28 + 0.3 * rain) * clamp(power, 0.0, 1.3);
    if dens < 0.003 {
        discard;
    }
    // Внизу дым подсвечен огнём, выше — серо-бурый.
    let lit = smoothstep(0.45, 0.0, h);
    let col = mix(vec3<f32>(0.045, 0.04, 0.037), vec3<f32>(0.9, 0.4, 0.12) * (0.4 + 0.6 * fire.params.x), lit * 0.6);
    return vec4<f32>(col, dens);
}

fn ember(uv: vec2<f32>) -> vec4<f32> {
    let r = length(uv - vec2<f32>(0.5)) * 2.0;
    if r > 1.0 {
        discard;
    }
    let a = (1.0 - smoothstep(0.15, 1.0, r));
    let core = 1.0 - smoothstep(0.0, 0.35, r);
    let col = mix(vec3<f32>(1.0, 0.35, 0.06), vec3<f32>(1.0, 0.8, 0.45), core);
    return vec4<f32>(col * a * 14.0, a);
}

fn coals(uv: vec2<f32>, seed: f32, power: f32, t: f32) -> vec4<f32> {
    // Тлеющая ткань и лучина под пламенем: светящиеся трещины в угле, сильнее у верха.
    let p = vec2<f32>(uv.x * 22.0 + seed, uv.y * 7.0);
    let cell = fbm(p * 0.9 + vec2<f32>(0.0, -t * 0.15));
    let crack = 1.0 - smoothstep(0.02, 0.12, abs(cell - 0.5));
    let pulse = 0.65 + 0.35 * fbm(vec2<f32>(uv.x * 6.0 + t * 0.7, uv.y * 3.0 + seed));
    let top = smoothstep(0.1, 0.95, uv.y);
    let g = (crack * 0.9 + 0.25 * smoothstep(0.55, 0.8, fbm(p * 1.7))) * top * pulse * power;
    if g < 0.01 {
        discard;
    }
    let col = mix(vec3<f32>(0.9, 0.12, 0.01), vec3<f32>(1.0, 0.55, 0.12), crack * top);
    return vec4<f32>(col * g * 4.0, g);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    var uv = vec2<f32>(0.5);
    @if(VERTEX_UVS_A) {
        uv = in.uv;
    }
    let tag = mesh_functions::get_tag(in.instance_index);
    let seed = f32(tag & 0xFFFFu) * 0.0137;
    let power = f32((tag >> 16u) & 0xFFu) / 127.5;
    let t = globals.time + seed * 3.0;
    let mode = i32(fire.params.w + 0.5);
    if mode == 0 {
        return flame(uv, seed, power, t);
    }
    if mode == 1 {
        return halo(uv, seed, power, t);
    }
    if mode == 2 {
        return smoke(uv, seed, power, t);
    }
    if mode == 3 {
        return ember(uv);
    }
    return coals(uv, seed, power, t);
}
