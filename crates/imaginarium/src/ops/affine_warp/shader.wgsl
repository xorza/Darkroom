// One invocation per output pixel. Interpolate in native units. Adjacent pixels can share a word,
// so OR sub-word samples into host-cleared output.

struct Params {
    // Inverse transform: output pixel centre → input position.
    inv_matrix: mat2x2<f32>,
    inv_translation: vec2<f32>,
    input_size: vec2<u32>,
    output_size: vec2<u32>,
    channel_count: u32,
    sample_byte_len: u32,
    // 0 = Nearest, 1 = Bilinear
    filter_mode: u32,
    _pad: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> input_data: array<u32>;
@group(0) @binding(2) var<storage, read_write> output_data: array<atomic<u32>>;

fn read_elem(index: u32) -> f32 {
    let byte = index * params.sample_byte_len;
    return unpack(input_data[byte / 4u], (byte % 4u) * 8u, params.sample_byte_len);
}

fn write_elem(index: u32, value: f32) {
    let byte = index * params.sample_byte_len;
    let bits = pack(value, (byte % 4u) * 8u, params.sample_byte_len);
    if params.sample_byte_len == 4u {
        atomicStore(&output_data[byte / 4u], bits);
    } else {
        atomicOr(&output_data[byte / 4u], bits);
    }
}

// The pixel's channels in the low lanes; the rest, and any pixel outside the
// input, read as zero.
fn read_pixel(x: i32, y: i32) -> vec4<f32> {
    var color = vec4<f32>(0.0);
    if x < 0 || x >= i32(params.input_size.x) || y < 0 || y >= i32(params.input_size.y) {
        return color;
    }
    let base = (u32(y) * params.input_size.x + u32(x)) * params.channel_count;
    for (var c = 0u; c < params.channel_count; c++) {
        color[c] = read_elem(base + c);
    }
    return color;
}

// The pixel whose area holds the point.
fn sample_nearest(point: vec2<f32>) -> vec4<f32> {
    return read_pixel(i32(floor(point.x)), i32(floor(point.y)));
}

// The share of the color beside `b`, the CPU's: weighed by the alphas `a` and `b`, which `t` mixes
// to `mixed`, and `t` itself where they are equal or one weighs nothing.
fn share(a: f32, b: f32, t: f32, mixed: f32) -> f32 {
    if a != b && a >= 0.0 && b >= 0.0 && mixed > 0.0 {
        return b * t / mixed;
    }
    return t;
}

// The mix of the four pixels whose centres surround the point; of four channels, the color in the
// shares the alphas give.
fn sample_bilinear(point: vec2<f32>) -> vec4<f32> {
    let pos = point - vec2<f32>(0.5, 0.5);
    let x0 = i32(floor(pos.x));
    let y0 = i32(floor(pos.y));
    let fx = pos.x - f32(x0);
    let fy = pos.y - f32(y0);

    let c00 = read_pixel(x0, y0);
    let c10 = read_pixel(x0 + 1, y0);
    let c01 = read_pixel(x0, y0 + 1);
    let c11 = read_pixel(x0 + 1, y0 + 1);
    if params.channel_count < 4u {
        return mix(mix(c00, c10, fx), mix(c01, c11, fx), fy);
    }
    let top = mix(c00.a, c10.a, fx);
    let bottom = mix(c01.a, c11.a, fx);
    let alpha = mix(top, bottom, fy);
    let color = mix(
        mix(c00.rgb, c10.rgb, share(c00.a, c10.a, fx, top)),
        mix(c01.rgb, c11.rgb, share(c01.a, c11.a, fx, bottom)),
        share(top, bottom, fy, alpha),
    );
    return vec4<f32>(color, alpha);
}

@compute @workgroup_size(256)
fn main(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
) {
    let pixel = linear_index(gid, groups);
    if pixel >= params.output_size.x * params.output_size.y {
        return;
    }
    let out_x = pixel % params.output_size.x;
    let out_y = pixel / params.output_size.x;

    let out_pos = vec2<f32>(f32(out_x) + 0.5, f32(out_y) + 0.5);
    let src_point = params.inv_matrix * out_pos + params.inv_translation;

    var color: vec4<f32>;
    if params.filter_mode == 0u {
        color = sample_nearest(src_point);
    } else {
        color = sample_bilinear(src_point);
    }

    let base = pixel * params.channel_count;
    for (var c = 0u; c < params.channel_count; c++) {
        write_elem(base + c, color[c]);
    }
}
