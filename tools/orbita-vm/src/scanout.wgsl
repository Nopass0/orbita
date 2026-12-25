// Guest test geometry renders only to the readback texture.
struct Vertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) rgba: vec4<f32>,
}
@vertex fn triangle(@location(0) pos: vec2<f32>, @location(1) rgba: vec4<f32>) -> Vertex {
    return Vertex(vec4(pos, 0., 1.), rgba);
}
@fragment fn color(v: Vertex) -> @location(0) vec4<f32> { return v.rgba; }
