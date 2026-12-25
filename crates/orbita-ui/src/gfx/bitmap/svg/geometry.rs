use super::{MAX_PIXELS, MAX_SIDE, Node, Options, Transform, charge, property};
use svgtypes::{
    Length, LengthUnit, PathParser, PathSegment, PointsParser, SimplePathSegment,
    SimplifyingPathParser, ViewBox,
};
use tiny_skia::{Path, PathBuilder, Rect};

fn coord(n: f64) -> Option<f32> {
    (n.is_finite() && n.abs() <= 65_536.).then_some(n as f32)
}

pub(super) fn length(input: &str, base: f32) -> Option<f32> {
    let n = input.trim().parse::<Length>().ok()?;
    let unit = match n.unit {
        LengthUnit::None | LengthUnit::Px => 1.,
        LengthUnit::Percent => base / 100.,
        LengthUnit::Em | LengthUnit::Pc => 16.,
        LengthUnit::Ex => 8.,
        LengthUnit::In => 96.,
        LengthUnit::Pt => 96. / 72.,
        LengthUnit::Cm => 96. / 2.54,
        LengthUnit::Mm => 96. / 25.4,
    };
    coord(n.number * f64::from(unit))
}

pub(super) fn transform(raw: Option<&str>) -> Option<Transform> {
    let Some(raw) = raw.filter(|s| *s != "none") else {
        return Some(Transform::identity());
    };
    if raw.len() > 1024 {
        return None;
    }
    let t = raw.parse::<svgtypes::Transform>().ok()?;
    Some(Transform::from_row(
        coord(t.a)?,
        coord(t.b)?,
        coord(t.c)?,
        coord(t.d)?,
        coord(t.e)?,
        coord(t.f)?,
    ))
}

#[derive(Clone, Copy)]
pub(super) struct Canvas {
    pub width: u32,
    pub height: u32,
    pub vw: f32,
    pub vh: f32,
    pub matrix: Transform,
}

impl Canvas {
    pub fn new(root: Node<'_, '_>, options: Options) -> Option<Self> {
        let view = root
            .attribute("viewBox")
            .or_else(|| root.attribute("viewbox"))
            .map(str::parse::<ViewBox>)
            .transpose()
            .ok()?;
        let size = |k, base| {
            property(root, k)
                .and_then(|s| length(s, base))
                .unwrap_or(base)
        };
        let (vw, vh, left, top) = if let Some(v) = view {
            (coord(v.w)?, coord(v.h)?, coord(v.x)?, coord(v.y)?)
        } else {
            (size("width", 300.), size("height", 150.), 0., 0.)
        };
        if vw <= 0. || vh <= 0. {
            return None;
        }
        let (width, height) = options.size.unwrap_or_else(|| {
            (
                libm::ceilf(size("width", vw)) as u32,
                libm::ceilf(size("height", vh)) as u32,
            )
        });
        if !(1..=MAX_SIDE).contains(&width)
            || !(1..=MAX_SIDE).contains(&height)
            || width as usize * height as usize > options.pixels.min(MAX_PIXELS)
        {
            return None;
        }
        let ratio = root
            .attribute("preserveAspectRatio")
            .or_else(|| root.attribute("preserveaspectratio"))
            .unwrap_or("xMidYMid meet");
        let (mut sx, mut sy) = (width as f32 / vw, height as f32 / vh);
        if !ratio.starts_with("none") {
            sx = if ratio.ends_with("slice") {
                sx.max(sy)
            } else {
                sx.min(sy)
            };
            sy = sx;
        }
        let align = |min: &str, max: &str| {
            if ratio.contains(min) {
                0.
            } else if ratio.contains(max) {
                1.
            } else {
                0.5
            }
        };
        let tx = (width as f32 - sx * vw) * align("xMin", "xMax") - sx * left;
        let ty = (height as f32 - sy * vh) * align("YMin", "YMax") - sy * top;
        let matrix = Transform::from_row(sx, 0., 0., sy, tx, ty);
        Some(Self {
            width,
            height,
            vw,
            vh,
            matrix,
        })
    }
    pub fn x(self, n: Node<'_, '_>, k: &str, fallback: f32) -> f32 {
        property(n, k)
            .and_then(|v| length(v, self.vw))
            .unwrap_or(fallback)
    }
    pub fn y(self, n: Node<'_, '_>, k: &str, fallback: f32) -> f32 {
        property(n, k)
            .and_then(|v| length(v, self.vh))
            .unwrap_or(fallback)
    }
}

fn rectangle(b: &mut PathBuilder, rect: Rect, rx: f32, ry: f32) {
    let (x, y, r, d) = (rect.left(), rect.top(), rect.right(), rect.bottom());
    let rx = rx.clamp(0., rect.width() * 0.5);
    let ry = ry.clamp(0., rect.height() * 0.5);
    if rx == 0. || ry == 0. {
        b.push_rect(rect);
        return;
    }
    // Cubic approximation of each quarter ellipse.
    let (ax, ay) = (rx * 0.44771525, ry * 0.44771525);
    b.move_to(x + rx, y);
    b.line_to(r - rx, y);
    b.cubic_to(r - ax, y, r, y + ay, r, y + ry);
    b.line_to(r, d - ry);
    b.cubic_to(r, d - ay, r - ax, d, r - rx, d);
    b.line_to(x + rx, d);
    b.cubic_to(x + ax, d, x, d - ay, x, d - ry);
    b.line_to(x, y + ry);
    b.cubic_to(x, y + ay, x + ax, y, x + rx, y);
    b.close();
}

fn outline(raw: &str, b: &mut PathBuilder, budget: &mut usize) -> Option<()> {
    if raw.len() > 96 * 1024 {
        return None;
    }
    // Put a ceiling on the input to arc subdivision as well as on its
    // output. Remote paths are normalized before reaching the painter.
    for (i, s) in PathParser::from(raw).enumerate() {
        if i >= *budget {
            return None;
        }
        match s.ok()? {
            PathSegment::EllipticalArc {
                rx,
                ry,
                x_axis_rotation,
                x,
                y,
                ..
            } => {
                for v in [rx, ry, x_axis_rotation, x, y] {
                    coord(v)?;
                }
                let low = rx.abs().min(ry.abs());
                if low > 0. && (low < 0.001 || rx.abs().max(ry.abs()) > low * 4096.) {
                    return None;
                }
            }
            PathSegment::HorizontalLineTo { x, .. } => {
                coord(x)?;
            }
            PathSegment::VerticalLineTo { y, .. } => {
                coord(y)?;
            }
            PathSegment::MoveTo { x, y, .. }
            | PathSegment::LineTo { x, y, .. }
            | PathSegment::CurveTo { x, y, .. }
            | PathSegment::SmoothCurveTo { x, y, .. }
            | PathSegment::Quadratic { x, y, .. }
            | PathSegment::SmoothQuadratic { x, y, .. } => {
                coord(x)?;
                coord(y)?;
            }
            PathSegment::ClosePath { .. } => {}
        }
    }
    for part in SimplifyingPathParser::from(raw) {
        charge(budget, 1)?;
        match part.ok()? {
            SimplePathSegment::MoveTo { x, y } => b.move_to(coord(x)?, coord(y)?),
            SimplePathSegment::LineTo { x, y } => b.line_to(coord(x)?, coord(y)?),
            SimplePathSegment::Quadratic { x1, y1, x, y } => {
                b.quad_to(coord(x1)?, coord(y1)?, coord(x)?, coord(y)?)
            }
            SimplePathSegment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => b.cubic_to(
                coord(x1)?,
                coord(y1)?,
                coord(x2)?,
                coord(y2)?,
                coord(x)?,
                coord(y)?,
            ),
            SimplePathSegment::ClosePath => b.close(),
        }
    }
    Some(())
}

pub(super) fn shape(
    node: Node<'_, '_>,
    canvas: Canvas,
    budget: &mut usize,
) -> Option<Option<Path>> {
    let mut b = PathBuilder::new();
    let x = |k| canvas.x(node, k, 0.);
    let y = |k| canvas.y(node, k, 0.);
    let tag = node.tag_name().name();
    charge(budget, 1)?;
    match tag {
        "path" => outline(node.attribute("d").unwrap_or(""), &mut b, budget)?,
        "polygon" | "polyline" => {
            for (i, (x, y)) in
                PointsParser::from(node.attribute("points").unwrap_or("")).enumerate()
            {
                charge(budget, 1)?;
                if i == 0 {
                    b.move_to(coord(x)?, coord(y)?);
                } else {
                    b.line_to(coord(x)?, coord(y)?);
                }
            }
            if tag == "polygon" {
                b.close();
            }
        }
        "line" => {
            b.move_to(x("x1"), y("y1"));
            b.line_to(x("x2"), y("y2"));
        }
        "rect" => {
            if let Some(rect) = Rect::from_xywh(x("x"), y("y"), x("width"), y("height")) {
                let rx = canvas.x(node, "rx", y("ry"));
                let ry = canvas.y(node, "ry", rx);
                rectangle(&mut b, rect, rx, ry);
            }
        }
        "circle" | "ellipse" => {
            let (rx, ry) = if tag == "circle" {
                (x("r"), x("r"))
            } else {
                (x("rx"), y("ry"))
            };
            if let Some(oval) = Rect::from_xywh(x("cx") - rx, y("cy") - ry, 2. * rx, 2. * ry) {
                b.push_oval(oval);
            }
        }
        _ => return Some(None),
    }
    Some(b.finish())
}
