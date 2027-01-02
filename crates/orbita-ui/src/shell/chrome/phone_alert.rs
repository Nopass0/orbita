//! A single foreground confirmation or live operation in the phone title
//! strip. Full messages and their separate actions remain in the center.
use super::{Desktop, Notice, progress_bar, toast_leave};
use crate::{
    geom::{Rect, Vec2},
    shell::{phone::TOP, status_badge},
    tokens::text,
};
use alloc::format;

pub(in crate::shell) fn visible(d: &Desktop) -> bool {
    d.ui.touch
        && !d.settings.dnd
        && !d.center_open
        && !d.skin.style.phone_cards
        && d.toasts.iter().any(|id| {
            d.notices.iter().any(|n| {
                n.id == *id && toast_leave(d, n) < 1.
            })
        })
}

fn bounds(width: f32, limit: f32, right: f32) -> Rect {
    let room = (width - 87. - right.max(71.)).max(0.);
    let w = room.min(limit);
    Rect::new(87.+(room-w)*0.5, 0., w, TOP)
}

pub(super) fn render(d: &mut Desktop, n: &Notice, key: u64, alpha: f32) -> bool {
    let right = d.phone_strip().right_width();
    let mut options = d.center_layout.notices();
    options.preview &= !d.settings.redact;
    let ui = &mut d.ui;
    let t = ui.theme;
    let area = bounds(ui.screen().w, d.skin.style.toast_width,right);
    if area.w < 64. {
        return false;
    }
    ui.layer(super::TOAST_LAYER, area);
    let resp = ui.interact(key, area);
    ui.push_clip(area, 0.);
    ui.p.push_opacity(alpha);
    ui.p.push_transform(
        area.center(),
        0.94 + 0.06 * alpha,
        Vec2::new(0., -13. * (1. - alpha)),
    );
    let r = area.inset_xy(1., 5.);
    ui.lens(r,20.,if resp.down {t.surface_overlay} else {t.surface_raised.with_alpha(0.89)});
    let (badge, rest) = r.split_left(if options.badges {40.} else {12.});
    if options.badges {
        let glyph = badge.center_box(28., 28.);
        if let Some(sender) = &n.android {
            sender.draw(ui, &d.windows, glyph);
        } else {
            status_badge(ui, glyph, n.status, n.icon);
        }
    }
    let (text_area, _) = rest.split_right(11.);
    let label = if let Some(file) = &n.file
        && options.preview && text_area.w > 238.
    {
        format!(
            "{} · {}",
            n.title,
            file.rsplit('/').next().unwrap_or_default()
        )
    } else {
        options.title(n,d.settings.language).into()
    };
    let show_percent = !n.indeterminate && text_area.w >= 75.;
    let (title, percent) = text_area.split_right(if n.progress.is_some() && show_percent {
        43.
    } else {
        0.
    });
    let y = if n.progress.is_some() { -3. } else { 0. };
    ui.p.text_in(
        Rect {
            y: title.y + y,
            ..title
        },
        &text::LABEL_13,
        &label,
        t.ink,
        0.,
    );
    if let Some(p) = n.progress {
        if show_percent {
            ui.p.text_in(
                Rect {
                    y: percent.y + y,
                    ..percent
                },
                &text::LABEL_SM,
                &format!("{p}%"),
                t.accent_text,
                1.,
            );
        }
        progress_bar(
            ui,
            key,
            Rect::new(title.x, r.bottom() - 9., text_area.w - 3., 3.),
            p,
            n.indeterminate,
        );
    }
    ui.p.pop_transform();
    ui.p.pop_opacity();
    ui.pop_clip();
    resp.clicked
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::{
        FrameInput, apps::AppKind, input::MouseButtons, shell::Status, system::DemoSystem,
    };

    #[test]
    fn motion_changes_only_banner_exit_and_releases_the_phone_hit_area() {
        use crate::ui::MotionPace;
        for (pace, enabled) in [(MotionPace::Fast, true), (MotionPace::Calm, true), (MotionPace::Calm, false)] {
            let mut d = Desktop::new(DemoSystem::boxed());
            d.enable_phone();
            d.ui.touch = true;
            d.settings.look.motion_pace = pace;
            d.settings.look.animations = enabled;
            d.ui.look = d.settings.look.clone();
            d.notify(Notice::new("Saved", "done", Status::Success));
            let start = d.notices[0].time;
            let duration = 0.3 * f64::from(d.settings.look.motion_factor());
            d.ui.now = start + 5.99;
            assert!(visible(&d));
            assert_eq!(toast_leave(&d, &d.notices[0]), 0.);
            d.ui.look.motion_pace = MotionPace::Standard;
            if enabled {
                d.ui.now = start + 6. + duration * 0.5;
                assert!(visible(&d));
                assert!((toast_leave(&d, &d.notices[0]) - 0.5).abs() < 0.001);
            }
            d.ui.now = start + 6. + duration + 0.001;
            assert!(!visible(&d));
            assert_eq!(toast_leave(&d, &d.notices[0]), 1.);
        }
    }

    #[test]
    fn compact_touch_alerts_leave_clock_bell_and_document_available() {
        for width in [280., 320., 360., 414., 600., 880.] {
            let r = bounds(width, 364.,68.);
            assert!(r.x >= 82. && r.right() <= width - 64. && r.bottom() <= TOP);
        }
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        d.settings.look.animations = false;
        d.open(AppKind::Editor, None);
        let path = "/home/user/message.txt";
        d.sys.write_file(path, b"opened by touch").unwrap();
        d.notify(Notice::new("Saved", "past", Status::Success));
        d.notify(Notice::new("Saved", path, Status::Success).with_file(path));
        for (i, pressed) in [false, true, false].into_iter().enumerate() {
            d.frame(&FrameInput {
                width: 360,
                height: 800,
                scale: 1.,
                time: 0.2 + i as f64 / 10.,
                mouse: Some(Vec2::new(170., 24.)),
                buttons: MouseButtons(if pressed { MouseButtons::LEFT } else { 0 }),
                ..Default::default()
            });
        }
        assert_eq!(
            d.windows.last().unwrap().app.session_arg().as_deref(),
            Some(path)
        );
        assert_eq!(d.notices.len(), 2);
        assert!(visible(&d));
        assert!(!d.center_open);
        for (i, (y, down)) in [(24., true), (196., false)].into_iter().enumerate() {
            d.frame(&FrameInput {
                width: 360,
                height: 800,
                scale: 1.,
                time: 0.5 + i as f64 / 10.,
                mouse: Some(Vec2::new(170., y)),
                buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
                ..Default::default()
            });
        }
        assert!(d.center_open);
        assert!(d.toasts.is_empty());
        d.center_open = false;
        d.notify(Notice::new("Later", path, Status::Success));
        d.skin.style.phone_cards = true;
        assert!(!visible(&d));
    }
}
