//! The audio list shares the gallery's scrolling, press and context
//! gestures. The trailing transport can be used without leaving Photos.
use super::{Photos, design::Design};
use crate::{
    anim::Ease,
    apps::{AppCx, Request},
    color::Color,
    geom::Rect,
    gfx::{Paint, bitmap::photos::Signal},
    icons::Icon,
    tokens::{Theme, motion, text},
    ui::{Ui, id, id2},
};
use alloc::format;

pub(in crate::apps) fn tint(t: Theme, ext: &str) -> Color {
    let group = match ext.to_ascii_lowercase().as_str() {
        "m4a" | "aac" => t.amb_rose,
        "webm" | "weba" => t.amb_cyan,
        "ogg" | "opus" => t.amb_indigo,
        "wav" | "flac" => t.amb_teal,
        _ => t.amb_amber,
    };
    t.accent.mix(group.with_alpha(1.), 0.81)
}

/// A measured snippet from the start of this recording. Silent or
/// unavailable samples have no substitute. The bars only animate on entry.
fn trace(ui: &mut Ui, r: Rect, levels: &[u8; 32], ink: Color, amount: f32) {
    let count = ((r.w / 3.) as usize).clamp(1, levels.len());
    let dx = r.w / count as f32;
    let width = (dx * 0.58).min(3.);
    let max = levels.iter().copied().max().unwrap_or(1).max(24);
    for i in 0..count {
        let slice = &levels[i * levels.len() / count..(i + 1) * levels.len() / count];
        let level = f32::from(slice.iter().copied().max().unwrap_or(0)) / f32::from(max);
        let h = width + (r.h - width) * amount * level;
        let x = r.x + dx * (i as f32 + 0.5) - width * 0.5;
        ui.p.rect(
            Rect::new(x, r.center().y - h * 0.5, width, h),
            width * 0.5,
            Paint::Solid(ink.fade(0.42 + 0.58 * level)),
        );
    }
}

pub(in crate::apps) fn badge(
    ui: &mut Ui,
    r: Rect,
    radius: f32,
    color: Color,
    signal: Option<Signal>,
    reveal: f32,
) {
    let t = ui.theme;
    let deep = color.mix(Color::BLACK, 0.34);
    let high = color.mix(Color::WHITE, 0.18);
    ui.p.rect(
        r,
        radius,
        Paint::Linear {
            angle: 136.,
            c0: high,
            c1: color.mix(t.accent, 0.14),
            c2: deep,
            mid: 0.42,
        },
    );
    ui.p.stroke_rect(
        r.inset(0.5),
        (radius - 0.5).max(0.),
        1.,
        Color::WHITE.fade(0.18),
    );
    if let Some(levels) = signal
        .and_then(|s| s.levels)
        .filter(|_| ui.views.video.waveform)
    {
        trace(
            ui,
            r.center_box(r.w * 0.73, r.h * 0.46),
            &levels,
            Color::WHITE,
            reveal,
        );
    } else {
        let side = (r.w * 0.42).min(27.);
        ui.icon_w(Icon::IVolume, r.center_box(side, side), Color::WHITE, 1.65);
    }
}

/// Drawing and hit testing use the same checked SDK ordering. Reserve
/// the time slot while a card is pending, avoiding motion under the hand.
fn regions(d: Design, r: Rect) -> [Rect; 4] {
    let artwork = if d.recording.contains(0) {
        r.h.min(92.)
    } else {
        0.
    };
    let play = if d.recording.contains(3) {
        d.audio_button + 20.
    } else {
        0.
    };
    let flexible = (r.w - artwork - play).max(0.);
    let time = if d.recording.contains(2) && flexible > 130. {
        52.
    } else {
        0.
    };
    let widths = [artwork, flexible - time, time, play];
    let mut cells = [Rect::default(); 4];
    let mut x = r.x;
    for i in d.recording.iter() {
        let width = widths[i];
        cells[i] = Rect::new(x, r.y, width, r.h);
        x += width;
    }
    cells
}

pub(super) fn artwork(d: Design, r: Rect) -> Rect {
    let slot = regions(d, r)[0];
    let side = (r.h - 16.).min(76.).min(slot.w).max(0.);
    slot.center_box(side, side)
}

pub(super) fn on_play(d: Design, r: Rect, at: crate::geom::Vec2) -> bool {
    let button = regions(d, r)[3];
    !button.is_empty() && button.contains(at)
}

impl Photos {
    /// For display only. The shell verifies the full file path again on
    /// every button action, never using the compact display key as a grant.
    pub(crate) fn set_recording(&mut self, state: Option<(u64, bool, f32)>, opening: Option<u64>) {
        self.browse.opening_recording = opening;
        self.browse.recording = state;
    }

    /// Capture audio rows in the current search and sort order. Include
    /// the active entry even if its position exceeds the queue bound.
    pub(crate) fn recording_order(&self, path: &str) -> alloc::vec::Vec<alloc::string::String> {
        use crate::apps::video::queue::LIMIT;
        if !self.gallery {
            return alloc::vec::Vec::new();
        }
        let rows = || {
            self.album.grid.iter().filter_map(|&i| {
                let entry = &self.album.entries[i];
                (entry.audio() && entry.path.len() <= 1024).then_some(&entry.path)
            })
        };
        let Some(index) = rows().position(|p| p == path) else {
            return alloc::vec::Vec::new();
        };
        let start = index
            .saturating_sub(LIMIT / 3)
            .min(rows().count().saturating_sub(LIMIT));
        rows().skip(start).take(LIMIT).cloned().collect()
    }

    /// Snapshot only metadata already available from visible album cards.
    /// The queue must not reread files or retain evicted image pixels.
    pub(crate) fn recording_details(
        &self,
        paths: &[alloc::string::String],
    ) -> alloc::vec::Vec<crate::apps::video::queue::Row> {
        let mut rows = alloc::vec::Vec::with_capacity(paths.len());
        for &i in &self.album.grid {
            let Some(path) = paths.get(rows.len()) else {
                break;
            };
            let entry = &self.album.entries[i];
            if &entry.path == path && entry.audio() {
                rows.push(crate::apps::video::queue::Row::library(
                    self.labels.get(&i),
                    self.durations.get(&i).copied(),
                    self.signals.get(&i).copied(),
                    self.cards.get(&i).and_then(Option::as_ref),
                ));
            }
        }
        rows
    }

    pub(crate) fn contains_recording(&self, path: &str) -> bool {
        self.gallery
            && self.album.scope == super::album::Scope::Audio
            && !self.browse.audio_grid
            && self.album.grid.iter().any(|&i| {
                let entry = &self.album.entries[i];
                entry.audio() && entry.path == path && self.durations.contains_key(&i)
            })
    }

    pub(super) fn play_in_library(&mut self, cx: &mut AppCx, index: usize, r: Rect) -> bool {
        if !on_play(cx.ui.views.photos, r, cx.ui.mouse) {
            return false;
        }
        if !self.cards.contains_key(&index) {
            // A pending button is a spinner, not a shortcut to another app.
            return true;
        }
        if !cx.settings.mixer.pcm || !self.durations.contains_key(&index) {
            return false;
        }
        let path = self.album.entries[index].path.clone();
        self.album.index = index;
        self.browse.focus = false;
        self.browse.hold = None;
        cx.requests.push(Request::PlayRecording(cx.wid, path));
        cx.ui.anims.mark_active();
        true
    }

    pub(super) fn recording_row(
        &mut self,
        cx: &mut AppCx,
        index: usize,
        r: Rect,
        interaction: f32,
        reveal: f32,
        focus: bool,
    ) {
        if self.cards.contains_key(&index) {
            self.touch_card(index);
        }
        self.request_card(index);
        let lang = cx.settings.language;
        let ui = &mut *cx.ui;
        let t = ui.theme;
        let d = ui.views.photos;
        let entry = &self.album.entries[index];
        let identity = id(&entry.path);
        let key = id2(cx.wid, identity);
        let (stem, ext) = entry.name().rsplit_once('.').unwrap_or((entry.name(), ""));
        let color = tint(t, ext);
        let signal = self.signals.get(&index).copied();
        let cover = self
            .cards
            .get(&index)
            .and_then(Option::as_ref)
            .filter(|_| ui.views.video.artwork);
        let labels = self.labels.get(&index).filter(|_| ui.views.video.metadata);
        let duration = self.durations.get(&index).copied();
        let pending =
            !self.cards.contains_key(&index) || self.browse.opening_recording == Some(identity);
        let broken = !pending && duration.is_none();
        let current = self.browse.recording.filter(|s| s.0 == identity);
        let playing = current.is_some_and(|s| s.1);
        let active = ui.anim(
            id2(key, 0xb042),
            if current.is_some() { 1. } else { 0. },
            motion::BASE,
            Ease::Soft,
        );
        let enabled = cx.settings.mixer.pcm && !broken;
        let amount = ui.anim(
            id2(key, 0xb043),
            if enabled && playing { 1. } else { 0. },
            motion::FAST,
            Ease::Out,
        );
        let radius = (d.media_radius + 8.).min(r.h * 0.45);
        let focus_fill = t
            .accent
            .fade(0.075 * interaction + 0.115 * active + if focus { 0.06 } else { 0. });
        if focus_fill.a > 0.001 {
            ui.p.rect(r, radius, Paint::Solid(focus_fill));
        }
        if focus {
            ui.p.stroke_rect(r.inset(1.), radius, 2., t.accent_line);
        }
        let [slot, title_cell, elapsed, control] = regions(d, r);
        if !slot.is_empty() {
            let art = artwork(d, r);
            let round = d.media_radius.min(art.h * 0.32);
            if let Some(image) = cover {
                ui.p.bitmap_card(art, round, t.surface_sunken, || Some(image.clone()));
                ui.p.stroke_rect(art.inset(0.5), round, 1., t.ink.fade(0.09));
            } else {
                badge(
                    ui,
                    art,
                    round,
                    if broken { t.danger } else { color },
                    signal,
                    reveal,
                );
            }
            if self.album.starred(index) {
                let star = Rect::new(art.x + 4., art.bottom() - 19., 16., 16.);
                ui.icon(Icon::IHeartSolid, star.inset(-1.), Color::BLACK.fade(0.26));
                ui.icon(Icon::IHeartSolid, star, Color::WHITE);
            }
        }
        let text_box = title_cell.center_box((title_cell.w - 12.).max(0.), title_cell.h);
        let show_time = !elapsed.is_empty() && duration.is_some();
        let label = text_box.center_box(text_box.w, 46.);
        let title = labels
            .map(|s| s.0.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(stem);
        let artist = labels.map(|s| s.1.as_str()).filter(|s| !s.is_empty());
        let label_style = if ui.touch && text_box.w > 156. {
            &text::TITLE_MD
        } else {
            &text::TITLE_SM
        };
        let short = ui.p.ellipsize(label_style, title, label.w - 4.);
        ui.p.text_in(label.split_top(24.).0, label_style, &short, t.ink, 0.);
        let format = ext.to_ascii_uppercase();
        let caption = if broken {
            lang.text("Файл недоступен", "Unavailable").into()
        } else if let Some(artist) = artist {
            format!("{artist}  ·  {format}")
        } else if let Some(signal) = signal.filter(|_| text_box.w >= 120.) {
            let channels = crate::apps::video::channel_layout(lang, usize::from(signal.channels));
            let frequency = crate::apps::video::sample_rate(lang, u64::from(signal.rate));
            let details = format!("{format}  ·  {frequency}  ·  {channels}");
            if ui.p.measure(&text::BODY_SM, &details) > text_box.w - 4. {
                format!("{format}  ·  {channels}")
            } else {
                details
            }
        } else {
            format
        };
        let details = ui.p.ellipsize(&text::BODY_SM, &caption, label.w - 4.);
        ui.p.text_in(
            label.split_bottom(19.).1,
            &text::BODY_SM,
            &details,
            t.ink_muted,
            0.,
        );
        if show_time {
            let length = duration.unwrap_or_default();
            let label = match current {
                Some((_, _, position)) if d.audio_time == 1 => {
                    let n = (length * f64::from(position)) as usize;
                    format!("{}:{:02}", n / 60, n % 60)
                }
                Some((_, _, position)) if d.audio_time == 0 && position < 1. => {
                    let n = libm::ceil(length * (1. - f64::from(position))) as usize;
                    format!("−{}:{:02}", n / 60, n % 60)
                }
                _ => {
                    let n = (length as usize).max(1);
                    format!("{}:{:02}", n / 60, n % 60)
                }
            };
            ui.p.text_in(
                elapsed,
                &text::LABEL_13,
                &label,
                t.ink_muted.mix(t.accent_text, active),
                0.5,
            );
        }

        // Cross-fade the current icon set while the material picks up the
        // accent. The shared animation clock snaps both on reduced motion.
        let accent = t.accent.mix(color, 0.2);
        if !control.is_empty() {
            let side =
                d.audio_button - if ui.touch { 0. } else { 4. } + 2.5 * interaction + 2. * amount;
            let circle = control.center_box(side, side);
            let bg = t.surface_raised.mix(accent, 0.13 + amount * 0.87);
            ui.lens(circle, side * 0.5, bg.fade(d.glass));
            if pending {
                ui.activity(circle.center_box(15., 15.), t.ink_muted);
            } else if !enabled {
                ui.icon(Icon::IChevR, circle.center_box(17., 17.), t.ink);
            } else {
                if amount < 1. {
                    let size = 17. - 5. * amount;
                    ui.icon(
                        Icon::IPlay,
                        circle.center_box(size, size),
                        t.ink.fade(1. - amount),
                    );
                }
                if amount > 0. {
                    let size = 12. + 5. * amount;
                    ui.icon(
                        Icon::IPause,
                        circle.center_box(size, size),
                        t.on_accent.fade(amount),
                    );
                }
            }
        }
        let start = text_box.x;
        let end = if elapsed.x == title_cell.right() {
            elapsed.right()
        } else {
            text_box.right()
        };
        let divider = Rect::new(start, r.bottom() - 0.5, end - start, 1.);
        ui.p.rect(
            divider,
            0.5,
            Paint::Solid(t.ink.fade(0.075 * (1. - active))),
        );
        if let Some((_, _, progress)) = current.filter(|_| d.audio_progress) {
            ui.p.rect(
                Rect::new(divider.x, divider.y - 3., divider.w, 2.),
                1.,
                Paint::Solid(t.ink.fade(0.12)),
            );
            ui.p.rect(
                Rect::new(divider.x, divider.y - 3., divider.w * progress * active, 2.),
                1.,
                Paint::Solid(accent),
            );
        }
    }
}

#[test]
fn order_and_visibility_control_hit_targets_without_changing_the_row() {
    const HTML: &str = include_str!("../../../../../assets/apps/photos/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/photos/v1/style.css");
    let area = Rect::new(10., 130., 460., 84.);
    let d = Design::parse(HTML, CSS).unwrap();
    let [art, title, time, action] = regions(d, area);
    assert_eq!(action.right(), area.right());
    assert_eq!(time.right(), action.x);
    assert_eq!(art.right(), title.x);
    assert!(on_play(d, area, action.center()));
    assert!(!on_play(d, area, title.center()));
    let (head, rest) = HTML.split_once("<nav id=\"photos-recording\">").unwrap();
    let (_, tail) = rest.split_once("</nav>").unwrap();
    let modified = format!(
        "{head}<nav id=\"photos-recording\"><button data-action=\"play\"></button><button data-action=\"open\"></button></nav>{tail}"
    );
    let d = Design::parse(&modified, CSS).unwrap();
    let [a, t, e, button] = regions(d, area);
    assert!(a.is_empty() && e.is_empty());
    assert_eq!(t.right(), area.right());
    assert_eq!(button.x, area.x);
    assert!(on_play(d, area, button.center()));
    assert!(!on_play(d, area, action.center()));
    let hidden = modified.replace("<button data-action=\"play\"></button>", "");
    let d = Design::parse(&hidden, CSS).unwrap();
    assert_eq!(regions(d, area)[1], area);
    assert!(!on_play(d, area, button.center()));
}
