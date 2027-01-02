use super::*;
use Value::{DrawingConstant as Const, Graphic as Ref, Int};

const APK: &[u8] = include_bytes!("../../../tests/plot/Plot.apk");
const FONT: &[u8] = include_bytes!("../../../../../assets/fonts/Onest-Variable.ttf");
fn launch() -> Activity {
    let mut package = crate::Package::inspect(APK.to_vec()).unwrap();
    package.installable().unwrap();
    package.set_drawing_font(FONT);
    package.launch().unwrap()
}
#[test]
fn signed_plot_renders_text_shapes_and_updates_the_bound_image() {
    let mut app = launch();
    assert_eq!(app.views().len(), 7);
    assert_eq!(app.views()[4].text, "Soft · 240 lx");
    let object = app.views()[3].identity();
    let initial = app.drawing_image(object).unwrap();
    assert_eq!(initial.dimensions(), (320, 184));
    assert_eq!(initial.pixel(285, 23).unwrap() as u32, 0xff68e8c7);
    assert_eq!(initial.pixel(0, 0).unwrap() as u32, 0xff12273c);
    assert_eq!(initial.pixel(300, 81).unwrap() as u32, 0xffff_ffff);
    assert_ne!(initial.pixel(60, 131).unwrap() as u32, 0xff12273c);
    let first = initial.pixels();
    let letter_ink = first
        .chunks_exact(320)
        .take(33)
        .flat_map(|row| &row[16..110])
        .filter(|&&v| v != 0xff12273c)
        .count();
    assert!(letter_ink > 120);
    for _ in 0..20 {
        app.click(5).unwrap();
        assert_eq!(app.views()[4].text, "Bright · 420 lx");
        let changed = app.drawing_image(object).unwrap();
        assert_eq!(changed.pixel(285, 23).unwrap() as u32, 0xfff9cb63);
        assert_eq!(changed.pixel(300, 44).unwrap() as u32, 0xffff_ffff);
        assert_eq!(first[23 * 320 + 285], 0xff68e8c7);
        app.click(5).unwrap();
        assert_eq!(app.views()[4].text, "Soft · 240 lx");
        assert!(app.drawing_image(object).unwrap().pixels() == first);
    }
    assert!(app.drawing_image(app.views()[4].identity()).is_none());
    assert!(app.camera_image(object).is_none() && app.media_view().is_none());
}
#[test]
fn bitmap_argb_uses_premultiplied_native_words_and_keeps_the_previous_frame_immutable() {
    let mut event = Store::default().mark(&[], &[]).unwrap();
    for (w, h) in [(0, 1), (-1, 1), (1, 1025), (257, 256), (i32::MAX, i32::MAX)] {
        assert!(CanvasBitmap::new(w, h, &mut event).is_err());
    }
    let mut image = CanvasBitmap::new(2, 3, &mut event).unwrap();
    assert_eq!(image.pixel(1, 2), Ok(0));
    image.set(1, 2, 0x80ff0080, &mut event).unwrap();
    let frame = image.pixels();
    assert_eq!(frame[5], 0x80800040);
    assert_eq!(image.pixel(1, 2).unwrap() as u32, 0x80ff0080);
    for (x, y) in [(-1, 1), (2, 2), (1, 3), (i32::MAX, i32::MAX)] {
        assert!(image.pixel(x, y).is_err());
        assert!(image.set(x, y, 0, &mut event).is_err());
    }
    image.erase(0xff0000ff, &mut event).unwrap();
    image.over(0x80ff0000, &mut event).unwrap();
    assert_eq!(image.pixel(0, 0).unwrap() as u32, 0xff80007f);
    assert_eq!(frame[5], 0x80800040);
    image.set(0, 0, 0x00abcdef, &mut event).unwrap();
    assert_eq!(image.pixel(0, 0), Ok(0));
    let mut output = CanvasBitmap::new(4, 4, &mut event).unwrap();
    output
        .blit(
            &image,
            (1., 1.),
            255,
            tiny_skia::Transform::identity(),
            &mut event,
        )
        .unwrap();
    assert_eq!(output.pixel(1, 1), Ok(0));
    assert_eq!(output.pixel(2, 3), image.pixel(1, 2));
    event.work = 0;
    assert_eq!(image.erase(0, &mut event), Err(Error::Budget));
}
#[test]
fn typed_drawing_handles_do_not_expose_photos_or_uninitialized_paint() {
    let mut store = Store::default();
    let mut event = store.mark(&[], &[]).unwrap();
    let canvas = store.reserve(Kind::Canvas, &mut event).unwrap();
    let ink = store.reserve(Kind::Paint, &mut event).unwrap();
    assert!(store.mark(&[ink], &[]).is_err());
    let invoke = |s: &mut Store, e: &mut Event, op, args: &[Value]| s.call(op, args, e, None, None);
    for wrong in [
        Value::CameraBitmap,
        Value::MediaBitmap,
        Int(0),
        ink,
        Ref(Kind::Bitmap, 255),
    ] {
        assert!(invoke(&mut store, &mut event, Op::CanvasInit, &[canvas, wrong]).is_err());
    }
    assert!(invoke(&mut store, &mut event, Op::SetColor, &[ink, Int(0)]).is_err());
    invoke(&mut store, &mut event, Op::PaintFlags, &[ink, Int(1)]).unwrap();
    assert!(invoke(&mut store, &mut event, Op::PaintInit, &[ink]).is_err());
    assert!(invoke(&mut store, &mut event, Op::SetStyle, &[ink, Const(D::Bold)]).is_err());
    for bad in [f32::NAN, f32::INFINITY, -1., 4097.] {
        assert!(
            invoke(
                &mut store,
                &mut event,
                Op::SetWidth,
                &[ink, Int(bad.to_bits() as i32)]
            )
            .is_err()
        );
    }
    let args = [Int(2), Int(3), Const(D::Argb8888)];
    let bitmap = invoke(&mut store, &mut event, Op::Create, &args)
        .unwrap()
        .unwrap();
    invoke(&mut store, &mut event, Op::CanvasInit, &[canvas, bitmap]).unwrap();
    for _ in 1..BITMAPS {
        invoke(&mut store, &mut event, Op::Create, &args).unwrap();
    }
    assert!(matches!(
        invoke(&mut store, &mut event, Op::Create, &args),
        Err(Error::Budget)
    ));
    let mut next = store.mark(&[canvas], &[]).unwrap();
    assert_eq!(next.bitmaps, 1);
    assert!(matches!(
        invoke(&mut store, &mut next, Op::Width, &[canvas]),
        Ok(Some(Int(2)))
    ));
    assert!(invoke(&mut store, &mut next, Op::GetColor, &[ink]).is_err());
    assert!(invoke(&mut store, &mut next, Op::Create, &args).is_ok());
}
#[test]
fn path_and_glyph_limits_apply_even_to_invisible_geometry() {
    let mut event = Store::default().mark(&[], &[]).unwrap();
    let mut shape = Outline::default();
    for _ in 0..256 {
        shape
            .command(Op::LineTo, &[Int(0), Int(0)], &mut event)
            .unwrap();
    }
    assert!(matches!(
        shape.command(Op::LineTo, &[Int(0), Int(0)], &mut event),
        Err(Error::Budget)
    ));
    let mut faces = text::Faces::default();
    let source = CanvasFonts([Some(FONT), None, None]);
    event.glyphs = 3;
    assert!(matches!(
        faces.layout(source, &Brush::default(), "test", &mut event),
        Err(Error::Budget)
    ));
}

#[test]
fn failure_after_erase_does_not_commit_the_bitmap_or_activity_fields() {
    let mut app = launch();
    let index = app.views()[3].identity();
    let pixels = app.drawing_image(index).unwrap().pixels();
    let before = app.state.fields.clone();
    let views = app.views().to_vec();
    // render() erases its target before drawing any text. Simulate
    // missing host text support after the prior frame has been published.
    app.state.graphics.1 = Default::default();
    app.program.drawing_font = None;
    assert!(app.click(5).is_err());
    assert!(app.state.fields == before);
    assert_eq!(app.views(), views);
    assert!(Arc::ptr_eq(
        &app.drawing_image(index).unwrap().pixels(),
        &pixels
    ));
    app.program.drawing_font = Some(CanvasFonts([Some(FONT), None, None]));
    app.click(5).unwrap();
    assert_eq!(app.views()[4].text, "Bright · 420 lx");
}

#[test]
fn signed_dial_exercises_seven_and_eight_word_ranges_and_persistent_bounds() {
    let mut package =
        crate::Package::inspect(include_bytes!("../../../tests/dial/Dial.apk").to_vec()).unwrap();
    package.installable().unwrap();
    package.set_drawing_font(FONT);
    let mut app = package.launch().unwrap();
    let id = app.views()[3].identity();
    let original = app.drawing_image(id).unwrap().pixels();
    for (step, advanced) in [false, true, false].into_iter().enumerate() {
        if step != 0 {
            app.click(5).unwrap();
        }
        let gauge = app.drawing_image(id).unwrap();
        let track = 0xff2e4961;
        let fill = 0xff5aedc6;
        let active = if advanced { fill } else { track };
        assert_eq!(
            app.views()[4].text,
            if advanced { "Goal 75%" } else { "Goal 25%" }
        );
        assert_eq!(gauge.pixel(127, 133).unwrap() as u32, fill);
        assert_eq!(gauge.pixel(45, 51).unwrap() as u32, active);
        assert_eq!(gauge.pixel(127, 51).unwrap() as u32, track);
        assert_eq!(gauge.pixel(177, 95).unwrap() as u32, 0xff10233a);
        assert_eq!(gauge.pixel(183, 100).unwrap() as u32, fill);
        assert_eq!(gauge.pixel(210, 100).unwrap() as u32, active);
        assert_eq!(gauge.pixel(280, 100).unwrap() as u32, track);
        assert_eq!(*original == *gauge.pixels(), !advanced);
    }
}

#[test]
fn rectf_observes_half_open_edges_and_rejects_bad_coordinates() {
    let f = |x: f32| Int(x.to_bits() as i32);
    let mut rect = Bounds::new(&[f(-1.), f(5.), f(15.), f(13.)]).unwrap();
    for (op, value) in [
        (Op::RectWidth, 16.),
        (Op::RectHeight, 8.),
        (Op::CenterX, 7.),
        (Op::CenterY, 9.),
    ] {
        let Some(Int(bits)) = rect.command(op, &[]).unwrap() else {
            panic!("missing coordinate")
        };
        assert_eq!(f32::from_bits(bits as u32), value);
    }
    for (x, y, inside) in [(-1., 5., 1), (14.9, 12.9, 1), (15., 12., 0), (0., 13., 0)] {
        assert!(
            matches!(rect.command(Op::Contains,&[f(x),f(y)]).unwrap(),Some(Int(i)) if i==inside)
        );
    }
    let before = rect;
    for bad in [f(f32::NAN), f(f32::INFINITY), f(4096.)] {
        assert!(rect.command(Op::Offset, &[bad, f(0.)]).is_err());
        assert_eq!(before, rect);
    }
    assert!(rect.shape(Op::DrawArcF, &[f(0.), f(180.), Int(2)]).is_err());
    assert!(
        rect.shape(Op::DrawArcF, &[f(f32::NAN), f(0.), Int(1)])
            .is_err()
    );
    assert!(
        rect.shape(Op::DrawArcF, &[f(0.), f(0.), Int(0)])
            .unwrap()
            .is_none()
    );
    rect.command(Op::Inset, &[f(12.), f(5.)]).unwrap();
    assert!(matches!(rect.command(Op::RectEmpty, &[]), Ok(Some(Int(1)))));
    assert!(
        rect.shape(Op::DrawRoundF, &[f(3.), f(3.)])
            .unwrap()
            .is_none()
    );
}

#[test]
fn paint_keeps_join_and_cap_types_distinct_and_copies_their_values() {
    let mut store = Store::default();
    let mut event = store.mark(&[], &[]).unwrap();
    let first = store.reserve(Kind::Paint, &mut event).unwrap();
    let other = store.reserve(Kind::Paint, &mut event).unwrap();
    let mut call = |op, args: &[Value]| store.call(op, args, &mut event, None, None);
    for p in [first, other] {
        call(Op::PaintInit, &[p]).unwrap();
    }
    assert!(call(Op::SetCap, &[first, Const(D::JoinRound)]).is_err());
    assert!(call(Op::SetJoin, &[first, Const(D::Round)]).is_err());
    call(Op::SetCap, &[first, Const(D::Round)]).unwrap();
    call(Op::SetJoin, &[first, Const(D::JoinRound)]).unwrap();
    call(Op::SetPaint, &[other, first]).unwrap();
    call(Op::ResetPaint, &[first]).unwrap();
    assert!(matches!(
        call(Op::GetJoin, &[first]),
        Ok(Some(Const(D::Miter)))
    ));
    assert!(matches!(
        call(Op::GetJoin, &[other]),
        Ok(Some(Const(D::JoinRound)))
    ));
    assert!(matches!(
        call(Op::GetCap, &[other]),
        Ok(Some(Const(D::Round)))
    ));
}

#[test]
fn translated_scaled_and_rotated_shapes_bitmaps_and_text_share_the_canvas_stack() {
    use Op::*;
    let ink_source = Some(CanvasFonts([Some(FONT), None, None]));
    let f = |x: f32| Int(x.to_bits() as i32);
    let mut store = Store::default();
    let mut event = store.mark(&[], &[]).unwrap();
    let canvas = store.reserve(Kind::Canvas, &mut event).unwrap();
    let paint = store.reserve(Kind::Paint, &mut event).unwrap();
    let mut call = |op, args: &[Value]| store.call(op, args, &mut event, Some("Ink"), ink_source);
    let bitmap = call(Create, &[Int(128), Int(128), Const(D::Argb8888)])
        .unwrap()
        .unwrap();
    let stamp = call(Create, &[Int(2), Int(2), Const(D::Argb8888)])
        .unwrap()
        .unwrap();
    let white = Int(-1);
    let red = Int(0xffff0000u32 as i32);
    let blue = Int(0xff0000ffu32 as i32);
    call(Erase, &[stamp, red]).unwrap();
    call(CanvasInit, &[canvas, bitmap]).unwrap();
    call(PaintInit, &[paint]).unwrap();
    call(SetColor, &[paint, white]).unwrap();
    assert!(matches!(call(Save, &[canvas]), Ok(Some(Int(1)))));
    call(Translate, &[canvas, f(32.), f(40.)]).unwrap();
    call(Scale, &[canvas, f(2.), f(3.)]).unwrap();
    call(Rect, &[canvas, f(1.), f(1.), f(8.), f(5.), paint]).unwrap();
    call(DrawBitmap, &[canvas, stamp, f(10.), f(2.), Int(0)]).unwrap();
    call(Save, &[canvas]).unwrap();
    call(Scale, &[canvas, f(0.), f(0.)]).unwrap();
    call(Circle, &[canvas, f(16.), f(25.), f(300.), paint]).unwrap();
    call(RestoreToCount, &[canvas, Int(1)]).unwrap();
    call(RotateAt, &[canvas, f(90.), f(64.), f(64.)]).unwrap();
    call(SetColor, &[paint, blue]).unwrap();
    call(Circle, &[canvas, f(76.), f(64.), f(3.), paint]).unwrap();
    call(SetColor, &[paint, white]).unwrap();
    call(Text, &[canvas, Value::Input(0), f(72.), f(45.), paint]).unwrap();
    let Ref(Kind::Bitmap, slot) = bitmap else {
        panic!()
    };
    let image = store.bitmap(slot).unwrap();
    assert_eq!(image.pixel(35, 44).unwrap(), -1);
    assert_eq!(image.pixel(34, 42).unwrap(), 0);
    assert_eq!(image.pixel(53, 47).unwrap() as u32, 0xffff0000);
    assert_eq!(image.pixel(64, 76).unwrap() as u32, 0xff0000ff);
    assert_eq!(image.pixel(76, 64).unwrap(), 0);
    let pixels = image.pixels();
    assert!(
        pixels
            .chunks_exact(128)
            .skip(72)
            .take(36)
            .flat_map(|row| &row[82..99])
            .filter(|c| **c != 0)
            .count()
            > 18
    );
    assert!(
        pixels
            .chunks_exact(128)
            .skip(28)
            .take(18)
            .flat_map(|row| &row[72..106])
            .all(|c| *c == 0)
    );
}

#[test]
fn float_fields_are_local_to_ready_rectangles_or_metrics_from_the_same_activity() {
    use GraphicMember::{Ascent, Bottom, Descent, Left};
    let mut store = Store::default();
    let mut event = store.mark(&[], &[]).unwrap();
    let rect = store.reserve(Kind::RectF, &mut event).unwrap();
    let ink = store.reserve(Kind::Paint, &mut event).unwrap();
    assert!(store.member(rect, Left, None, &mut event).is_err());
    let f = |n: f32| Int(n.to_bits() as i32);
    store
        .call(
            Op::RectCoords,
            &[rect, f(3.), f(4.), f(15.), f(22.)],
            &mut event,
            None,
            None,
        )
        .unwrap();
    let value = |v: Value| f32::from_bits(v.int().unwrap() as u32);
    assert_eq!(
        value(store.member(rect, Left, None, &mut event).unwrap()),
        3.
    );
    store
        .member(rect, Bottom, Some(f(18.)), &mut event)
        .unwrap();
    assert!(
        store
            .member(rect, Bottom, Some(f(f32::NAN)), &mut event)
            .is_err()
    );
    assert_eq!(
        value(
            store
                .call(Op::RectHeight, &[rect], &mut event, None, None)
                .unwrap()
                .unwrap()
        ),
        14.
    );
    assert!(store.member(rect, Ascent, None, &mut event).is_err());
    store
        .call(Op::PaintInit, &[ink], &mut event, None, None)
        .unwrap();
    let fonts = Some(CanvasFonts([
        Some(FONT),
        Some(include_bytes!(
            "../../../../../assets/fonts/JetBrainsMono-Variable.ttf"
        )),
        None,
    ]));
    let metrics = store
        .call(Op::GetMetrics, &[ink], &mut event, None, fonts)
        .unwrap()
        .unwrap();
    let a = value(store.member(metrics, Ascent, None, &mut event).unwrap());
    let d = value(store.member(metrics, Descent, None, &mut event).unwrap());
    assert!(a < 0. && d > 0.);
    assert!(store.member(metrics, Left, None, &mut event).is_err());
    store
        .member(metrics, Ascent, Some(f(-100.)), &mut event)
        .unwrap();
    let actual = value(
        store
            .call(Op::Ascent, &[ink], &mut event, None, fonts)
            .unwrap()
            .unwrap(),
    );
    assert_eq!(actual, a);
    let spacing = value(
        store
            .call(Op::FillMetrics, &[ink, metrics], &mut event, None, fonts)
            .unwrap()
            .unwrap(),
    );
    assert!(spacing >= d - a);
    assert_eq!(
        value(store.member(metrics, Ascent, None, &mut event).unwrap()),
        a
    );
    assert!(
        store
            .call(Op::FillMetrics, &[ink, rect], &mut event, None, fonts)
            .is_err()
    );
    store
        .call(
            Op::SetTypeface,
            &[ink, Const(D::Mono)],
            &mut event,
            None,
            fonts,
        )
        .unwrap();
    assert!(matches!(
        store.call(Op::GetTypeface, &[ink], &mut event, None, fonts),
        Ok(Some(Const(D::Mono)))
    ));
    let mut measure = |text: &str| {
        value(
            store
                .call(
                    Op::Measure,
                    &[ink, Value::Input(0)],
                    &mut event,
                    Some(text),
                    fonts,
                )
                .unwrap()
                .unwrap(),
        )
    };
    assert_eq!(measure("iiii"), measure("WWWW"));
    let mut next = store.mark(&[ink], &[]).unwrap();
    assert!(store.member(rect, Bottom, None, &mut next).is_err());
    assert!(store.member(metrics, Ascent, None, &mut next).is_err());
}
