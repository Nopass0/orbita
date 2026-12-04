// The VM provides guest BGRA through a sampled texture. Rasterize a full-screen
// triangle, then optionally draw three guest vertices into the same render target.
@group(0) @binding(0) var desktop: texture_2d<f32>;

@vertex fn screen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let xy = array(vec2(-1., -1.), vec2(3., -1.), vec2(-1., 3.));
    return vec4(xy[i], 0., 1.);
}
@fragment fn pixel(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(desktop, vec2<i32>(pos.xy), 0);
}

struct Vertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) rgba: vec4<f32>,
}
@vertex fn triangle(@location(0) pos: vec2<f32>, @location(1) rgba: vec4<f32>) -> Vertex {
    return Vertex(vec4(pos, 0., 1.), rgba);
}
@fragment fn color(v: Vertex) -> @location(0) vec4<f32> { return v.rgba; }
