// Видно ли море (см. sea_pass.rs), и копия кадра для него.

struct Look {
    // Точка экрана (x, y в −1..1, глубина, 1), умноженная на это, меньше нуля — место в ней ниже
    // гребней волн: между камерой и тем, что там нарисовано, луч проходит сквозь море.
    below: vec4<f32>,
    // Квадраты: где глубина уже не настоящая (дальше купола неба она поджата, far_land.wesl).
    // Там виден любой луч, идущий вниз.
    far: vec4<f32>,
    size: vec2<u32>,
}

@group(0) @binding(0) var<uniform> look: Look;
@group(0) @binding(1) var depth: texture_depth_2d;
// Команда рисования копии: число вершин, экземпляров и откуда начинать.
@group(0) @binding(2) var<storage, read_write> draw: array<atomic<u32>, 4>;

@compute @workgroup_size(8, 8, 1)
fn seen(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= look.size) {
        return;
    }
    let at = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(look.size) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    var d = textureLoad(depth, id.xy, 0);
    if d * d <= dot(look.far.xyz, vec3<f32>(at * at, 1.0)) {
        d = 0.0;
    }
    if dot(look.below, vec4<f32>(at, d, 1.0)) < 0.0 {
        atomicStore(&draw[0], 3u);
    }
}

@group(0) @binding(0) var scene: texture_2d<f32>;

@fragment
fn copy(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(scene, vec2<i32>(at.xy), 0);
}
