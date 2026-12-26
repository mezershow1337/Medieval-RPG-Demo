//! Visibility Bitmask Ambient Occlusion (VBAO)
//! Paper: ttps://ar5iv.labs.arxiv.org/html/2301.11376
//!
//! Source code heavily based on XeGTAO v1.30 from Intel
//! https://github.com/GameTechDev/XeGTAO/blob/0d177ce06bfa642f64d8af4de1197ad1bcb862d4/Source/Rendering/Shaders/XeGTAO.hlsli
//!
//! Source code based on the existing XeGTAO implementation and
//! https://cdrinmatane.github.io/posts/ssaovb-code/
//!
//! Source code base on SSRT3 implementation
//! https://github.com/cdrinmatane/SSRT3

import bevy_render::{
    view::View,
    globals::Globals,
    maths::PI,
};

@group(0) @binding(0) var preprocessed_depth: texture_2d<f32>;
@group(0) @binding(1) var normals: texture_2d<f32>;
@group(0) @binding(2) var hilbert_index_lut: texture_2d<u32>;
@if(USE_R16FLOAT)
@group(0) @binding(3) var ambient_occlusion: texture_storage_2d<r16float, write>;
@else
@group(0) @binding(3) var ambient_occlusion: texture_storage_2d<r32float, write>;
@group(0) @binding(4) var depth_differences: texture_storage_2d<r32uint, write>;
@group(0) @binding(5) var<uniform> globals: Globals;
struct SsaoSettings {
    radius: f32,
    thickness: f32,
}
@group(0) @binding(6) var<uniform> settings: SsaoSettings;
@group(1) @binding(0) var point_clamp_sampler: sampler;
@group(1) @binding(1) var linear_clamp_sampler: sampler;
@group(1) @binding(2) var<uniform> view: View;

fn load_noise(pixel_coordinates: vec2<i32>) -> vec2<f32> {
    var index = textureLoad(hilbert_index_lut, pixel_coordinates % 64, 0).r;

@if(TEMPORAL_JITTER)
    index += 288u * (globals.frame_count % 64u);

    // R2 sequence - http://extremelearning.com.au/unreasonable-effectiveness-of-quasirandom-sequences
    return fract(0.5 + f32(index) * vec2<f32>(0.75487766624669276005, 0.5698402909980532659114));
}

/// Calculate differences in depth between neighbor pixels (later used by the spatial denoiser pass to preserve object edges)
fn calculate_neighboring_depth_differences(pixel_coordinates: vec2<i32>) -> f32 {
    // Sample the pixel's depth and 4 depths around it
    let uv = vec2<f32>(pixel_coordinates) / view.viewport.zw;
    let depths_upper_left = textureGather(0, preprocessed_depth, point_clamp_sampler, uv);
    let depths_bottom_right = textureGather(0, preprocessed_depth, point_clamp_sampler, uv, vec2<i32>(1i, 1i));
    let depth_center = depths_upper_left.y;
    let depth_left = depths_upper_left.x;
    let depth_top = depths_upper_left.z;
    let depth_bottom = depths_bottom_right.x;
    let depth_right = depths_bottom_right.z;

    // Medieval RPG patch: the sky has no edges to keep (its depth is zero, and so was the scale below).
    if depth_center <= 0.0 {
        textureStore(depth_differences, pixel_coordinates, vec4<u32>(0u));
        return depth_center;
    }

    // Calculate the depth differences (large differences represent object edges)
    var edge_info = vec4<f32>(depth_left, depth_right, depth_top, depth_bottom) - depth_center;
    let slope_left_right = (edge_info.y - edge_info.x) * 0.5;
    let slope_top_bottom = (edge_info.w - edge_info.z) * 0.5;
    let edge_info_slope_adjusted = edge_info + vec4<f32>(slope_left_right, -slope_left_right, slope_top_bottom, -slope_top_bottom);
    edge_info = min(abs(edge_info), abs(edge_info_slope_adjusted));
    let bias = 0.25; // Using the bias and then saturating nudges the values a bit
    let scale = depth_center * 0.011; // Weight the edges by their distance from the camera
    edge_info = saturate((1.0 + bias) - edge_info / scale); // Apply the bias and scale, and invert edge_info so that small values become large, and vice versa

    // Pack the edge info into the texture
    let edge_info_packed = vec4<u32>(pack4x8unorm(edge_info), 0u, 0u, 0u);
    textureStore(depth_differences, pixel_coordinates, edge_info_packed);

    return depth_center;
}

fn load_normal_view_space(uv_normals: vec2<f32>) -> vec3<f32> {
    var world_normal = textureSampleLevel(normals, point_clamp_sampler, uv_normals, 0.0).xyz;
    world_normal = (world_normal * 2.0) - 1.0;
    let view_from_world = mat3x3<f32>(
        view.view_from_world[0].xyz,
        view.view_from_world[1].xyz,
        view.view_from_world[2].xyz,
    );
    return view_from_world * world_normal;
}

// Medieval RPG patch: the same occlusion as in Bevy with half the arithmetic. The shader is all
// arithmetic (18 samples per pixel, two horizon angles each), and on a 1920x1080 screen it was one of
// the longest passes of the frame.
//
// - A view-space position is a ray through the pixel times the distance along the view axis
//   (`near / depth`, the projection is perspective with an infinite reversed depth), so the inverse
//   projection matrix is not needed for every sample.
// - The slice angles come from dot products with vectors found once per pixel. The view vector has
//   length one, so the back face of a sample needs no second difference vector and no `normalize`.
// - Angles are counted in units of PI from the start: they are only used as fractions of the half circle.
// - Where nothing is drawn (sky) nothing is computed.

/// Polynomial approximation of `acos(x) / PI` (`fast_acos` in bevy_render::maths).
fn fast_acos_over_pi(x: f32) -> f32 {
    let a = abs(x);
    let res = (0.5 - 0.0498419184 * a) * sqrt(saturate(1.0 - a));
    return select(1.0 - res, res, x >= 0.0);
}

/// Sectors of the slice covered by one sample, as bits. `depth` is the raw depth of the sample.
fn occluded_sectors(
    delta_position: vec3<f32>,
    depth: f32,
    view_vec: vec3<f32>,
    sampling_direction: f32,
    n: f32,
    samples_per_slice: f32,
) -> u32 {
    // The back face is `thickness` further along the view vector: `delta_position - view_vec * thickness`.
    let front_dot = dot(delta_position, view_vec);
    let back_dot = front_dot - settings.thickness;
    let front_sq = dot(delta_position, delta_position);
    let back_sq = front_sq - settings.thickness * (front_dot + back_dot);

    let front = saturate(n - sampling_direction * fast_acos_over_pi(front_dot * inverseSqrt(front_sq)));
    let back = saturate(n - sampling_direction * fast_acos_over_pi(back_dot * inverseSqrt(max(back_sq, 1e-10))));
    let min_horizon = select(front, back, sampling_direction >= 0.0);
    let max_horizon = select(back, front, sampling_direction >= 0.0);

    let start_horizon = u32(min_horizon * samples_per_slice);
    let angle_horizon = u32(ceil((max_horizon - min_horizon) * samples_per_slice));
    // Nothing is drawn at the sample: it occludes nothing.
    return select(0u, ((1u << angle_horizon) - 1u) << start_horizon, depth > 0.0);
}

@compute
@workgroup_size(8, 8, 1)
fn ssao(@builtin(global_invocation_id) global_id: vec3<u32>) {
    let slice_count = f32(constants::SLICE_COUNT);
    let samples_per_slice_side = f32(constants::SAMPLES_PER_SLICE_SIDE);

    let pixel_coordinates = vec2<i32>(global_id.xy);
    let uv = (vec2<f32>(pixel_coordinates) + 0.5) / view.viewport.zw;

    let drawn_depth = calculate_neighboring_depth_differences(pixel_coordinates);
    if drawn_depth <= 0.0 {
        textureStore(ambient_occlusion, pixel_coordinates, vec4<f32>(1.0, 0.0, 0.0, 0.0));
        return;
    }
    let pixel_depth = drawn_depth + 0.00001; // Avoid depth precision issues

    let projection = view.clip_from_view;
    let near = projection[3][2];
    // View-space ray of a point of the screen, one unit along the view axis: `uv * ray_scale + ray_offset`.
    let ray_scale = vec2<f32>(2.0, -2.0) / vec2<f32>(projection[0][0], projection[1][1]);
    let pixel_ray = uv * ray_scale + (projection[2].xy + vec2<f32>(-1.0, 1.0)) / vec2<f32>(projection[0][0], projection[1][1]);
    let pixel_distance = near / pixel_depth;
    let pixel_position = pixel_ray * pixel_distance;

    let normals_size = vec2<f32>(textureDimensions(normals));
    let uv_normals = (vec2<f32>(pixel_coordinates) + 0.5 + view.viewport.xy) / normals_size;
    let pixel_normal = load_normal_view_space(uv_normals);
    let view_vec = normalize(vec3<f32>(-pixel_ray, 1.0));

    let noise = load_noise(pixel_coordinates);
    let safe_radius = max(settings.radius, 0.0001);
    let sample_scale = 0.5 * safe_radius * projection[0][0] / pixel_distance;

    let normal_dot_view = dot(pixel_normal, view_vec);
    let normal_sq = dot(pixel_normal, pixel_normal);
    let view_cross_normal = cross(view_vec, pixel_normal).xy;

    var occluded_sample_count = 0u;
    for (var slice_t = 0.0; slice_t < slice_count; slice_t += 1.0) {
        let slice = slice_t + noise.x;
        let phi = (PI / slice_count) * slice;
        let omega = vec2<f32>(cos(phi), sin(phi));

        // direction = vec3(omega, 0), axis = cross(direction, view_vec): perpendicular to both, so
        // dot(pixel_normal, axis) = dot(direction, cross(view_vec, pixel_normal)) and
        // |axis|^2 = 1 - direction_dot_view^2.
        // The projected normal is pixel_normal - axis * normal_dot_axis.
        let direction_dot_view = dot(omega, view_vec.xy);
        let normal_dot_axis = dot(omega, view_cross_normal);
        let projected_normal_sq = normal_sq - normal_dot_axis * normal_dot_axis * (1.0 + direction_dot_view * direction_dot_view);

        let sign_norm = sign(dot(omega, pixel_normal.xy) - direction_dot_view * normal_dot_view);
        let cos_norm = saturate(normal_dot_view * inverseSqrt(max(projected_normal_sq, 1e-10)));
        let n = 0.5 - sign_norm * fast_acos_over_pi(cos_norm);

        var bitmask = 0u;

        let sample_mul = vec2<f32>(omega.x, -omega.y) * sample_scale;
        let ray_mul = sample_mul * ray_scale;
        // * view.viewport.zw gets us from [0, 1] to [0, viewport_size], which is needed for this to get the correct mip levels
        let mip_offset = log2(length(sample_mul * view.viewport.zw)) - 3.3; // https://github.com/GameTechDev/XeGTAO#memory-bandwidth-bottleneck
        for (var sample_t = 0.0; sample_t < samples_per_slice_side; sample_t += 1.0) {
            var sample_noise = (slice_t + sample_t * samples_per_slice_side) * 0.6180339887498948482;
            sample_noise = fract(noise.y + sample_noise);

            var s = (sample_t + sample_noise) / samples_per_slice_side;
            s *= s; // https://github.com/GameTechDev/XeGTAO#sample-distribution
            let sample = s * sample_mul;

            let sample_mip_level = clamp(log2(s) + mip_offset, 0.0, 5.0);
            let depth_1 = textureSampleLevel(preprocessed_depth, linear_clamp_sampler, uv + sample, sample_mip_level).r;
            let depth_2 = textureSampleLevel(preprocessed_depth, linear_clamp_sampler, uv - sample, sample_mip_level).r;
            let distance_1 = near / depth_1;
            let distance_2 = near / depth_2;

            let ray_step = s * ray_mul;
            let sample_difference_1 = vec3<f32>((pixel_ray + ray_step) * distance_1 - pixel_position, pixel_distance - distance_1);
            let sample_difference_2 = vec3<f32>((pixel_ray - ray_step) * distance_2 - pixel_position, pixel_distance - distance_2);

            bitmask |= occluded_sectors(sample_difference_1, depth_1, view_vec, -1.0, n, samples_per_slice_side * 2.0);
            bitmask |= occluded_sectors(sample_difference_2, depth_2, view_vec, 1.0, n, samples_per_slice_side * 2.0);
        }

        occluded_sample_count += countOneBits(bitmask);
    }

    var visibility = 1.0 - f32(occluded_sample_count) / (slice_count * 2.0 * samples_per_slice_side);

    visibility = clamp(visibility, 0.03, 1.0);

    textureStore(ambient_occlusion, pixel_coordinates, vec4<f32>(visibility, 0.0, 0.0, 0.0));
}
