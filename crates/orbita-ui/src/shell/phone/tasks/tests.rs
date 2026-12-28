use super::*;
use crate::{input::MouseButtons, system::DemoSystem};

fn desktop(animated: bool) -> Desktop {
    let mut d = Desktop::new(DemoSystem::boxed());
    d.enable_phone();
    d.settings.look.animations = animated;
    d
}

fn event(d: &mut Desktop, x: f32, y: f32, down: bool, dt: f64) {
    let time = d.ui.now + dt;
    d.frame(&FrameInput {
        width: 480,
        height: 1040,
        scale: 1.,
        time,
        mouse: Some(Vec2::new(x, y)),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
}
fn idle(d: &mut Desktop) {
    event(d, 240., 520., false, 0.8);
}
fn open(d: &mut Desktop, kind: AppKind) -> u64 {
    let id = d.open(kind, None);
    idle(d);
    idle(d);
    assert_eq!(d.focused, Some(id));
    id
}
fn recents(d: &mut Desktop) {
    event(d, 240., 1025., true, 0.1);
    event(d, 240., 1025., false, 0.57);
    idle(d);
    assert!(d.phone.as_ref().unwrap().recent);
    assert!(d.focused.is_none());
}
fn tasks(d: &Desktop) -> &Tasks {
    &d.phone.as_ref().unwrap().tasks
}
fn swipe(d: &mut Desktop, dx: f32, dy: f32, duration: f64) {
    event(d, 228., 520., true, 0.14);
    event(d, 228. + dx, 520. + dy, true, duration);
    event(d, 228. + dx, 520. + dy, false, 0.03);
}
fn owners(d: &Desktop) -> Vec<u64> {
    live(&d.windows).map(|w| w.id).collect()
}

#[test]
fn home_return_and_card_dismissal_scale_once_without_moving_the_hold_threshold() {
    use crate::ui::MotionPace;
    for (pace, duration) in [(MotionPace::Fast, 0.28), (MotionPace::Calm, 0.56)] {
        let mut d = desktop(true);
        d.settings.look.motion_pace = pace;
        d.skin.style.return_duration = 0.4;
        d.skin.style.recent_duration = 0.4;
        let app = open(&mut d, AppKind::Calculator);
        event(&mut d, 240., 1025., true, 0.1);
        event(&mut d, 240., 1025., false, 0.44);
        assert!(d.focused.is_none() && !d.phone.as_ref().unwrap().recent);
        let area = Rect::new(0., TOP, 480., 1040. - TOP - BOTTOM);
        let returning = |d: &mut Desktop| {
            d.phone.as_mut().unwrap().motion.leaving(&mut d.ui, area).is_some()
        };
        d.settings.look.motion_pace = MotionPace::Standard;
        event(&mut d, 240., 1025., false, duration - 0.001);
        assert!(returning(&mut d));
        event(&mut d, 240., 1025., false, 0.002);
        assert!(!returning(&mut d));

        d.settings.look.motion_pace = pace;
        event(&mut d, 240., 1025., true, 0.1);
        event(&mut d, 240., 1025., false, 0.46);
        assert!(d.phone.as_ref().unwrap().recent);
        idle(&mut d);
        swipe(&mut d, 0., -218., 0.19);
        d.settings.look.motion_pace = MotionPace::Standard;
        event(&mut d, 240., 520., false, duration * 0.69 - 0.001);
        assert_eq!(owners(&d), [app]);
        event(&mut d, 240., 520., false, 0.002);
        assert!(owners(&d).is_empty());
    }
}

#[test]
fn task_previews_reuse_real_frames_and_clear_for_redaction() {
    use alloc::sync::Arc;
    let mut d = desktop(false);
    let calc = open(&mut d, AppKind::Calculator);
    assert!(tasks(&d).surfaces.get(calc).is_none());
    recents(&mut d);
    let image = tasks(&d).surfaces.get(calc).unwrap().clone();
    assert!(image.dimensions().0 <= 232 && image.dimensions().1 <= 480);
    idle(&mut d);
    assert!(Arc::ptr_eq(&image, tasks(&d).surfaces.get(calc).unwrap()));
    d.settings.redact = true;
    idle(&mut d);
    assert!(tasks(&d).surfaces.get(calc).is_none());
    swipe(&mut d, 0., -216., 0.35);
    assert!(owners(&d).is_empty());
}

#[test]
fn task_previews_block_terminal_security_and_camera_and_leave_other_apps_intact() {
    let mut d = desktop(false);
    d.ui.developer.enabled = true;
    let editor = open(&mut d, AppKind::Editor);
    let terminal = open(&mut d, AppKind::Terminal);
    let security = d.open(AppKind::Settings, Some("security"));
    idle(&mut d);
    recents(&mut d);
    assert!(tasks(&d).surfaces.get(editor).is_some());
    assert!(tasks(&d).surfaces.get(terminal).is_none());
    assert!(tasks(&d).surfaces.get(security).is_none());
    d.clear_phone_surfaces();
    assert!(tasks(&d).surfaces.get(editor).is_none());
    let camera = d.open(AppKind::Photos, Some("camera"));
    idle(&mut d);
    assert!(matches!(&d.windows.last().unwrap().app, App::Photos(p) if p.is_camera()));
    recents(&mut d);
    assert!(tasks(&d).surfaces.get(camera).is_none());
}

#[test]
fn gesture_targets_the_selected_window_and_resume_keeps_the_original_state() {
    for animations in [true, false] {
        let mut d = desktop(animations);
        let a = open(&mut d, AppKind::Calculator);
        let b = open(&mut d, AppKind::About);
        let c = open(&mut d, AppKind::Editor);
        recents(&mut d);
        assert_eq!(owners(&d), [c, b, a]);
        swipe(&mut d, 215., -12., 0.40);
        if animations {
            assert!(tasks(&d).motion.position < 1.);
        }
        idle(&mut d);
        assert_eq!(tasks(&d).motion.position, 1.);
        swipe(&mut d, -5., -218., 0.19);
        if animations {
            assert_eq!(owners(&d), [c, b, a]);
            event(&mut d, 240., 520., false, 0.11);
            assert_eq!(tasks(&d).motion.moving_card(), Some(b));
            idle(&mut d);
        }
        assert_eq!(owners(&d), [c, a]);
        assert!(tasks(&d).surfaces.get(b).is_none());
        assert_eq!(tasks(&d).motion.position, 1.);
        event(&mut d, 240., 520., true, 0.13);
        event(&mut d, 240., 520., false, 0.07);
        assert_eq!(d.focused, Some(a));
        event(&mut d, 240., 520., false, 0.04);
        assert_eq!(d.phone.as_ref().unwrap().motion.resuming(), animations);
        idle(&mut d);
        assert!(!d.phone.as_ref().unwrap().motion.resuming());
        assert_eq!(owners(&d), [a, c]);
    }
}

#[test]
fn stale_interrupted_and_short_swipes_do_not_close_a_neighbor() {
    let mut d = desktop(true);
    let left = open(&mut d, AppKind::About);
    let center = open(&mut d, AppKind::Calculator);
    recents(&mut d);
    swipe(&mut d, 1., -32., 0.36);
    idle(&mut d);
    assert_eq!(owners(&d), [center, left]);
    event(&mut d, 221., 515., true, 0.1);
    event(&mut d, 221., 219., true, 0.1);
    d.cancel_phone_gesture();
    event(&mut d, 221., 219., false, 0.1);
    idle(&mut d);
    assert_eq!(owners(&d), [center, left]);
    swipe(&mut d, 0., -198., 0.27);
    assert_eq!(tasks(&d).motion.moving_card(), Some(center));
    d.close(center);
    idle(&mut d);
    assert_eq!(owners(&d), [left]);
    assert!(tasks(&d).motion.moving_card().is_none());
}

#[test]
fn flick_projects_velocity_and_excess_drag_springs_back_at_end() {
    let mut d = desktop(true);
    let _ = open(&mut d, AppKind::About);
    let _ = open(&mut d, AppKind::Calculator);
    recents(&mut d);
    swipe(&mut d, 92., -3., 0.045);
    idle(&mut d);
    assert_eq!(tasks(&d).motion.position, 1.);
    event(&mut d, 150., 520., true, 0.1);
    event(&mut d, 417., 520., true, 0.13);
    assert!((1.0..1.20).contains(&tasks(&d).motion.position));
    event(&mut d, 417., 520., false, 0.15);
    idle(&mut d);
    assert_eq!(tasks(&d).motion.position, 1.);
    assert!(d.focused.is_none());
}

#[test]
fn swipe_honors_editor_unsaved_document_prompt() {
    let mut d = desktop(false);
    let editor = open(&mut d, AppKind::Editor);
    let App::Editor(e) = &mut d.windows.last_mut().unwrap().app else {
        panic!()
    };
    e.insert("Unsaved draft");
    recents(&mut d);
    swipe(&mut d, 0., -240., 0.33);
    idle(&mut d);
    assert_eq!(d.focused, Some(editor));
    assert_eq!(owners(&d), [editor]);
    let App::Editor(e) = &d.windows[0].app else {
        panic!()
    };
    assert_eq!(e.lines[0], "Unsaved draft");
}

#[test]
fn card_header_and_neighbors_fit_small_phones_and_landscape() {
    let d = desktop(false);
    for (w, h) in [(320., 544.), (360., 640.), (480., 1040.), (1040., 480.)] {
        let area = Rect::new(0., TOP, w, h - TOP - BOTTOM);
        let m = Layout::new(area, &d.skin);
        assert!(m.header(m.card).y >= TOP - 0.01);
        assert!(m.card.bottom() <= area.bottom() - 20.);
        assert!(m.card_at(-1., 0.).right() > 7.);
        assert!(m.card_at(1., 0.).x < w - 7.);
    }
}

#[test]
fn layout_moves_the_close_hit_and_hidden_buttons_are_inert() {
    let mut d = desktop(false);
    let editor = open(&mut d, AppKind::Editor);
    let area = Rect::new(0., TOP, 480., 1040. - TOP - BOTTOM);
    let m = Layout::new(area, &d.skin);
    let old = m.close(m.card).unwrap().center();
    assert_eq!(m.hit(old, 0., &d.windows), gesture::Hit::Close(editor));
    let (pages, hint) = m.slots.footer(120., 480., 3);
    assert!(pages.unwrap() < hint.unwrap());
    d.skin.recents = alloc::vec![2, 1, 4, 3];
    let m = Layout::new(area, &d.skin);
    let left = m.close(m.card).unwrap().center();
    assert!(left.x < m.card.center().x);
    assert_eq!(m.hit(old, 0., &d.windows), gesture::Hit::Card(editor));
    assert_eq!(m.hit(left, 0., &d.windows), gesture::Hit::Close(editor));
    let (pages, hint) = m.slots.footer(120., 480., 3);
    assert!(hint.unwrap() < pages.unwrap());
    d.skin.recents = alloc::vec![1];
    let m = Layout::new(area, &d.skin);
    assert!(m.close(m.card).is_none());
    assert_eq!(m.hit(left, 0., &d.windows), gesture::Hit::Card(editor));
    assert_eq!(m.slots.footer(120., 480., 3), (None, None));
}
