//! Explicit descriptors for in-process Android drawing. No hardware
//! surfaces, GPU handles, arbitrary View subclasses or callbacks.
use super::*;

const BITMAP: &str = camera::BITMAP;
const CONFIG: &str = "Landroid/graphics/Bitmap$Config;";
const CANVAS: &str = "Landroid/graphics/Canvas;";
const COLOR: &str = "Landroid/graphics/Color;";
const PAINT: &str = "Landroid/graphics/Paint;";
const STYLE: &str = "Landroid/graphics/Paint$Style;";
const ALIGN: &str = "Landroid/graphics/Paint$Align;";
const CAP: &str = "Landroid/graphics/Paint$Cap;";
const JOIN: &str = "Landroid/graphics/Paint$Join;";
const PATH: &str = "Landroid/graphics/Path;";
const RECT_F: &str = "Landroid/graphics/RectF;";
const METRICS: &str = "Landroid/graphics/Paint$FontMetrics;";
const TYPEFACE: &str = "Landroid/graphics/Typeface;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Graphic {
    Bitmap,
    Canvas,
    Paint,
    Path,
    RectF,
    FontMetrics,
}

impl Graphic {
    pub(super) fn class(name: &str) -> Option<Self> {
        Some(match name {
            BITMAP => Self::Bitmap,
            CANVAS => Self::Canvas,
            PAINT => Self::Paint,
            PATH => Self::Path,
            RECT_F => Self::RectF,
            METRICS => Self::FontMetrics,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DrawingConstant {
    Argb8888,
    Fill,
    Stroke,
    Both,
    Left,
    Center,
    Right,
    Butt,
    Round,
    Square,
    JoinRound,
    Miter,
    Bevel,
    Normal,
    Bold,
    Mono,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GraphicMember {
    Left,
    Top,
    Right,
    Bottom,
    Ascent,
    Descent,
    Leading,
}

pub(super) fn field(owner: &str, name: &str, ty: &str) -> Option<Field> {
    use DrawingConstant::*;
    if ty == "F" {
        return Some(Field::GraphicMember(match (owner, name) {
            (RECT_F, "left") => GraphicMember::Left,
            (RECT_F, "top") => GraphicMember::Top,
            (RECT_F, "right") => GraphicMember::Right,
            (RECT_F, "bottom") => GraphicMember::Bottom,
            (METRICS, "ascent") => GraphicMember::Ascent,
            (METRICS, "descent") => GraphicMember::Descent,
            (METRICS, "leading") => GraphicMember::Leading,
            _ => return None,
        }));
    }
    if ty != owner {
        return None;
    }
    Some(Field::DrawingConstant(match (owner, name) {
        (CONFIG, "ARGB_8888") => Argb8888,
        (STYLE, "FILL") => Fill,
        (STYLE, "STROKE") => Stroke,
        (STYLE, "FILL_AND_STROKE") => Both,
        (ALIGN, "LEFT") => Left,
        (ALIGN, "CENTER") => Center,
        (ALIGN, "RIGHT") => Right,
        (CAP, "BUTT") => Butt,
        (CAP, "ROUND") => Round,
        (CAP, "SQUARE") => Square,
        (JOIN, "ROUND") => JoinRound,
        (JOIN, "MITER") => Miter,
        (JOIN, "BEVEL") => Bevel,
        (TYPEFACE, "DEFAULT") => Normal,
        (TYPEFACE, "MONOSPACE") => Mono,
        (TYPEFACE, "DEFAULT_BOLD") => Bold,
        _ => return None,
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DrawingOp {
    Create,
    Argb,
    Rgb,
    Channel(u8),
    Erase,
    SetPixel,
    Mutable,
    Config,
    CanvasInit,
    Save,
    SaveCount,
    Restore,
    RestoreToCount,
    Scale,
    ScaleAt,
    Rotate,
    RotateAt,
    Translate,
    Skew,
    Width,
    Height,
    DrawColor,
    DrawPaint,
    RoundRect,
    DrawRectF,
    DrawRoundF,
    DrawOvalF,
    DrawArcF,
    RectInit,
    CopyRect,
    RectCoords,
    SetRect,
    SetBounds,
    SetEmpty,
    RectEmpty,
    RectWidth,
    RectHeight,
    CenterX,
    CenterY,
    Contains,
    Inset,
    Offset,
    DrawBitmap,
    Line,
    Point,
    Circle,
    Rect,
    Oval,
    DrawPath,
    Text,
    TextRange,
    PaintInit,
    PaintFlags,
    CopyPaint,
    GetColor,
    SetColor,
    SetArgb,
    GetAlpha,
    SetAlpha,
    GetWidth,
    SetWidth,
    GetSize,
    Ascent,
    Descent,
    HasGlyph,
    SetFakeBold,
    GetFakeBold,
    SetSpacing,
    GetSpacing,
    GetAlign,
    SetSize,
    GetStyle,
    SetStyle,
    SetCap,
    GetCap,
    SetJoin,
    GetJoin,
    SetPaint,
    SetAlign,
    SetTypeface,
    GetTypeface,
    MetricsInit,
    GetMetrics,
    FillMetrics,
    AntiAlias,
    GetAntiAlias,
    Measure,
    MeasureRange,
    ResetPaint,
    PathInit,
    CopyPath,
    MoveTo,
    LineTo,
    QuadTo,
    Close,
    ResetPath,
    IsEmpty,
    LabelFace,
}

// These are the only non-wide prototypes that can exceed the normal
// five-parameter limit. Validate each element of the type list before
// entering the normal resolver, including the exact number of words.
pub(super) fn extended_argument(parameters: usize, i: usize, ty: &str) -> bool {
    let expected = match (parameters, i) {
        (6, 0) => "Ljava/lang/String;",
        (6, 1 | 2) => "I",
        (6, 3 | 4) | (7, 0..=5) => "F",
        (6, 5) | (7, 6) => PAINT,
        _ => return false,
    };
    ty == expected
}

impl DrawingOp {
    pub(crate) fn range(self) -> Option<u8> {
        use DrawingOp::*;
        match self {
            Line | Rect | Oval | DrawArcF => Some(6),
            TextRange => Some(7),
            RoundRect => Some(8),
            _ => None,
        }
    }
    pub(super) fn accepts(self, code: u8) -> bool {
        use DrawingOp::*;
        match self {
            MetricsInit | RectInit | CopyRect | RectCoords | CanvasInit | PaintInit
            | PaintFlags | CopyPaint | PathInit | CopyPath => {
                matches!(code, 0x70 | 0x76)
            }
            Create | Rgb | Argb | Channel(_) => matches!(code, 0x71 | 0x77),
            _ if self.range().is_some() => code == 0x74,
            _ => matches!(code, 0x6e | 0x74),
        }
    }

    pub(super) fn object(self) -> bool {
        matches!(
            self,
            Self::Create
                | Self::Config
                | Self::GetStyle
                | Self::SetTypeface
                | Self::GetTypeface
                | Self::GetMetrics
                | Self::GetAlign
                | Self::GetCap
                | Self::GetJoin
        )
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use DrawingOp::*;
    let (op, count) = match (owner, name, p.descriptor.as_str()) {
        (
            BITMAP,
            "createBitmap",
            "(IILandroid/graphics/Bitmap$Config;)Landroid/graphics/Bitmap;",
        ) => (Create, 3),
        (COLOR, "rgb", "(III)I") => (Rgb, 3),
        (COLOR, "argb", "(IIII)I") => (Argb, 4),
        (COLOR, "alpha", "(I)I") => (Channel(24), 1),
        (COLOR, "red", "(I)I") => (Channel(16), 1),
        (COLOR, "green", "(I)I") => (Channel(8), 1),
        (COLOR, "blue", "(I)I") => (Channel(0), 1),
        // Existing Bitmap reads and setImageBitmap also support camera and
        // picker results. Those signatures remain with the camera resolver.
        (BITMAP, "eraseColor", "(I)V") => (Erase, 1),
        (BITMAP, "setPixel", "(III)V") => (SetPixel, 3),
        (BITMAP, "isMutable", "()Z") => (Mutable, 0),
        (BITMAP, "getConfig", "()Landroid/graphics/Bitmap$Config;") => (Config, 0),
        (CANVAS, "<init>", "(Landroid/graphics/Bitmap;)V") => (CanvasInit, 1),
        (CANVAS, "save", "()I") => (Save, 0),
        (CANVAS, "getSaveCount", "()I") => (SaveCount, 0),
        (CANVAS, "restore", "()V") => (Restore, 0),
        (CANVAS, "restoreToCount", "(I)V") => (RestoreToCount, 1),
        (CANVAS, "translate", "(FF)V") => (Translate, 2),
        (CANVAS, "scale", "(FF)V") => (Scale, 2),
        (CANVAS, "scale", "(FFFF)V") => (ScaleAt, 4),
        (CANVAS, "rotate", "(F)V") => (Rotate, 1),
        (CANVAS, "rotate", "(FFF)V") => (RotateAt, 3),
        (CANVAS, "skew", "(FF)V") => (Skew, 2),
        (CANVAS, "getWidth", "()I") => (Width, 0),
        (CANVAS, "getHeight", "()I") => (Height, 0),
        (CANVAS, "drawColor", "(I)V") => (DrawColor, 1),
        (CANVAS, "drawPaint", "(Landroid/graphics/Paint;)V") => (DrawPaint, 1),
        (CANVAS, "drawRect", "(Landroid/graphics/RectF;Landroid/graphics/Paint;)V") => {
            (DrawRectF, 2)
        }
        (CANVAS, "drawRoundRect", "(Landroid/graphics/RectF;FFLandroid/graphics/Paint;)V") => {
            (DrawRoundF, 4)
        }
        (CANVAS, "drawRoundRect", "(FFFFFFLandroid/graphics/Paint;)V") => (RoundRect, 7),
        (CANVAS, "drawOval", "(Landroid/graphics/RectF;Landroid/graphics/Paint;)V") => {
            (DrawOvalF, 2)
        }
        (CANVAS, "drawArc", "(Landroid/graphics/RectF;FFZLandroid/graphics/Paint;)V") => {
            (DrawArcF, 5)
        }
        (CANVAS, "drawText", "(Ljava/lang/String;IIFFLandroid/graphics/Paint;)V") => (TextRange, 6),
        (RECT_F, "<init>", "()V") => (RectInit, 0),
        (RECT_F, "<init>", "(FFFF)V") => (RectCoords, 4),
        (RECT_F, "<init>", "(Landroid/graphics/RectF;)V") => (CopyRect, 1),
        (RECT_F, "set", "(FFFF)V") => (SetBounds, 4),
        (RECT_F, "set", "(Landroid/graphics/RectF;)V") => (SetRect, 1),
        (RECT_F, "setEmpty", "()V") => (SetEmpty, 0),
        (RECT_F, "isEmpty", "()Z") => (RectEmpty, 0),
        (RECT_F, "width", "()F") => (RectWidth, 0),
        (RECT_F, "height", "()F") => (RectHeight, 0),
        (RECT_F, "centerX", "()F") => (CenterX, 0),
        (RECT_F, "centerY", "()F") => (CenterY, 0),
        (RECT_F, "contains", "(FF)Z") => (Contains, 2),
        (RECT_F, "offset", "(FF)V") => (Offset, 2),
        (RECT_F, "inset", "(FF)V") => (Inset, 2),
        (CANVAS, "drawBitmap", "(Landroid/graphics/Bitmap;FFLandroid/graphics/Paint;)V") => {
            (DrawBitmap, 4)
        }
        (CANVAS, "drawLine", "(FFFFLandroid/graphics/Paint;)V") => (Line, 5),
        (CANVAS, "drawPoint", "(FFLandroid/graphics/Paint;)V") => (Point, 3),
        (CANVAS, "drawCircle", "(FFFLandroid/graphics/Paint;)V") => (Circle, 4),
        (CANVAS, "drawRect", "(FFFFLandroid/graphics/Paint;)V") => (Rect, 5),
        (CANVAS, "drawOval", "(FFFFLandroid/graphics/Paint;)V") => (Oval, 5),
        (CANVAS, "drawPath", "(Landroid/graphics/Path;Landroid/graphics/Paint;)V") => (DrawPath, 2),
        (CANVAS, "drawText", "(Ljava/lang/String;FFLandroid/graphics/Paint;)V") => (Text, 4),
        (PAINT, "<init>", "()V") => (PaintInit, 0),
        (PAINT, "<init>", "(I)V") => (PaintFlags, 1),
        (PAINT, "<init>", "(Landroid/graphics/Paint;)V") => (CopyPaint, 1),
        (PAINT, "getColor", "()I") => (GetColor, 0),
        (PAINT, "setColor", "(I)V") => (SetColor, 1),
        (PAINT, "setARGB", "(IIII)V") => (SetArgb, 4),
        (PAINT, "getAlpha", "()I") => (GetAlpha, 0),
        (PAINT, "setAlpha", "(I)V") => (SetAlpha, 1),
        (PAINT, "getStrokeWidth", "()F") => (GetWidth, 0),
        (PAINT, "setStrokeWidth", "(F)V") => (SetWidth, 1),
        (PAINT, "getTextSize", "()F") => (GetSize, 0),
        (PAINT, "ascent", "()F") => (Ascent, 0),
        (PAINT, "descent", "()F") => (Descent, 0),
        (PAINT, "hasGlyph", "(Ljava/lang/String;)Z") => (HasGlyph, 1),
        (PAINT, "setFakeBoldText", "(Z)V") => (SetFakeBold, 1),
        (PAINT, "isFakeBoldText", "()Z") => (GetFakeBold, 0),
        (PAINT, "setLetterSpacing", "(F)V") => (SetSpacing, 1),
        (PAINT, "getLetterSpacing", "()F") => (GetSpacing, 0),
        (PAINT, "getTextAlign", "()Landroid/graphics/Paint$Align;") => (GetAlign, 0),
        (PAINT, "setTextSize", "(F)V") => (SetSize, 1),
        (PAINT, "getStyle", "()Landroid/graphics/Paint$Style;") => (GetStyle, 0),
        (PAINT, "setStyle", "(Landroid/graphics/Paint$Style;)V") => (SetStyle, 1),
        (PAINT, "setStrokeCap", "(Landroid/graphics/Paint$Cap;)V") => (SetCap, 1),
        (PAINT, "getStrokeCap", "()Landroid/graphics/Paint$Cap;") => (GetCap, 0),
        (PAINT, "setStrokeJoin", "(Landroid/graphics/Paint$Join;)V") => (SetJoin, 1),
        (PAINT, "getStrokeJoin", "()Landroid/graphics/Paint$Join;") => (GetJoin, 0),
        (PAINT, "set", "(Landroid/graphics/Paint;)V") => (SetPaint, 1),
        (PAINT, "setTextAlign", "(Landroid/graphics/Paint$Align;)V") => (SetAlign, 1),
        (METRICS, "<init>", "()V") => (MetricsInit, 0),
        (PAINT, "getFontMetrics", "()Landroid/graphics/Paint$FontMetrics;") => (GetMetrics, 0),
        (PAINT, "getFontMetrics", "(Landroid/graphics/Paint$FontMetrics;)F") => (FillMetrics, 1),
        (PAINT, "getTypeface", "()Landroid/graphics/Typeface;") => (GetTypeface, 0),
        (PAINT, "setTypeface", "(Landroid/graphics/Typeface;)Landroid/graphics/Typeface;") => {
            (SetTypeface, 1)
        }
        (PAINT, "setAntiAlias", "(Z)V") => (AntiAlias, 1),
        (PAINT, "isAntiAlias", "()Z") => (GetAntiAlias, 0),
        (PAINT, "measureText", "(Ljava/lang/String;)F") => (Measure, 1),
        (PAINT, "measureText", "(Ljava/lang/String;II)F") => (MeasureRange, 3),
        (PAINT, "reset", "()V") => (ResetPaint, 0),
        (PATH, "<init>", "()V") => (PathInit, 0),
        (PATH, "<init>", "(Landroid/graphics/Path;)V") => (CopyPath, 1),
        (PATH, "moveTo", "(FF)V") => (MoveTo, 2),
        (PATH, "lineTo", "(FF)V") => (LineTo, 2),
        (PATH, "quadTo", "(FFFF)V") => (QuadTo, 4),
        (PATH, "close", "()V") => (Close, 0),
        (PATH, "reset" | "rewind", "()V") => (ResetPath, 0),
        (PATH, "isEmpty", "()Z") => (IsEmpty, 0),
        (TEXT | BUTTON, "setTypeface", "(Landroid/graphics/Typeface;)V") => (LabelFace, 1),
        _ => return None,
    };
    if p.count != count {
        return None;
    }
    let is_static = matches!(op, Create | Rgb | Argb | Channel(_));
    Some(Target {
        call: Call::Drawing(op),
        argc: count + u8::from(!is_static),
        is_static,
        returns: !p.descriptor.ends_with(")V"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_signatures_are_restricted_to_two_exact_canvas_overloads() {
        for (name, args) in [
            (
                "drawText",
                &["Ljava/lang/String;", "I", "I", "F", "F", PAINT][..],
            ),
            ("drawRoundRect", &["F", "F", "F", "F", "F", "F", PAINT][..]),
        ] {
            for (i, expected) in args.iter().enumerate() {
                assert!(extended_argument(args.len(), i, expected));
                for wrong in ["J", "D", "V", "Ltest/Paint;", "F", "I", PAINT] {
                    assert_eq!(extended_argument(args.len(), i, wrong), wrong == *expected);
                }
            }
            assert!(!extended_argument(args.len(), args.len(), PAINT));
            let proto = Proto {
                descriptor: alloc::format!("({})V", args.concat()),
                count: args.len() as u8,
            };
            assert!(resolve(CANVAS, name, &proto).is_some());
            assert!(resolve(CANVAS, "drawBitmap", &proto).is_none());
            assert!(resolve(PAINT, name, &proto).is_none());
        }
        assert!(!extended_argument(8, 0, "F"));
        assert!(!extended_argument(5, 0, "F"));
    }

    #[test]
    fn drawing_requires_matching_constants_invoke_modes_and_return_types() {
        assert_eq!(
            field(CONFIG, "ARGB_8888", CONFIG),
            Some(Field::DrawingConstant(DrawingConstant::Argb8888))
        );
        assert_eq!(field(CONFIG, "RGB_565", CONFIG), None);
        assert_eq!(field(CONFIG, "ARGB_8888", STYLE), None);
        assert_eq!(field("Lexample/Config;", "ARGB_8888", CONFIG), None);
        for (owner, name, sig, n, opcode, object) in [
            (
                BITMAP,
                "createBitmap",
                "(IILandroid/graphics/Bitmap$Config;)Landroid/graphics/Bitmap;",
                3,
                0x71,
                true,
            ),
            (COLOR, "rgb", "(III)I", 3, 0x71, false),
            (PAINT, "<init>", "(I)V", 1, 0x70, false),
            (
                PAINT,
                "setStyle",
                "(Landroid/graphics/Paint$Style;)V",
                1,
                0x6e,
                false,
            ),
            (PATH, "<init>", "(Landroid/graphics/Path;)V", 1, 0x70, false),
            (
                CANVAS,
                "<init>",
                "(Landroid/graphics/Bitmap;)V",
                1,
                0x70,
                false,
            ),
            (
                CANVAS,
                "drawPath",
                "(Landroid/graphics/Path;Landroid/graphics/Paint;)V",
                2,
                0x6e,
                false,
            ),
            (
                CANVAS,
                "drawText",
                "(Ljava/lang/String;FFLandroid/graphics/Paint;)V",
                4,
                0x6e,
                false,
            ),
            (
                PAINT,
                "getStyle",
                "()Landroid/graphics/Paint$Style;",
                0,
                0x6e,
                true,
            ),
        ] {
            let mut p = Proto {
                descriptor: sig.into(),
                count: n,
            };
            let target = resolve(owner, name, &p).unwrap();
            let Call::Drawing(op) = target.call else {
                panic!("wrong service")
            };
            assert_eq!(target.is_static, opcode == 0x71);
            assert_eq!(op.object(), object);
            assert_eq!(target.returns, !sig.ends_with(")V"));
            for candidate in [0x6e, 0x6f, 0x70, 0x71, 0x72] {
                assert_eq!(op.accepts(candidate), candidate == opcode);
                assert_eq!(op.accepts(candidate + 6), candidate == opcode);
            }
            assert!(resolve("Ltest/Canvas;", name, &p).is_none());
            p.count += 1;
            assert!(resolve(owner, name, &p).is_none());
            p.count -= 1;
            p.descriptor.push('V');
            assert!(resolve(owner, name, &p).is_none());
        }
    }
}
