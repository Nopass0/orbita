//! Transport controls. Layout files choose action order and size, the
//! player owns playback, the desktop owns the real video mixer channel.
pub(crate) mod glyphs;
use super::{Player, design::Design};
use crate::{
    anim::Ease,
    apps::{AppCx, AppKind, Request, ShellDesign},
    color::Color,
    geom::{Rect, Vec2},
    gfx::{Paint, Shadow},
    icons::Icon,
    input::Key,
    shell::{Notice, Status, sound::Source},
    system::SystemPort,
    tokens::{DARK, motion, text},
    ui::{CursorKind, MenuItem, Ui, id2},
};
use alloc::{borrow::Cow, format, string::String};
use orbita_abi::{appearance::Language, shell_actions as sdk};

const SPEED_LABELS: [&str; super::SPEEDS.len()] = [
    "0.25×", "0.5×", "0.75×", "1×", "1.25×", "1.5×", "1.75×", "2×",
];
const VIDEO: usize = Source::Video as usize;
const MENU: u64 = 11;
const RATE: u64 = 12;
pub(super) const CC: u64 = 13;

#[derive(Default)]
pub(super) struct Controls {
    pub(super) halo: super::cinema::Halo,
    pub(super) queue: super::queue::Queue,
    pub(super) cover: bool,
    pub(super) captions_hidden: bool,
    pub(super) captions_ready: bool,
    pub(super) captions_requested: Option<Rect>,
    pub(super) info: bool,
    pointer: Option<Vec2>,
    until: f64,
    touch_hidden: bool,
    double: bool,
    prior_playing: bool,
    pub(super) scrub: super::scrub::Scrub,
}

pub(super) struct Bar {
    pub(super) rect: Rect,
    row: Rect,
    timeline: Rect,
    pub(super) track: Rect,
    phone: bool,
    pub(super) header: bool,
    pub(super) opacity: f32,
    sidebar: f32,
}

pub(super) fn timestamp(seconds: f64) -> String {
    let secs = seconds as u32;
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

// Do not label a short captured moment as a zero-length movie.
fn timeline_time(seconds: f64, total: f64) -> String {
    if total < 1. {
        format!("{seconds:.2}")
    } else {
        timestamp(seconds)
    }
}

impl Bar {
    fn buttons_y(&self, body: Rect, audio: bool) -> f32 {
        let center = body.center().y;
        if audio && self.phone {
            (center + (self.rect.y - center) * 0.48).min(self.rect.y - 51.)
        } else {
            center
        }
    }

    pub(super) fn recording_area(&self, body: Rect) -> Rect {
        let body = body.split_right(self.sidebar).0;
        let bottom = if self.phone {
            self.buttons_y(body, true) - 49.
        } else {
            self.rect.y - 10.
        };
        let landscape = self.header && body.w >= 540. && body.w > body.h;
        let top = body.y + if self.header && !landscape { 78. } else { 8. };
        let side = if landscape { 90. } else { 20. };
        Rect::new(
            body.x + side,
            top,
            body.w - side * 2.,
            (bottom - top).max(0.),
        )
    }

    pub(super) fn layout(d: Design, body: Rect, touch: bool) -> Self {
        let phone = touch && body.h >= 292. && body.w >= 244.;
        let inset = if phone {
            d.margin
        } else if d.floating {
            d.inset
        } else {
            0.
        };
        let inset = inset
            .min((body.w - 188.) / 2.)
            .min((body.h - 110.) / 2.)
            .max(0.);
        let landscape = phone && body.w >= 600. && body.w > body.h;
        let width = if landscape {
            d.wide
        } else if phone || !d.floating {
            body.w
        } else {
            d.width
        }
        .min(body.w - 2. * inset);
        let height = if landscape {
            86.
        } else if phone {
            94.
        } else {
            88.
        };
        let rect = Rect::new(
            body.center().x - width / 2.,
            body.bottom() - inset - height,
            width,
            height,
        );
        let inner = rect.inset_xy(
            if phone {
                0.
            } else if width < 282. {
                9.
            } else {
                16.
            },
            6.,
        );
        let bottom = if phone { d.phone_bottom } else { d.bottom };
        let (row, timeline) = if bottom {
            inner.split_bottom(30.)
        } else {
            let (line, controls) = inner.split_top(30.);
            (controls, line)
        };
        let track = timeline.inset_xy(if timeline.w < 230. { 43. } else { 54. }, 0.);
        Self {
            rect,
            row,
            timeline,
            track,
            phone,
            sidebar: 0.,
            header: phone && d.header && body.h >= 356.,
            opacity: 1.,
        }
    }
}

pub(super) fn save_frame(sys: &mut dyn SystemPort, player: &Player) -> Result<String, String> {
    let index = player.movie.at(player.position);
    let (data, extension) = if let Some(jpeg) = player.movie.jpeg(index) {
        (Cow::Borrowed(jpeg), "jpg")
    } else {
        let pixels = player
            .picture
            .as_ref()
            .filter(|frame| frame.index == index)
            .ok_or_else(|| String::from("Waiting for frame"))?;
        let png = pixels
            .image
            .encode_png()
            .ok_or_else(|| String::from("PNG"))?;
        (Cow::Owned(png), "png")
    };
    let folder = "/home/user/Изображения";
    let entries = sys.list_dir(folder).or_else(|_| {
        sys.mkdir(folder)?;
        sys.list_dir(folder)
    })?;
    // Choose a free name in one pass, including collisions with directories.
    let mut used = alloc::vec![false; entries.len() + 1];
    for entry in &entries {
        let Some(n) = entry
            .name
            .strip_prefix("Frame-")
            .and_then(|s| s.rsplit_once('.'))
            .filter(|(_, suffix)| suffix.eq_ignore_ascii_case(extension))
            .map(|(n, _)| n)
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|i| i.checked_sub(1))
        else {
            continue;
        };
        if let Some(v) = used.get_mut(n) {
            *v = true;
        }
    }
    let n = used.iter().position(|&x| !x).unwrap_or(used.len()) + 1;
    let path = format!("{folder}/Frame-{n}.{extension}");
    if sys.read_optional(&path, 0)?.is_some() {
        return Err(String::from("File exists"));
    }
    sys.write_file(&path, data.as_ref())?;
    Ok(path)
}

struct State {
    body: Rect,
    lang: Language,
    available: bool,
    muted: bool,
    subtitles: bool,
    audio_only: bool,
    ambient: bool,
    ambient_allowed: bool,
    full: bool,
}

impl State {
    fn new(
        cx: &AppCx,
        p: &Player,
        subtitles: bool,
        halo: &super::cinema::Halo,
        body: Rect,
    ) -> Self {
        let level = cx.settings.mixer.levels[VIDEO];
        Self {
            body,
            lang: cx.settings.language,
            available: cx.settings.mixer.pcm && p.movie.has_audio(),
            muted: level & 128 != 0 || level == 0,
            subtitles,
            audio_only: p.movie.audio_only.is_some(),
            ambient: halo.enabled(cx.ui.views.video, cx.ui.look.animations),
            ambient_allowed: super::cinema::Halo::available(
                cx.ui.views.video,
                cx.ui.look.animations,
            ),
            full: cx.ui.fullscreen == Some(cx.wid),
        }
    }
}

impl Controls {
    fn menu(
        d: Design,
        audio: bool,
        queued: bool,
        touch: bool,
    ) -> impl Iterator<Item = &'static str> {
        d.menu
            .iter()
            .filter(move |_| !audio)
            .map(|i| sdk::VIDEO_MENU[i])
            .chain(
                d.audio_menu
                    .iter()
                    .filter(move |_| audio)
                    .map(|i| sdk::VIDEO_AUDIO_MENU[i]),
            )
            .filter(move |&name| (name != "queue" || queued) && (name != "fullscreen" || !touch))
    }

    fn label(&self, p: &Player, state: &State, action: &str) -> (&'static str, Icon, &'static str) {
        use Icon::*;
        let l = state.lang;
        match action {
            "play" if p.playing => (l.text("Пауза", "Pause"), IPause, "Space"),
            "play" if state.audio_only => (l.text("Слушать", "Play"), IPlay, "Space"),
            "queue" => (l.text("Очередь", "Playback queue"), IList, "Q"),
            "previous" if self.queue.enabled() => (
                l.text("Предыдущая запись", "Previous track"),
                IPrevious,
                "Ctrl+←",
            ),
            "next" if self.queue.enabled() => {
                (l.text("Следующая запись", "Next track"), INext, "Ctrl+→")
            }
            "previous" if state.audio_only => {
                (l.text("Назад на 5 с", "Back 5 s"), IPrevious, "Ctrl+←")
            }
            "next" if state.audio_only => (l.text("Вперёд на 5 с", "Forward 5 s"), INext, "Ctrl+→"),
            "info" if state.audio_only => (l.text("О записи", "Audio info"), IInfo, "I"),
            "play" => (l.text("Смотреть", "Play"), IPlay, "Space"),
            "previous" => (l.text("Кадр назад", "Previous frame"), IPrevious, "Ctrl+←"),
            "next" => (l.text("Кадр вперёд", "Next frame"), INext, "Ctrl+→"),
            "forward" => (l.text("Вперёд на 5 с", "Forward 5 s"), INext, "Shift+→"),
            "rewind" => (l.text("Назад на 5 с", "Back 5 s"), IPrevious, "Shift+←"),
            "folder" => (l.text("Открыть папку", "Open folder"), IFolder, ""),
            "library" => (l.text("Медиатека", "Library"), IGrid, "G"),
            "save" => (l.text("Сохранить кадр", "Save frame"), ICamera, "Ctrl+S"),
            "loop" => (l.text("Повторять", "Repeat"), IRepeat, "L"),
            "speed" => (l.text("Скорость", "Speed"), ISpeed, "S · ↑ ↓"),
            "captions" if !state.subtitles => {
                (l.text("Нет субтитров", "No subtitles"), ICaptions, "")
            }
            "captions" => (l.text("Субтитры", "Subtitles"), ICaptions, "C"),
            "fit" if self.cover => (l.text("Вписать", "Fit to window"), IFit, "Z"),
            "fit" => (l.text("Заполнить", "Fill window"), IFit, "Z"),
            "fullscreen" if state.full => (
                l.text("Выйти из полного экрана", "Exit full screen"),
                ICollapse,
                "Esc",
            ),
            "fullscreen" => (l.text("На весь экран", "Full screen"), IFullscreen, "F11"),
            "mute" if !state.available => {
                (l.text("Звук недоступен", "Audio unavailable"), IMute, "")
            }
            "mute" if state.muted => (l.text("Включить звук", "Unmute"), IMute, "M"),
            "mute" => (l.text("Выключить звук", "Mute"), IVolume, "M"),
            "info" => (l.text("О видео", "Video info"), IInfo, "I"),
            "ambient" => (l.text("Подсветка кадра", "Ambient light"), ISun, "A"),
            "style" => (l.text("Дизайн плеера", "Player design"), IPalette, ""),
            _ => (l.text("Ещё", "More"), IMore, ""),
        }
    }

    fn checked(&self, p: &Player, state: &State, action: &str) -> bool {
        match action {
            "loop" => p.repeat,
            "info" => self.info,
            "captions" => state.subtitles && self.captions_ready && !self.captions_hidden,
            "speed" => p.speed != super::NORMAL_SPEED,
            "fit" => self.cover,
            "ambient" => !state.audio_only && state.ambient,
            _ => false,
        }
    }

    fn enabled(state: &State, action: &str) -> bool {
        match action {
            "mute" | "volume" => state.available,
            "captions" => state.subtitles,
            "ambient" => !state.audio_only && state.ambient_allowed,
            "save" | "fit" => !state.audio_only,
            _ => true,
        }
    }

    fn action(
        &mut self,
        cx: &mut AppCx,
        p: &mut Player,
        state: &State,
        folder: &str,
        action: &str,
        rect: Rect,
    ) {
        if !Self::enabled(state, action) {
            return;
        }
        let scope = cx.id("video");
        let l = state.lang;
        match action {
            "play" => p.toggle(),
            "queue" if self.queue.enabled() => self.queue.menu(cx.ui, scope, rect, l, state.body),
            "previous" | "next" if self.queue.enabled() => self.queue.skip(p, action == "next"),
            "previous" => p.step(-1),
            "next" => p.step(1),
            "rewind" => p.seek(p.position - 5.),
            "forward" => p.seek(p.position + 5.),
            "loop" => p.repeat = !p.repeat,
            "ambient" => self.halo.toggle(cx.ui.views.video, cx.ui.look.animations),
            "fit" => self.cover = !self.cover,
            "info" => self.info = !self.info,
            "captions" => self.captions_requested = Some(rect),
            "mute" => {
                let level = &mut cx.settings.mixer.levels[VIDEO];
                *level = if *level & 127 == 0 { 50 } else { *level ^ 128 };
            }
            "fullscreen" if !cx.ui.touch => cx.ui.fullscreen = (!state.full).then_some(cx.wid),
            "library" => {
                if !state.audio_only {
                    p.playing = false;
                }
                if state.full {
                    cx.ui.fullscreen = None;
                }
                let source = state.audio_only.then(|| "orbita:photos/audio".into());
                cx.requests.push(Request::Open(AppKind::Photos, source));
            }
            "folder" => cx
                .requests
                .push(Request::Open(AppKind::Files, Some(folder.into()))),
            "style" => cx
                .requests
                .push(Request::AppDesign(AppKind::Video, ShellDesign::Edit)),
            "save" => {
                let notice = match save_frame(cx.sys, p) {
                    Ok(path) => Notice::new(
                        l.text("Кадр сохранён", "Frame saved"),
                        &path,
                        Status::Success,
                    )
                    .with_file(&path),
                    Err(error) => Notice::new(
                        l.text("Кадр не сохранён", "Could not save frame"),
                        &error,
                        Status::Warning,
                    ),
                };
                cx.notify(notice.from_app(AppKind::Video));
            }
            "speed" => {
                let mut list: alloc::vec::Vec<_> = SPEED_LABELS
                    .iter()
                    .enumerate()
                    .map(|(i, label)| {
                        let mut item = MenuItem::new(label, None);
                        item.checked = i == p.speed;
                        item
                    })
                    .collect();
                if p.movie.has_audio() {
                    list.push(MenuItem::sep());
                    list.push(
                        MenuItem::new(l.text("Сохранять высоту звука", "Preserve pitch"), None)
                            .checked(p.preserve_pitch),
                    );
                }
                let width = if p.movie.has_audio() { 218. } else { 130. };
                cx.ui.open_keyboard_popup(
                    id2(scope, RATE),
                    Vec2::new(rect.center().x - width * 0.5, rect.bottom() + 4.),
                    width,
                    list,
                );
            }
            "menu" => {
                let list = Self::menu(
                    cx.ui.views.video,
                    state.audio_only,
                    self.queue.enabled(),
                    cx.ui.touch,
                )
                .map(|name| {
                    let (caption, icon, hotkey) = self.label(p, state, name);
                    let mut item = MenuItem::new(caption, Some(icon));
                    item.checked = self.checked(p, state, name);
                    item.disabled = !Self::enabled(state, name);
                    if !cx.ui.touch && !hotkey.is_empty() {
                        item.kbd = Some(hotkey);
                    }
                    item
                })
                .collect();
                let w = if cx.ui.touch { 234. } else { 260. };
                cx.ui.open_keyboard_popup(
                    id2(scope, MENU),
                    Vec2::new((rect.right() - w).max(6.), rect.bottom() + 4.),
                    w,
                    list,
                );
            }
            _ => return,
        }
        self.wake(cx.ui.now);
        cx.ui.anims.mark_active();
    }

    fn wake(&mut self, now: f64) {
        self.until = now + 2.6;
        self.touch_hidden = false;
    }

    pub(super) fn before(
        &mut self,
        cx: &mut AppCx,
        p: &mut Player,
        subtitles: bool,
        folder: &str,
        body: Rect,
    ) -> Bar {
        let d = cx.ui.views.video;
        let scope = cx.id("video");
        let mut bar = Bar::layout(d, body, cx.ui.touch);
        let state = State::new(cx, p, subtitles, &self.halo, body);
        let slider = id2(scope, 2);
        let dragging = self.scrub.advance(cx.ui, p, body, &bar);
        p.tick(
            cx.ui.now,
            self.queue.loading() || dragging || cx.ui.active == Some(slider),
        );
        if self.queue.enabled() {
            self.queue.auto(p);
            if self.queue.pick(cx.ui, scope, p) {
                self.wake(cx.ui.now);
            }
        }
        if dragging {
            self.wake(cx.ui.now);
        }
        if let Some(i) = cx
            .ui
            .take_popup_result(id2(scope, MENU))
            .and_then(|i| Self::menu(d, state.audio_only, self.queue.enabled(), cx.ui.touch).nth(i))
        {
            self.action(cx, p, &state, folder, i, bar.row);
        }
        if let Some(i) = cx.ui.take_popup_result(id2(scope, RATE)) {
            if i < SPEED_LABELS.len() {
                p.speed = i;
            } else if i == SPEED_LABELS.len() + 1 && p.movie.has_audio() {
                p.preserve_pitch = !p.preserve_pitch;
            }
            self.wake(cx.ui.now);
        }
        if cx.focused && cx.ui.popup.is_none() && !cx.ui.keys_taken {
            let input = &cx.ui.input;
            let mut cmd = None;
            if input.mods.ctrl {
                if input.pressed(Key::Char('s')) {
                    cmd = Some("save");
                } else if self.queue.enabled() && input.pressed(Key::Right) {
                    cmd = Some("next");
                } else if self.queue.enabled() && input.pressed(Key::Left) {
                    cmd = Some("previous");
                }
            } else if self.queue.enabled() && input.pressed(Key::Char('q')) {
                cmd = Some("queue");
            } else {
                for (key, name) in [
                    ('m', "mute"),
                    ('s', "speed"),
                    ('a', "ambient"),
                    ('c', "captions"),
                    ('i', "info"),
                    ('f', "fullscreen"),
                    ('z', "fit"),
                    ('g', "library"),
                ] {
                    if input.pressed(Key::Char(key)) {
                        cmd = Some(name);
                        break;
                    }
                }
            }
            if let Some(action) = cmd {
                if action == "captions" && subtitles && self.captions_ready && !input.mods.shift {
                    self.captions_hidden = !self.captions_hidden;
                    self.wake(cx.ui.now);
                } else {
                    self.action(cx, p, &state, folder, action, bar.row);
                }
                cx.ui.keys_taken = true;
            } else {
                p.keyboard(cx.ui);
                if cx.ui.keys_taken {
                    self.wake(cx.ui.now);
                }
            }
        }
        let ui = &mut *cx.ui;
        let moved = self.pointer.replace(ui.mouse) != Some(ui.mouse);
        let hover = ui.hovering(bar.rect);
        let busy = ui.active == Some(slider)
            || ui.active == Some(id2(scope, 4))
            || ui.popup.as_ref().is_some_and(|v| {
                v.owner == id2(scope, MENU)
                    || v.owner == id2(scope, RATE)
                    || v.owner == id2(scope, CC)
                    || v.owner == id2(scope, super::queue::MENU)
            });
        if self.until == 0. || (!ui.touch && ((moved && ui.hovering(body)) || hover)) || busy {
            self.wake(ui.now);
        }
        let shown = state.audio_only
            || !d.hide
            || busy
            || (!self.touch_hidden && (!p.playing || ui.now < self.until));
        bar.opacity = ui.anim(
            id2(scope, 5),
            if shown { 1. } else { 0. },
            motion::BASE,
            Ease::Soft,
        );
        let motion = Vec2::new(0., d.travel * (1. - bar.opacity));
        if state.audio_only {
            // Fade the transport in place without moving the artwork.
            bar.opacity *= 1. - self.queue.visibility(ui.look.animations);
            bar.sidebar = self.queue.sidebar_space(body, ui);
        }
        bar.rect = bar.rect.translate(motion);
        bar.track = bar.track.translate(motion);
        bar.timeline = bar.timeline.translate(motion);
        bar.row = bar.row.translate(motion);
        if shown || ui.active == Some(slider) {
            let hit = ui.interact(slider, bar.track);
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
                if !ui.touch && !self.scrub.active {
                    let at = (ui.mouse.x - bar.track.x) / bar.track.w;
                    ui.show_tooltip(
                        &timeline_time(at as f64 * p.movie.duration(), p.movie.duration()),
                        Rect::new(ui.mouse.x - 2., bar.track.y, 4., bar.track.h),
                    );
                }
            }
            if hit.pressed {
                self.scrub.begin(ui, slider, p.playing, true);
                self.scrub.advance(ui, p, body, &bar);
            }
        }
        bar
    }

    pub(super) fn after(
        &mut self,
        cx: &mut AppCx,
        p: &mut Player,
        subtitles: bool,
        folder: &str,
        body: Rect,
        bar: Bar,
    ) {
        let d = cx.ui.views.video;
        let scope = cx.id("video");
        let state = State::new(cx, p, subtitles, &self.halo, body);
        let ui = &mut *cx.ui;
        let mut command: Option<(&'static str, Rect)> = None;
        let mut over = false;
        if bar.opacity > 0.001 {
            let t = if (d.cinema || bar.phone) && !state.audio_only || state.audio_only && d.black {
                DARK
            } else {
                ui.theme
            };
            ui.p.push_opacity(bar.opacity);
            let row = bar.row;
            over = bar.rect.contains(ui.mouse);
            if bar.phone {
                if !state.audio_only {
                    ui.p.rect(body, 0., Paint::Solid(Color::BLACK.fade(d.dim)));
                }
                if !state.audio_only || !ui.touch {
                    let shade = Rect::new(
                        body.x,
                        bar.rect.y - 52.,
                        body.w,
                        body.bottom() - bar.rect.y + 52.,
                    );
                    ui.p.rect(
                        shade,
                        0.,
                        Paint::linear(
                            180.,
                            Color::BLACK.fade(0.),
                            Color::BLACK.fade(if state.audio_only { 0.09 } else { 0.62 }),
                        ),
                    );
                }
                if d.glass {
                    ui.lens(
                        bar.rect.inset_xy(-9., 0.),
                        d.radius,
                        d.controls.color(t).fade(d.opacity * 0.75),
                    );
                }
            } else {
                let radius = if d.floating { d.radius } else { 0. };
                if d.floating {
                    ui.p.shadow(
                        bar.rect,
                        radius,
                        Shadow::new(0., 5., 20., -3., Color::BLACK.fade(0.36)),
                    );
                }
                let fill = d.controls.color(t).fade(d.opacity);
                if d.glass && d.floating {
                    ui.lens(bar.rect, radius, fill);
                } else {
                    ui.p.rect(bar.rect, radius, Paint::Solid(fill));
                    if d.floating {
                        ui.p.stroke_rect(bar.rect, radius, 1., t.ink.fade(0.12));
                    }
                }
            }
            let line = bar.timeline;
            ui.p.text_in(
                line,
                &text::MONO_SM,
                &timeline_time(p.position, p.movie.duration()),
                t.ink,
                0.,
            );
            ui.p.text_in(
                line,
                &text::MONO_SM,
                &timeline_time(p.movie.duration(), p.movie.duration()),
                t.ink_muted,
                1.,
            );
            let active = self.scrub.active
                || ui.hot == Some(id2(scope, 2))
                || ui.active == Some(id2(scope, 2));
            let expansion = ui.hover_t(id2(scope, 9), active);
            meter(
                ui,
                bar.track,
                (p.position / p.movie.duration()) as f32,
                if d.accent { ui.theme.accent } else { t.ink },
                t.ink.fade(0.23),
                d.track,
                expansion,
            );

            let mut button =
                |ui: &mut Ui, key: u64, action: &'static str, r: Rect, circle: bool| {
                    let id = id2(scope, key);
                    let hit = ui.interact(id, r);
                    over |= r.contains(ui.mouse);
                    let (label, icon, _) = self.label(p, &state, action);
                    let enabled = Self::enabled(&state, action);
                    let selected = self.checked(p, &state, action);
                    if hit.hovered {
                        if enabled {
                            ui.cursor = CursorKind::Hand;
                        }
                        if !ui.touch {
                            ui.show_tooltip(label, r);
                        }
                    }
                    if enabled && hit.clicked {
                        command = Some((action, r));
                    }
                    let hover = ui.hover_t(id, hit.hovered && enabled && !ui.touch);
                    let play = action == "play";
                    let press = ui.anim(
                        id2(id, 901),
                        if hit.down && enabled { 1. } else { 0. },
                        motion::FAST,
                        Ease::Out,
                    );
                    let advance = if d.animated_transport && enabled && circle && ui.look.animations
                    {
                        ui.anim(
                            id2(id, 902),
                            if hit.down { 1. } else { 0. },
                            if hit.down { 0.085 } else { 0.25 },
                            Ease::Settle,
                        )
                    } else {
                        press
                    };
                    let diameter = r.w.min(r.h) * (1. + 0.036 * hover - 0.075 * advance);
                    let shape = r.center_box(diameter, diameter);
                    let base = if circle {
                        d.controls.color(t).fade(if play { 0.72 } else { 0.59 })
                    } else if selected {
                        t.ink.fade(0.16)
                    } else {
                        t.ink.fade(0.)
                    };
                    let fill = base.mix(t.ink.fade(0.27), (0.20 * press + 0.42 * hover).min(1.));
                    if circle && d.glass {
                        ui.lens(shape, diameter / 2., fill);
                    } else {
                        ui.p.rect(shape, diameter / 2., Paint::Solid(fill));
                        if circle {
                            ui.p.stroke_rect(shape, diameter / 2., 1., t.ink.fade(0.15));
                        }
                    }
                    let ink = if enabled { t.ink } else { t.ink.fade(0.38) };
                    let size = if circle {
                        diameter * 0.49
                    } else if play {
                        d.icon + 7.
                    } else {
                        d.icon
                    };
                    let size = size.min(diameter - 4.) * (1. - press * 0.08 + hover * 0.04);
                    if action == "speed" && r.w >= 43. {
                        ui.p.text_in(r, &text::LABEL_MD, SPEED_LABELS[p.speed], ink, 0.5);
                    } else if play && d.animated_transport {
                        glyphs::transport(ui, id, r.center_box(size, size), p.playing, ink);
                    } else if d.visual_seek && circle && matches!(action, "forward" | "rewind") {
                        let side = (size * 1.12).min(diameter);
                        glyphs::skip(ui, r.center_box(side, side), action == "forward", ink);
                    } else {
                        let mark = if bar.phone && d.animated_transport && action == "library" {
                            Icon::IBack
                        } else {
                            icon
                        };
                        ui.icon(mark, r.center_box(size, size), ink);
                    }
                };
            let left = row.x;
            let center = row.center();
            let (mut start, mut end) = (left, row.right());
            let queued = self.queue.enabled();
            let follow = queued && d.queue.iter().len() > 0;
            if bar.phone {
                let transport = if follow { d.queue } else { d.phone };
                let count = transport.iter().len();
                let space = (body.w - 2. * d.margin).max(168.);
                let gap = if count > 3 { 6. } else { 20. };
                let w = d.play_size + (count - 1) as f32 * (d.skip_size + gap);
                let scale = (space / w).min(1.);
                let mut x = body.center().x - w * scale / 2.;
                for i in transport.iter() {
                    let action = if follow {
                        sdk::VIDEO_TRANSPORT[i]
                    } else {
                        sdk::VIDEO_PHONE[i]
                    };
                    let size = scale
                        * if action == "play" {
                            d.play_size
                        } else {
                            d.skip_size
                        };
                    let r = Rect::new(
                        x,
                        bar.buttons_y(body, state.audio_only) - size / 2.,
                        size,
                        size,
                    );
                    button(ui, 30 + i as u64, action, r, true);
                    x += size + gap * scale;
                }
            } else {
                let transport = if follow { d.queue } else { d.playback };
                let count = transport.iter().len();
                let pitch = 42.0f32.min((row.w - 68.) / count as f32).max(18.);
                let w = count as f32 * pitch;
                start = center.x - w / 2.;
                end = center.x + w / 2.;
                for (j, i) in transport.iter().enumerate() {
                    let action = sdk::VIDEO_TRANSPORT[i];
                    let side = pitch.min(if action == "play" { 42. } else { 36. });
                    let r = Rect::new(start + j as f32 * pitch, row.y, pitch, row.h)
                        .center_box(side, side);
                    button(ui, 30 + i as u64, action, r, false);
                }
                // Keep a compact sound console at the left. A narrow layout
                // exposes the remaining actions from the registered menu.
                end += 2.;
            }
            if bar.header {
                let y = body.y + d.margin - (1. - bar.opacity) * d.travel;
                let library = if state.audio_only {
                    d.audio_tools.contains(0)
                } else {
                    d.tools.contains(7)
                };
                if library {
                    button(
                        ui,
                        57,
                        "library",
                        Rect::new(body.x + d.margin, y, 46., 46.),
                        true,
                    );
                }
                button(
                    ui,
                    54,
                    "menu",
                    Rect::new(body.right() - d.margin - 46., y, 46., 46.),
                    true,
                );
            }
            let mut right_budget = if bar.phone {
                row.w - 44.
            } else {
                row.right() - end
            };
            let mut keep = [false; sdk::VIDEO_TOOLS.len()];
            let mut used = 0.;
            let priority: &[usize] = if state.audio_only {
                &[4, 3, 2, 1, 0]
            } else {
                &[4, 3, 2, 0, 7, 1, 5, 6]
            };
            let tool = |i: usize| {
                if state.audio_only {
                    sdk::VIDEO_AUDIO[i]
                } else {
                    sdk::VIDEO_TOOLS[i]
                }
            };
            for &i in priority {
                let action = tool(i);
                let shown = if state.audio_only {
                    d.audio_tools.contains(i)
                } else {
                    d.tools.contains(i)
                };
                if !shown
                    || (action == "queue" && !queued)
                    || (bar.phone && action == "fullscreen")
                    || (bar.header && matches!(action, "library" | "menu"))
                {
                    continue;
                }
                let size = match action {
                    "speed" => 50.,
                    _ if bar.phone => 44.,
                    _ => 36.,
                };
                if action == "menu" || size <= right_budget {
                    keep[i] = true;
                    right_budget -= size;
                    used += size;
                }
            }
            let mut x = row.right() - used;
            let order = d
                .tools
                .iter()
                .filter(|_| !state.audio_only)
                .chain(d.audio_tools.iter().filter(|_| state.audio_only));
            for i in order.filter(|&i| keep[i]) {
                let action = tool(i);
                let side = match action {
                    "speed" => 50.,
                    _ if bar.phone => 44.,
                    _ => 36.,
                };
                let r = Rect::new(x, row.y, side, row.h).center_box(side, side.min(38.));
                button(ui, 50 + i as u64, action, r, false);
                x += side;
            }
            if bar.phone {
                start = row.right() - used;
            }
            let mut x = left;
            let mut volume = None;
            for i in d.sound.iter() {
                let action = sdk::VIDEO_SOUND[i];
                let available = start - x;
                if action == "volume" {
                    if available >= 48. {
                        let width = 92.0f32.min(available - 10.);
                        volume = Some(Rect::new(x + 4., center.y - 16., width, 32.));
                        x += width + 10.;
                    }
                } else {
                    let side = if bar.phone { 44. } else { 34. };
                    if side > available {
                        continue;
                    }
                    let r = Rect::new(x, row.y, side, row.h).center_box(side, side);
                    button(ui, 70 + i as u64, action, r, false);
                    x += side;
                }
            }
            if let Some(r) = volume {
                let level = &mut cx.settings.mixer.levels[VIDEO];
                let response = ui.interact(id2(scope, 4), r);
                if state.available && (response.down || response.clicked) {
                    *level = (((ui.mouse.x - r.x) / r.w).clamp(0., 1.) * 100. + 0.5) as u8;
                    ui.anims.mark_active();
                }
                let percent = if *level & 128 != 0 || !state.available {
                    0
                } else {
                    *level
                };
                if state.available && response.hovered {
                    ui.cursor = CursorKind::Hand;
                    if !ui.touch {
                        ui.show_tooltip(&format!("{percent}%"), r);
                    }
                }
                let expansion = ui.hover_t(
                    id2(scope, 10),
                    state.available && (response.hovered || response.down),
                );
                meter(
                    ui,
                    r,
                    percent as f32 / 100.,
                    t.ink.fade(if state.available { 0.92 } else { 0.35 }),
                    t.ink.fade(0.19),
                    3.5,
                    expansion,
                );
            }
            ui.p.pop_opacity();
        }
        self.scrub.draw(ui, p, scope, body, &bar);
        if !over || ui.active == Some(id2(scope, 3)) {
            let r = ui.interact(id2(scope, 3), body);
            if r.right_clicked {
                command = Some(("menu", Rect::new(ui.mouse.x, ui.mouse.y, 0., 0.)));
            }
            if r.pressed {
                self.double = r.double_clicked;
                if self.double {
                    if ui.touch {
                        command = Some(("fit", body));
                    } else {
                        p.playing = self.prior_playing;
                        command = Some(("fullscreen", body));
                    }
                } else {
                    self.prior_playing = p.playing;
                    if d.gesture {
                        self.scrub.begin(ui, id2(scope, 3), p.playing, false);
                    }
                }
            }
            if r.clicked && !self.double && !self.scrub.ignore_tap {
                if bar.phone && d.hide && !state.audio_only {
                    if bar.opacity >= 0.50 {
                        self.touch_hidden = true;
                    } else {
                        self.wake(ui.now);
                    }
                    ui.anims.mark_active();
                } else {
                    command = Some(("play", body));
                }
            }
        }
        if let Some((name, r)) = command {
            self.action(cx, p, &state, folder, name, r);
        }
    }
}

fn meter(ui: &mut Ui, r: Rect, fraction: f32, ink: Color, track: Color, thickness: f32, hot: f32) {
    let h = thickness + hot * 2.;
    let mut line = r.center_box(r.w, h);
    ui.p.rect(line, h / 2., Paint::Solid(track));
    line.w *= fraction.clamp(0., 1.);
    if line.w > 0. {
        ui.p.rect(line, h / 2., Paint::Solid(ink));
    }
    let size = 8. + hot * 7.;
    ui.p.rect(
        Rect::new(
            line.right() - size / 2.,
            r.center().y - size / 2.,
            size,
            size,
        ),
        size / 2.,
        Paint::Solid(ink),
    );
}

#[test]
fn landscape_transport_is_centered_bounded_and_large_enough_for_touch() {
    let d = Ui::new().views.video;
    let body = Rect::new(0., 50., 1040., 378.);
    let bar = Bar::layout(d, body, true);
    assert!(bar.phone && bar.header && bar.row.h >= 44.);
    assert_eq!(bar.rect.w, d.wide);
    assert_eq!(bar.track.center().x, body.center().x);
    assert!(bar.rect.y > body.center().y + d.play_size / 2.);
    let portrait = Bar::layout(d, Rect::new(0., 50., 480., 936.), true);
    assert_eq!(portrait.rect.w, 480. - d.margin * 2.);
}
