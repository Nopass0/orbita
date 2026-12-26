// The first 64 scene words index per-pass tables. Each table points to
// ordered lists of 12-vec4 primitives intersecting one 8x8 tile. All offsets
// are in 32-bit words. Textures and the scanout use little-endian BGRA8.
struct Surface {
    size: vec2<u32>,
    glyph: u32,
    sprite: u32,
    clear_color: u32,
    columns: u32,
    backdrop: u32,
    tile_origin: u32,
}

@group(0) @binding(0) var<storage, read> scene: array<u32>;
@group(0) @binding(1) var<storage, read> images: array<u32>;
@group(0) @binding(2) var<storage, read_write> pixels: array<u32>;
@group(0) @binding(3) var<uniform> surface: Surface;
var<immediate> layer: u32;

fn data(i: u32, field: u32) -> vec4f {
    let b = i + field * 4u;
    return bitcast<vec4f>(vec4u(scene[b], scene[b+1u], scene[b+2u], scene[b+3u]));
}

fn decode(word: u32) -> vec4f {
    return unpack4x8unorm(word).bgra;
}

fn pack(rgb: vec3f) -> u32 {
    return pack4x8unorm(vec4f(rgb.bgr, 1.0));
}

fn premul(color: vec4f) -> vec4f {
    return vec4f(color.rgb * color.a, color.a);
}

fn over(src: vec4f, dst: vec4f) -> vec4f {
    return src + dst * (1.0 - src.a);
}

fn distance_to_rect(p: vec2f, rect: vec4f, radii: vec4f) -> f32 {
    let h = 0.5 * rect.zw;
    let v = p - (rect.xy + h);
    let pair = select(radii.xy, radii.wz, v.y > 0.0);
    let r = min(select(pair.x, pair.y, v.x > 0.0), min(h.x, h.y));
    let q = abs(v) - h + vec2f(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - r;
}

fn fill(i: u32, p: vec2f) -> vec4f {
    let a = data(i, 7u);
    let c0 = premul(data(i, 2u));
    if a.x == 0.0 { return c0; }
    let b = data(i, 8u);
    let v = p - a.yz;
    let dir = b.xy - a.yz;
    var t: f32;
    if a.x == 1.0 {
        t = max(0.0, dot(v, dir) / max(0.000001, dot(dir, dir)));
    } else {
        t = length(v / max(abs(b.xy), vec2f(0.000001)));
    }
    let c1 = premul(data(i, 3u));
    if t <= a.w { return mix(c0, c1, select(1.0, t / max(a.w, 0.000001), a.w > 0.0)); }
    return mix(c1, premul(data(i, 4u)), saturate((t - a.w) / max(b.z - a.w, 0.000001)));
}

fn erf_pair(p: vec2f) -> vec2f {
    let a = abs(p);
    let t = 1.0 + (0.278393 + (0.230389 + 0.078108 * a * a) * a) * a;
    return sign(p) * (1.0 - vec2f(1.0) / (t*t*t*t));
}

// Integrate four horizontal Gaussian slices over the curved silhouette.
fn shadow(i: u32, p: vec2f, radii: vec4f, sigma: f32) -> f32 {
    let excluded = data(i, 7u);
    var mask = 1.0;
    if excluded.z > 0.0 {
        mask = saturate(0.5 + distance_to_rect(p, excluded, data(i, 8u)));
        if mask == 0.0 { return 0.0; }
    }
    let shape = data(i, 11u);
    let h = shape.zw * 0.5;
    let q = p - shape.xy - h;
    let r = min(min(h.x, h.y), max(max(radii.x, radii.y), max(radii.z, radii.w)));
    let sample_range = clamp(vec2f(-3.0, 3.0) * sigma, vec2f(q.y - h.y), vec2f(q.y + h.y));
    let step = (sample_range.y - sample_range.x) * 0.25;
    var density = 0.0;
    for (var j = 0; j < 4; j++) {
        let y = sample_range.x + (f32(j)+0.5) * step;
        let d = min(0.0, h.y - r - abs(q.y - y));
        let edge = h.x - r + sqrt(max(0.0, r*r - d*d));
        let v = erf_pair((q.x + vec2f(-edge, edge)) * (0.70710678 / sigma));
        density += (v.y - v.x) * exp(-0.5 * y * y / (sigma*sigma));
    }
    return density * mask * step / (5.01325655 * sigma);
}

fn sprite_at(xy: vec2u) -> vec4f {
    return decode(images[surface.sprite + xy.y*2048u + xy.x]);
}

fn sprite(uv: vec2f, bounds: vec4f) -> vec4f {
    let t = uv * 2048.0 - 0.5;
    let f = fract(t);
    let q = vec4f(floor(t), floor(t) + 1.0);
    let edge = bounds * 2048.0;
    let v = vec4u(clamp(q, edge.xyxy, edge.zwzw - 1.0));
    return mix(mix(sprite_at(v.xy), sprite_at(v.zy), f.x),
               mix(sprite_at(v.xw), sprite_at(v.zw), f.x), f.y);
}

// TRANSFER_TO_HOST_3D uses top-down rows in the attached backing.
fn at(xy: vec2u) -> u32 {
    // The backdrop starts immediately after the last row. Venus uses a
    // packed width, direct VM uses an aligned buffer-to-texture pitch.
    return xy.y * (surface.backdrop / surface.size.y) + xy.x;
}

fn sample_backdrop(p: vec2i) -> vec3f {
    let xy = vec2u(clamp(p, vec2i(0), vec2i((surface.size + 7u)/8u) - 1));
    return decode(pixels[surface.backdrop + xy.y * surface.columns + xy.x]).rgb;
}

// Cubic B-spline reconstruction is continuous across 8x8 tile boundaries.
fn weights(t: f32) -> vec4f {
    let u = 1.0 - t;
    return vec4f(u*u*u, 4.0 - 6.0*t*t + 3.0*t*t*t,
                 4.0 - 6.0*u*u + 3.0*u*u*u, t*t*t) / 6.0;
}

fn glass(p: vec2f, saturation: f32) -> vec3f {
    let t = p / 8.0 - 0.5;
    let base = vec2i(floor(t)) - 1;
    let wx = weights(fract(t.x));
    let wy = weights(fract(t.y));
    var rgb = vec3f(0.0);
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            rgb += sample_backdrop(base + vec2i(x, y)) * (wx[x] * wy[y]);
        }
    }
    let l = dot(rgb, vec3f(0.2126,0.7152,0.0722));
    return saturate(mix(vec3f(l), rgb, saturation));
}

fn capture(xy: vec2u) {
    let start = xy * 8u;
    if any(start >= surface.size) { return; }
    let end = min(start + vec2u(8u), surface.size);
    var sum = vec3f(0.0);
    for (var y = start.y; y < end.y; y++) {
        for (var x = start.x; x < end.x; x++) {
            sum += decode(pixels[at(vec2u(x,y))]).rgb;
        }
    }
    let span = end - start;
    pixels[surface.backdrop + xy.y*surface.columns + xy.x] = pack(sum / f32(span.x * span.y));
}

fn shade(i: u32, xy: vec2u, p: vec2f) -> vec4f {
    let rect = data(i, 0u);
    let pos = p - rect.xy;
    if any(pos < vec2f(-0.5)) || any(pos >= rect.zw + 0.5) { return vec4f(0.0); }
    let params = data(i, 6u);
    let kind = u32(params.x);
    if kind == 6u { return decode(images[xy.y * surface.size.x + xy.x]); }
    let clip = data(i, 9u);
    if any(p < clip.xy) || any(p >= clip.zw) { return vec4f(0.0); }
    let extra = data(i, 10u);
    var mask = 1.0;
    if extra.x > 0.0 {
        mask = saturate(0.5 - distance_to_rect(p, vec4f(clip.xy, clip.zw-clip.xy), vec4f(extra.x)));
        if mask == 0.0 { return vec4f(0.0); }
    }
    let color = data(i, 2u);
    if kind == 2u || kind == 3u {
        if any(pos < vec2f(0.0)) || any(pos >= rect.zw) { return vec4f(0.0); }
        let bounds = data(i, 11u);
        let uv = mix(bounds.xy, bounds.zw, pos / rect.zw);
        if kind == 3u {
            return sprite(uv, bounds) * (color.a * mask);
        }
        let g = vec2u(clamp(uv * 2048.0, vec2f(0.0), vec2f(2047.0)));
        let byte = g.y * 2048u + g.x;
        let word = images[surface.glyph + byte / 4u];
        let alpha = f32((word >> ((byte & 3u) * 8u)) & 255u) / 255.0;
        return premul(color) * (alpha * mask);
    }
    let radii = data(i, 1u);
    if kind == 1u {
        return premul(color) * (shadow(i, p, radii, max(0.5, params.w)) * mask);
    }
    let d = distance_to_rect(p, rect, radii);
    let coverage = saturate(0.5 - d);
    if kind == 4u && params.z > 0.0 && extra.w > 0.0 {
        if layer == 0u { return vec4f(0.0); }
        // The same continuous corner and directional reflection as soft/lens.
        let source = data(i, 7u);
        let h = rect.zw * 0.5;
        let v = pos - h;
        let q = abs(v) - h + radii.xx;
        let a = max(q, vec2f(0.0));
        let product = a.x * a.y / max(0.00000001, dot(a, a));
        let bend = source.w * product;
        let dist = d - length(a) * bend * product;
        let alpha = color.a * saturate(0.5 - dist) * mask;
        if alpha <= 0.0 { return vec4f(0.0); }
        let axis = select(vec2f(0.0, 1.0), vec2f(1.0, 0.0), q.x > q.y);
        let slope = a * (1.0 + 3.0 * bend * product) - (2.0 * bend) * a.yx;
        let n = select(axis, slope / max(0.00001, length(slope)), any(a > vec2f(0.0))) * sign(v);
        let edge = saturate(1.0 + dist * extra.w);
        let curve = edge * edge;
        let shift = curve * (2.2 - 1.2 * curve) * extra.z;
        let backdrop = glass(p - n * shift, extra.y);
        let tint = mix(premul(data(i, 3u)), premul(data(i, 4u)), saturate(pos.y / rect.w));
        let dye = tint * (1.0 - 0.23 * curve * params.z);
        let rgb = dye.rgb + backdrop * (1.0 - dye.a);
        let light = dot(n, source.xy);
        let along = dot(v / h, source.xy) * 0.705;
        let spec = clamp(0.64 * light + 0.36 * along, -1.0, 1.0);
        let square = spec * spec;
        let sixth = square * square * square;
        let rim = saturate(1.35 + dist * params.y);
        let offset = curve - (0.49 + 0.10 * spec + 0.08 * source.z);
        let band = max(0.0, 1.0 - 10.5 * offset * offset);
        let focus = data(i, 8u).y * square * band * band;
        let shine = min(0.96, params.z * data(i, 8u).x * (1.0 + 0.32 * source.z) *
            (rim * (0.062 + 0.29 * square + 0.71 * sixth)
             + curve * (0.009 + 0.056 * square + 0.035 * spec) + focus));
        let contrast = 1.0 + 3.1 * (1.0 - tint.a) * dot(rgb, vec3f(0.2126, 0.7152, 0.0722));
        let shade = params.z * contrast * (0.087 * curve * (1.0 - curve) + 0.076 * rim * (1.0 - square));
        let light_color = vec3f(0.958 - 0.042 * spec, 0.985, 0.974 + 0.026 * spec);
        let lit = rgb * ((1.0 - shine) * (1.0 - shade)) + light_color * shine;
        return vec4f(lit, 1.0) * alpha;
    }
    if coverage == 0.0 { return vec4f(0.0); }
    if kind == 4u {
        if layer == 0u { return vec4f(0.0); }
        return vec4f(glass(p, extra.y), 1.0) * (color.a * coverage * mask);
    }
    if kind == 5u {
        var h = xy.x * 1664525u + xy.y * 1013904223u;
        h = (h ^ (h >> 16u)) * 2246822519u;
        let n = f32(h >> 16u) / 65535.0 - 0.5;
        return vec4f(vec3f(select(0.0,1.0,n>0.0)), 1.0) * (abs(n)*params.z*0.9*coverage*mask);
    }
    if extra.w > 0.0 {
        let inner = distance_to_rect(p - vec2f(0.0,extra.w), rect, radii);
        return premul(color) * (coverage * mask * saturate(0.5 + inner));
    }
    let paint = fill(i, p) * coverage;
    if params.y > 0.0 {
        let edge = coverage - saturate(0.5 - d - params.y);
        return over(premul(data(i, 5u)) * edge, paint) * mask;
    }
    return paint * mask;
}

@compute @workgroup_size(8,8)
fn compose(@builtin(global_invocation_id) id: vec3u, @builtin(workgroup_id) group: vec3u,
           @builtin(num_workgroups) groups: vec3u) {
    let origin = vec2u(surface.tile_origin & 65535u, surface.tile_origin >> 16u);
    if layer == 0xffffffffu { capture(id.xy + origin); return; }
    let xy = id.xy + origin * 8u;
    if any(xy >= surface.size) { return; }
    let tile = group.y * groups.x + group.x;
    let entries = scene[scene[layer] + tile];
    if entries == 0u && layer > 0u { return; }
    var color = decode(surface.clear_color);
    if layer > 0u { color = decode(pixels[at(xy)]); }
    if entries != 0u {
        let point = vec2f(xy) + 0.5;
        let count = scene[entries];
        for (var n = 0u; n < count; n++) {
            color = over(shade(scene[entries+1u+n],xy,point),color);
        }
    }
    pixels[at(xy)] = pack(color.rgb);
}
