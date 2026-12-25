// Everything below is in logical pixels except the one-to-one text mask.
// A single oversized triangle covers only the physical caption strip.
struct State {
    frame: vec4<f32>,   // physical width, header, scale factor, button width
    flags: vec4<f32>,   // focused, maximized, guest presented, status dot x
    hover: vec4<f32>,
    press: vec4<f32>,
}
struct Point {
    @builtin(position) clip: vec4<f32>,
    @location(0) pixel: vec2<f32>,
}
@group(0) @binding(0) var<uniform> bar: State;
@group(0) @binding(1) var labels: texture_2d<f32>;

@vertex fn strip(@builtin(vertex_index) i: u32) -> Point {
    let t = array(vec2(0., 0.), vec2(2., 0.), vec2(0., 2.))[i];
    return Point(vec4(t.x * 2. - 1., 1. - t.y * 2., 0., 1.), t * bar.frame.xy);
}

fn coverage(distance: f32) -> f32 {
    return clamp(.5 - distance * bar.frame.z, 0., 1.);
}

fn box_distance(p: vec2<f32>, half: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - half + radius;
    return length(max(q, vec2(0.))) + min(max(q.x, q.y), 0.) - radius;
}

// The same tilted orbit as the native taskbar icon, rendered analytically.
fn mark(bg: vec3<f32>, p: vec2<f32>) -> vec3<f32> {
    let badge = coverage(length(p) - 9.);
    let tint = mix(vec3(.34, .68, 1.), vec3(.24, .32, .91), clamp(.5 + (p.y - .30 * p.x) / 19., 0., 1.));
    let d = vec2(.866 * p.x - .5 * p.y, .5 * p.x + .866 * p.y);
    let ring = abs(length(d * vec2(.53, 1.)) - 3.28) - .50;
    let solid = min(ring, length(p) - 2.2);
    return mix(bg, mix(tint, vec3(1.), coverage(solid)), badge);
}

fn icon(button: u32, pos: vec2<f32>) -> f32 {
    let p = pos / (1. - .12 * bar.press[button]);
    let line = .60;
    if button == 0u {
        return coverage(box_distance(p, vec2(5.25, .68), .58));
    }
    if button == 1u {
        if bar.flags.y > .5 {
            let front = box_distance(p - vec2(-1.2, 1.2), vec2(4.1), 1.25);
            let back = box_distance(p - vec2(1.2, -1.2), vec2(4.1), 1.25);
            return coverage(min(abs(front), max(abs(back), 1.35 - front)) - line);
        }
        return coverage(abs(box_distance(p, vec2(4.8), 1.45)) - line);
    }
    let cross = vec2(p.x + p.y, p.y - p.x) * .70710678;
    return coverage(min(box_distance(cross, vec2(6.65, .68), .67),
                        box_distance(cross.yx, vec2(6.65, .68), .67)));
}

fn caption(pixel: vec2<f32>) -> vec3<f32> {
    let focus = bar.flags.x;
    let scale = bar.frame.z;
    let p = vec2(pixel.x, pixel.y - .5 * bar.frame.y) / scale;
    let y = pixel.y / bar.frame.y;
    let background = mix(vec3(.105, .122, .157), vec3(.078, .090, .121), y);
    var color = background;
    let start = bar.frame.x - 3. * bar.frame.w;
    if pixel.x >= start {
        let button = min(2u, u32((pixel.x - start) / bar.frame.w));
        let center = start + (f32(button) + .5) * bar.frame.w;
        let q = vec2((pixel.x - center) / scale, p.y);
        let extent = vec2(.5 * bar.frame.w / scale - 2., 13.) * (1. - .06 * bar.press[button]);
        let surround = coverage(box_distance(q, extent, 7.));
        let neutral = mix(vec3(.226, .25, .297), vec3(.29, .31, .36), bar.press[button]);
        let danger = mix(vec3(.827, .184, .253), vec3(.68, .118, .173), bar.press[button]);
        let emphasis = max(bar.hover[button], bar.press[button]);
        color = mix(color, select(neutral, danger, button == 2u), emphasis * surround);
        let ink = mix(vec3(.815, .841, .886), vec3(1.), emphasis);
        color = mix(color, ink, icon(button, q));
    } else {
        if p.x < 31. {
            color = mark(color, p - vec2(19., 0.));
        }
        if bar.flags.w > 0. {
            let dot = coverage(length(p - vec2(bar.flags.w, 0.)) - 2.65);
            let indicator = mix(vec3(1., .718, .318), vec3(.307, .82, .625), bar.flags.z);
            color = mix(color, indicator, dot);
        }
        if pixel.x < f32(textureDimensions(labels).x) {
            let ink = textureLoad(labels, vec2<i32>(pixel), 0).r;
            color = mix(color, vec3(.957, .968, 1.), ink);
        }
    }
    color = mix(background, color, .68 + .32 * focus);
    // Exactly one physical pixel even on a high-DPI display.
    return select(color, vec3(.20, .223, .267), pixel.y >= bar.frame.y - 1.);
}

@fragment fn caption_unorm(v: Point) -> @location(0) vec4<f32> {
    return vec4(caption(v.pixel), 1.);
}

@fragment fn caption_srgb(v: Point) -> @location(0) vec4<f32> {
    let c = caption(v.pixel);
    let linear = select(pow((c + .055) / 1.055, vec3(2.4)), c / 12.92, c <= vec3(.04045));
    return vec4(linear, 1.);
}
