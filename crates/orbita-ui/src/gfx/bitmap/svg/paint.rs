use super::{
    Ids, Node, Options,
    geometry::{Canvas, length, transform},
    property,
};
use alloc::vec::Vec;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, Point,
    RadialGradient, Shader, SpreadMode, Stroke, Transform,
};

fn alpha(raw: Option<&str>, otherwise: f32) -> f32 {
    raw.and_then(|s| length(s, 1.))
        .unwrap_or(otherwise)
        .clamp(0., 1.)
}

fn color(v: &str, ink: crate::Color, a: f32) -> Option<Color> {
    if v.eq_ignore_ascii_case("currentColor") {
        return Color::from_rgba(ink.r, ink.g, ink.b, ink.a * a);
    }
    if v.len() > 192 {
        return None;
    }
    let c = v.parse::<svgtypes::Color>().ok()?;
    Some(Color::from_rgba8(
        c.red,
        c.green,
        c.blue,
        (f32::from(c.alpha) * a + 0.5) as u8,
    ))
}

fn stop(node: Node<'_, '_>, ink: crate::Color, a: f32, night: bool) -> Option<GradientStop> {
    let offset = alpha(node.attribute("offset"), 0.);
    let value = node
        .attribute("data-night")
        .filter(|_| night)
        .or_else(|| property(node, "stop-color"))
        .unwrap_or("black");
    let opacity = a * alpha(property(node, "stop-opacity"), 1.);
    Some(GradientStop::new(offset, color(value, ink, opacity)?))
}

fn gradient(
    node: Node<'_, '_>,
    path: &Path,
    canvas: Canvas,
    ink: crate::Color,
    opacity: f32,
    night: bool,
) -> Option<Shader<'static>> {
    let stops = node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "stop")
        .take(32)
        .filter_map(|n| stop(n, ink, opacity, night))
        .collect::<Vec<_>>();
    if stops.is_empty() {
        return None;
    }
    let spread = match node.attribute("spreadMethod") {
        Some("repeat") => SpreadMode::Repeat,
        Some("reflect") => SpreadMode::Reflect,
        _ => SpreadMode::Pad,
    };
    let user = node
        .attribute("gradientUnits")
        .or_else(|| node.attribute("gradientunits"))
        == Some("userSpaceOnUse");
    let bounds = path.bounds();
    let (width, height, base) = if user {
        (canvas.vw, canvas.vh, Transform::identity())
    } else {
        (
            1.,
            1.,
            Transform::from_row(
                bounds.width(),
                0.,
                0.,
                bounds.height(),
                bounds.left(),
                bounds.top(),
            ),
        )
    };
    let extra = transform(
        node.attribute("gradientTransform")
            .or_else(|| node.attribute("gradienttransform")),
    )?;
    let matrix = base.pre_concat(extra);
    if !matrix.is_valid() {
        return None;
    }
    let coordinate = |name, unit, otherwise| {
        node.attribute(name)
            .and_then(|v| length(v, unit))
            .unwrap_or(otherwise)
    };
    let point = |x, y, dx, dy| Point::from_xy(coordinate(x, width, dx), coordinate(y, height, dy));
    match node.tag_name().name() {
        "linearGradient" | "lineargradient" => LinearGradient::new(
            point("x1", "y1", 0., 0.),
            point("x2", "y2", width, 0.),
            stops,
            spread,
            matrix,
        ),
        "radialGradient" | "radialgradient" => {
            let c = point("cx", "cy", width * 0.5, height * 0.5);
            let f = point("fx", "fy", c.x, c.y);
            let r = coordinate("r", width, width * 0.5);
            if r <= 0. {
                return None;
            }
            RadialGradient::new(f, 0., c, r, stops, spread, matrix)
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub(super) struct Style<'a> {
    pub fill: &'a str,
    pub stroke: &'a str,
    pub fill_alpha: f32,
    pub stroke_alpha: f32,
    pub opacity: f32,
    pub rule: FillRule,
    pub width: f32,
    ink: crate::Color,
    cap: LineCap,
    join: LineJoin,
}

impl<'a> Style<'a> {
    pub fn initial(options: Options) -> Self {
        Self {
            fill: "black",
            stroke: "none",
            width: 1.,
            fill_alpha: 1.,
            stroke_alpha: 1.,
            opacity: 1.,
            ink: options.ink,
            rule: FillRule::Winding,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
        }
    }
    pub fn inherit(mut self, node: Node<'a, '_>, night: bool, canvas: Canvas) -> Self {
        self.opacity *= alpha(property(node, "opacity"), 1.);
        self.fill_alpha = alpha(property(node, "fill-opacity"), self.fill_alpha);
        self.stroke_alpha = alpha(property(node, "stroke-opacity"), self.stroke_alpha);
        let alternate = node.attribute("data-night").filter(|_| night);
        if let Some(fill) = property(node, "fill").filter(|s| *s != "inherit") {
            self.fill = alternate.filter(|_| fill != "none").unwrap_or(fill);
        }
        if let Some(stroke) = property(node, "stroke").filter(|s| *s != "inherit") {
            self.stroke = alternate.filter(|_| stroke != "none").unwrap_or(stroke);
        }
        if let Some(ink) = property(node, "color").and_then(|v| color(v, self.ink, 1.)) {
            self.ink = crate::Color::rgba(ink.red(), ink.green(), ink.blue(), ink.alpha());
        }
        self.width = canvas.x(node, "stroke-width", self.width).clamp(0., 1024.);
        self.rule = match property(node, "fill-rule") {
            Some("evenodd") => FillRule::EvenOdd,
            Some("nonzero") => FillRule::Winding,
            _ => self.rule,
        };
        self.cap = match property(node, "stroke-linecap") {
            Some("round") => LineCap::Round,
            Some("square") => LineCap::Square,
            Some("butt") => LineCap::Butt,
            _ => self.cap,
        };
        self.join = match property(node, "stroke-linejoin") {
            Some("round") => LineJoin::Round,
            Some("bevel") => LineJoin::Bevel,
            Some("miter") => LineJoin::Miter,
            _ => self.join,
        };
        self
    }
    pub fn pen(&self) -> Stroke {
        Stroke {
            width: self.width,
            line_cap: self.cap,
            line_join: self.join,
            ..Default::default()
        }
    }
    pub fn paint(
        &self,
        raw: &str,
        a: f32,
        ids: &Ids<'_, '_>,
        path: &Path,
        canvas: Canvas,
        night: bool,
    ) -> Option<Paint<'static>> {
        let a = self.opacity * a;
        if raw == "none" || a <= 0. {
            return None;
        }
        let shader = if let Some(id) = raw.strip_prefix("url(#").and_then(|s| s.strip_suffix(')')) {
            gradient(*ids.get(id)?, path, canvas, self.ink, a, night)?
        } else {
            Shader::SolidColor(color(raw, self.ink, a)?)
        };
        Some(Paint {
            shader,
            ..Default::default()
        })
    }
}
