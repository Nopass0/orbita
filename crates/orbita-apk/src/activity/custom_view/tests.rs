use super::*;

const APK: &[u8] = include_bytes!("../../../tests/sketch/Sketch.apk");
const FONT: &[u8] = include_bytes!("../../../../../assets/fonts/Onest-Variable.ttf");

fn launch(width: f32, scale: f32) -> Activity {
    let mut package = crate::Package::inspect(APK.to_vec()).unwrap();
    package.installable().unwrap();
    package.set_viewport(Viewport::from_window(width, 640., scale, true));
    package.set_drawing_font(FONT);
    package.launch().unwrap()
}

#[test]
fn signed_custom_view_draws_survives_rollover_and_repaints_only_when_invalidated() {
    let mut app = launch(320., 1.);
    assert_eq!(app.views().len(), 6);
    let id = app.views()[2].identity();
    let first = app.drawing_image(id).unwrap();
    assert!(app.is_custom_view(id));
    assert_eq!(app.views()[2].margin_top, 12);
    assert_eq!(app.views()[2].image_height, 150);
    assert_eq!(first.dimensions(), (320, 150));
    let old = first.pixels();
    assert_eq!(old[0], 0xff13263b);
    assert!(old.iter().filter(|&&x| x == 0xff65e0c7).count() > 50);
    app.click(5).unwrap();
    assert_eq!(app.views()[1].text, "Sketch keeps 120 samples in memory");
    assert!(Arc::ptr_eq(&app.drawing_image(id).unwrap().pixels(), &old));
    app.click(3).unwrap();
    assert_eq!(app.views()[1].text, "Added one sample");
    let next = app.drawing_image(id).unwrap().pixels();
    assert_ne!(&old[..], &next[..]);
    assert_eq!(old[0], 0xff13263b);
    // Exercise every circular-buffer position, including 120 and wrap-around.
    for _ in 0..120 {
        app.click(3).unwrap();
    }
    let full = app.drawing_image(id).unwrap().pixels();
    assert!(full.iter().filter(|&&x| x == 0xff65e0c7).count() > 120);
    app.click(4).unwrap();
    let empty = app.drawing_image(id).unwrap().pixels();
    assert!(!empty.contains(&0xff65e0c7));
    assert!(full.contains(&0xff65e0c7));
    assert!(app.camera_image(id).is_none() && app.media_view().is_none());
}

#[test]
fn shell_card_inset_limits_the_view_canvas_without_rotating_resources() {
    let full = Viewport::from_window(430., 820., 1., true).unwrap();
    let inside = full.with_drawing_inset(18.);
    assert_eq!(inside.changes(full), 0);
    assert_eq!(inside.drawing_size(0, 150).unwrap(), [394, 150]);
    assert_eq!(inside.drawing_size(16, 150).unwrap(), [378, 150]);
    assert_eq!(inside.drawing_height(), 784);
    let mut app = launch(430., 1.);
    let id = app.views()[2].identity();
    app.set_viewport(Some(inside));
    assert!(app.configuration_changed().unwrap());
    assert_eq!(app.drawing_image(id).unwrap().dimensions(), (394, 150));
}

#[test]
fn drawable_tracks_density_but_limits_physical_backing_pixels() {
    for (width, scale) in [(192., 1.), (480., 2.), (1280., 3.)] {
        let mut app = launch(width, scale);
        let view = app.views()[2].identity();
        assert_eq!(app.views()[2].margin_top, 12);
        assert_eq!(app.views()[2].image_height, 150);
        let physical = [(width * scale) as i32, (150. * scale) as i32];
        assert_eq!(app.state.custom_view.unwrap().size, physical);
        let (w, h) = app.drawing_image(view).unwrap().dimensions();
        assert!(w <= CanvasBitmap::MAX_EDGE && h <= CanvasBitmap::MAX_EDGE);
        assert!(w * h <= CanvasBitmap::MAX_PIXELS);
        assert!((w as f32 / width - h as f32 / 150.).abs() < 0.02);
        app.click(3).unwrap();
        assert_eq!(app.drawing_image(view).unwrap().dimensions(), (w, h));
    }
}

#[test]
fn duplicate_or_forged_surface_cannot_use_the_native_callback() {
    let mut app = launch(240., 1.);
    let id = app.views()[2].identity();
    let other = app.views()[0].identity();
    let state = &mut app.state;
    let p = &app.program;
    assert_eq!(state.new_custom(p), Err(Error::Framework));
    assert_eq!(state.check_custom(Value::Object(id)), Ok(()));
    assert!(state.check_custom(Value::Object(other)).is_err());
    let plan = p.custom_view.as_ref().unwrap();
    let mut caller = Frame::new(p, plan.init, &[Value::Object(id), Value::This]).unwrap();
    for which in [ViewCall::Draw, ViewCall::Invalidate, ViewCall::Width] {
        assert!(
            state
                .view_call(p, &mut caller, which, &[Value::Object(other)])
                .is_err()
        );
    }
    assert!(
        state
            .view_call(
                p,
                &mut caller,
                ViewCall::ParentInit,
                &[Value::Object(id), Value::This]
            )
            .is_err()
    );
    assert!(
        state
            .view_call(
                p,
                &mut caller,
                ViewCall::Edit(plan.draw),
                &[Value::Object(id)]
            )
            .is_err()
    );
    assert!(
        state
            .view_call(p, &mut caller, ViewCall::Draw, &[Value::Object(id)])
            .is_err()
    );
}

#[test]
fn top_margin_is_a_checked_event_local_field() {
    let app = launch(320., 1.);
    let mut budget = Budget::new(&app.state).unwrap();
    let p = budget.allocate_layout().unwrap();
    assert!(budget.layout_margin(p, None).is_err());
    let mut state = app.state.clone();
    state
        .layout_call(
            Call::LayoutInit,
            &[p, Value::Int(-1), Value::Int(200)],
            &mut budget,
            None,
        )
        .unwrap();
    assert_eq!(budget.layout_margin(p, None), Ok(Value::Int(0)));
    assert_eq!(
        budget.layout_margin(p, Some(Value::Int(40))),
        Ok(Value::Int(40))
    );
    assert_eq!(budget.layout_margin(p, None), Ok(Value::Int(40)));
    for invalid in [Value::Int(-1), Value::Int(i32::MAX), Value::This] {
        assert!(budget.layout_margin(p, Some(invalid)).is_err());
        assert_eq!(budget.layout_margin(p, None), Ok(Value::Int(40)));
    }
    let mut next = Budget::new(&app.state).unwrap();
    assert!(next.layout_margin(p, None).is_err());
}

#[test]
fn resizing_foreground_view_is_deferred_coalesced_and_never_a_grant() {
    let mut app = launch(320., 1.);
    let id = app.views()[2].identity();
    app.click(3).unwrap();
    let before = app.drawing_image(id).unwrap().pixels();
    let a = Viewport::from_window(400., 600., 1., true);
    let b = Viewport::from_window(360., 520., 1., true);
    assert_eq!(app.configuration_target(), None);
    app.set_viewport(a);
    assert_eq!(app.configuration_target(), a);
    app.set_viewport(b);
    assert_eq!(app.configuration_target(), b);
    assert!(!app.configuration_recreates());
    assert!(Arc::ptr_eq(
        &app.drawing_image(id).unwrap().pixels(),
        &before
    ));
    app.state.pending = Some(intents::Action::Finish);
    assert_eq!(app.configuration_target(), None);
    assert!(!app.configuration_changed().unwrap());
    app.state.pending = None;
    assert!(app.pause().unwrap());
    assert_eq!(app.configuration_target(), None);
    assert!(!app.configuration_changed().unwrap());
    assert!(app.resume_foreground().unwrap());
    assert_eq!(app.configuration_target(), b);
    assert!(app.configuration_changed().unwrap());
    assert!(!app.configuration_changed().unwrap());
    assert!(app.notification_request().is_none() && app.camera_request().is_none());
    assert!(app.media_request().is_none() && app.web_request().is_none());
    assert_eq!(app.drawing_image(id).unwrap().dimensions(), (360, 150));
    assert_eq!(app.views()[1].text, "Added one sample");
    assert!(!Arc::ptr_eq(
        &app.drawing_image(id).unwrap().pixels(),
        &before
    ));
    assert_eq!(app.configuration_target(), None);
    app.set_viewport(Viewport::from_window(360., 420., 1., true));
    assert_eq!(app.configuration_target(), None);
}

#[test]
fn failed_draw_discards_private_frame_and_preserves_last_visible_bitmap() {
    let app = launch(240., 1.);
    let id = app.views()[2].identity();
    let before = app.drawing_image(id).unwrap().pixels();
    let mut state = app.state.clone();
    let mut budget = Budget::new(&state).unwrap();
    state.custom_view.as_mut().unwrap().dirty = true;
    budget.steps = 0;
    assert!(state.flush_view(&app.program, &mut budget).is_err());
    assert!(Arc::ptr_eq(
        &app.drawing_image(id).unwrap().pixels(),
        &before
    ));
    assert!(before.contains(&0xff65e0c7));
}
