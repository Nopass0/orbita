struct Region {
    surface: vec2<u32>,
    origin: vec2<u32>,
    extent: vec2<u32>,
    padding: vec2<u32>,
}

@group(0) @binding(0) var<storage, read> background: array<u32>;
@group(0) @binding(1) var<storage, read> foreground: array<u32>;
@group(0) @binding(2) var<storage, read_write> result: array<u32>;
@group(0) @binding(3) var<uniform> region: Region;

fn unpack(pixel: u32) -> vec4<u32> {
    return (vec4<u32>(pixel) >> vec4<u32>(0, 8, 16, 24)) & vec4<u32>(255);
}

@compute @workgroup_size(8, 8)
fn compose(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= region.extent) { return; }
    let point = region.origin + id.xy;
    let i = point.y * region.surface.x + point.x;
    let src = foreground[i];
    let top = unpack(src);
    if top.a == 255u {
        result[i] = src;
        return;
    }
    let dst = background[i];
    let base = unpack(dst);
    if top.a == 0u {
        result[i] = select(dst, 0u, base.a == 0u);
        return;
    }
    // Straight RGBA inputs: weight the destination by its own opacity.
    // Keep the denominator in units of 1 / 65025 until the final rounding.
    let a = top.a * 255u;
    let b = base.a * (255u - top.a);
    let total = a + b;
    let rgb = (top.rgb * a + base.rgb * b + vec3<u32>(total / 2u)) / total;
    let alpha = (total + 127u) / 255u;
    result[i] = rgb.r | (rgb.g << 8u) | (rgb.b << 16u) | (alpha << 24u);
}
