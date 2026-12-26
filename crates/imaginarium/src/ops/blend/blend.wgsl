// An invocation owns a whole output word, as a channel depends only on the matching source and
// destination channels. An RGBA one owns a whole pixel, one word of u8, two of u16 or four of f32: its
// color depends on the alphas, and the destination's must not be overwritten first.

struct Params {
    mode: u32,             // 0=Normal,1=Add,2=Subtract,3=Multiply,4=Screen,5=Overlay
    alpha: f32,
    clamp: u32,
    _pad: u32,
    byte_len: u32,         // packed image size = width * height * bytes_per_pixel
    sample_byte_len: u32,  // bytes per channel value: 1 (u8), 2 (u16), 4 (f32)
    channel_count: u32,    // channels per pixel, four of them with an alpha
    alpha_channel: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> src: array<u32>;
@group(0) @binding(2) var<storage, read_write> dst: array<u32>;

fn blend_channel(s: f32, d: f32, mode: u32) -> f32 {
    switch mode {
        case 1u: { return s + d; }                      // Add
        case 2u: { return d - s; }                      // Subtract
        case 3u: { return s * d; }                      // Multiply
        case 4u: { return 1.0 - (1.0 - s) * (1.0 - d); } // Screen
        case 5u: {                                      // Overlay
            if d < 0.5 { return 2.0 * s * d; }
            return 1.0 - 2.0 * (1.0 - s) * (1.0 - d);
        }
        default: { return s; }                          // Normal
    }
}

// `share` of `blended` over `d`, held to the clamp.
fn mixed(blended: f32, d: f32, share: f32) -> f32 {
    return hold(blended * share + d * (1.0 - share), params.clamp, 1.0);
}

// An RGBA pixel laid over another, as `Blend::over` on the CPU.
fn over(s: vec4<f32>, d: vec4<f32>) -> vec4<f32> {
    let src_alpha = s.a * params.alpha;
    let is_opaque = d.a == 1.0;
    let covered = src_alpha + d.a * (1.0 - src_alpha);
    var share = 0.0;
    if is_opaque {
        share = src_alpha;
    } else if covered > 0.0 {
        share = src_alpha / covered;
    }
    var out = vec4<f32>(0.0, 0.0, 0.0, covered);
    if is_opaque {
        out.a = 1.0;
    }
    for (var c = 0u; c < 3u; c++) {
        var blended = blend_channel(s[c], d[c], params.mode);
        if !is_opaque && params.mode != 0u {
            blended = (1.0 - d.a) * s[c] + d.a * blended;
        }
        out[c] = mixed(blended, d[c], share);
    }
    return out;
}

fn blend_word(w: u32) {
    let sample_byte_len = params.sample_byte_len;
    let scale = full_scale(sample_byte_len);
    var out_word: u32 = 0u;
    for (var byte: u32 = 0u; byte < 4u; byte += sample_byte_len) {
        if w * 4u + byte >= params.byte_len {
            break;
        }
        let shift = byte * 8u;
        let s = unpack(src[w], shift, sample_byte_len) / scale;
        let d = unpack(dst[w], shift, sample_byte_len) / scale;
        let blended = mixed(blend_channel(s, d, params.mode), d, params.alpha) * scale;
        out_word = out_word | pack(blended, shift, sample_byte_len);
    }
    dst[w] = out_word;
}

// Four samples of `sample_byte_len` bytes are as many words.
fn blend_pixel(pixel: u32) {
    let sample_byte_len = params.sample_byte_len;
    let scale = full_scale(sample_byte_len);
    let base = pixel * sample_byte_len;
    var s: vec4<f32>;
    var d: vec4<f32>;
    for (var c = 0u; c < 4u; c++) {
        let byte = c * sample_byte_len;
        let shift = (byte % 4u) * 8u;
        s[c] = unpack(src[base + byte / 4u], shift, sample_byte_len) / scale;
        d[c] = unpack(dst[base + byte / 4u], shift, sample_byte_len) / scale;
    }
    let out = over(s, d) * scale;
    for (var word = 0u; word < sample_byte_len; word++) {
        var out_word = 0u;
        for (var byte = 0u; byte < 4u; byte += sample_byte_len) {
            let c = (word * 4u + byte) / sample_byte_len;
            out_word = out_word | pack(out[c], byte * 8u, sample_byte_len);
        }
        dst[base + word] = out_word;
    }
}

@compute @workgroup_size(256)
fn main(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
) {
    let i = linear_index(gid, groups);
    if params.channel_count == 4u {
        if i < arrayLength(&dst) / params.sample_byte_len {
            blend_pixel(i);
        }
    } else if i < arrayLength(&dst) {
        blend_word(i);
    }
}
