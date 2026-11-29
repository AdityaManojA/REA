// Separable Gaussian blur for effects, as two ordinary render passes (no compute):
// `fs_h` blurs the straight-alpha source along x into a premultiplied texture; `fs_v` blurs
// that along y, sampled at `offset` texels back, and finishes per `mode` into straight alpha.
// Texels outside a texture read as transparent.

struct Params {
    // Straight-alpha shadow colour.
    color: vec4<f32>,
    // Texels: output pixel p reads the blur at p - offset.
    offset: vec2<f32>,
    // Standard deviation in texels.
    sigma: f32,
    // 0 drop shadow, 1 drop shadow cut out by the mask, 2 inner shadow, 3 layer blur.
    mode: u32,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var mask: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: Params;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One triangle covering the target.
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn texel(t: texture_2d<f32>, c: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(t));
    if (any(c < vec2<i32>(0)) || any(c >= size)) {
        return vec4<f32>(0.0);
    }
    return textureLoad(t, c, 0);
}

fn premultiplied(t: texture_2d<f32>, c: vec2<i32>) -> vec4<f32> {
    let v = texel(t, c);
    return vec4<f32>(v.rgb * v.a, v.a);
}

// Bilinear read at texel-space point p (texel centres at +0.5).
fn bilinear(t: texture_2d<f32>, p: vec2<f32>) -> vec4<f32> {
    let q = p - vec2<f32>(0.5);
    let f = floor(q);
    let w = q - f;
    let c = vec2<i32>(f);
    let top = mix(texel(t, c), texel(t, c + vec2<i32>(1, 0)), w.x);
    let bottom = mix(texel(t, c + vec2<i32>(0, 1)), texel(t, c + vec2<i32>(1, 1)), w.x);
    return mix(top, bottom, w.y);
}

fn reach() -> i32 {
    return i32(ceil(3.0 * params.sigma));
}

fn weight(i: i32) -> f32 {
    let x = f32(i);
    return exp(-x * x / (2.0 * params.sigma * params.sigma));
}

@fragment
fn fs_h(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec2<i32>(floor(pos.xy));
    let r = reach();
    if (params.sigma < 0.05 || r == 0) {
        return premultiplied(src, c);
    }
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = -r; i <= r; i++) {
        let w = weight(i);
        sum += w * premultiplied(src, c + vec2<i32>(i, 0));
        total += w;
    }
    return sum / total;
}

@fragment
fn fs_v(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pos.xy - params.offset;
    let r = reach();
    var blurred: vec4<f32>;
    if (params.sigma < 0.05 || r == 0) {
        blurred = bilinear(src, p);
    } else {
        var sum = vec4<f32>(0.0);
        var total = 0.0;
        for (var i = -r; i <= r; i++) {
            let w = weight(i);
            sum += w * bilinear(src, p + vec2<f32>(0.0, f32(i)));
            total += w;
        }
        blurred = sum / total;
    }
    let m = texel(mask, vec2<i32>(floor(pos.xy))).a;
    var a: f32;
    switch params.mode {
        case 0u: { a = blurred.a; }
        case 1u: { a = blurred.a * (1.0 - m); }
        case 2u: { a = (1.0 - blurred.a) * m; }
        default: {
            if (blurred.a <= 0.0) {
                return vec4<f32>(0.0);
            }
            return vec4<f32>(clamp(blurred.rgb / blurred.a, vec3<f32>(0.0), vec3<f32>(1.0)), blurred.a);
        }
    }
    return vec4<f32>(params.color.rgb, params.color.a * clamp(a, 0.0, 1.0));
}
