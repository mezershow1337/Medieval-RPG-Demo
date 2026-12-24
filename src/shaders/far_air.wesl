// Воздух между глазом и тем, что стоит вдали. Дымка одна для дальней земли (surface.wesl) и моря
// (water.wesl): с разной у горизонта между ближней водой и дальней видна ровная черта.

import bevy_pbr::render::{mesh_view_bindings::lights, mesh_view_types::Fog};
@if(DISTANCE_FOG)
import bevy_pbr::render::{mesh_view_bindings::view, pbr_functions::apply_fog};

// Уровень моря (`terrain::WATER_Y`).
const SEA_Y: f32 = -26.0;
// Длина пробега света в воздухе у моря — во столько раз больше конца дымки уровня (та идёт по
// погоде): в ясный день даль прозрачна на десятки километров, в дымку и дождь горы тонут быстрее.
const HAZE_PATH: f32 = 7.0;
// На такой высоте воздух реже в e раз, м.
const HAZE_HEIGHT: f32 = 1500.0;

// Насколько солнце низко (0 — день, 1 — у горизонта; ночью — 0): закат, утро.
fn far_sun_low() -> f32 {
    if lights.n_directional_lights == 0u {
        return 0.0;
    }
    let ly = lights.directional_lights[0].direction_to_light.y;
    return (1.0 - smoothstep(0.08, 0.38, ly)) * smoothstep(-0.12, -0.02, ly);
}

// Цвет `c` точки `wp` сквозь воздух: до купола неба (`dome` — его радиус) — дымка уровня `fog`;
// дальше свет гаснет в воздухе по его плотности (у моря гуще, к вершинам реже):
// подножия гор тонут в голубоватой дымке, а снежные вершины видны чисто — как на горизонте.
fn far_haze(c: vec4<f32>, wp: vec3<f32>, frag: vec2<f32>, fog: Fog, dome: f32) -> vec4<f32> {
    var col = c;
@if(DISTANCE_FOG) {
    let cam = view.world_position.xyz;
    let v = wp - cam;
    let d = max(length(v), 0.001);
    if d <= dome {
        col = apply_fog(fog, c, wp, cam, frag);
    } else {
        // Свет дымки — как в `apply_fog`, только без тени солнца: карты теней кончаются ближе
        // купола, и читать их здесь незачем.
        var air = fog.base_color.rgb;
        for (var i = 0u; i < lights.n_directional_lights; i++) {
            let toward = max(dot(v / d, lights.directional_lights[i].direction_to_light), 0.0);
            air += lights.directional_lights[i].color.rgb * (pow(toward, fog.directional_light_exponent) * view.exposure * fog.directional_light_color.a) * fog.directional_light_color.rgb;
        }
        let near = 1.0 - clamp((fog.be.y - dome) / (fog.be.y - fog.be.x), 0.0, 1.0);
        let y0 = max(cam.y + v.y * (dome / d) - SEA_Y, 0.0);
        let y1 = max(wp.y - SEA_Y, 0.0);
        let dy = y1 - y0;
        var dens = exp(-y0 / HAZE_HEIGHT);
        if abs(dy) > 1.0 {
            dens = HAZE_HEIGHT * (exp(-y0 / HAZE_HEIGHT) - exp(-y1 / HAZE_HEIGHT)) / dy;
        }
        // Пробег света — по концу дымки уровня (она идёт по погоде).
        // На закате воздух прозрачнее белёсой дневной дымки и темнее: горы не тонут в молоке,
        // а уходят в сизую тень.
        let low = far_sun_low();
        let tau = (d - dome) * dens / (max(fog.be.y, 50.0) * HAZE_PATH) * mix(1.0, 0.5, low);
        let far = mix(air, air * vec3<f32>(0.62, 0.64, 0.82), low * 0.7);
        let a = fog.base_color.a;
        col = vec4<f32>(mix(mix(c.rgb, air, near * a), far * a, 1.0 - exp(-tau)), c.a);
    }
}
    return col;
}
