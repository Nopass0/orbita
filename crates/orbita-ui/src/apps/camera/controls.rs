//! The preview is aspect-fitted, so grid intersections and the final
//! image agree. The circular shutter has a separate, stable hit target.
use super::{Camera, Design, Exit, Framing, State};
use crate::{
    anim::Ease,
    apps::AppCx,
    color::Color,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    input::Key,
    tokens::{DARK, Theme, text},
    ui::{CursorKind, id2},
};
use alloc::format;
use orbita_abi::shell_actions as sdk;

struct Layout {
    content: Rect,
    tools: Rect,
    capture: Rect,
    framing: Rect,
    modes: Rect,
    lens: f32,
    side: bool,
}

impl Layout {
    fn new(r: Rect, d: Design, touch: bool) -> Self {
        let margin = d.margin.min(r.w * 0.05).min(r.h * 0.05);
        let lens = 46f32
            .min((r.w - 2. * margin - 8.) / d.tools.iter().len() as f32)
            .min(r.h * 0.21);
        let cap = d
            .shutter
            .min((r.w - 2. * margin) / d.actions.iter().len() as f32)
            .min(r.h * 0.32);
        let safe = r.inset(margin);
        if touch && d.landscape != 2 && safe.w >= 650. && safe.h >= 270. && r.w > r.h {
            // Keep a large, undistorted image between the two thumb
            // zones. The mode switch and aspect ratios share one row.
            let rail = cap + margin;
            let (left, middle) = safe.split_left(rail);
            let (middle, right) = middle.split_right(rail);
            let (tools, capture) = if d.landscape == 0 {
                (left, right)
            } else {
                (right, left)
            };
            let lens = lens.min((tools.h - 6.) / d.tools.iter().len() as f32);
            let tools = tools.center_box(lens, tools.h);
            let capture = capture.center_box(cap, safe.h.min(354.));
            let show_modes = d.modes.iter().len() > 1;
            let show_ratios = d.ratios.iter().len() > 1;
            let (content, footer) =
                middle.split_bottom(if show_modes || show_ratios { 52. } else { 0. });
            // The full sensor rectangle remains available beneath the
            // translucent controls. Older skins keep the separate strip.
            let content = if d.overlay { middle } else { content };
            let group = footer.center_box(footer.w.min(432.), footer.h);
            let (ratios, modes) = if show_modes && show_ratios {
                group.split_right(group.w * 0.47)
            } else if show_modes {
                group.split_left(0.)
            } else {
                group.split_right(0.)
            };
            let modes = modes.center_box((modes.w - 10.).clamp(0., 188.), 42.);
            let framing = if show_ratios {
                ratios.center_box((ratios.w - 10.).clamp(0., 224.), 42.)
            } else {
                Rect::default()
            };
            return Self {
                content,
                tools,
                capture,
                framing,
                modes,
                lens,
                side: true,
            };
        }
        let (tools, rest) = safe.split_top(lens);
        let (middle, capture) = rest.split_bottom(cap);
        let two_rows = r.h >= 510. && r.w >= 228. && d.modes.iter().len() == 2;
        let (middle, modes) = middle.split_bottom(if two_rows { 52. } else { 0. });
        let modes = modes.center_box(modes.w.min(188.), modes.h.min(42.));
        let (middle, choices) = middle.split_bottom(if r.h >= 340. && d.ratios.iter().len() > 1 {
            52.
        } else {
            0.
        });
        let framing = choices.center_box(choices.w.min(224.), choices.h.min(38.));
        let capture = capture.center_box(capture.w.min(354.), capture.h);
        let pad: f32 = if r.h > 380. { 24. } else { 8. };
        let content = middle.inset_xy(0., pad.min(middle.h * 0.08));
        Self {
            content,
            tools,
            capture,
            framing,
            modes,
            lens,
            side: false,
        }
    }

    fn top(&self, index: usize, count: usize) -> Rect {
        if self.side {
            let y = if index == 0 {
                self.tools.y
            } else {
                self.tools.bottom() - self.lens * (count - index) as f32
            };
            return Rect::new(self.tools.x, y, self.lens, self.lens);
        }
        let x = if index == 0 {
            self.tools.x
        } else {
            self.tools.right() - self.lens * (count - index) as f32
        };
        Rect::new(x, self.tools.y, self.lens, self.lens)
    }

    fn bottom(&self, index: usize, count: usize) -> Rect {
        let side = self.capture.h.min(self.capture.w);
        let progress = if count == 1 {
            0.5
        } else {
            index as f32 / (count - 1) as f32
        };
        Rect::new(
            self.capture.x + (self.capture.w - side) * progress,
            self.capture.y + (self.capture.h - side) * progress,
            side,
            side,
        )
    }
}

impl Camera {
    pub(in crate::apps) fn pause(&mut self) {
        self.stop(State::Paused);
        self.next = 0.;
    }

    fn keyboard(&self, cx: &mut AppCx) -> Option<&'static str> {
        if !cx.focused || cx.ui.keys_taken || cx.ui.popup.is_some() {
            return None;
        }
        let k = cx
            .ui
            .input
            .keys
            .iter()
            .find(|k| k.down && !k.mods.alt && !k.mods.ctrl)?;
        let op = match k.key {
            Key::Space | Key::Enter => "shutter",
            Key::Escape => "back",
            Key::Char('1') => "sensor",
            Key::Char('2') => "square",
            Key::Char('3') => "portrait",
            Key::Char('g') => "grid",
            Key::Char('m') => "mirror",
            Key::Char('t') => "timer",
            Key::Char('v') => "video",
            Key::Char('z') => "zoom",
            Key::Char('o') => "recent",
            _ => return None,
        };
        cx.ui.keys_taken = true;
        Some(op)
    }

    pub(in crate::apps) fn ui(&mut self, cx: &mut AppCx, body: Rect) -> Option<Exit> {
        self.service(cx);
        let d = cx.ui.views.photos.camera;
        let t = if d.cinema { DARK } else { cx.ui.theme };
        let now = cx.ui.now;
        cx.ui.p.rect(
            body,
            0.,
            Paint::Solid(if d.cinema {
                Color::BLACK
            } else {
                t.surface_base
            }),
        );
        if body.w < 168. || body.h < 144. {
            self.pause();
            return None;
        }
        if !cx.focused || cx.ui.popup.is_some() || body.intersect(&cx.ui.screen()).is_empty() {
            self.pause();
        } else {
            if self.state == State::Paused {
                self.state = State::Starting;
            }
            self.receive(cx.sys, cx.wid, now, d.interval);
            if let (Some(clip), Some(frame)) = (&mut self.clip, &self.current) {
                clip.tick(now, frame);
            }
            if self.saving() {
                self.service(cx);
            }
            if self.deadline.is_some_and(|ms| now >= ms) {
                self.capture(cx);
            }
            if matches!(self.state, State::Starting | State::Live)
                || self.deadline.is_some()
                || self.decoding.is_some()
            {
                cx.ui.anims.mark_active();
            }
        }
        if let Some([top, bottom]) = self.palette
            && d.ambient > 0.
        {
            let backdrop = if d.cinema {
                Color::BLACK
            } else {
                t.surface_base
            };
            cx.ui.p.rect(
                body,
                0.,
                Paint::Linear {
                    angle: 160.,
                    c0: backdrop.mix(top, d.ambient * 0.5),
                    c1: backdrop.mix(top.mix(bottom, 0.5), d.ambient),
                    c2: backdrop.mix(bottom, d.ambient * 0.5),
                    mid: 0.48,
                },
            );
        }
        let layout = Layout::new(body, d, cx.ui.touch);
        let key = self.keyboard(cx);
        let gesture = self.gesture(cx, &layout, d);
        self.preview(cx, &layout, d, t);
        cx.ui.p.fresh_lenses();
        let top = self.tools(cx, &layout, d, t);
        let bottom = self.transport(cx, &layout, d, t);
        let framing = self.choices(cx, &layout, d, t);
        let mode = self.modes(cx, &layout, d, t);
        if let Some(op) = key.or(top).or(bottom).or(framing).or(mode).or(gesture)
            && self.state != State::Paused
        {
            if op == "zoom" && !self.zoomed && gesture == Some(op) && key.is_none() {
                self.target_at(cx, &layout);
            }
            return self.execute(cx, op);
        }
        None
    }

    fn sensor_rect(&self, stage: Rect) -> Option<Rect> {
        let (w, h) = self.current.as_ref()?.bitmap.1.dimensions();
        let fit = (stage.w / w as f32).min(stage.h / h as f32);
        Some(stage.center_box(w as f32 * fit, h as f32 * fit))
    }

    fn target_at(&mut self, cx: &AppCx, layout: &Layout) {
        self.anchor = None;
        self.reticle = None;
        let p = cx.ui.mouse;
        if let Some(area) = self.sensor_rect(layout.content).filter(|r| r.contains(p))
            && self.ready()
        {
            let mut x = (p.x - area.x) / area.w;
            let y = (p.y - area.y) / area.h;
            if self.mirror() {
                x = 1. - x;
            }
            self.anchor = Some([(x * 65535. + 0.5) as u16, (y * 65535. + 0.5) as u16]);
            self.reticle = Some((cx.ui.now, p));
        }
    }

    fn gesture(&mut self, cx: &mut AppCx, g: &Layout, d: Design) -> Option<&'static str> {
        let ui = &mut *cx.ui;
        if self.current.is_none() || self.deadline.is_some() || self.saving() || self.recording() {
            self.pan = None;
            return None;
        }
        let id = id2(cx.wid, 0x67ca);
        let gesture_area = if g.side && d.overlay && !(g.modes.is_empty() && g.framing.is_empty()) {
            g.content.split_bottom(52.).0
        } else {
            g.content
        };
        let hit = ui.interact(id, gesture_area);
        if hit.double_clicked && !self.video && d.tools.contains(3) {
            self.pan = None;
            return Some("zoom");
        }
        if hit.pressed {
            self.pan = Some(ui.mouse);
        }
        if hit.down {
            return None;
        }
        let delta = ui.mouse.sub(self.pan.take()?);
        if ui.active != Some(id)
            || !ui.left_released()
            || delta.x.abs() < (g.content.w * 0.14).clamp(34., 84.)
            || delta.x.abs() <= delta.y.abs() * 1.6
            || d.modes.iter().len() != 2
        {
            return None;
        }
        let video_on_right = d
            .modes
            .iter()
            .nth(1)
            .is_some_and(|i| sdk::PHOTOS_MODES[i] == "video");
        let target_video = (delta.x < 0.) == video_on_right;
        (target_video != self.video).then_some("video")
    }

    fn preview(&mut self, cx: &mut AppCx, layout: &Layout, d: Design, t: Theme) {
        let l = cx.settings.language;
        let ui = &mut *cx.ui;
        let stage = layout.content;
        let (Some(frame), Some(mut rect)) = (&self.current, self.sensor_rect(stage)) else {
            if self.state == State::Starting {
                ui.activity(stage.center_box(32., 32.), t.ink);
                return;
            }
            let label = match self.state {
                State::Invalid => l.text("Кадр повреждён", "Invalid camera frame"),
                State::TimedOut => l.text("Камера не отвечает", "Camera timed out"),
                State::Paused => l.text("Камера приостановлена", "Camera paused"),
                _ => l.text("Камера не подключена", "No camera connected"),
            };
            let compact = stage.h < 114.;
            if !compact {
                let icon = Rect::new(stage.center().x - 22., stage.center().y - 60., 44., 44.);
                ui.icon(Icon::ICamera, icon, t.ink_muted);
            }
            ui.p.text_in(stage, &text::TITLE_SM, label, t.ink, 0.5);
            if !compact && self.state != State::Paused {
                let hint = l.text("Кнопка съёмки повторит поиск", "Press the shutter to retry");
                let r = Rect::new(stage.x, stage.center().y + 16., stage.w, 24.);
                ui.p.text_in(r, &text::BODY_SM, hint, t.ink_muted, 0.5);
            }
            return;
        };
        if ui.look.animations {
            let target = self.pan.map_or(0., |start| {
                let drag = ui.mouse.sub(start);
                if drag.x.abs() > drag.y.abs() {
                    (drag.x / 110.).clamp(-1., 1.)
                } else {
                    0.
                }
            });
            let x = ui.anims.to(
                id2(cx.wid, 0x68ca),
                target,
                if self.pan.is_some() { 0. } else { 0.24 },
                Ease::Out,
                ui.now,
            );
            let move_by = x * 11.;
            rect.x += move_by;
            rect = rect.inset_xy(move_by.abs() * 0.35, move_by.abs() * 0.20);
        }
        let radius = d.corner.min(rect.h.min(rect.w) * 0.125);
        let fade = if ui.look.animations {
            let a = ((ui.now - self.acquired.unwrap_or(ui.now)) / 0.24).clamp(0., 1.) as f32;
            Ease::Out.apply(a)
        } else {
            1.
        };
        if fade < 1. {
            if let Some(old) = &self.previous {
                let (a, b) = old.1.dimensions();
                let scale = (stage.w / a as f32).min(stage.h / b as f32);
                let prior = stage.center_box(a as f32 * scale, b as f32 * scale);
                ui.p.push_opacity(1. - fade);
                ui.p.push_clip(prior, radius);
                ui.p.media_frame(id2(cx.wid, 0x69ca), prior, old.0, &old.1);
                ui.p.pop_clip();
                ui.p.pop_opacity();
            }
            ui.anims.mark_active();
        } else {
            self.previous = None;
        }
        ui.p.push_opacity(fade);
        // Keep rounding in destination pixels. A stable stream slot lets
        // VirGL replace the incoming image and the CPU skip opaque rows.
        ui.p.push_clip(rect, radius);
        ui.p.media_frame(id2(cx.wid, 0x70ca), rect, frame.bitmap.0, &frame.bitmap.1);
        ui.p.pop_clip();
        ui.p.pop_opacity();
        if fade < 1. {
            ui.p.stroke_rect(rect, radius, 1., Color::WHITE.fade(0.16 * (1. - fade)));
        }
        let amount = ui.hover_t(id2(cx.wid, 0x11ca), self.grid.unwrap_or(d.grid));
        if amount > 0.001 {
            for k in [1. / 3., 2. / 3.] {
                for line in [
                    Rect::new(rect.x + rect.w * k, rect.y, 1., rect.h),
                    Rect::new(rect.x, rect.y + rect.h * k, rect.w, 1.),
                ] {
                    ui.p.rect(line, 0., Paint::Solid(Color::WHITE.fade(0.48 * amount)));
                }
            }
        }
        if let Some((start, point)) = self.reticle {
            let phase = ((ui.now - start) / 0.48).clamp(0., 1.) as f32;
            if phase >= 1. || !ui.look.animations || d.reticle <= 0. || !rect.contains(point) {
                self.reticle = None;
            } else {
                let progress = Ease::Out.apply((phase * 3.).min(1.));
                let alpha = (1. - phase * phase).max(0.);
                let size = (d.reticle * (1. - 0.32 * progress)).min(rect.w.min(rect.h));
                let x = (point.x - size / 2.).max(rect.x).min(rect.right() - size);
                let y = (point.y - size / 2.).max(rect.y).min(rect.bottom() - size);
                let outline = Rect::new(x, y, size, size);
                ui.p.push_clip(rect, radius);
                ui.p.stroke_rect(outline, size * 0.23, 3., Color::BLACK.fade(alpha * 0.38));
                ui.p.stroke_rect(
                    outline.inset(1.),
                    size * 0.23,
                    1.5,
                    Color::WHITE.mix(t.accent, 0.16).fade(alpha),
                );
                ui.p.pop_clip();
                ui.anims.mark_active();
            }
        }
        if let Some(start) = self.flash {
            let f = ((ui.now - start) / 0.28).clamp(0., 1.) as f32;
            if f >= 1. || !ui.look.animations {
                self.flash = None;
            } else {
                let opacity = (1. - Ease::Out.apply(f)) * 0.72;
                ui.p.rect(rect, radius, Paint::Solid(Color::BLACK.fade(opacity)));
            }
        }
        if let Some(deadline) = self.deadline {
            let left = (deadline - ui.now).max(0.);
            let number = libm::ceil(left) as u32;
            let beat = if ui.look.animations {
                (number as f64 - left) as f32
            } else {
                0.
            };
            let size = (78. - 10. * Ease::Out.apply(beat)).min(rect.w.min(rect.h));
            let target = rect.center_box(size, size);
            ui.p.rect(target, size / 2., Paint::Solid(Color::BLACK.fade(0.66)));
            ui.p.text_in(
                target,
                &text::TITLE_LG,
                &format!("{number}"),
                Color::WHITE,
                0.5,
            );
        }
        // A source indicator has no button and cannot start a capture.
        if stage.h > 150. && stage.w > 196. {
            let slot = Rect::new(stage.center().x - 76., stage.y + 10., 152., 26.);
            ui.p.rect(slot, 13., Paint::Solid(Color::BLACK.fade(0.60)));
            let (dot, label) = slot.split_left(22.);
            ui.p.rect(
                dot.center_box(7., 7.),
                4.,
                Paint::Solid(Color::rgb_hex(0x55dc89)),
            );
            ui.p.text_in(
                label,
                &text::LABEL_SM,
                l.text("Виртуальная камера", "Virtual camera"),
                Color::WHITE,
                0.,
            );
        }
    }

    fn modes(&self, cx: &mut AppCx, g: &Layout, d: Design, t: Theme) -> Option<&'static str> {
        if g.modes.is_empty() || self.recording() || self.current.is_none() {
            return None;
        }
        let ui = &mut *cx.ui;
        let l = cx.settings.language;
        let mut labels = [""; 2];
        let mut active = 0;
        for (i, id) in d.modes.iter().enumerate() {
            let video = sdk::PHOTOS_MODES[id] == "video";
            if self.video == video {
                active = i;
            }
            labels[i] = if video {
                l.text("Видео", "Video")
            } else {
                l.text("Фото", "Photo")
            };
        }
        let key = id2(cx.wid, 0x66ca);
        if ui.controls.liquid {
            ui.lens(g.modes, g.modes.h * 0.5, t.surface_raised.fade(d.glass));
        }
        let saved = core::mem::replace(&mut ui.theme, t);
        let changed = ui.segmented(key, g.modes, &labels, &mut active);
        ui.theme = saved;
        changed.then_some("video")
    }

    fn choices(&self, cx: &mut AppCx, g: &Layout, d: Design, t: Theme) -> Option<&'static str> {
        if (g.framing.is_empty() && (!self.recording() || g.modes.is_empty()))
            || self.current.is_none()
        {
            return None;
        }
        let l = cx.settings.language;
        let ui = &mut *cx.ui;
        let track = if self.recording() && !g.modes.is_empty() {
            g.modes
        } else {
            g.framing
        };
        if self.video {
            let red = Color::rgb_hex(0xff5149);
            let opacity = ui.hover_t(id2(cx.wid, 0x61ca), self.recording());
            ui.lens(
                track,
                track.h / 2.,
                t.surface_raised.mix(red, 0.65 * opacity).fade(d.glass),
            );
            let (icon, label) = track.split_left(track.h);
            ui.icon(Icon::IMute, icon.center_box(16., 16.), t.ink);
            if let Some(clip) = &self.clip {
                let secs = clip.seconds();
                let (clock, bar) = label.split_left(58.);
                ui.p.text_in(
                    clock,
                    &text::LABEL_MD,
                    &format!("{:02}:{:02}", secs / 60, secs % 60),
                    t.ink,
                    0.,
                );
                let rail = bar.inset_xy(9., 0.).center_box((bar.w - 24.).max(1.), 4.);
                ui.p.rect(rail, 2., Paint::Solid(t.ink.fade(0.3)));
                ui.p.rect(
                    Rect::new(rail.x, rail.y, rail.w * clip.fill(), 4.),
                    2.,
                    Paint::Solid(t.ink),
                );
            } else {
                ui.p.text_in(
                    label,
                    &text::LABEL_MD,
                    l.text("Видео без звука", "Silent video"),
                    t.ink,
                    0.36,
                );
            }
            return None;
        }
        let selected = match self.framing {
            Framing::Sensor => "sensor",
            Framing::Square => "square",
            Framing::Portrait => "portrait",
        };
        let mut labels = [""; 3];
        let mut active = 0usize;
        let n = d.ratios.iter().len();
        for (i, id) in d.ratios.iter().enumerate() {
            let op = sdk::PHOTOS_FRAMING[id];
            if op == selected {
                active = i;
            }
            labels[i] = match op {
                "portrait" => "3:4",
                "square" => "1:1",
                _ => l.text("Авто", "Auto"),
            };
        }
        let key = id2(cx.wid, 0x17ca);
        if ui.controls.liquid {
            ui.lens(track, track.h * 0.5, t.surface_raised.fade(d.glass));
        }
        let saved = core::mem::replace(&mut ui.theme, t);
        let changed = ui.segmented(key, track, &labels[..n], &mut active);
        ui.theme = saved;
        if changed {
            return d
                .ratios
                .iter()
                .nth(active)
                .map(|id| sdk::PHOTOS_FRAMING[id]);
        }
        None
    }

    fn tools(&self, cx: &mut AppCx, g: &Layout, d: Design, t: Theme) -> Option<&'static str> {
        let ui = &mut *cx.ui;
        let enabled = |key: &usize| {
            let op = sdk::PHOTOS_CAMERA[*key];
            match op {
                "back" | "grid" => true,
                "zoom" => !self.video,
                "video" => (g.modes.is_empty() || self.current.is_none()) && !self.recording(),
                _ => !self.recording(),
            }
        };
        let n = d.tools.iter().filter(enabled).count();
        let first = g.top(0, n);
        ui.lens(first, g.lens * 0.5, t.surface_raised.fade(d.glass));
        if n > 1 {
            let mut group = g.top(1, n);
            if g.side {
                group.h *= (n - 1) as f32;
            } else {
                group.w *= (n - 1) as f32;
            }
            ui.lens(group, g.lens * 0.5, t.surface_raised.fade(d.glass));
        }
        let mut pressed = None;
        for (i, id) in d.tools.iter().filter(enabled).enumerate() {
            let op = sdk::PHOTOS_CAMERA[id];
            let slot = g.top(i, n);
            let key = id2(cx.wid, 0x12ca + id as u64);
            let hit = ui.interact(key, slot);
            if hit.clicked {
                pressed = Some(op);
            }
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            let selected = match op {
                "timer" => self.timer > 0,
                "grid" => self.grid.unwrap_or(d.grid),
                "zoom" => self.zoomed,
                "video" => self.video,
                _ => false,
            };
            let emphasis = ui.hover_t(key, selected || hit.down);
            let color = t.ink.mix(t.accent_text, emphasis);
            ui.p.rect(
                slot.inset(4.),
                g.lens / 2.,
                Paint::Solid(t.accent.fade(emphasis * 0.18)),
            );
            let glyph = slot.center_box(19., 19.);
            match op {
                "timer" if self.timer > 0 => {
                    ui.p.text_in(
                        slot,
                        &text::LABEL_MD,
                        &format!("{}s", self.timer),
                        color,
                        0.5,
                    );
                }
                "timer" => ui.icon(Icon::IClock, glyph, color),
                "grid" => ui.icon(Icon::IGrid, glyph, color),
                "video" => ui.icon(
                    if self.video {
                        Icon::ICamera
                    } else {
                        Icon::IFilmstrip
                    },
                    glyph,
                    color,
                ),
                "zoom" => {
                    ui.p.text_in(
                        slot,
                        &text::LABEL_MD,
                        if self.zoomed { "2×" } else { "1×" },
                        color,
                        0.5,
                    );
                }
                _ => ui.icon(Icon::IChevL, glyph, color),
            }
        }
        pressed
    }

    fn transport(&self, cx: &mut AppCx, g: &Layout, d: Design, t: Theme) -> Option<&'static str> {
        let ui = &mut *cx.ui;
        let mut pressed = None;
        for (i, id) in d.actions.iter().enumerate() {
            let op = sdk::PHOTOS_CAPTURE[id];
            if (op == "mirror" && self.video) || (op == "recent" && self.recording()) {
                continue;
            }
            let slot = g.bottom(i, d.actions.iter().len());
            let key = id2(cx.wid, 0x13ca + id as u64);
            let hit = ui.interact(key, slot);
            if hit.clicked {
                pressed = Some(op);
            }
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            let pressure = ui.hover_t(key, hit.down);
            let side = slot.w.min(50.);
            let button = slot.center_box(side, side);
            match op {
                "shutter" => {
                    let size = slot.w;
                    let ink = if self.ready() {
                        t.ink
                    } else {
                        t.ink.fade(0.46)
                    };
                    ui.p.stroke_rect(slot, size / 2., 3., ink);
                    let cancel =
                        ui.hover_t(id2(key, 2), self.deadline.is_some() || self.recording());
                    let face = slot.inset(6. + pressure * 4. + size * 0.18 * cancel);
                    let video = ui.hover_t(id2(key, 3), self.video);
                    let fill = ink.mix(Color::rgb_hex(0xff5149), cancel.max(video));
                    ui.p.rect(
                        face,
                        (face.w / 2.).max(0.) * (1. - 0.72 * cancel),
                        Paint::Solid(fill),
                    );
                    if self.saving() || self.decoding.is_some() && !self.ready() {
                        ui.activity(slot.center_box(21., 21.), t.surface_base);
                    }
                }
                "recent" => {
                    if let Some((path, thumb)) = &self.recent {
                        let r = button.inset(1. + pressure * 2.);
                        ui.p.bitmap_card(r, d.corner.min(14.), t.surface_raised, || {
                            Some(thumb.clone())
                        });
                        ui.p.stroke_rect(r, d.corner.min(14.), 1., t.ink.fade(0.3));
                        if path.ends_with(".avi") {
                            ui.p.rect(
                                r.center_box(24., 24.),
                                12.,
                                Paint::Solid(Color::BLACK.fade(0.45)),
                            );
                            ui.icon(Icon::IPlay, r.center_box(14., 14.), Color::WHITE);
                        }
                    } else {
                        ui.lens(button, side / 2., t.surface_raised.fade(d.glass));
                        ui.icon(Icon::IImage, button.center_box(23., 23.), t.ink);
                    }
                }
                _ => {
                    ui.lens(button, side / 2., t.surface_raised.fade(d.glass));
                    let selected = ui.hover_t(id2(key, 2), self.mirror);
                    let icon = button.center_box(23. - 3. * pressure, 23. - 3. * pressure);
                    ui.icon(Icon::IRepeat, icon, t.ink.mix(t.accent_text, selected));
                }
            }
        }
        pressed
    }
}
