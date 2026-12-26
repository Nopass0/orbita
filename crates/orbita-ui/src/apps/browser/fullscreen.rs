//! The compositor presents the existing decoder over its window. Neither the
//! window rect nor the page viewport changes. Only the trusted media surface
//! and origin badge can paint while a video owns that layer.
use super::{BrowserApp, Panel, Tab, resources::Surface};
use crate::{
    Color,
    apps::AppCx,
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    input::Key,
    tokens::text,
    ui::{CursorKind, Ui, id2},
};
use alloc::{borrow::Cow, format, string::String};
use orbita_abi::appearance::Language;

pub(super) struct Video {
    pub(super) key: u32,
    pub(super) shown: bool,
    origin: String,
    swipe: Option<Vec2>,
}

impl Video {
    pub(super) fn new(key: u32) -> Self {
        Self {
            key,
            shown: false,
            origin: String::new(),
            swipe: None,
        }
    }

    // A vertical pull in the picture exits. A seek, a horizontal movement
    // and a pull started on the system bars never acquire the gesture.
    fn pull(&mut self, ui: &Ui, area: Rect) -> bool {
        if !ui.touch || ui.popup.is_some() {
            self.swipe = None;
            return false;
        }
        if ui.left_pressed() {
            self.swipe = ui.hovering(area).then_some(ui.mouse);
        }
        if ui.left_released()
            && let Some(start) = self.swipe.take()
        {
            let delta = ui.mouse.sub(start);
            return delta.y > (area.h * 0.16).clamp(54., 96.) && delta.y > 1.5 * delta.x.abs();
        }
        false
    }
}

fn origin(url: &str, lang: Language) -> String {
    let Some(address) = orbita_web::Address::parse(url) else {
        return lang.text("На устройстве", "On this device").into();
    };
    format!(
        "{}://{}",
        if address.secure() { "https" } else { "http" },
        address.authority()
    )
}

// Keep the right edge of a long hostname visible, including its real suffix
// and non-default port. Never use a page title, author text or editable URL.
fn fitted_origin<'a>(ui: &Ui, label: &'a str, width: f32) -> Cow<'a, str> {
    if ui.p.measure(&text::LABEL_13, label) <= width {
        return label.into();
    }
    let mut boundaries = label.char_indices();
    let mut start = label.len();
    let available = width - ui.p.measure(&text::LABEL_13, "…");
    while let Some((i, _)) = boundaries.next_back() {
        if ui.p.measure(&text::LABEL_13, &label[i..]) > available {
            break;
        }
        start = i;
    }
    format!("…{}", &label[start..]).into()
}

impl Tab {
    fn fullscreen_loop(&self, key: u32) -> Option<bool> {
        if self.panel != Panel::Page
            || self.session.hidden
            || self.pending.is_some()
            || self.resources.pip.is_some()
            || self.problem.is_some()
        {
            return None;
        }
        let tree = &self.document.tree;
        let node = &tree.nodes[tree.index(key)?];
        let Surface::Movie(movie) = self.resources.surfaces.get(&key)? else {
            return None;
        };
        (node.tag == "video" && !movie.audio_only() && movie.size().0 != 0)
            .then(|| node.has("loop"))
    }

    /// Called only after checking the native click in the browser event loop.
    pub(super) fn request_fullscreen(&mut self, target: Option<u32>) -> bool {
        let Some(key) = target else {
            return self.resources.fullscreen.take().is_some();
        };
        if self.resources.visible_video != Some(key) || self.fullscreen_loop(key).is_none() {
            return false;
        }
        if let Some(current) = self.resources.fullscreen.as_ref() {
            return current.key == key;
        }
        self.resources.fullscreen = Some(Video::new(key));
        true
    }
}

impl BrowserApp {
    pub(crate) fn fullscreen_video(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|tab| tab.resources.fullscreen.is_some())
    }

    pub(super) fn fullscreen_ui(&mut self, cx: &mut AppCx, body: Rect) -> bool {
        let tab = &mut self.tabs[self.active];
        let owner = cx.ui.fullscreen == Some(cx.wid);
        let Some(video) = tab.resources.fullscreen.as_ref() else {
            // A tab shortcut, navigation or document.exitFullscreen() ran
            // between frames. Do not expose a page at monitor dimensions.
            if owner {
                cx.ui.fullscreen = None;
                cx.ui.anims.mark_active();
                cx.ui.p.rect(body, 0., Paint::Solid(Color::BLACK));
            }
            return owner;
        };
        let key = video.key;
        let looping = tab.fullscreen_loop(key);
        let keyboard = cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none();
        let escape =
            keyboard && (cx.ui.input.pressed(Key::Escape) || cx.ui.input.pressed(Key::F(11)));
        if !cx.focused || looping.is_none() || escape || (video.shown && !owner && !cx.ui.touch) {
            tab.resources.fullscreen = None;
            if escape {
                cx.ui.keys_taken = true;
            }
            if owner {
                cx.ui.fullscreen = None;
            }
            cx.ui.anims.mark_active();
            if owner {
                cx.ui.p.rect(body, 0., Paint::Solid(Color::BLACK));
            }
            return owner;
        }
        let lang = tab.language;
        if !video.shown {
            let source = origin(tab.url(), lang);
            let video = tab.resources.fullscreen.as_mut().unwrap();
            video.shown = true;
            video.origin = source;
            if !cx.ui.touch {
                cx.ui.fullscreen = Some(cx.wid);
            }
            cx.ui.hide_keyboard = true;
            cx.ui.focus = None;
            cx.ui.anims.mark_active();
        }
        tab.session.now = (cx.ui.now * 1000.) as u64;
        if tab.session.timed() {
            cx.ui.anims.mark_active();
        }
        if keyboard && let Some(Surface::Movie(movie)) = tab.resources.surfaces.get_mut(&key) {
            let input = &cx.ui.input;
            if input.pressed(Key::Space) {
                if movie.playing() {
                    movie.pause();
                } else {
                    movie.play();
                }
            } else if input.pressed(Key::Left) || input.pressed(Key::Right) {
                let by = if input.pressed(Key::Left) { -5. } else { 5. };
                movie.seek(movie.position() + by);
            }
        }
        let ui = &mut *cx.ui;
        let video = tab.resources.fullscreen.as_mut().unwrap();
        let header = body.inset(8.).split_top(46.).0;
        let width = (ui.p.measure(&text::LABEL_13, &video.origin) + 68.).clamp(202., 390.);
        let badge = header.split_left(width.min(header.w)).0;
        let exit = id2(cx.wid, 0x66756c6c);
        let area = body.split_bottom(ui.views.browser.media_height + 16.).0;
        let pull = video.pull(ui, area.split_top(56.).1);
        let held = (pull || ui.hovering(badge) || ui.active == Some(exit)).then(|| ui.hold_input());
        let scope = cx.id("browser");
        tab.resources.draw_media(
            cx,
            scope,
            key,
            body,
            0.,
            false,
            true,
            looping.unwrap(),
            false,
        );
        let ui = &mut *cx.ui;
        if let Some(input) = held {
            ui.resume_input(input);
        }
        let event = ui.interact(exit, badge);
        if event.hovered {
            ui.cursor = CursorKind::Hand;
        }
        let hover = ui.hover_t(exit, event.hovered && !event.down);
        let ink = Color::BLACK.fade(0.74 - 0.12 * hover);
        if ui.views.browser.media_glass {
            ui.p.fresh_lenses();
            ui.lens(badge, 23., ink);
        } else {
            ui.p.rect(badge, 23., Paint::Solid(ink));
        }
        let (symbol, labels) = badge.split_left(44.);
        let size = if event.down { 15. } else { 18. + hover };
        ui.icon(
            if ui.touch {
                Icon::IChevD
            } else {
                Icon::ICollapse
            },
            symbol.center_box(size, size),
            Color::WHITE,
        );
        let (source, hint) = labels.inset_xy(0., 5.).split_top(19.);
        let video = tab.resources.fullscreen.as_ref().unwrap();
        let label = fitted_origin(ui, &video.origin, (source.w - 16.).max(0.));
        ui.p.text_in(source, &text::LABEL_13, &label, Color::WHITE, 0.);
        let help = if ui.touch {
            lang.text("Выход · свайп вниз", "Exit · swipe down")
        } else {
            lang.text("Выйти · Esc", "Exit · Esc")
        };
        ui.p.text_in(hint, &text::LABEL_SM, help, Color::WHITE.fade(0.78), 0.);
        if pull || event.clicked {
            tab.resources.fullscreen = None;
            if ui.fullscreen == Some(cx.wid) {
                ui.fullscreen = None;
            }
            ui.active = None;
            ui.anims.mark_active();
        }
        true
    }
}
