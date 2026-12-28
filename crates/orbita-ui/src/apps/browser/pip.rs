//! Picture-in-picture belongs to a single visible page. Keep a node id
//! here, never a second player, a copy of decoded media or a stream handle.
mod floating;
mod seek;
use super::{
    BrowserApp, Panel, Tab,
    resources::{Resources, Surface},
};
use crate::{
    Color, Rect, Vec2,
    apps::{AppCx, video::Embedded},
    gfx::{Paint, Shadow},
    icons::Icon,
    input::Key,
    ui::{CursorKind, Ui, id2},
};
use floating::Owner;
use orbita_abi::appearance::Language;

#[derive(Clone, Copy)]
pub(super) struct Overlay {
    pub(super) key: u32,
    pub(super) bounds: Rect,
    right: bool,
    bottom: bool,
    large: bool,
    drag: Option<Grab>,
    scrub: seek::Scrub,
    pin: Option<Owner>,
    now: f64,
}

#[derive(Clone, Copy)]
struct Grab {
    offset: Vec2,
    origin: Vec2,
    moved: bool,
}

impl Overlay {
    fn new(key: u32, aspect: f32) -> Self {
        let width = (180. * aspect).clamp(172., 360.);
        Self {
            key,
            bounds: Rect::new(0., 0., width, width / aspect),
            right: true,
            bottom: true,
            large: false,
            drag: None,
            scrub: seek::Scrub::default(),
            pin: None,
            now: -1.,
        }
    }
}

impl Resources {
    pub(super) fn in_pip(&self, key: u32) -> bool {
        self.pip.is_some_and(|overlay| overlay.key == key)
    }

    fn aspect(&self, key: u32) -> Option<f32> {
        let Surface::Movie(movie) = self.surfaces.get(&key)? else {
            return None;
        };
        let (w, h) = movie.size();
        (w != 0 && h != 0 && !movie.audio_only()).then(|| (w as f32 / h as f32).clamp(0.58, 2.4))
    }
}

impl Tab {
    fn pip_source(&self, key: u32) -> Option<f32> {
        if self.panel != Panel::Page || self.session.hidden || self.pending.is_some() || self.resources.fullscreen.is_some() {
            return None;
        }
        let tree = &self.document.tree;
        let node = &tree.nodes[tree.index(key)?];
        if node.tag != "video" || node.has("disablepictureinpicture") {
            return None;
        }
        self.resources.aspect(key)
    }

    /// The JS bridge separately checks for a trusted activation before entry.
    pub(super) fn request_pip(&mut self, target: Option<u32>) -> bool {
        let Some(key) = target else {
            return self.resources.pip.take().is_some();
        };
        let Some(aspect) = self.pip_source(key) else {
            return false;
        };
        if !self.resources.in_pip(key) {
            self.resources.pip = Some(Overlay::new(key, aspect));
        }
        true
    }

    pub(super) fn pip_node(&self) -> Option<(u32, u16, u16)> {
        let overlay = self.resources.pip?;
        self.pip_source(overlay.key)?;
        Some((
            overlay.key,
            overlay.bounds.w as u16,
            overlay.bounds.h as u16,
        ))
    }
}

impl BrowserApp {
    pub(super) fn close_pip(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.resources.pip = None;
        }
    }
}

impl Overlay {
    /// Keep the entire card away from the address/search bars, even after
    /// the phone rotates, the browser narrows or a stream changes aspect.
    fn safe(body: Rect, touch: bool, bar: f32) -> Option<Rect> {
        let outer = body.inset(if touch { 10. } else { 12. });
        let pane = if touch {
            outer.split_top(bar.min(56.)).1.split_bottom(bar.min(56.)).0
        } else {
            outer.split_top(bar.min(52.)).1
        };
        (pane.w >= 152. && pane.h >= 100.).then_some(pane)
    }

    fn target(&self, pane: Rect, aspect: f32) -> Rect {
        // Thin portrait films and ultra-wide clips are letterboxed into
        // the control surface. A small phone still has usable buttons.
        let limit = (pane.w * if self.large { 0.91 } else { 0.58 })
            .min(if self.large { 560. } else { 328. })
            .max(172.)
            .min(pane.w);
        let h_limit = (pane.h * if self.large { 0.87 } else { 0.58 })
            .max(116.)
            .min(pane.h);
        let width = limit.min(h_limit * aspect).max(152.).min(pane.w);
        let height = (width / aspect).max(100.).min(h_limit);
        Rect::new(
            if self.right {
                pane.right() - width
            } else {
                pane.x
            },
            if self.bottom {
                pane.bottom() - height
            } else {
                pane.y
            },
            width,
            height,
        )
    }

    fn constrain(mut bounds: Rect, pane: Rect) -> Rect {
        bounds.w = bounds.w.min(pane.w);
        bounds.h = bounds.h.min(pane.h);
        bounds.x = bounds
            .x
            .clamp(pane.x, (pane.right() - bounds.w).max(pane.x));
        bounds.y = bounds
            .y
            .clamp(pane.y, (pane.bottom() - bounds.h).max(pane.y));
        bounds
    }

    fn frame(&mut self, pane: Rect, aspect: f32, ui: &mut Ui) {
        let mut goal = self.target(pane, aspect);
        let dt = (ui.now - self.now).max(0.).min(0.1) as f32;
        let first = self.now < 0.;
        self.now = ui.now;
        if self.scrub.held() {
            // Do not slide the rail out from under a held finger.
            self.bounds = Self::constrain(self.bounds, pane);
            return;
        }
        if let Some(grab) = &mut self.drag {
            let delta = ui.mouse.sub(grab.origin);
            if !grab.moved && delta.length() >= if ui.touch { 8. } else { 4. } {
                grab.moved = true;
                if let Some(owner) = ui.active {
                    // Do not count a completed drag as the first tap in a double tap.
                    ui.capture_gesture(owner);
                }
            }
            if grab.moved {
                let p = ui.mouse.sub(grab.offset);
                goal.x = p.x;
                goal.y = p.y;
                self.bounds = Self::constrain(goal, pane);
                let center = self.bounds.center();
                self.right = center.x >= pane.center().x;
                self.bottom = center.y >= pane.center().y;
            }
            return;
        }
        if !ui.look.animations {
            self.bounds = goal;
            return;
        }
        let start = if first {
            goal.scale_about(goal.center(), 0.89)
        } else {
            self.bounds
        };
        let distance = start.center().sub(goal.center()).length()
            + (start.w - goal.w).abs()
            + (start.h - goal.h).abs();
        if distance <= 0.7 {
            self.bounds = goal;
        } else {
            let k = 1. - libm::expf(-23. * if first { 0. } else { dt });
            self.bounds = Self::constrain(start.lerp(&goal, k), pane);
            ui.anims.mark_active();
        }
    }
}

fn glyph(ui: &mut Ui, rect: Rect, return_to_page: bool) {
    let outline = rect.center_box(20., 15.);
    ui.p.stroke_rect(outline, 3., 1.45, Color::WHITE);
    let tile = Rect::new(outline.right() - 10.2, outline.bottom() - 8., 8., 5.6);
    ui.p.rect(tile, 1.3, Paint::Solid(Color::WHITE));
    if return_to_page {
        let b = Rect::new(outline.x + 3., outline.y + 3., 4.5, 4.5);
        ui.p.rect(b.split_top(1.45).0, 0.55, Paint::Solid(Color::WHITE));
        ui.p.rect(b.split_left(1.45).0, 0.55, Paint::Solid(Color::WHITE));
    }
}

fn control(ui: &mut Ui, owner: u64, rect: Rect, icon: Option<Icon>, tip: &str, back: bool) -> bool {
    let event = ui.interact(owner, rect);
    if event.hovered {
        ui.cursor = CursorKind::Hand;
        if !ui.touch {
            ui.show_tooltip(tip, rect);
        }
    }
    let hover = ui.hover_t(owner, event.hovered && !event.down);
    let size = rect.w.min(rect.h).min(38.) - 4. + 2. * hover;
    let circle = rect.center_box(size, size);
    let fill = Color::BLACK.fade(0.60 - 0.13 * hover);
    if ui.views.browser.media_glass {
        ui.lens(circle, size * 0.5, fill);
    } else {
        ui.p.rect(circle, size * 0.5, Paint::Solid(fill));
    }
    let button = if event.down { 14. } else { 16. + hover };
    match icon {
        Some(icon) => ui.icon(icon, circle.center_box(button, button), Color::WHITE),
        None => glyph(ui, circle, back),
    }
    event.clicked
}

impl Resources {
    pub(super) fn video_buttons(&mut self, ui: &mut Ui, key: u32, id: u64, area: Rect, lang: Language, pip: bool) {
        if area.w < 156. || area.h < 104. {
            return;
        }
        let Some(aspect) = self.aspect(key) else {
            return;
        };
        let slot = Rect::new(area.right() - 49., area.y + 3., 46., 46.);
        let owner = id2(id, 0x706970);
        let expand = id2(id, 0x66756c6c);
        let visible = ui.touch
            || ui.hovering(area)
            || ui.active == Some(owner)
            || ui.active == Some(expand)
            || matches!(self.surfaces.get(&key), Some(Surface::Movie(m)) if !m.playing());
        let alpha = ui.hover_t(id2(owner, 1), visible);
        if alpha > 0.01 {
            ui.p.push_opacity(alpha);
            ui.p.fresh_lenses();
            let enter = pip && control(
                ui,
                owner,
                slot,
                None,
                lang.text("Картинка в картинке", "Picture in picture"),
                false,
            );
            let fullscreen = control(
                ui,
                expand,
                if pip { Rect::new(slot.x - slot.w, slot.y, slot.w, slot.h) } else { slot },
                Some(Icon::IFullscreen),
                lang.text("На весь экран", "Full screen"),
                false,
            );
            ui.p.pop_opacity();
            if fullscreen {
                self.fullscreen = Some(super::fullscreen::Video::new(key));
                ui.anims.mark_active();
            } else if enter {
                self.pip = Some(Overlay::new(key, aspect));
                ui.anims.mark_active();
            }
        }
    }

    pub(super) fn placeholder(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        radius: f32,
        owner: u64,
        controls: bool,
        lang: Language,
    ) {
        let theme = ui.theme;
        let neutral = theme.surface_sunken;
        ui.p.rect(
            area,
            radius,
            Paint::Linear {
                angle: 146.,
                c0: neutral.mix(theme.amb_blue, 0.23),
                c1: neutral,
                c2: neutral.mix(theme.accent, 0.08),
                mid: 0.70,
            },
        );
        if area.w < 46. || area.h < 46. {
            return;
        }
        let caption = area.w >= 206. && area.h >= 112.;
        let height = if caption { 86. } else { 44. };
        let button = area.center_box(if caption { 188. } else { 44. }, height);
        let resp = if controls {
            ui.interact(owner, button)
        } else {
            Default::default()
        };
        let gain = ui.hover_t(owner, resp.hovered && !resp.down);
        let mid = button.split_top(44.).0.center_box(44., 44.);
        let color = theme.accent_text.mix(Color::BLACK, 0.34);
        ui.p.rect(mid, 16., Paint::Solid(color.fade(0.85 + 0.15 * gain)));
        ui.p.stroke_rect(mid, 16., 1., Color::WHITE.fade(0.30));
        glyph(ui, mid, true);
        if caption {
            ui.p.text_in(
                button.split_bottom(30.).1,
                &crate::tokens::text::LABEL_MD,
                if controls {
                    lang.text("Вернуть на страницу", "Return to page")
                } else {
                    lang.text("Картинка в картинке", "Picture in picture")
                },
                theme.ink,
                0.5,
            );
        }
        if resp.hovered {
            ui.cursor = CursorKind::Hand;
        }
        if resp.clicked {
            self.pip = None;
            ui.anims.mark_active();
        }
    }
}

impl BrowserApp {
    pub(super) fn page_with_pip(&mut self, cx: &mut AppCx, body: Rect) {
        let tab = &mut self.tabs[self.active];
        // The native shortcut is a user action even if a site's JS hides
        // standard controls. Respect the same opt-out as the overlay button.
        if cx.focused
            && !cx.ui.keys_taken
            && cx.ui.popup.is_none()
            && cx.ui.input.keys.iter().any(|k| {
                k.down && k.key == Key::Char('p') && k.mods.ctrl && k.mods.shift && !k.mods.alt
            })
        {
            let target = if tab.resources.pip.is_some() {
                None
            } else {
                tab.resources.loaded_movie().map(|(key, _, _)| key)
            };
            if tab.request_pip(target) {
                cx.ui.keys_taken = true;
                cx.ui.anims.mark_active();
            }
        }
        let mut shield = false;
        if let Some(mut pip) = tab.resources.pip.filter(|p| p.pin.is_none()) {
            if let Some((aspect, pane)) = tab.pip_source(pip.key).zip(Overlay::safe(
                body,
                cx.ui.touch,
                cx.ui.views.browser.height,
            )) {
                let ui = &mut *cx.ui;
                if !cx.focused || !pip.owns(ui, cx.wid) || ui.popup.is_some() {
                    pip.drag = None;
                    pip.scrub.cancel();
                }
                pip.frame(pane, aspect, ui);
                shield = pip.drag.is_some()
                    || (ui.hovering(pip.bounds)
                        && (ui.active.is_none() || ui.left_pressed() || ui.left_released()))
                    || pip.owns(ui, cx.wid);
                tab.resources.pip = Some(pip);
                if cx.focused
                    && !ui.keys_taken
                    && ui.popup.is_none()
                    && ui.input.pressed(Key::Escape)
                {
                    tab.request_pip(None);
                    ui.keys_taken = true;
                    ui.anims.mark_active();
                }
            } else {
                tab.resources.pip = None;
            }
        }
        let held = shield.then(|| cx.ui.hold_input());
        tab.ui(cx, body);
        if let Some(input) = held {
            cx.ui.resume_input(input)
        }
        self.draw_pip(cx, body);
    }

    pub(super) fn draw_pip(&mut self, cx: &mut AppCx, body: Rect) {
        let tab = &mut self.tabs[self.active];
        if tab.resources.pip.is_some_and(|pip| pip.pin.is_some()) {
            return;
        }
        let Some(mut overlay) = tab.resources.pip.take() else {
            return;
        };
        if overlay.now < 0. {
            // Entry was requested by the document in this frame. The
            // page has already painted, so do not tick the decoder twice.
            tab.resources.pip = Some(overlay);
            cx.ui.anims.mark_active();
            return;
        }
        if tab.pip_source(overlay.key).is_none() || body.intersect(&overlay.bounds).is_empty() {
            return;
        }
        let Some(Surface::Movie(movie)) = tab.resources.surfaces.get_mut(&overlay.key) else {
            return;
        };
        let action = overlay.draw(
            cx,
            movie,
            &tab.resources.captions,
            tab.language,
            !tab.private,
        );
        if action == Action::Pin && !tab.private && cx.focused {
            overlay.pin = Some(Owner::for_tab(cx.wid, tab));
            overlay.drag = None;
            overlay.scrub.cancel();
        }
        if matches!(action, Action::Keep | Action::Pin) {
            tab.resources.show_live(overlay.key, true);
            tab.resources.pip = Some(overlay);
        }
        if action != Action::Keep {
            cx.ui.anims.mark_active();
        }
    }
}

#[derive(PartialEq, Eq)]
enum Action {
    Keep,
    Pin,
    Return,
    Stop,
}

impl Overlay {
    fn scope(self, owner: u64) -> u64 {
        id2(id2(owner, 0x706970), self.key as u64)
    }

    fn owns(self, ui: &Ui, owner: u64) -> bool {
        let scope = self.scope(owner);
        ui.active
            .is_some_and(|a| (0..=6).any(|i| id2(scope, i) == a))
    }

    fn draw(
        &mut self,
        cx: &mut AppCx,
        movie: &mut Embedded,
        captions: &super::resources::captions::Captions,
        lang: Language,
        can_pin: bool,
    ) -> Action {
        let area = self.bounds;
        let scope = self.scope(cx.wid);
        let radius = if cx.ui.touch { 18. } else { 15. };
        let ui = &mut *cx.ui;
        ui.p.shadow(
            area,
            radius,
            Shadow::new(0., 7., 17., 0., Color::BLACK.fade(0.40)),
        );
        ui.p.rect(area, radius, Paint::Solid(Color::BLACK));
        ui.push_clip(area, radius);
        if !movie.draw_attached(cx, scope, area) {
            cx.ui.pop_clip();
            movie.pause();
            return Action::Stop;
        }
        let ui = &mut *cx.ui;
        let playing = movie.playing();
        if playing {
            ui.anims.mark_active();
        }
        let visible = ui.touch || ui.hovering(area) || !playing || self.owns(ui, cx.wid);
        let alpha = ui.hover_t(id2(scope, 7), visible);
        let row = area.inset(4.);
        let show = alpha > 0.01;
        let icons = area.w > 172. && area.h >= 120.;
        let controls = if icons { 44. } else { 38. };
        let (top, _) = row.split_top(controls);
        let (_, bottom) = row.split_bottom(controls);
        let left = top.split_left(controls).0;
        let right = top.split_right(controls).1;
        let play = bottom.split_left(controls).0;
        let sound = bottom.split_right(controls).1;
        let window = if show && ui.views.browser.media().any(|action| action == 1) {
            seek::Span::new(movie.buffered_start(), movie.buffered(), movie.live(), movie.loading())
        } else {
            None
        };
        let safe = if show && (area.h > 120. || window.is_some()) {
            area.split_bottom(controls).0
        } else {
            area
        };
        captions.paint(ui, self.key, safe, movie.position());
        let mut action = Action::Keep;
        if show {
            ui.p.push_opacity(alpha);
            ui.p.fresh_lenses();
            if control(
                ui,
                id2(scope, 1),
                left,
                Some(Icon::IClose),
                lang.text("Закрыть и приостановить", "Close and pause"),
                false,
            ) {
                movie.pause();
                action = Action::Stop;
            }
            if control(
                ui,
                id2(scope, 2),
                right,
                None,
                lang.text("На страницу", "Return to page"),
                true,
            ) {
                action = Action::Return;
            }
            if can_pin {
                let pin = top.center_box(controls, controls);
                let title = if self.pin.is_some() {
                    lang.text("Только в браузере", "Only inside browser")
                } else {
                    lang.text("Поверх окон", "Keep above other windows")
                };
                if control(ui, id2(scope, 5), pin, Some(Icon::IPin), title, false) {
                    action = Action::Pin;
                }
                if self.pin.is_some() {
                    let bar = pin.center_box(10., 2.7).translate(Vec2::new(0., 11.5));
                    ui.p.rect(bar, 1.35, Paint::Solid(ui.theme.accent));
                }
            }
            if control(
                ui,
                id2(scope, 3),
                play,
                Some(if playing { Icon::IPause } else { Icon::IPlay }),
                if playing {
                    lang.text("Пауза", "Pause")
                } else {
                    lang.text("Продолжить", "Play")
                },
                false,
            ) {
                if playing {
                    movie.pause()
                } else {
                    movie.play()
                }
                ui.anims.mark_active();
            }
            let muted = movie.muted();
            if movie.has_audio()
                && control(
                    ui,
                    id2(scope, 4),
                    sound,
                    Some(if muted { Icon::IMute } else { Icon::IVolume }),
                    if muted {
                        lang.text("Включить звук", "Unmute")
                    } else {
                        lang.text("Выключить звук", "Mute")
                    },
                    false,
                )
            {
                movie.set_muted(!muted);
                ui.anims.mark_active();
            }
            if let Some(span) = window {
                let seek = id2(scope, 6);
                let slot = bottom.inset_xy(controls, 0.);
                self.scrub.draw(ui, seek, slot, span, movie);
                if self.scrub.held() && ui.left_pressed() {
                    ui.capture_gesture(seek);
                }
            }
            ui.p.pop_opacity();
        }
        if window.is_none() {
            self.scrub.cancel();
        }
        if window.is_none() && movie.duration() > 0. {
            let rail = Rect::new(
                area.x + radius,
                area.bottom() - 4.,
                area.w - 2. * radius,
                1.8,
            );
            let played = (movie.position() / movie.duration()).clamp(0., 1.) as f32;
            ui.p.rect(rail, 0.9, Paint::Solid(Color::WHITE.fade(0.26)));
            ui.p.rect(
                rail.split_left(rail.w * played).0,
                0.9,
                Paint::Solid(Color::WHITE.fade(0.92)),
            );
        }
        let drag = id2(scope, 0);
        let response = ui.interact(drag, area);
        if response.pressed {
            self.drag = Some(Grab {
                origin: ui.mouse,
                offset: ui.mouse.sub(Vec2::new(area.x, area.y)),
                moved: false,
            });
            if response.double_clicked {
                self.large = !self.large;
                self.drag = None;
                ui.anims.mark_active();
            }
        }
        if response.hovered || self.drag.is_some() {
            ui.cursor = CursorKind::Hand
        }
        if self.drag.is_some() && (!response.down || ui.active != Some(drag)) {
            self.drag = None;
            ui.anims.mark_active();
        }
        ui.pop_clip();
        ui.p.stroke_rect(area, radius, 1., Color::WHITE.fade(0.30));
        action
    }
}
