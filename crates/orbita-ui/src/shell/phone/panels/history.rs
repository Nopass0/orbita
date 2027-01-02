//! Notification history. Only explicit buttons may cancel a background operation.
use super::*;

#[derive(Clone, Copy)]
enum Action {
    Open,
    Reveal,
    Cancel,
    Save,
    Sender,
    Dismiss(f32),
    Clear,
}

fn finish_dismissal(d: &mut Desktop) {
    if let Some((id, _, _)) = d.phone.as_mut().and_then(|p| p.dismissing.take()) {
        d.notices.retain(|n| n.id != id || n.progress.is_some());
        d.dismiss_toast(id);
    }
}

fn apply(d: &mut Desktop, id: u64, action: Action) {
    if matches!(action, Action::Clear) {
        finish_dismissal(d);
        d.notices.retain(|n| n.progress.is_some());
        d.clear_toasts();
        d.notice_drag = None;
        d.notice_scroll = 0.;
        return;
    }
    let Some(i) = d.notices.iter().position(|n| n.id == id) else {
        return;
    };
    let n = &d.notices[i];
    match action {
        Action::Open | Action::Reveal if n.file.is_some() => {
            let path = n.file.clone().unwrap();
            chrome::center::open_notice_file(d, path, matches!(action, Action::Reveal));
        }
        Action::Open if chrome::screenshot_notice_actions(d, id).0 => d.pending_screenshot_open = Some(id),
        Action::Save if chrome::screenshot_notice_actions(d, id).1 => d.pending_screenshot_save = Some(id),
        Action::Cancel if n.progress.is_some() => {
            if let Some(ticket) = n.transfer {
                d.cancel_transfer(ticket);
            } else if let Some(job) = d.install.as_mut().filter(|j| j.notice == id) {
                job.cancel = true;
            } else if d.background.as_ref().is_some_and(|j| j.notice == Some(id)) {
                d.cancel_background();
            }
        }
        Action::Sender if n.android.is_some() => d.focus_android_notice(id),
        Action::Sender if n.origin.is_some() => crate::shell::native_notices::focus(d, n.origin.unwrap()),
        Action::Sender if n.sender.is_some() => chrome::center::focus_sender(d, n.sender.unwrap()),
        Action::Dismiss(shift) if n.progress.is_none() => {
            if d.ui.look.animations {
                // A second swipe can finish before the first card leaves the screen.
                // Commit the accepted dismissal before reusing its animation slot.
                finish_dismissal(d);
                if let Some(phone) = d.phone.as_mut() {
                    let exit = crate::anim::Tween {
                        from: 0.,
                        to: 1.,
                        start: d.ui.now,
                        duration: 0.22 * d.ui.look.motion_factor(),
                        ease: Ease::Out,
                    };
                    phone.dismissing = Some((id, shift, exit));
                    d.ui.anims.mark_active();
                }
            } else {
                d.notices.remove(i);
                d.dismiss_toast(id);
            }
        }
        _ => {}
    }
}

fn button(ui: &mut Ui, key: u64, r: Rect, title: &str) -> bool {
    let hit = ui.interact(key, r);
    let t = ui.theme;
    let press = ui.hover_t(key, hit.down);
    ui.p.rect(
        r.inset_xy(1., 3.),
        16.,
        Paint::Solid(t.accent_soft.mix(t.accent, press * 0.24)),
    );
    caption(ui, r, title, &text::LABEL_MD, t.accent_text, 0.5);
    hit.clicked
}

pub(super) fn dismissing(d: &mut Desktop) -> Option<(u64, f32, f32)> {
    let (id, start, exit) = d.phone.as_ref()?.dismissing?;
    if exit.done(d.ui.now) || !d.ui.look.animations {
        finish_dismissal(d);
        None
    } else {
        d.ui.anims.mark_active();
        Some((id, start, exit.value(d.ui.now)))
    }
}

pub(super) fn show(
    d: &mut Desktop,
    area: Rect,
    gap: f32,
    now: Option<crate::system::WallClock>,
    exit: Option<(u64, f32, f32)>,
) {
    let t = d.ui.theme;
    let l = d.settings.language;
    let options = d.center_layout.notices();
    let shrink = if options.compact { 20. } else { 0. };
    let gap = if options.compact {gap.min(7.)} else {gap};
    let width = area.w;
    let stamp = now.map(|c| chrome::localized_date(c, l));
    let (date, list) = area.split_top(54.);
    let (left, right) = date.split_right(46.);
    if round(
        &mut d.ui,
        id("notice-prefs"),
        right.center_box(46., 46.),
        Icon::ITune,
    ) {
        d.center_open = false;
        d.open(AppKind::Settings, Some("notifications"));
    }
    let mut selected = None;
    let mut label = left;
    if d.notices.iter().any(|n| n.progress.is_none()) {
        let (room, clear) = left.split_right(96.);
        if d.ui.interact(id("phone-clear"), clear).clicked {
            selected = Some((0, Action::Clear));
        }
        label = room;
        caption(
            &mut d.ui,
            clear,
            l.text("Очистить", "Clear"),
            &text::TITLE_SM,
            t.accent_text,
            0.5,
        );
    }
    caption(
        &mut d.ui,
        label,
        stamp.as_deref().unwrap_or(l.text("Сегодня", "Today")),
        &text::LABEL_MD,
        t.ink_muted,
        0.,
    );
    let viewport = Rect::new(list.x, list.y + gap, list.w, (list.h - gap).max(0.));
    if d.notices.is_empty() {
        let center = viewport.center().y - viewport.h * 0.11;
        let disk = Rect::new(area.center().x - 38., center - 85., 76., 76.);
        d.ui.p.rect(disk, 38., Paint::Solid(t.surface_overlay));
        d.ui.icon(Icon::IBell, disk.inset(20.), t.accent_text);
        caption(
            &mut d.ui,
            Rect::new(viewport.x, center, viewport.w, 42.),
            l.text("Нет уведомлений", "No notifications"),
            &text::TITLE_MD,
            t.ink,
            0.5,
        );
        let active = d.settings.dnd;
        let focus = Rect::new(area.center().x - 115., center + 55., 230., 48.);
        if button(
            &mut d.ui,
            id("notices-quiet"),
            focus,
            if active {
                l.text("Включить уведомления", "Resume notifications")
            } else {
                l.text("Не беспокоить", "Do Not Disturb")
            },
        ) {
            d.settings.dnd = !active;
        }
        return;
    }
    // Derive geometry once per frame so painting, touch and kinetic scrolling
    // agree even when new background jobs arrive during a dismissal.
    let mut heights = [(0., 0., false, false); MAX_NOTICE_HISTORY];
    let mut total = 0.;
    for (n, entry) in d.notices.iter().zip(&mut heights) {
        let (open, save) = chrome::screenshot_notice_actions(d, n.id);
        let live = n.progress.is_some();
        let actions = n.file.is_some() || live || open || save;
        let h = (if live {
            146.
        } else if actions {
            128.
        } else {
            82.
        }) - shrink;
        let collapse = exit.filter(|e| e.0 == n.id).map_or(0., |e| e.2);
        let advance = (h + gap) * (1. - collapse);
        total += advance;
        *entry = (h, advance, open, save);
    }
    let scroll =
        d.ui.scroll(id("phone-notices"), viewport, total, &mut d.notice_scroll);
    let mut y = viewport.y - scroll;
    d.ui.push_clip(viewport, 0.);
    for (n, (h, advance, screenshot_open, screenshot_save)) in d.notices.iter().zip(heights) {
        let row = Rect::new(viewport.x, y, width, h);
        y += advance;
        if row.intersect(&viewport).is_empty() {
            continue;
        }
        let ui = &mut d.ui;
        let key = id2(id("phone-notice"), n.id);
        // The next card can already occupy the departing card's original hit area.
        let row_exit = exit.filter(|e| e.0 == n.id);
        let held = row_exit.is_some().then(|| ui.hold_input());
        let live = n.progress.is_some();
        let body = Rect::new(row.x, row.y, row.w, (if live { 94. } else { 82. }) - shrink);
        let hit = ui.interact(key, body);
        if hit.pressed && !live {
            d.notice_drag = Some((n.id, ui.mouse));
        }
        let diff = d
            .notice_drag
            .filter(|v| v.0 == n.id)
            .map_or(Vec2::ZERO, |v| ui.mouse.sub(v.1));
        let moving = !ui.panning() && diff.x.abs() > 8. && diff.x.abs() > diff.y.abs() * 1.4;
        let offset = if moving { diff.x.clamp(-width, width) } else { 0. };
        let shift = ui.anim(
            id2(key, 1),
            offset,
            if moving { 0. } else { motion::FAST },
            Ease::Out,
        );
        let (shift, alpha) = if let Some((_, from, k)) = row_exit {
            (from + (from.signum() * (width + gap) - from) * k, 1. - k)
        } else {
            (shift, 1. - shift.abs() / width * 0.65)
        };
        if moving && ui.left_released() && offset.abs() > width * 0.22 {
            selected = Some((n.id, Action::Dismiss(offset)));
        } else if hit.clicked && diff.length() < 12. && !ui.panning() && exit.is_none() {
            let action = if n.file.is_some() {
                Action::Open
            } else if n.sender.is_some() {
                Action::Sender
            } else {
                Action::Dismiss(width * 0.03)
            };
            selected = Some((n.id, action));
        }
        ui.p.push_transform(Vec2::ZERO, 1., Vec2::new(shift, 0.));
        ui.p.push_opacity(alpha);
        let press = ui.hover_t(key, hit.down && !moving);
        card(ui, row, d.skin.style.phone_panel_radius.min(27.), press, 0.);
        let size = 42.-shrink*0.35;
        let glyph = Rect::new(body.x + 15., body.y + (80.-shrink-size)/2., size, size);
        let tx = if options.badges {
            if let Some(sender) = &n.android {
                sender.draw(ui, &d.windows, glyph);
            } else if let Some(ticket) = n.origin {
                ticket.channel.draw(ui, glyph);
            } else if let Some(app) = n.sender {
                crate::apps::draw_app_icon(ui, app, glyph, false);
            } else {
                status_badge(ui, glyph, n.status, n.icon);
            }
            glyph.right()+13.
        } else {
            body.x+17.
        };
        let w = body.right() - tx - 17.;
        let title = Rect::new(tx, row.y + 15. - shrink * 0.43, w, 22.);
        let when = if let Some(p) = n.progress.filter(|_| !n.indeterminate) {
            format!("{p}%")
        } else if options.time {
            chrome::ago_text(ui.now - n.time, l)
        } else { String::new() };
        let (subject, time) = title.split_right((ui.p.measure(&text::LABEL_SM, &when) + 7.).min(w * 0.38));
        caption(ui, time, &when, &text::LABEL_SM, t.ink_muted, 1.);
        caption(ui, subject, options.title(n, l), &text::TITLE_SM, t.ink, 0.);
        caption(
            ui,
            Rect::new(tx, row.y + 40. - shrink * 0.6, w, 22.),
            options.message(n,l),
            &text::BODY_MD,
            t.ink_muted,
            0.,
        );
        if let Some(p) = n.progress {
            chrome::progress_bar(ui, key, Rect::new(tx, row.y + 72. - shrink * 0.86, w, 4.), p, n.indeterminate);
        }
        if h > 82. - shrink {
            let actions = Rect::new(row.x + 13., row.bottom() - 53., width - 26., 44.);
            let file = n.file.is_some();
            let can_open = file || screenshot_open;
            let can_save = file || live || screenshot_save;
            let (first, last) = if can_open && can_save {
                let (r, s) = actions.split_left(actions.w / 2.);
                (r.inset_xy(3., 0.), s.inset_xy(3., 0.))
            } else {
                (actions, actions)
            };
            if can_open && button(ui, id2(key, 3), first, l.text("Открыть", "Open")) {
                selected = Some((n.id, Action::Open));
            }
            let (text, action) = if file {
                (l.text("В папке", "Show in Files"), Action::Reveal)
            } else if live {
                (l.text("Отменить", "Cancel"), Action::Cancel)
            } else {
                (l.text("Сохранить", "Save"), Action::Save)
            };
            if can_save && button(ui, id2(key, 4), last, text) {
                selected = Some((n.id, action));
            }
        }
        ui.p.pop_opacity();
        ui.p.pop_transform();
        if let Some(input) = held {
            ui.resume_input(input);
        }
    }
    d.ui.pop_clip();
    if d.ui.left_released() {
        d.notice_drag = None;
    }
    if let Some((id, action)) = selected {
        apply(d, id, action);
    }
}
